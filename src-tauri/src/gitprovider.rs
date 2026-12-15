//! Connected Git accounts (GitHub for now): sign-in, the repositories an account can read, and the read-only
//! token that is copied to a server so it can fetch on its own.
//!
//! The token lives in the vault under `git:github:<login>`. What is not secret (the login, how the account was
//! connected, which servers hold a copy) is kept in `git-accounts.json` in the data folder, so the list shows
//! without unlocking anything. A copy on a server is the file `cred` in that site's state folder (mode 600, owned
//! by the account that runs the deploy); `run.sh` hands it to Git through `credential.helper=store --file=`.
//! The token is never placed in a remote address, a command line, job output or the audit log.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use crate::commands::{conn, AppState, Res};
use crate::deploy::valid_user;
use crate::detect::{self, Detected, Repo, KEY_FILES};
use crate::sitedeploy::{state_dir, valid_site_id};
use crate::ssh::sq;
use crate::store;
use crate::vault::Secret;

/// The public Client ID of the EdgePane GitHub App (device flow needs no secret; this is not a credential).
/// `EDGEPANE_GITHUB_CLIENT_ID` at build time overrides it, for a fork with its own app.
pub const CLIENT_ID: &str = match option_env!("EDGEPANE_GITHUB_CLIENT_ID") {
    Some(v) => v,
    None => "Iv23li5EhD3HF3UH6SWt",
};
const APP_SLUG: &str = match option_env!("EDGEPANE_GITHUB_APP_SLUG") {
    Some(v) => v,
    None => "edgepane",
};
const API: &str = "https://api.github.com";
const WEB: &str = "https://github.com";
const ID_PREFIX: &str = "git:github:";
const MAX_HOLDERS: usize = 200;
const MAX_FILE: usize = 300_000;

// ------------------------------------------------------------------------------------ accounts (no secrets)

/// A server and site that holds a copy of an account's token.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Holder {
    pub server: String,
    pub site: String,
    pub owner: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    /// also the vault id
    pub id: String,
    pub login: String,
    pub name: String,
    /// app: signed in through the GitHub App; token: a token that was pasted
    pub kind: String,
    /// the token stops working by itself (GitHub's default for app sign-ins is eight hours)
    pub expiring: bool,
    /// a classic token: it can read and write everything the person owns
    pub broad: bool,
    pub added_at: i64,
    pub holders: Vec<Holder>,
    /// the person disconnected it; these servers still have to be cleaned up
    pub disconnected: bool,
}

