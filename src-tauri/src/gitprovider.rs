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
    /// when it stops working, in seconds since 1970, if GitHub said (the sign-in's `expires_in`, or a pasted
    /// token's expiration header)
    pub expires_at: Option<i64>,
    /// when the saved renewal token stops working, if the sign-in has one: after that the person has to sign in
    /// again. An account GitHub never expires (the EdgePane app's user tokens do not, today) has neither date.
    pub refresh_expires_at: Option<i64>,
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

/// A website's deploy setup was removed, and its state directory (with the saved token) went with it: no account
/// holds a copy for that website any more.
pub fn drop_site_holders(root: &Path, server: &str, site: &str) -> Res<()> {
    with_accounts(root, |l| {
        for a in l.iter_mut() {
            a.holders.retain(|x| !(x.server == server && x.site == site));
        }
        l.retain(|a| !(a.disconnected && a.holders.is_empty()));
    })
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
    Done { token: String, expiring: bool, refresh: Option<String>, expires_in: Option<u64>, refresh_expires_in: Option<u64> },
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
        // the token that renews this one is kept too: without it an eight-hour sign-in could only be repeated by hand
        let refresh = v["refresh_token"].as_str().filter(|r| valid_token(r)).map(str::to_string);
        return Poll::Done { token: t.to_string(), expiring: v["expires_in"].is_number() || v["refresh_token"].is_string(), refresh, expires_in: v["expires_in"].as_u64(), refresh_expires_in: v["refresh_token_expires_in"].as_u64() };
    }
    match v["error"].as_str() {
        Some("authorization_pending") => Poll::Pending,
        Some("slow_down") => Poll::SlowDown(v["interval"].as_u64().unwrap_or(10).clamp(5, 120)),
        Some("access_denied") => Poll::Denied,
        Some("expired_token") | Some("bad_verification_code") | Some("incorrect_device_code") => Poll::Expired,
        Some("device_flow_disabled") => Poll::Failed("Device sign-in is turned off for the EdgePane app on GitHub.".into()),
        Some("bad_refresh_token") => Poll::Failed("GitHub no longer accepts the saved renewal. Connect the account again.".into()),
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

    async fn get_resp(&self, token: Option<&str>, path: &str, query: &[(&str, &str)]) -> Res<reqwest::Response> {
        let mut url = reqwest::Url::parse(&format!("{}{path}", self.api)).map_err(|_| "Invalid address".to_string())?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        self.send(self.http.get(url), token, "application/vnd.github+json").await
    }

    async fn get_json(&self, token: Option<&str>, path: &str, query: &[(&str, &str)]) -> Res<Value> {
        self.get_resp(token, path, query).await?.json::<Value>().await.map_err(|_| "GitHub sent an answer this app does not understand.".to_string())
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

    /// Trade the saved renewal token for a new access token. GitHub's documentation makes `client_secret` required
    /// "unless the user access token was generated using the device flow", which is the only way this app signs in,
    /// so no secret is sent (a desktop app cannot keep one). That is the documented behaviour and has NOT been seen
    /// to work: this app's tokens do not expire, so no real renewal token has ever been issued to try. A live probe
    /// with a made-up renewal token and no secret answers `incorrect_client_credentials`, which cannot tell the two
    /// cases apart. Any refusal, including that one, is reported as "sign in again".
    pub async fn refresh(&self, client_id: &str, refresh_token: &str) -> Res<Poll> {
        let r = self
            .http
            .post(format!("{}/login/oauth/access_token", self.web))
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form(&[("client_id", client_id), ("grant_type", "refresh_token"), ("refresh_token", refresh_token)]))
            .send()
            .await
            .map_err(|_| "Could not reach GitHub. Check your connection.".to_string())?;
        let v: Value = r.json().await.map_err(|_| "GitHub sent an answer this app does not understand.".to_string())?;
        if v["error"].as_str() == Some("incorrect_client_credentials") {
            return Ok(Poll::Failed("GitHub will not renew this sign-in without the app's secret. Connect the account again.".into()));
        }
        Ok(parse_poll(&v))
    }

    /// Who the token belongs to, and when it stops working if GitHub says (it does for fine-grained tokens, in the
    /// `github-authentication-token-expiration` header). Also the cheapest way to find out the token still works.
    pub async fn whoami(&self, token: &str) -> Res<Who> {
        let r = self.get_resp(Some(token), "/user", &[]).await?;
        let expires_at = r.headers().get("github-authentication-token-expiration").and_then(|v| v.to_str().ok()).and_then(parse_expiry);
        let v: Value = r.json().await.map_err(|_| "GitHub sent an answer this app does not understand.".to_string())?;
        let login = v["login"].as_str().filter(|l| valid_login(l)).ok_or("GitHub did not say whose token this is.")?;
        Ok(Who { login: login.to_string(), name: v["name"].as_str().unwrap_or("").chars().take(100).collect(), expires_at })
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

/// Whose token it is.
#[derive(Debug, PartialEq)]
pub struct Who {
    pub login: String,
    pub name: String,
    /// seconds since 1970, when GitHub said the token expires
    pub expires_at: Option<i64>,
}

/// `2026-03-01 12:00:00 UTC` (how GitHub writes a token's expiry) as seconds since 1970. Anything else is `None`.
fn parse_expiry(text: &str) -> Option<i64> {
    let t = text.trim();
    let t = t.strip_suffix("UTC").or_else(|| t.strip_suffix('Z')).unwrap_or(t).trim();
    let (date, time) = t.split_once([' ', 'T'])?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut c = time.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, s) = (c.next()??, c.next()??, c.next().flatten().unwrap_or(0));
    if d.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&day) || !(0..24).contains(&h) || !(0..60).contains(&mi) || !(0..61).contains(&s) {
        return None;
    }
    // days since 1970-01-01 (Howard Hinnant's days-from-civil)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + s)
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
trap 'exit 1' HUP INT TERM PIPE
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
///
/// If anything here fails, or the connection drops before the path is printed, the file is deleted by this script
/// itself: the clone script that would remove it later never runs, so nothing else would.
pub fn temp_cred_script(owner: &str) -> Res<String> {
    if !valid_user(owner) {
        return Err("Invalid account name".into());
    }
    Ok(format!(
        "set -e\numask 077\nT=$(mktemp /tmp/edgepane-cred.XXXXXX)\nDONE=0\ntrap '[ \"$DONE\" = 1 ] || rm -f -- \"$T\"' EXIT\ntrap 'exit 1' HUP INT TERM PIPE\nchmod 600 \"$T\"\ncat > \"$T\"\nchown {o} \"$T\"\necho \"$T\"\nDONE=1\n",
        o = sq(owner)
    ))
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

/// What GitHub said about a token's life when it was handed out.
#[derive(Default, Clone)]
struct Grant {
    expiring: bool,
    /// the token that renews it
    refresh: Option<String>,
    /// seconds from now until it stops working
    expires_in: Option<u64>,
    /// seconds from now until the renewal token stops working
    refresh_expires_in: Option<u64>,
}

/// GitHub's renewal tokens last six months, whatever the response says.
const REFRESH_LIFE: u64 = 15_897_600;

/// When the renewal token stops working: nothing when there is none.
fn refresh_expiry(has_refresh: bool, refresh_expires_in: Option<u64>, now: i64) -> Option<i64> {
    has_refresh.then(|| now.saturating_add(refresh_expires_in.unwrap_or(REFRESH_LIFE).min(i64::MAX as u64 / 2) as i64))
}

/// When a token stops working: what GitHub says about the token itself wins over the length of the sign-in.
fn expiry_of(who_says: Option<i64>, expires_in: Option<u64>, now: i64) -> Option<i64> {
    who_says.or(expires_in.map(|n| now.saturating_add(n.min(i64::MAX as u64 / 2) as i64)))
}

async fn save_token(state: &AppState, gh: &Gh, token: &str, grant: Grant) -> Res<Account> {
    let who = gh.whoami(token).await?;
    let (kind, broad) = kind_of(token);
    let id = format!("{ID_PREFIX}{}", who.login);
    state.vault.put(&id, Secret { token: Some(token.to_string()), refresh: grant.refresh.clone(), ..Default::default() })?;
    let expires_at = expiry_of(who.expires_at, grant.expires_in, store::now());
    let (login, name) = (who.login, who.name);
    let refresh_expires_at = refresh_expiry(grant.refresh.is_some(), grant.refresh_expires_in, store::now());
    let acc = Account { id, login, name, kind: kind.into(), expiring: grant.expiring || expires_at.is_some(), expires_at, refresh_expires_at, broad, added_at: store::now(), holders: Vec::new(), disconnected: false };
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
        Poll::Done { token, expiring, refresh, expires_in, refresh_expires_in } => {
            if !valid_token(&token) {
                return Err("GitHub sent a token this app cannot use.".into());
            }
            let acc = save_token(&state, &gh, &token, Grant { expiring, refresh, expires_in, refresh_expires_in }).await?;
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
    let acc = save_token(&state, &Gh::real()?, &token, Grant::default()).await?;
    audit(&state, "vault", "Connected a GitHub account", &acc.login, true, if acc.expires_at.is_some() { "pasted token, it expires" } else { "pasted token" });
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

/// Why a classic token is not copied to a server without being asked twice.
const BROAD_REFUSAL: &str = "This is a classic GitHub token. It can read and change every repository its owner can reach, and every build script that runs on the server can read it. Connect a fine-grained token with read-only Contents access for this repository (or use a deploy key) instead. To copy this one anyway, confirm that you understand this.";

/// A classic (broad) token only goes onto a server when the person has confirmed it.
fn broad_check(account: Option<&Account>, confirmed: bool) -> Res<()> {
    if account.is_some_and(|a| a.broad) && !confirmed {
        return Err(BROAD_REFUSAL.into());
    }
    Ok(())
}

/// Refuse to put `account`'s token on a server when it is a classic token and `confirmed` is not set. For every
/// command that copies a token to a server, in this file and in the clone and deploy code.
pub fn refuse_broad(state: &AppState, account: &str, confirmed: bool) -> Res<()> {
    broad_check(load_accounts(&state.store.root()).iter().find(|a| a.id == account), confirmed)
}

/// Put the account's token on a server for one site, so the server can fetch by itself. A classic token is only
/// copied when `allow_broad` is set (the person confirmed it).
#[tauri::command]
pub async fn git_token_push(state: State<'_, AppState>, id: String, account: String, site: String, owner: String, allow_broad: Option<bool>) -> Res<()> {
    refuse_broad(&state, &account, allow_broad.unwrap_or(false))?;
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

#[derive(Serialize, Default, Debug)]
pub struct Tally {
    pub done: usize,
    /// servers that could not be reached now; they are tried again later
    pub offline: usize,
    /// something the person still has to do, such as revoking a token at GitHub
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// A token that is within this many seconds of expiring is renewed before it is sent anywhere.
const RENEW_BEFORE: i64 = 600;

/// The account's token, checked with GitHub, renewed first when it has expired (or is about to) and a renewal
/// token is saved. Fails, with what to do, when the token does not work and cannot be renewed: nothing stale is
/// ever copied to a server.
async fn working_token(state: &AppState, gh: &Gh, account: &str) -> Res<String> {
    let secret = state.vault.get(account)?.ok_or("This account is not saved any more. Connect it again.")?;
    let mut token = secret.token.clone().ok_or("This account is not saved any more. Connect it again.")?;
    let root = state.store.root();
    let known = load_accounts(&root).into_iter().find(|a| a.id == account);
    let due = known.as_ref().and_then(|a| a.expires_at).is_some_and(|t| t <= store::now() + RENEW_BEFORE);
    let mut renewed = false;
    if due && secret.refresh.is_some() {
        token = renew(state, gh, account, &secret).await?;
        renewed = true;
    }
    match gh.whoami(&token).await {
        Ok(who) => {
            let expires_at = who.expires_at.or(known.and_then(|a| a.expires_at));
            with_accounts(&root, |l| {
                if let Some(a) = l.iter_mut().find(|a| a.id == account) {
                    a.expires_at = expires_at;
                    a.expiring = a.expiring || expires_at.is_some();
                }
            })?;
            Ok(token)
        }
        Err(e) if e == explain_status(401, false) && !renewed && secret.refresh.is_some() => {
            let token = renew(state, gh, account, &secret).await?;
            gh.whoami(&token).await?;
            Ok(token)
        }
        Err(e) => Err(e),
    }
}

/// Trade the saved renewal token for a new token and keep both.
async fn renew(state: &AppState, gh: &Gh, account: &str, old: &Secret) -> Res<String> {
    const AGAIN: &str = "GitHub did not renew this sign-in. Connect the account again.";
    let refresh = old.refresh.as_deref().ok_or(AGAIN)?;
    // a renewal token that has run out is not worth a request: the person has to sign in again
    let lapsed = load_accounts(&state.store.root()).into_iter().find(|a| a.id == account).and_then(|a| a.refresh_expires_at).is_some_and(|t| t <= store::now());
    if lapsed {
        return Err(AGAIN.into());
    }
    match gh.refresh(CLIENT_ID, refresh).await? {
        Poll::Done { token, refresh: next, expires_in, refresh_expires_in, .. } if valid_token(&token) => {
            // GitHub hands out a new renewal token each time; if it did not, the old one is still the one to keep
            let next_given = next.is_some();
            let secret = Secret { token: Some(token.clone()), refresh: next.or_else(|| old.refresh.clone()), ..Default::default() };
            state.vault.put(account, secret)?;
            let expires_at = expiry_of(None, expires_in, store::now());
            let refresh_expires_at = refresh_expiry(true, refresh_expires_in, store::now());
            with_accounts(&state.store.root(), |l| {
                if let Some(a) = l.iter_mut().find(|a| a.id == account) {
                    a.expires_at = expires_at;
                    // a response without a new renewal token keeps the old one, and the old deadline with it
                    if next_given {
                        a.refresh_expires_at = refresh_expires_at;
                    }
                    a.expiring = true;
                }
            })?;
            Ok(token)
        }
        Poll::Failed(m) => Err(m),
        _ => Err(AGAIN.into()),
    }
}

/// Send the account's current token to every server that holds a copy (after signing in again). The token is
/// checked with GitHub (and renewed when it can be) first: when it does not work the answer is an error saying so,
/// and no server is touched. A classic token is only sent when `allow_broad` is set.
#[tauri::command]
pub async fn git_token_refresh(state: State<'_, AppState>, account: String, allow_broad: Option<bool>) -> Res<Tally> {
    refresh_holders(&state, &Gh::real()?, &account, allow_broad.unwrap_or(false)).await
}

async fn refresh_holders(state: &AppState, gh: &Gh, account: &str, allow_broad: bool) -> Res<Tally> {
    if !valid_account_id(account) {
        return Err("Unknown account".into());
    }
    refuse_broad(state, account, allow_broad)?;
    let token = match working_token(state, gh, account).await {
        Ok(t) => t,
        Err(e) => {
            audit(state, "vault", "Could not update a GitHub token on servers", account.trim_start_matches(ID_PREFIX), false, &e);
            return Err(e);
        }
    };
    let line = cred_line(&token)?;
    let holders = load_accounts(&state.store.root()).into_iter().find(|a| a.id == account).map(|a| a.holders).unwrap_or_default();
    let mut t = Tally::default();
    for h in holders {
        let Ok(c) = conn(state, &h.server) else {
            t.offline += 1;
            continue;
        };
        let Ok(script) = push_script(&h.site, &h.owner) else { continue };
        match c.run(&script, true, Some(line.clone().into_bytes())).await {
            Ok(o) if o.code == Some(0) => t.done += 1,
            _ => t.offline += 1,
        }
    }
    audit(state, "vault", "Updated a GitHub token on servers", account.trim_start_matches(ID_PREFIX), t.offline == 0, &format!("{} updated, {} not reached", t.done, t.offline));
    Ok(t)
}

/// Forget an account: delete the token here and the copies on servers. Servers that are not connected are
/// remembered and cleaned up later.
#[tauri::command]
pub async fn git_disconnect(state: State<'_, AppState>, account: String) -> Res<Tally> {
    disconnect_account(&state, account).await
}

async fn disconnect_account(state: &AppState, account: String) -> Res<Tally> {
    if !valid_account_id(&account) {
        return Err("Unknown account".into());
    }
    let root = state.store.root();
    let kind = load_accounts(&root).into_iter().find(|a| a.id == account).map(|a| a.kind).unwrap_or_default();
    // a locked vault is an error (VAULT_LOCKED), and nothing below happens: the account stays connected, and the
    // token is never left in the vault while the list says it is gone
    state.vault.remove(&account)?;
    let holders = load_accounts(&root).into_iter().find(|a| a.id == account).map(|a| a.holders).unwrap_or_default();
    with_accounts(&root, |l| {
        if let Some(a) = l.iter_mut().find(|a| a.id == account) {
            a.disconnected = true;
        }
        l.retain(|a| !(a.disconnected && a.holders.is_empty()));
    })?;
    let mut t = clean_holders(state, &account, holders).await;
    t.note = revoke_note(&kind);
    audit(state, "vault", "Disconnected a GitHub account", account.trim_start_matches(ID_PREFIX), true, &format!("{} copies removed, {} waiting", t.done, t.offline));
    Ok(t)
}

/// Deleting a token here does not end it at GitHub: that is done on github.com.
fn revoke_note(kind: &str) -> String {
    if kind == "app" {
        "The token was deleted from EdgePane only. To end its access at GitHub, remove EdgePane at https://github.com/settings/applications (Authorized GitHub Apps).".into()
    } else {
        "The token was deleted from EdgePane only. GitHub still accepts it until you revoke it at https://github.com/settings/tokens.".into()
    }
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
        assert_eq!(parse_poll(&json!({"access_token":"ghu_x","token_type":"bearer","scope":""})), Poll::Done { token: "ghu_x".into(), expiring: false, refresh: None, expires_in: None, refresh_expires_in: None });
        // a token that expires is flagged, because a server's copy would stop working with it; the token that renews
        // it is kept, not thrown away
        let renewing = "ghr_abcdefghijklmnopqrstuvwxyz0123";
        assert_eq!(
            parse_poll(&json!({"access_token":"ghu_x","expires_in":28800,"refresh_token":renewing,"refresh_token_expires_in":15897600})),
            Poll::Done { token: "ghu_x".into(), expiring: true, refresh: Some(renewing.into()), expires_in: Some(28800), refresh_expires_in: Some(15897600) }
        );
        // a renewal token that is not shaped like a token is not stored
        assert_eq!(parse_poll(&json!({"access_token":"ghu_x","expires_in":28800,"refresh_token":"ghr_y\nz"})), Poll::Done { token: "ghu_x".into(), expiring: true, refresh: None, expires_in: Some(28800), refresh_expires_in: None });
        assert!(matches!(parse_poll(&json!({"error":"bad_refresh_token"})), Poll::Failed(m) if m.contains("Connect the account again")));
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

    /// Ask git for the credentials a helper would give for `host`: (exit status, stdout, stderr).
    fn git_fill(helper: &str, host: &str) -> (Option<i32>, String, String) {
        use std::io::Write;
        let mut c = std::process::Command::new("git")
            .args(["-c", "credential.helper=", "-c"])
            .arg(format!("credential.helper={helper}"))
            .args(["credential", "fill"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(format!("protocol=https\nhost={host}\n\n").as_bytes()).unwrap();
        let o = c.wait_with_output().unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    /// `false` (and a note) where git is missing and this is not CI; in CI a missing git fails the test.
    fn git_available() -> bool {
        if std::process::Command::new("git").arg("--version").output().is_ok() {
            return true;
        }
        assert!(std::env::var_os("CI").is_none(), "git is not installed, and CI needs it for this test");
        eprintln!("skipped: git is not installed");
        false
    }

    /// git hands the file's line back for github.com, with the user name and token, and for no other host.
    #[test]
    fn git_reads_the_credential_file() {
        if !git_available() {
            return;
        }
        // a folder name with a space in it, as a TEMP folder can have: git splits the helper string on whitespace
        let dir = tempfile::Builder::new().prefix("edge pane ").tempdir().unwrap();
        let f = dir.path().join("cred");
        fs::write(&f, cred_line("ghu_abcdefghijklmnopqrstuvwxyz0123").unwrap()).unwrap();
        let path = f.to_str().unwrap().replace('\\', "/");
        let quoted = format!("store --file={}", sq(&path));
        let (code, out, err) = git_fill(&quoted, "github.com");
        assert!(out.contains("username=x-access-token") && out.contains("password=ghu_abcdefghijklmnopqrstuvwxyz0123"), "exit {code:?}\nstdout: {out}\nstderr: {err}");
        let (code, other, err) = git_fill(&quoted, "evil.example.com");
        assert!(!other.contains("ghu_"), "other hosts never get the token (exit {code:?}, stderr: {err})");

        // the unquoted form the servers use (a path with no whitespace in it) works too
        let plain = tempfile::Builder::new().prefix("edgepane-cred-").tempdir().unwrap();
        let g = plain.path().join("cred");
        fs::write(&g, cred_line("ghu_abcdefghijklmnopqrstuvwxyz0123").unwrap()).unwrap();
        let gp = g.to_str().unwrap().replace('\\', "/");
        if !gp.contains(char::is_whitespace) {
            let (code, out, err) = git_fill(&format!("store --file={gp}"), "github.com");
            assert!(out.contains("password=ghu_abcdefghijklmnopqrstuvwxyz0123"), "exit {code:?}\nstdout: {out}\nstderr: {err}");
        }
        // and what the clone script hands git has that exact shape
        let clone = crate::sitedeploy::clone_script("https://github.com/a/b.git", "", "/var/www/x", "web", Some("/tmp/edgepane-cred.aB3dE9"), false);
        assert!(clone.contains("credential.helper=store --file=/tmp/edgepane-cred.aB3dE9"), "{clone}");
    }

    /// Run `script` in a real shell with `input` on its standard input.
    fn sh_with(script: &str, input: &str) -> Option<(Option<i32>, String, String)> {
        use std::io::Write;
        let mut c = std::process::Command::new("sh").arg("-c").arg(script).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().ok()?;
        let mut stdin = c.stdin.take()?;
        let data = input.to_string();
        let w = std::thread::spawn(move || {
            let _ = stdin.write_all(data.as_bytes());
        });
        let o = c.wait_with_output().ok()?;
        let _ = w.join();
        Some((o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned()))
    }

    /// If the account change fails, the file the script made is deleted by the script itself.
    #[test]
    fn a_failed_temporary_credential_file_does_not_stay_behind() {
        let list = "ls -1 /tmp/edgepane-cred.* 2>/dev/null | sort";
        let Some((_, before, _)) = sh_with(list, "") else { return };
        let script = temp_cred_script("edgepane-no-such-user-x").unwrap();
        let Some((code, out, err)) = sh_with(&script, "https://x-access-token:ghu_abcdefghijklmnopqrstuvwxyz0123@github.com\n") else { return };
        assert_ne!(code, Some(0), "the owner does not exist, so this has to fail: {out} {err}");
        let (_, after, _) = sh_with(list, "").unwrap();
        assert_eq!(before, after, "a credential file was left in /tmp (stdout: {out}, stderr: {err})");
    }

    /// On a successful run the file is private, holds the line, and is the one whose path was printed.
    #[cfg(unix)]
    #[test]
    fn a_temporary_credential_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let me = std::process::Command::new("id").arg("-un").output().unwrap();
        let me = String::from_utf8_lossy(&me.stdout).trim().to_string();
        let line = cred_line("ghu_abcdefghijklmnopqrstuvwxyz0123").unwrap();
        let (code, out, err) = sh_with(&temp_cred_script(&me).unwrap(), &line).unwrap();
        assert_eq!(code, Some(0), "{err}");
        let path = temp_cred_path(&out).expect("a path in the shape the clone expects");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(&path).unwrap(), line);
        fs::remove_file(path).unwrap();
    }

    // ------------------------------------------------------------------------------ against a local GitHub

    /// A tiny HTTP server: answers each request by the first route whose path is a prefix of the request path.
    async fn serve(routes: Vec<(&'static str, Value)>) -> String {
        serve_with(routes, "").await
    }

    /// `serve`, adding `extra` (header lines, each ending in \r\n) to every answer.
    async fn serve_with(routes: Vec<(&'static str, Value)>, extra: &'static str) -> String {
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
                    let _ = s.write_all(format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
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
        assert_eq!(gh.device_poll("Iv1.test", "dc1").await.unwrap(), Poll::Done { token: "ghu_testtoken0123456789abcdef".into(), expiring: false, refresh: None, expires_in: None, refresh_expires_in: None });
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
        assert_eq!(gh.whoami(t).await.unwrap(), Who { login: "acme-dev".into(), name: "Acme Dev".into(), expires_at: None });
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

    // ---------------------------------------------------------------------------- expiry, renewal, broad tokens

    #[test]
    fn token_expiry_headers_are_read() {
        assert_eq!(parse_expiry("1970-01-02 00:00:00 UTC"), Some(86_400));
        assert_eq!(parse_expiry("2024-02-29 12:30:15 UTC"), Some(1_709_209_815));
        assert_eq!(parse_expiry("2024-02-29T12:30:15Z"), Some(1_709_209_815));
        assert_eq!(parse_expiry(" 2000-03-01 00:00:00 UTC "), Some(951_868_800));
        for bad in ["", "never", "2024-13-01 00:00:00 UTC", "2024-02-30 25:00:00 UTC", "2024-02 UTC", "2024-02-29"] {
            assert_eq!(parse_expiry(bad), None, "{bad}");
        }
        // GitHub's own word wins over the length of the sign-in
        assert_eq!(expiry_of(Some(500), Some(28_800), 100), Some(500));
        assert_eq!(expiry_of(None, Some(28_800), 100), Some(28_900));
        assert_eq!(expiry_of(None, None, 100), None);
    }

    #[test]
    fn a_classic_token_is_not_copied_without_confirmation() {
        let classic = Account { broad: true, ..acc("git:github:me") };
        let narrow = acc("git:github:me");
        let e = broad_check(Some(&classic), false).unwrap_err();
        assert!(e.contains("classic") && e.contains("fine-grained") && e.contains("deploy key"), "{e}");
        assert!(broad_check(Some(&classic), true).is_ok());
        assert!(broad_check(Some(&narrow), false).is_ok());
        assert!(broad_check(None, false).is_ok(), "an unknown account is refused elsewhere");
        assert!(kind_of("ghp_abcdefghijklmnopqrstuvwxyz0123").1 && !kind_of("github_pat_11ABCDEFG0abcdefghij").1 && !kind_of("ghu_abcdefghijklmnopqrstuvwxyz0123").1);
    }

    #[test]
    fn disconnecting_says_the_token_is_still_good_at_github() {
        assert!(revoke_note("app").contains("settings/applications"));
        assert!(revoke_note("token").contains("settings/tokens"));
        let none = serde_json::to_value(Tally::default()).unwrap();
        assert!(none.get("note").is_none(), "no note when there is nothing to say");
        let t = serde_json::to_value(Tally { note: revoke_note("token"), ..Default::default() }).unwrap();
        assert!(t["note"].as_str().is_some_and(|n| n.contains("github.com")));
    }

    #[tokio::test]
    async fn the_expiry_of_a_pasted_token_is_read_from_github() {
        let base = serve_with(vec![("/user", json!({"login":"acme-dev","name":"Acme Dev"}))], "github-authentication-token-expiration: 2030-01-01 00:00:00 UTC\r\n").await;
        let gh = Gh::with_base(&base, &base).unwrap();
        let who = gh.whoami("ghu_testtoken0123456789abcdef").await.unwrap();
        assert_eq!((who.login.as_str(), who.expires_at), ("acme-dev", Some(1_893_456_000)));
    }

    #[tokio::test]
    async fn the_renewal_token_is_kept_and_used() {
        let base = serve(vec![("/login/oauth/access_token", json!({"access_token":"ghu_testtoken0123456789abcdef","token_type":"bearer","expires_in":28800,"refresh_token":"ghr_nextrefresh0123456789abc","refresh_token_expires_in":15897600}))]).await;
        let gh = Gh::with_base(&base, &base).unwrap();
        match gh.refresh("Iv1.test", "ghr_oldrefresh0123456789abcd").await.unwrap() {
            Poll::Done { token, refresh, expires_in, .. } => assert_eq!((token.as_str(), refresh.as_deref(), expires_in), ("ghu_testtoken0123456789abcdef", Some("ghr_nextrefresh0123456789abc"), Some(28_800))),
            other => panic!("{other:?}"),
        }
        let refused = serve(vec![("/login/oauth/access_token", json!({"error":"bad_refresh_token"}))]).await;
        let gh = Gh::with_base(&refused, &refused).unwrap();
        assert!(matches!(gh.refresh("Iv1.test", "ghr_oldrefresh0123456789abcd").await.unwrap(), Poll::Failed(m) if m.contains("Connect the account again")));
    }

    /// An app on this machine: its own folders, and an unlocked vault with a fast key derivation.
    fn app_state(name: &str) -> (AppState, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("edge-git-{name}-{}-{}", std::process::id(), store::now()));
        let _ = fs::remove_dir_all(&base);
        let state = AppState::new(base.join("app"), base.join("home"));
        state.vault.fast();
        state.vault.create("correct horse", false).unwrap();
        (state, base)
    }

    fn connect(state: &AppState, token: &str, refresh: Option<&str>, expires_at: Option<i64>) {
        state.vault.put("git:github:acme-dev", Secret { token: Some(token.into()), refresh: refresh.map(str::to_string), ..Default::default() }).unwrap();
        let a = Account { id: "git:github:acme-dev".into(), login: "acme-dev".into(), kind: "app".into(), expiring: true, expires_at, ..Default::default() };
        with_accounts(&state.store.root(), |l| upsert(l, a)).unwrap();
    }

    #[tokio::test]
    async fn refreshing_checks_the_token_first_and_renews_it_when_it_can() {
        let (state, base) = app_state("refresh");
        let t = "ghu_testtoken0123456789abcdef";
        let routes = || vec![
            ("/login/oauth/access_token", json!({"access_token":t,"token_type":"bearer","expires_in":28800,"refresh_token":"ghr_nextrefresh0123456789abc"})),
            ("/user", json!({"login":"acme-dev","name":"Acme Dev"})),
        ];
        let base_url = serve(routes()).await;
        let gh = Gh::with_base(&base_url, &base_url).unwrap();
        let acct = "git:github:acme-dev";

        // a token GitHub still accepts is used as it is
        connect(&state, t, None, None);
        assert_eq!(working_token(&state, &gh, acct).await.unwrap(), t);

        // a token that is rejected and cannot be renewed is an error: nothing is sent anywhere
        connect(&state, "ghu_expiredtoken0123456789abc", None, None);
        let e = working_token(&state, &gh, acct).await.unwrap_err();
        assert!(e.contains("no longer accepts"), "{e}");
        let tally = refresh_holders(&state, &gh, acct, false).await;
        assert!(tally.is_err(), "the failure is reported, not counted as 'updated 0 websites'");

        // rejected, with a renewal token saved: it is renewed, both are kept, and the expiry is noted
        connect(&state, "ghu_expiredtoken0123456789abc", Some("ghr_oldrefresh0123456789abcd"), None);
        assert_eq!(working_token(&state, &gh, acct).await.unwrap(), t);
        let saved = state.vault.get(acct).unwrap().unwrap();
        assert_eq!((saved.token.as_deref(), saved.refresh.as_deref()), (Some(t), Some("ghr_nextrefresh0123456789abc")));
        let a = load_accounts(&state.store.root()).into_iter().find(|a| a.id == acct).unwrap();
        assert!(a.expires_at.is_some_and(|e| e > store::now() + 20_000), "{:?}", a.expires_at);

        // one that is about to expire is renewed before it is sent, even though GitHub still accepts it
        connect(&state, t, Some("ghr_oldrefresh0123456789abcd"), Some(store::now() + 60));
        working_token(&state, &gh, acct).await.unwrap();
        assert_eq!(state.vault.get(acct).unwrap().unwrap().refresh.as_deref(), Some("ghr_nextrefresh0123456789abc"));

        // GitHub refusing the renewal ends in "connect again", with the old token left as it was
        let refused = serve(vec![("/login/oauth/access_token", json!({"error":"bad_refresh_token"})), ("/user", json!({"login":"acme-dev"}))]).await;
        let gh2 = Gh::with_base(&refused, &refused).unwrap();
        connect(&state, "ghu_expiredtoken0123456789abc", Some("ghr_oldrefresh0123456789abcd"), None);
        let e = working_token(&state, &gh2, acct).await.unwrap_err();
        assert!(e.contains("Connect the account again"), "{e}");
        assert_eq!(state.vault.get(acct).unwrap().unwrap().token.as_deref(), Some("ghu_expiredtoken0123456789abc"));

        // a classic token is not sent to servers unless that was confirmed
        with_accounts(&state.store.root(), |l| l[0].broad = true).unwrap();
        assert!(refresh_holders(&state, &gh, acct, false).await.unwrap_err().contains("classic"));
        let _ = fs::remove_dir_all(base);
    }

    fn saved(state: &AppState) -> Account {
        load_accounts(&state.store.root()).into_iter().find(|a| a.id == "git:github:acme-dev").unwrap()
    }

    #[tokio::test]
    async fn a_sign_in_that_never_expires_has_no_dates_and_no_renewal() {
        let (state, base) = app_state("never");
        let url = serve(vec![("/user", json!({"login":"acme-dev","name":"Acme Dev"}))]).await;
        let gh = Gh::with_base(&url, &url).unwrap();
        // what the device flow answers for an app with expiring tokens switched off: no expires_in, no refresh_token
        let Poll::Done { token, expiring, refresh, expires_in, refresh_expires_in } = parse_poll(&json!({"access_token":"ghu_testtoken0123456789abcdef","token_type":"bearer","scope":""})) else { panic!() };
        let a = save_token(&state, &gh, &token, Grant { expiring, refresh, expires_in, refresh_expires_in }).await.unwrap();
        assert_eq!((a.expiring, a.expires_at, a.refresh_expires_at), (false, None, None));
        assert!(state.vault.get(&a.id).unwrap().unwrap().refresh.is_none());
        // it is used as it is, with no renewal attempt
        assert_eq!(working_token(&state, &gh, &a.id).await.unwrap(), token);
        let _ = fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn an_expiring_sign_in_records_when_the_person_must_sign_in_again() {
        let (state, base) = app_state("expiring");
        let url = serve(vec![("/user", json!({"login":"acme-dev","name":"Acme Dev"}))]).await;
        let gh = Gh::with_base(&url, &url).unwrap();
        let Poll::Done { token, expiring, refresh, expires_in, refresh_expires_in } = parse_poll(&json!({"access_token":"ghu_testtoken0123456789abcdef","expires_in":28800,"refresh_token":"ghr_nextrefresh0123456789abc","refresh_token_expires_in":15897600})) else { panic!() };
        let before = store::now();
        let a = save_token(&state, &gh, &token, Grant { expiring, refresh, expires_in, refresh_expires_in }).await.unwrap();
        assert!(a.expiring);
        let r = a.refresh_expires_at.unwrap();
        assert!(r >= before + 15_897_600 && r <= store::now() + 15_897_600, "{r}");
        let _ = fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn a_lapsed_renewal_token_asks_to_sign_in_again_without_calling_github() {
        let (state, base) = app_state("lapsed");
        let t = "ghu_testtoken0123456789abcdef";
        // GitHub would happily renew: the answer must still be "sign in again", because the renewal token ran out
        let url = serve(vec![
            ("/login/oauth/access_token", json!({"access_token":t,"expires_in":28800,"refresh_token":"ghr_nextrefresh0123456789abc"})),
            ("/user", json!({"login":"acme-dev"})),
        ]).await;
        let gh = Gh::with_base(&url, &url).unwrap();
        let acct = "git:github:acme-dev";
        connect(&state, "ghu_expiredtoken0123456789abc", Some("ghr_oldrefresh0123456789abcd"), Some(store::now() - 5));
        with_accounts(&state.store.root(), |l| l[0].refresh_expires_at = Some(store::now() - 5)).unwrap();
        let e = working_token(&state, &gh, acct).await.unwrap_err();
        assert!(e.contains("Connect the account again"), "{e}");
        assert_eq!(state.vault.get(acct).unwrap().unwrap().token.as_deref(), Some("ghu_expiredtoken0123456789abc"));

        // still inside its life: renewed, and the new deadline is saved
        connect(&state, "ghu_expiredtoken0123456789abc", Some("ghr_oldrefresh0123456789abcd"), Some(store::now() - 5));
        with_accounts(&state.store.root(), |l| l[0].refresh_expires_at = Some(store::now() + 86_400)).unwrap();
        assert_eq!(working_token(&state, &gh, acct).await.unwrap(), t);
        assert!(saved(&state).refresh_expires_at.is_some_and(|e| e > store::now() + 15_000_000));
        let _ = fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn a_renewal_that_needs_the_app_secret_reads_as_sign_in_again() {
        let url = serve(vec![("/login/oauth/access_token", json!({"error":"incorrect_client_credentials"}))]).await;
        let gh = Gh::with_base(&url, &url).unwrap();
        assert!(matches!(gh.refresh("Iv1.test", "ghr_oldrefresh0123456789abcd").await.unwrap(), Poll::Failed(m) if m.contains("Connect the account again")));
    }

    #[tokio::test]
    async fn disconnecting_with_a_locked_vault_changes_nothing() {
        let (state, base) = app_state("disconnect");
        connect(&state, "ghu_testtoken0123456789abcdef", None, None);
        state.vault.lock();
        let e = disconnect_account(&state, "git:github:acme-dev".into()).await.unwrap_err();
        assert_eq!(e, "VAULT_LOCKED");
        let list = load_accounts(&state.store.root());
        assert!(list.len() == 1 && !list[0].disconnected, "the account is still connected");
        state.vault.unlock("correct horse", false).unwrap();
        assert!(state.vault.get("git:github:acme-dev").unwrap().is_some(), "the token was not touched");
        let t = disconnect_account(&state, "git:github:acme-dev".into()).await.unwrap();
        assert!(t.note.contains("github.com") && state.vault.get("git:github:acme-dev").unwrap().is_none());
        assert!(load_accounts(&state.store.root()).is_empty());
        let _ = fs::remove_dir_all(base);
    }
}