pub fn valid_login(s: &str) -> bool {
    !s.is_empty() && s.len() <= 39 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub fn valid_account_id(id: &str) -> bool {
    id.strip_prefix(ID_PREFIX).is_some_and(valid_login)
}

/// Tokens are letters, digits and underscores (and a hyphen in old ones). Anything else would let a pasted
/// value add lines or fields to the credential file.
pub fn valid_token(t: &str) -> bool {
    (20..=255).contains(&t.len()) && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The credential file's single line. `x-access-token` is the user name GitHub documents for its app tokens;
/// GitHub ignores the user name for the others.
pub fn cred_line(token: &str) -> Res<String> {
    if !valid_token(token) {
        return Err("That does not look like a GitHub token".into());
    }
    Ok(format!("https://x-access-token:{token}@github.com\n"))
}

/// (kind, broad): how a token was made, from its prefix. Classic tokens (`ghp_`) can read and write everything.
fn kind_of(token: &str) -> (&'static str, bool) {
    if token.starts_with("ghu_") {
        ("app", false)
    } else {
        ("token", token.starts_with("ghp_"))
    }
}

static META: Mutex<()> = Mutex::new(());

fn meta_path(root: &Path) -> PathBuf {
    root.join("git-accounts.json")
}

fn load_accounts(root: &Path) -> Vec<Account> {
    fs::read_to_string(meta_path(root)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_accounts(root: &Path, list: &[Account]) -> Res<()> {
    let p = meta_path(root);
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?).map_err(|e| format!("Could not save the account list: {e}"))?;
    fs::rename(&tmp, &p).map_err(|e| format!("Could not save the account list: {e}"))
}

/// Run `f` on the saved list and write it back, one at a time.
fn with_accounts<T>(root: &Path, f: impl FnOnce(&mut Vec<Account>) -> T) -> Res<T> {
    let _g = META.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load_accounts(root);
    let out = f(&mut list);
    save_accounts(root, &list)?;
    Ok(out)
}

/// Add an account, or replace one that was connected before (its servers are kept).
fn upsert(list: &mut Vec<Account>, mut a: Account) {
    if let Some(old) = list.iter_mut().find(|x| x.id == a.id) {
        a.holders = std::mem::take(&mut old.holders);
        a.added_at = old.added_at;
        *old = a;
    } else {
        list.push(a);
    }
}

fn note_holder(list: &mut [Account], id: &str, h: Holder) {
    if let Some(a) = list.iter_mut().find(|x| x.id == id) {
        a.holders.retain(|x| !(x.server == h.server && x.site == h.site));
        a.holders.push(h);
        if a.holders.len() > MAX_HOLDERS {
            let extra = a.holders.len() - MAX_HOLDERS;
            a.holders.drain(..extra);
        }
    }
}

fn drop_holder(list: &mut Vec<Account>, id: &str, server: &str, site: &str) {
    if let Some(a) = list.iter_mut().find(|x| x.id == id) {
        a.holders.retain(|x| !(x.server == server && x.site == site));
    }
    // a disconnected account with nothing left to clean up is gone
    list.retain(|a| !(a.disconnected && a.holders.is_empty()));
}

// --------------------------------------------------------------------------------------------- GitHub calls

pub struct Gh {
    api: String,
    web: String,
    http: reqwest::Client,
}

fn form(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
    pub expires_in: u64,
}

#[derive(Debug, PartialEq)]
pub enum Poll {
    Pending,
    SlowDown(u64),
    Done { token: String, expiring: bool },
    Denied,
    Expired,
    Failed(String),
}

fn parse_device_start(v: &Value) -> Res<DeviceStart> {
    let s = |k: &str| v[k].as_str().map(str::to_string);
    match (s("device_code"), s("user_code"), s("verification_uri")) {
        (Some(device_code), Some(user_code), Some(verification_uri)) => {
            // only ever show or open GitHub's own page
            if !verification_uri.starts_with("https://github.com/") {
                return Err("GitHub sent an unexpected address, so the sign-in was stopped.".into());
            }
            Ok(DeviceStart { device_code, user_code, verification_uri, interval: v["interval"].as_u64().unwrap_or(5).clamp(1, 60), expires_in: v["expires_in"].as_u64().unwrap_or(900) })
        }
        _ => Err(match v["error"].as_str() {
            Some("device_flow_disabled") => "Device sign-in is turned off for the EdgePane app on GitHub.".to_string(),
            Some("incorrect_client_credentials") => "GitHub does not know this EdgePane app.".to_string(),
            _ => "GitHub did not start a sign-in.".to_string(),
        }),
    }
}

fn parse_poll(v: &Value) -> Poll {
    if let Some(t) = v["access_token"].as_str() {
        return Poll::Done { token: t.to_string(), expiring: v["expires_in"].is_number() || v["refresh_token"].is_string() };
    }
    match v["error"].as_str() {
        Some("authorization_pending") => Poll::Pending,
        Some("slow_down") => Poll::SlowDown(v["interval"].as_u64().unwrap_or(10).clamp(5, 120)),
        Some("access_denied") => Poll::Denied,
        Some("expired_token") | Some("bad_verification_code") | Some("incorrect_device_code") => Poll::Expired,
        Some("device_flow_disabled") => Poll::Failed("Device sign-in is turned off for the EdgePane app on GitHub.".into()),
        Some(other) => Poll::Failed(format!("GitHub refused the sign-in ({other}).")),
        None => Poll::Failed("GitHub sent an answer this app does not understand.".into()),
    }
}

/// What a failed call means, in words a person can act on. Never includes the token.
fn explain_status(code: u16, rate_limited: bool) -> String {
    match code {
        401 => "GitHub no longer accepts this sign-in. Connect the account again.".into(),
        403 if rate_limited => "GitHub's request limit was reached. Try again in a few minutes.".into(),
        403 => "GitHub says this account is not allowed to see that. Check which repositories it can read.".into(),
        404 => "GitHub cannot find that repository, or this account cannot see it.".into(),
        422 | 400 => "GitHub did not accept the request.".into(),
        500..=599 => "GitHub is having trouble right now. Try again in a moment.".into(),
        c => format!("GitHub answered with an unexpected status ({c})."),
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RepoItem {
    pub full_name: String,
    pub private: bool,
    pub description: String,
    pub pushed_at: String,
    pub default_branch: String,
    pub clone_url: String,
}

fn repo_item(v: &Value) -> Option<RepoItem> {
    let full = v["full_name"].as_str()?;
    if !valid_repo(full) {
        return None;
    }
    Some(RepoItem {
        full_name: full.to_string(),
        private: v["private"].as_bool().unwrap_or(false),
        description: v["description"].as_str().unwrap_or("").chars().take(200).collect(),
        pushed_at: v["pushed_at"].as_str().unwrap_or("").to_string(),
        default_branch: v["default_branch"].as_str().unwrap_or("").to_string(),
        // built here, so what is cloned is always the repository that was listed
        clone_url: format!("https://github.com/{full}.git"),
    })
}

/// `owner/name` as GitHub spells it.
pub fn valid_repo(s: &str) -> bool {
    let ok = |p: &str| !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    s.split_once('/').is_some_and(|(o, n)| ok(o) && ok(n))
}

/// `owner/name` from an address of a GitHub repository, in any of the usual spellings.
pub fn repo_from_url(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u
        .strip_prefix("https://github.com/")
        .or_else(|| u.strip_prefix("http://github.com/"))
        .or_else(|| u.strip_prefix("git@github.com:"))
        .or_else(|| u.strip_prefix("ssh://git@github.com/"))?;
    let rest = rest.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    valid_repo(rest).then(|| rest.to_string())
}

impl Gh {
    pub fn real() -> Res<Gh> {
        Gh::with_base(API, WEB)
    }

    fn with_base(api: &str, web: &str) -> Res<Gh> {
        // reqwest is built without a bundled TLS provider; installing it twice is harmless
        #[allow(deprecated)] // the ring provider has no post-quantum key exchange; GitHub does not need it
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut b = reqwest::Client::builder().user_agent("EdgePane").timeout(Duration::from_secs(20));
        if api.starts_with("http://127.0.0.1") {
            b = b.no_proxy();
        }
        Ok(Gh { api: api.trim_end_matches('/').to_string(), web: web.trim_end_matches('/').to_string(), http: b.build().map_err(|e| format!("Could not start the network client: {e}"))? })
    }

    async fn send(&self, req: reqwest::RequestBuilder, token: Option<&str>, accept: &str) -> Res<reqwest::Response> {
        let mut req = req.header("Accept", accept).header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(t) = token {
            req = req.bearer_auth(t);
        }
        let r = req.send().await.map_err(|e| if e.is_timeout() { "GitHub did not answer in time.".to_string() } else { "Could not reach GitHub. Check your connection.".to_string() })?;
        let code = r.status().as_u16();
        if (200..300).contains(&code) {
            return Ok(r);
        }
        let limited = r.headers().get("x-ratelimit-remaining").and_then(|v| v.to_str().ok()) == Some("0");
        Err(explain_status(code, limited))
    }

    async fn get_json(&self, token: Option<&str>, path: &str, query: &[(&str, &str)]) -> Res<Value> {
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.api)).map_err(|_| "Invalid address".to_string())?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        self.send(self.http.get(url), token, "application/vnd.github+json").await?.json::<Value>().await.map_err(|_| "GitHub sent an answer this app does not understand.".to_string())
    }

    async fn get_raw(&self, token: Option<&str>, path: &str, branch: &str) -> Res<Option<String>> {
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.api)).map_err(|_| "Invalid address".to_string())?;
        if !branch.is_empty() {
            url.query_pairs_mut().append_pair("ref", branch);
        }
        let r = self.send(self.http.get(url), token, "application/vnd.github.raw+json").await?;
        if r.content_length().is_some_and(|n| n as usize > MAX_FILE) {
            return Ok(None);
        }
        let bytes = r.bytes().await.map_err(|_| "GitHub did not finish sending a file.".to_string())?;
        Ok((bytes.len() <= MAX_FILE).then(|| String::from_utf8_lossy(&bytes).into_owned()))
    }

    pub async fn device_start(&self, client_id: &str) -> Res<DeviceStart> {
        let r = self
            .http
            .post(format!("{}/login/device/code", self.web))
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form(&[("client_id", client_id)]))
            .send()
            .await
            .map_err(|_| "Could not reach GitHub. Check your connection.".to_string())?;
        let v: Value = r.json().await.map_err(|_| "GitHub sent an answer this app does not understand.".to_string())?;
        parse_device_start(&v)
    }

    pub async fn device_poll(&self, client_id: &str, device_code: &str) -> Res<Poll> {
        let r = self
            .http
            .post(format!("{}/login/oauth/access_token", self.web))
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form(&[("client_id", client_id), ("device_code", device_code), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")]))
            .send()
            .await
            .map_err(|_| "Could not reach GitHub. Check your connection.".to_string())?;
        let v: Value = r.json().await.map_err(|_| "GitHub sent an answer this app does not understand.".to_string())?;
        Ok(parse_poll(&v))
    }

    /// Who the token belongs to: (login, display name).
    pub async fn whoami(&self, token: &str) -> Res<(String, String)> {
        let v = self.get_json(Some(token), "/user", &[]).await?;
        let login = v["login"].as_str().filter(|l| valid_login(l)).ok_or("GitHub did not say whose token this is.")?;
        Ok((login.to_string(), v["name"].as_str().unwrap_or("").chars().take(100).collect()))
    }

    /// The repositories the account can read, most recently pushed first. An app sign-in lists what was granted to
    /// the app; a pasted token lists what the token covers.
    pub async fn repos(&self, token: &str, kind: &str) -> Res<Vec<RepoItem>> {
        let mut out: Vec<RepoItem> = Vec::new();
        if kind == "app" {
            let inst = self.get_json(Some(token), "/user/installations", &[("per_page", "100")]).await?;
            let ids: Vec<u64> = inst["installations"].as_array().map(|a| a.iter().filter_map(|i| i["id"].as_u64()).collect()).unwrap_or_default();
            for id in ids.into_iter().take(20) {
                for page in 1..=3 {
                    let p = page.to_string();
                    let v = self.get_json(Some(token), &format!("/user/installations/{id}/repositories"), &[("per_page", "100"), ("page", &p)]).await?;
                    let items: Vec<RepoItem> = v["repositories"].as_array().map(|a| a.iter().filter_map(repo_item).collect()).unwrap_or_default();
                    let n = items.len();
                    out.extend(items);
                    if n < 100 {
                        break;
                    }
                }
            }
        } else {
            for page in 1..=3 {
                let p = page.to_string();
                let v = self.get_json(Some(token), "/user/repos", &[("per_page", "100"), ("page", &p), ("sort", "pushed"), ("affiliation", "owner,collaborator,organization_member")]).await?;
                let items: Vec<RepoItem> = v.as_array().map(|a| a.iter().filter_map(repo_item).collect()).unwrap_or_default();
                let n = items.len();
                out.extend(items);
                if n < 100 {
                    break;
                }
            }
        }
        out.sort_by(|a, b| b.pushed_at.cmp(&a.pushed_at));
        out.dedup_by(|a, b| a.full_name == b.full_name);
        Ok(out)
    }

    /// The default branch and the branch names of one repository.
    pub async fn branches(&self, token: Option<&str>, full: &str) -> Res<Branches> {
        if !valid_repo(full) {
            return Err("Enter the repository as owner/name".into());
        }
        let info = self.get_json(token, &format!("/repos/{full}"), &[]).await?;
        let default = info["default_branch"].as_str().unwrap_or("").to_string();
        let v = self.get_json(token, &format!("/repos/{full}/branches"), &[("per_page", "100")]).await?;
        let mut names: Vec<String> = v.as_array().map(|a| a.iter().filter_map(|b| b["name"].as_str().map(str::to_string)).collect()).unwrap_or_default();
        names.retain(|n| detect_branch_ok(n));
        if let Some(i) = names.iter().position(|n| *n == default) {
            let d = names.remove(i);
            names.insert(0, d);
        }
        Ok(Branches { default, names, private: info["private"].as_bool().unwrap_or(false) })
    }

    /// Read the top of a repository (or of a folder in it, when the site is not at the top) through the API, and say
    /// what it looks like. Nothing is cloned.
    pub async fn detect(&self, token: Option<&str>, full: &str, branch: &str, subdir: &str) -> Res<Detected> {
        if !valid_repo(full) {
            return Err("Enter the repository as owner/name".into());
        }
        if !detect_branch_ok(branch) {
            return Err("Invalid branch name".into());
        }
        let sub = crate::deploy::check_subdir(subdir)?;
        let at = if sub.is_empty() { String::new() } else { format!("/{sub}") };
        let mut q: Vec<(&str, &str)> = Vec::new();
        if !branch.is_empty() {
            q.push(("ref", branch));
        }
        let list = self.get_json(token, &format!("/repos/{full}/contents{at}"), &q).await.map_err(|e| if !sub.is_empty() && e.contains("cannot find") { "That folder is not in this repository on this branch.".to_string() } else { e })?;
        let entries = list.as_array().ok_or(if sub.is_empty() { "That repository has no files at the top." } else { "That is a file, not a folder." })?;
        let names: Vec<String> = entries
            .iter()
            .filter_map(|e| {
                let n = e["name"].as_str()?;
                Some(if e["type"].as_str() == Some("dir") { format!("{n}/") } else { n.to_string() })
            })
            .collect();
        let want: Vec<&str> = KEY_FILES.iter().copied().filter(|k| names.iter().any(|n| n == k)).collect();
        let at = at.as_str();
        let got = join_all(want.iter().map(|k| async move { (*k, self.get_raw(token, &format!("/repos/{full}/contents{at}/{k}"), branch).await) })).await;
        let mut files = std::collections::HashMap::new();
        for (k, r) in got {
            if let Some(text) = r? {
                files.insert(k.to_string(), text);
            }
        }
        Ok(detect::detect(&Repo::new(names, files)))
    }
}

fn detect_branch_ok(b: &str) -> bool {
    b.is_empty() || (b.len() <= 200 && b.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/')) && !b.contains(".."))
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Branches {
    pub default: String,
    pub names: Vec<String>,
    pub private: bool,
}

// ------------------------------------------------------------------------------------- the server's copy

/// Write the credential line from stdin into the site's state folder, readable only by the account that deploys.
pub fn push_script(site: &str, owner: &str) -> Res<String> {
    if !valid_site_id(site) {
        return Err("Invalid site name".into());
    }
    if !valid_user(owner) {
        return Err("Invalid account name".into());
    }
    Ok(format!(
        r#"set -eu
ST={st}
[ -d "$ST" ] && [ ! -L "$ST" ] && [ "$(stat -c %U "$ST")" = {o} ] && [ "$(id -u {o})" -gt 0 ] || exit 1
umask 077
work=$(mktemp -d /var/lib/edgepane/.git.XXXXXXXX)
trap 'rm -f "$work/cred"; rmdir "$work"' EXIT
cat > "$work/cred"
chmod 600 "$work/cred"
chown {o} "$work/cred"
mv -fT "$work/cred" "$ST/cred"
"#,
        st = sq(&state_dir(site)),
        o = sq(owner),
    ))
}

pub fn remove_script(site: &str) -> Res<String> {
    if !valid_site_id(site) {
        return Err("Invalid site name".into());
    }
    Ok(format!("rm -f {} {}\n", sq(&format!("{}/cred", state_dir(site))), sq(&format!("{}/cred.new", state_dir(site)))))
}

/// A temporary credential file for a first clone, before the site has a state folder: made by the server, owned by
/// the account that clones, removed when the clone ends. The line arrives on stdin and prints the file's path.
pub fn temp_cred_script(owner: &str) -> Res<String> {
    if !valid_user(owner) {
        return Err("Invalid account name".into());
    }
    Ok(format!("set -e\nT=$(mktemp /tmp/edgepane-cred.XXXXXX)\nchmod 600 \"$T\"\ncat > \"$T\"\nchown {o} \"$T\"\necho \"$T\"\n", o = sq(owner)))
}

/// The path `temp_cred_script` printed, if it is one the script could have made.
pub fn temp_cred_path(out: &str) -> Option<String> {
    let p = out.trim();
    let tail = p.strip_prefix("/tmp/edgepane-cred.")?;
    (tail.len() == 6 && tail.chars().all(|c| c.is_ascii_alphanumeric())).then(|| p.to_string())
}

// --------------------------------------------------------------------------------------------- commands

fn audit(state: &AppState, server: &str, action: &str, target: &str, ok: bool, detail: &str) {
    store::audit_for(state, server, "user", "deploys", action, target, ok, detail, None);
}

pub fn token_for(state: &AppState, account: &str) -> Res<String> {
    if !valid_account_id(account) {
        return Err("Unknown account".into());
    }
    state.vault.get(account)?.and_then(|s| s.token).ok_or_else(|| "This account is not saved any more. Connect it again.".to_string())
}

fn kind_for(state: &AppState, account: &str) -> String {
    load_accounts(&state.store.root()).into_iter().find(|a| a.id == account).map(|a| a.kind).unwrap_or_else(|| "token".into())
}

async fn save_token(state: &AppState, gh: &Gh, token: &str, expiring: bool) -> Res<Account> {
    let (login, name) = gh.whoami(token).await?;
    let (kind, broad) = kind_of(token);
    let id = format!("{ID_PREFIX}{login}");
    state.vault.put(&id, Secret { token: Some(token.to_string()), ..Default::default() })?;
    let acc = Account { id, login, name, kind: kind.into(), expiring, broad, added_at: store::now(), holders: Vec::new(), disconnected: false };
    let root = state.store.root();
    let out = acc.clone();
    with_accounts(&root, |l| upsert(l, acc))?;
    let mut shown = load_accounts(&root).into_iter().find(|a| a.id == out.id).unwrap_or(out);
    shown.holders.truncate(MAX_HOLDERS);
    Ok(shown)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignIn {
    /// the app is registered, so "Continue with GitHub" works
    pub available: bool,
    /// where a person chooses which repositories the app may read
    pub install_url: String,
}

#[tauri::command]
pub async fn git_signin_info() -> Res<SignIn> {
    Ok(SignIn { available: !CLIENT_ID.is_empty(), install_url: format!("https://github.com/apps/{APP_SLUG}/installations/new") })
}

#[tauri::command]
pub async fn git_accounts(state: State<'_, AppState>) -> Res<Vec<Account>> {
    Ok(load_accounts(&state.store.root()))
}

#[tauri::command]
pub async fn git_device_start() -> Res<DeviceStart> {
    if CLIENT_ID.is_empty() {
        return Err("GitHub sign-in is not set up in this version yet. Paste a token instead.".into());
    }
    Gh::real()?.device_start(CLIENT_ID).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollOut {
    /// pending, slow, done, denied, expired or failed
    pub status: String,
    pub interval: u64,
    pub message: String,
    pub account: Option<Account>,
}

#[tauri::command]
pub async fn git_device_poll(state: State<'_, AppState>, device_code: String) -> Res<PollOut> {
    if device_code.len() > 200 || !device_code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err("Invalid sign-in code".into());
    }
    let gh = Gh::real()?;
    let mut out = PollOut { status: "pending".into(), interval: 0, message: String::new(), account: None };
    match gh.device_poll(CLIENT_ID, &device_code).await? {
        Poll::Pending => {}
        Poll::SlowDown(i) => {
            out.status = "slow".into();
            out.interval = i;
        }
        Poll::Denied => out.status = "denied".into(),
        Poll::Expired => out.status = "expired".into(),
        Poll::Failed(m) => {
            out.status = "failed".into();
            out.message = m;
        }
        Poll::Done { token, expiring } => {
            if !valid_token(&token) {
                return Err("GitHub sent a token this app cannot use.".into());
            }
            let acc = save_token(&state, &gh, &token, expiring).await?;
            audit(&state, "vault", "Connected a GitHub account", &acc.login, true, if expiring { "the token expires" } else { "" });
            out.status = "done".into();
            out.account = Some(acc);
        }
    }
    Ok(out)
}

/// Connect with a token that was pasted (a fine-grained token with read-only Contents access is the one to use).
#[tauri::command]
pub async fn git_token_connect(state: State<'_, AppState>, token: String) -> Res<Account> {
    let token = token.trim().to_string();
    if !valid_token(&token) {
        return Err("That does not look like a GitHub token. It is one line of letters, numbers and underscores.".into());
    }
    let acc = save_token(&state, &Gh::real()?, &token, false).await?;
    audit(&state, "vault", "Connected a GitHub account", &acc.login, true, "pasted token");
    Ok(acc)
}

#[tauri::command]
pub async fn git_repos(state: State<'_, AppState>, account: String) -> Res<Vec<RepoItem>> {
    let t = token_for(&state, &account)?;
    Gh::real()?.repos(&t, &kind_for(&state, &account)).await
}

/// `account` empty reads a public repository without signing in.
#[tauri::command]
pub async fn git_branches(state: State<'_, AppState>, account: String, repo: String) -> Res<Branches> {
    let t = if account.is_empty() { None } else { Some(token_for(&state, &account)?) };
    Gh::real()?.branches(t.as_deref(), &repo).await
}

#[tauri::command]
pub async fn git_detect(state: State<'_, AppState>, account: String, repo: String, branch: String, subdir: Option<String>) -> Res<Detected> {
    let t = if account.is_empty() { None } else { Some(token_for(&state, &account)?) };
    Gh::real()?.detect(t.as_deref(), &repo, &branch, subdir.as_deref().unwrap_or("")).await
}

/// `owner/name` for an address a person pasted, when it is a GitHub repository.
#[tauri::command]
pub async fn git_repo_from_url(url: String) -> Res<Option<String>> {
    Ok(repo_from_url(&url))
}

/// Put the account's token on a server for one site, so the server can fetch by itself.
#[tauri::command]
pub async fn git_token_push(state: State<'_, AppState>, id: String, account: String, site: String, owner: String) -> Res<()> {
    let token = token_for(&state, &account)?;
    let script = push_script(&site, &owner)?;
    let c = conn(&state, &id)?;
    crate::sitedeploy::verify_owner(&c, &site, &owner).await?;
    let o = c.run(&script, true, Some(cred_line(&token)?.into_bytes())).await?;
    if o.code != Some(0) {
        let m = o.stderr.trim();
        return Err(if m.is_empty() { "The server did not accept the sign-in file.".into() } else { m.to_string() });
    }
    with_accounts(&state.store.root(), |l| note_holder(l, &account, Holder { server: id.clone(), site: site.clone(), owner }))?;
    audit(&state, &id, "Gave a site read access to its repository", &site, true, &format!("account {}", account.trim_start_matches(ID_PREFIX)));
    Ok(())
}

/// Take the token off one site again (it goes back to the server's own access).
#[tauri::command]
pub async fn git_token_drop(state: State<'_, AppState>, id: String, account: String, site: String) -> Res<()> {
    if !valid_account_id(&account) {
        return Err("Unknown account".into());
    }
    let script = remove_script(&site)?;
    let c = conn(&state, &id)?;
    let o = c.run(&script, true, None).await?;
    if o.code != Some(0) {
        return Err(if o.stderr.trim().is_empty() { "The server did not remove the sign-in file.".into() } else { o.stderr.trim().to_string() });
    }
    with_accounts(&state.store.root(), |l| drop_holder(l, &account, &id, &site))?;
    audit(&state, &id, "Removed a site's read access to its repository", &site, true, "");
    Ok(())
}

#[derive(Serialize, Default)]
pub struct Tally {
    pub done: usize,
    /// servers that could not be reached now; they are tried again later
    pub offline: usize,
}

/// Send the account's current token to every server that holds a copy (after signing in again).
#[tauri::command]
pub async fn git_token_refresh(state: State<'_, AppState>, account: String) -> Res<Tally> {
    let token = token_for(&state, &account)?;
    let line = cred_line(&token)?;
    let holders = load_accounts(&state.store.root()).into_iter().find(|a| a.id == account).map(|a| a.holders).unwrap_or_default();
    let mut t = Tally::default();
    for h in holders {
        let Ok(c) = conn(&state, &h.server) else {
            t.offline += 1;
            continue;
        };
        let Ok(script) = push_script(&h.site, &h.owner) else { continue };
        match c.run(&script, true, Some(line.clone().into_bytes())).await {
            Ok(o) if o.code == Some(0) => t.done += 1,
            _ => t.offline += 1,
        }
    }
    audit(&state, "vault", "Updated a GitHub token on servers", account.trim_start_matches(ID_PREFIX), t.offline == 0, &format!("{} updated, {} not reached", t.done, t.offline));
    Ok(t)
}

/// Forget an account: delete the token here and the copies on servers. Servers that are not connected are
/// remembered and cleaned up later.
#[tauri::command]
pub async fn git_disconnect(state: State<'_, AppState>, account: String) -> Res<Tally> {
    if !valid_account_id(&account) {
        return Err("Unknown account".into());
    }
    state.vault.remove(&account)?;
    let root = state.store.root();
    let holders = load_accounts(&root).into_iter().find(|a| a.id == account).map(|a| a.holders).unwrap_or_default();
    with_accounts(&root, |l| {
        if let Some(a) = l.iter_mut().find(|a| a.id == account) {
            a.disconnected = true;
        }
        l.retain(|a| !(a.disconnected && a.holders.is_empty()));
    })?;
    let t = clean_holders(&state, &account, holders).await;
    audit(&state, "vault", "Disconnected a GitHub account", account.trim_start_matches(ID_PREFIX), true, &format!("{} copies removed, {} waiting", t.done, t.offline));
    Ok(t)
}

async fn clean_holders(state: &AppState, account: &str, holders: Vec<Holder>) -> Tally {
    let mut t = Tally::default();
    for h in holders {
        let gone = match (conn(state, &h.server), remove_script(&h.site)) {
            (Ok(c), Ok(s)) => c.run(&s, true, None).await.is_ok_and(|o| o.code == Some(0)),
            // a site name that cannot be valid has nothing to remove
            (_, Err(_)) => true,
            _ => false,
        };
        if gone {
            t.done += 1;
            let _ = with_accounts(&state.store.root(), |l| drop_holder(l, account, &h.server, &h.site));
        } else {
            t.offline += 1;
        }
    }
    t
}

/// Finish removing copies of disconnected accounts from servers that are connected now.
#[tauri::command]
pub async fn git_sync_pending(state: State<'_, AppState>) -> Res<Tally> {
    let list: Vec<Account> = load_accounts(&state.store.root()).into_iter().filter(|a| a.disconnected).collect();
    let mut total = Tally::default();
    for a in list {
        let t = clean_holders(&state, &a.id, a.holders).await;
        total.done += t.done;
        total.offline += t.offline;
    }
    Ok(total)
}

/// Only GitHub's own pages are opened from here (the sign-in page, installing the app, creating a token).
pub fn github_page(url: &str) -> bool {
    url.starts_with("https://github.com/") && !url.contains(char::is_whitespace) && url.len() <= 300
}

/// Open a GitHub page in the person's browser.
#[tauri::command]
pub async fn git_open(app: tauri::AppHandle, url: String) -> Res<()> {
    use tauri_plugin_opener::OpenerExt;
    if !github_page(&url) {
        return Err("Only GitHub pages are opened from here.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| format!("Could not open the browser: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_github_pages_open() {
        assert!(github_page("https://github.com/login/device"));
        for bad in ["https://github.com.evil.com/x", "http://github.com/x", "file:///c:/x", "https://evil.com/https://github.com/", "https://github.com/a b", "javascript:alert(1)"] {
            assert!(!github_page(bad), "{bad}");
        }
    }

    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn tokens_cannot_add_lines_or_fields() {
        assert!(valid_token("ghu_abcdefghijklmnopqrstuvwxyz0123"));
        assert!(valid_token("github_pat_11ABCDEFG0abcdefghijklmnop_qrstuvwxyz"));
        for bad in ["short", "ghu_abc def abcdefghijklmnop", "ghu_abcdefghijklmnopqrstuvwxyz\nhttps://evil@x", "ghu_abcdefghijklmnopqrstuvwxyz@evil", &"a".repeat(300)] {
            assert!(!valid_token(bad), "{bad}");
            assert!(cred_line(bad).is_err());
        }
        assert_eq!(cred_line("ghu_abcdefghijklmnopqrstuvwxyz0123").unwrap(), "https://x-access-token:ghu_abcdefghijklmnopqrstuvwxyz0123@github.com\n");
    }

    #[test]
    fn repo_names_and_addresses() {
        assert!(valid_repo("acme/shop") && valid_repo("a-b/c.d_e"));
        for bad in ["acme", "acme/", "/shop", "acme/shop/x", "../x", "a/..", "a b/c", "a/b;rm"] {
            assert!(!valid_repo(bad), "{bad}");
        }
        for (u, r) in [
            ("https://github.com/acme/shop", "acme/shop"),
            ("https://github.com/acme/shop.git", "acme/shop"),
            ("https://github.com/acme/shop/", "acme/shop"),
            ("git@github.com:acme/shop.git", "acme/shop"),
            ("ssh://git@github.com/acme/shop.git", "acme/shop"),
            ("  https://github.com/acme/shop.git?x=1  ", "acme/shop"),
        ] {
            assert_eq!(repo_from_url(u).as_deref(), Some(r), "{u}");
        }
        for u in ["https://gitlab.com/acme/shop", "https://github.com/acme", "https://github.com.evil.com/a/b", "file:///etc/passwd", ""] {
            assert_eq!(repo_from_url(u), None, "{u}");
        }
    }

    #[test]
    fn account_ids_are_checked() {
        assert!(valid_account_id("git:github:ritechoice23"));
        for bad in ["git:github:", "git:github:a/b", "server-1", "git:gitlab:me", "git:github:a b"] {
            assert!(!valid_account_id(bad), "{bad}");
        }
    }

    #[test]
    fn device_flow_answers() {
        let s = parse_device_start(&json!({"device_code":"dc","user_code":"WDJB-MJHT","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5})).unwrap();
        assert_eq!((s.user_code.as_str(), s.interval, s.expires_in), ("WDJB-MJHT", 5, 900));
        // GitHub's own page only
        assert!(parse_device_start(&json!({"device_code":"dc","user_code":"X","verification_uri":"https://evil.example/login"})).is_err());
        assert!(parse_device_start(&json!({"error":"device_flow_disabled"})).unwrap_err().contains("turned off"));

        assert_eq!(parse_poll(&json!({"error":"authorization_pending"})), Poll::Pending);
        assert_eq!(parse_poll(&json!({"error":"slow_down","interval":10})), Poll::SlowDown(10));
        assert_eq!(parse_poll(&json!({"error":"access_denied"})), Poll::Denied);
        assert_eq!(parse_poll(&json!({"error":"expired_token"})), Poll::Expired);
        assert!(matches!(parse_poll(&json!({"error":"device_flow_disabled"})), Poll::Failed(_)));
        assert_eq!(parse_poll(&json!({"access_token":"ghu_x","token_type":"bearer","scope":""})), Poll::Done { token: "ghu_x".into(), expiring: false });
        // a token that expires is flagged, because a server's copy would stop working with it
        assert_eq!(parse_poll(&json!({"access_token":"ghu_x","expires_in":28800,"refresh_token":"ghr_y"})), Poll::Done { token: "ghu_x".into(), expiring: true });
    }

    #[test]
    fn form_bodies_are_encoded() {
        assert_eq!(form(&[("client_id", "Iv1.abc"), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")]), "client_id=Iv1.abc&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code");
        assert_eq!(form(&[("a", "x y&z=1")]), "a=x%20y%26z%3D1");
    }

    #[test]
    fn errors_never_hold_the_token() {
        for c in [400u16, 401, 403, 404, 422, 500, 502, 418] {
            let m = explain_status(c, false);
            assert!(!m.is_empty() && !m.contains("ghu_"));
        }
        assert!(explain_status(403, true).contains("limit"));
    }

    fn acc(id: &str) -> Account {
        Account { id: id.into(), login: id.trim_start_matches(ID_PREFIX).into(), kind: "app".into(), ..Default::default() }
    }

    #[test]
    fn account_list_keeps_servers_and_cleans_up() {
        let mut l = vec![];
        upsert(&mut l, acc("git:github:me"));
        note_holder(&mut l, "git:github:me", Holder { server: "s1".into(), site: "shop".into(), owner: "www".into() });
        note_holder(&mut l, "git:github:me", Holder { server: "s1".into(), site: "shop".into(), owner: "www".into() });
        note_holder(&mut l, "git:github:me", Holder { server: "s2".into(), site: "blog".into(), owner: "www".into() });
        assert_eq!(l[0].holders.len(), 2, "the same site is not listed twice");
        // signing in again replaces the account but not where it is used
        let mut again = acc("git:github:me");
        again.kind = "token".into();
        upsert(&mut l, again);
        assert_eq!((l.len(), l[0].holders.len(), l[0].kind.as_str()), (1, 2, "token"));
        l[0].disconnected = true;
        drop_holder(&mut l, "git:github:me", "s1", "shop");
        assert_eq!(l.len(), 1, "still has a server to clean");
        drop_holder(&mut l, "git:github:me", "s2", "blog");
        assert!(l.is_empty(), "nothing left, so it is forgotten");
    }

    #[test]
    fn account_list_survives_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_accounts(dir.path()).is_empty());
        with_accounts(dir.path(), |l| upsert(l, acc("git:github:me"))).unwrap();
        let text = fs::read_to_string(meta_path(dir.path())).unwrap();
        assert!(!text.contains("token\":") || !text.contains("ghu_"), "no secrets in the list");
        assert_eq!(load_accounts(dir.path())[0].login, "me");
        fs::write(meta_path(dir.path()), "{ not json").unwrap();
        assert!(load_accounts(dir.path()).is_empty(), "a damaged list is treated as empty, not a crash");
    }

    #[test]
    fn server_scripts_are_validated_and_quiet() {
        let s = push_script("shop", "www-data").unwrap();
        assert!(s.contains("umask 077") && s.contains("chmod 600") && s.contains("mv -f"));
        assert!(!s.contains("ghu_") && !s.contains("x-access-token"), "the token goes on stdin, not in the script");
        assert!(push_script("../x", "www").is_err() && push_script("shop", "a b").is_err() && remove_script("a;b").is_err());
        assert!(remove_script("shop").unwrap().contains("cred"));
        let t = temp_cred_script("www").unwrap();
        assert!(t.contains("mktemp /tmp/edgepane-cred.XXXXXX") && t.contains("chmod 600"));
        assert_eq!(temp_cred_path("/tmp/edgepane-cred.aB3dE9\n").as_deref(), Some("/tmp/edgepane-cred.aB3dE9"));
        for bad in ["/tmp/edgepane-cred.", "/tmp/edgepane-cred.ab;rm", "/etc/passwd", "/tmp/edgepane-cred.a b c", "oops"] {
            assert_eq!(temp_cred_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn scripts_parse() {
        for s in [push_script("shop", "www").unwrap(), remove_script("shop").unwrap(), temp_cred_script("www").unwrap()] {
            let mut p = std::process::Command::new("sh").arg("-n").stdin(std::process::Stdio::piped()).spawn();
            let Ok(p) = p.as_mut() else { return };
            use std::io::Write;
            p.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
            assert!(p.wait().unwrap().success(), "{s}");
        }
    }

    /// git hands the file's line back for github.com, with the user name and token, and for no other host.
    #[test]
    fn git_reads_the_credential_file() {
        if std::process::Command::new("git").arg("--version").output().is_err() {
            eprintln!("skipped: git is not installed");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("cred");
        fs::write(&f, cred_line("ghu_abcdefghijklmnopqrstuvwxyz0123").unwrap()).unwrap();
        let ask = |host: &str| {
            use std::io::Write;
            let mut c = std::process::Command::new("git")
                .args(["-c", "credential.helper=", "-c"])
                .arg(format!("credential.helper=store --file={}", f.to_str().unwrap().replace('\\', "/")))
                .args(["credential", "fill"])
                .env("GIT_TERMINAL_PROMPT", "0")
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(format!("protocol=https\nhost={host}\n\n").as_bytes()).unwrap();
            String::from_utf8_lossy(&c.wait_with_output().unwrap().stdout).into_owned()
        };
        let ok = ask("github.com");
        assert!(ok.contains("username=x-access-token") && ok.contains("password=ghu_abcdefghijklmnopqrstuvwxyz0123"), "{ok}");
        assert!(!ask("evil.example.com").contains("ghu_"), "other hosts never get the token");
    }

    // ------------------------------------------------------------------------------ against a local GitHub

    /// A tiny HTTP server: answers each request by the first route whose path is a prefix of the request path.
    async fn serve(routes: Vec<(&'static str, Value)>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { return };
                let routes = routes.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let path = req.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap().to_string();
                    let auth = req.to_lowercase().contains("authorization: bearer ghu_testtoken");
                    let (code, body) = match routes.iter().find(|(p, _)| path == *p) {
                        Some((p, _)) if p.starts_with("/user") && !auth => ("401 Unauthorized", json!({})),
                        Some((_, b)) => ("200 OK", b.clone()),
                        None => ("404 Not Found", json!({})),
                    };
                    let body = match &body {
                        Value::String(t) => t.clone(),
                        v => v.to_string(),
                    };
                    let _ = s.write_all(format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn signs_in_with_the_device_flow() {
        let base = serve(vec![
            ("/login/device/code", json!({"device_code":"dc1","user_code":"ABCD-1234","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5})),
            ("/login/oauth/access_token", json!({"access_token":"ghu_testtoken0123456789abcdef","token_type":"bearer","scope":""})),
        ])
        .await;
        let gh = Gh::with_base(&base, &base).unwrap();
        let s = gh.device_start("Iv1.test").await.unwrap();
        assert_eq!((s.user_code.as_str(), s.device_code.as_str()), ("ABCD-1234", "dc1"));
        assert_eq!(gh.device_poll("Iv1.test", "dc1").await.unwrap(), Poll::Done { token: "ghu_testtoken0123456789abcdef".into(), expiring: false });
    }

    #[tokio::test]
    async fn lists_repositories_branches_and_detects_a_project() {
        let base = serve(vec![
            ("/user/installations/7/repositories", json!({"repositories":[
                {"full_name":"acme/old","private":true,"pushed_at":"2024-01-01T00:00:00Z","default_branch":"main"},
                {"full_name":"acme/shop","private":true,"description":"The shop","pushed_at":"2026-05-01T00:00:00Z","default_branch":"main"},
                {"full_name":"bad name/x","private":false}
            ]})),
            ("/user/installations", json!({"installations":[{"id":7}]})),
            ("/user", json!({"login":"acme-dev","name":"Acme Dev"})),
            ("/repos/acme/shop/branches", json!([{"name":"dev"},{"name":"main"},{"name":"bad..name"}])),
            ("/repos/acme/shop/contents/package.json", json!("{\"scripts\":{\"build\":\"next build\",\"start\":\"next start\"},\"dependencies\":{\"next\":\"14.2.0\",\"react\":\"18.0.0\"}}")),
            ("/repos/acme/shop/contents/web/package.json", json!("{\"scripts\":{\"build\":\"vite build\"},\"dependencies\":{\"react\":\"18.0.0\"},\"devDependencies\":{\"vite\":\"5.0.0\",\"@vitejs/plugin-react\":\"4.0.0\"}}")),
            ("/repos/acme/shop/contents/web", json!([{"name":"package.json","type":"file"},{"name":"src","type":"dir"}])),
            ("/repos/acme/shop/contents", json!([{"name":"package.json","type":"file"},{"name":"app","type":"dir"},{"name":"README.md","type":"file"}])),
            ("/repos/acme/shop", json!({"default_branch":"main","private":true})),
        ])
        .await;
        let gh = Gh::with_base(&base, &base).unwrap();
        let t = "ghu_testtoken0123456789abcdef";
        assert_eq!(gh.whoami(t).await.unwrap(), ("acme-dev".into(), "Acme Dev".into()));
        // not signed in: the same call is refused with a plain message
        assert!(gh.whoami("ghu_wrongtoken0123456789abcdef").await.unwrap_err().contains("no longer accepts"));

        let repos = gh.repos(t, "app").await.unwrap();
        assert_eq!(repos.iter().map(|r| r.full_name.as_str()).collect::<Vec<_>>(), ["acme/shop", "acme/old"], "newest push first, invalid names dropped");
        assert_eq!(repos[0].clone_url, "https://github.com/acme/shop.git");

        let b = gh.branches(Some(t), "acme/shop").await.unwrap();
        assert_eq!((b.default.as_str(), b.names.as_slice(), b.private), ("main", &["main".to_string(), "dev".to_string()][..], true));
        assert!(gh.branches(Some(t), "../etc").await.is_err());

        let d = gh.detect(Some(t), "acme/shop", "main", "").await.unwrap();
        assert_eq!(d.framework, "Next.js");
        assert_eq!(d.serve, "process");
        assert!(gh.detect(Some(t), "acme/shop", "a..b", "").await.is_err());
        // a site that lives in a folder of the repository is read from there
        let w = gh.detect(Some(t), "acme/shop", "main", " /web/ ").await.unwrap();
        assert_eq!(w.framework, "Vite + React");
        assert!(gh.detect(Some(t), "acme/shop", "main", "../x").await.is_err());
        assert!(gh.detect(Some(t), "acme/shop", "main", "nope").await.unwrap_err().contains("not in this repository"));
    }

    #[tokio::test]
    async fn missing_repositories_say_so() {
        let base = serve(vec![]).await;
        let gh = Gh::with_base(&base, &base).unwrap();
        assert!(gh.branches(None, "acme/none").await.unwrap_err().contains("cannot find"));
    }
}
