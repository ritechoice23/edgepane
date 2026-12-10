//! Import servers from the OpenSSH client config (`~/.ssh/config`). Reads only; nothing is written to that file.
//! Understands `Host` blocks with patterns, `HostName`, `User`, `Port`, `IdentityFile` and `ProxyJump`, with
//! OpenSSH's rule that the first value found for an option wins. `Include` and `Match` are not followed.

use serde::Serialize;
use tauri::State;

use crate::commands::{read_profiles, write_profiles, AppState, Profile, Res};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostEntry {
    pub alias: String,
    pub host: String,
    pub user: Option<String>,
    pub port: u16,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

struct Block {
    patterns: Vec<String>,
    opts: Vec<(String, String)>,
}

/// `Key value`, `Key=value` or `Key = value`; keys are case-insensitive, quotes around the value are dropped.
fn split_kv(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let at = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..at].to_lowercase();
    let rest = line[at..].trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    let rest = rest.trim();
    let val = rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(rest);
    (!val.is_empty()).then(|| (key, val.to_string()))
}

fn blocks(text: &str) -> Vec<Block> {
    // options before the first Host line apply to every host
    let mut out = vec![Block { patterns: vec!["*".into()], opts: vec![] }];
    for line in text.lines() {
        let Some((k, v)) = split_kv(line) else { continue };
        match k.as_str() {
            "host" => out.push(Block { patterns: v.split_whitespace().map(String::from).collect(), opts: vec![] }),
            "match" => out.push(Block { patterns: vec![], opts: vec![] }), // not supported: its options apply to nobody
            _ => out.last_mut().unwrap().opts.push((k, v)),
        }
    }
    out
}

/// Shell-style match with `*` and `?`.
fn glob(pat: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pat.chars().collect(), text.chars().collect());
    fn go(p: &[char], t: &[char]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some(('*', rest)) => (0..=t.len()).any(|i| go(rest, &t[i..])),
            Some(('?', rest)) => !t.is_empty() && go(rest, &t[1..]),
            Some((c, rest)) => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    go(&p, &t)
}

fn applies(b: &Block, alias: &str) -> bool {
    let negated = b.patterns.iter().filter_map(|p| p.strip_prefix('!')).any(|p| glob(p, alias));
    !negated && b.patterns.iter().filter(|p| !p.starts_with('!')).any(|p| glob(p, alias))
}

fn is_concrete(p: &str) -> bool {
    !p.is_empty() && !p.contains(['*', '?', '!'])
}

/// Every concrete host name in the file with its settings resolved the way `ssh <alias>` would.
pub fn entries(text: &str) -> Vec<HostEntry> {
    let bl = blocks(text);
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for b in &bl {
        for alias in b.patterns.iter().filter(|p| is_concrete(p)) {
            if seen.contains(alias) {
                continue;
            }
            seen.push(alias.clone());
            let first = |key: &str| bl.iter().filter(|b| applies(b, alias)).flat_map(|b| b.opts.iter()).find(|(k, _)| k == key).map(|(_, v)| v.clone());
            let host = first("hostname").map(|h| h.replace("%h", alias)).unwrap_or_else(|| alias.clone());
            out.push(HostEntry {
                alias: alias.clone(),
                host,
                user: first("user"),
                port: first("port").and_then(|p| p.parse().ok()).filter(|p| *p > 0).unwrap_or(22),
                identity_file: first("identityfile").filter(|f| !f.eq_ignore_ascii_case("none")),
                proxy_jump: first("proxyjump").filter(|j| !j.eq_ignore_ascii_case("none")),
            });
        }
    }
    out
}

/// `user@host:port` (user and port optional) as written in a `ProxyJump` list.
fn literal_hop(s: &str) -> (Option<String>, String, u16) {
    let (user, rest) = match s.split_once('@') {
        Some((u, r)) => (Some(u.to_string()), r),
        None => (None, s),
    };
    match rest.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() && !h.contains(':') => (user, h.to_string(), p.parse().unwrap()),
        _ => (user, rest.to_string(), 22),
    }
}

fn config_text() -> String {
    std::fs::read_to_string(crate::ssh::expand_home("~/.ssh/config")).unwrap_or_default()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scanned {
    #[serde(flatten)]
    pub entry: HostEntry,
    /// a server with the same address, port and user is already saved
    pub saved: bool,
}

fn same(p: &Profile, host: &str, port: u16, user: &str) -> bool {
    p.host.eq_ignore_ascii_case(host) && p.port == port && p.user == user
}

#[tauri::command]
pub fn ssh_config_scan(state: State<'_, AppState>) -> Vec<Scanned> {
    let saved = read_profiles(&state);
    entries(&config_text())
        .into_iter()
        .map(|e| {
            let user = e.user.clone().unwrap_or_else(|| "root".into());
            let saved = saved.iter().any(|p| same(p, &e.host, e.port, &user));
            Scanned { entry: e, saved }
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub added: usize,
    pub skipped: usize,
    pub notes: Vec<String>,
}

pub(crate) fn new_id(n: usize) -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("s{t}{n}")
}

/// Save the chosen hosts as servers. Jump hosts they need are added too. No passwords are involved: a host with an
/// `IdentityFile` signs in with that key file, every other host with the SSH agent.
#[tauri::command]
pub fn ssh_config_import(state: State<'_, AppState>, aliases: Vec<String>) -> Res<Imported> {
    let all = entries(&config_text());
    let mut profiles = read_profiles(&state);
    let (mut added, mut skipped, mut notes) = (0usize, 0usize, Vec::<String>::new());
    let mut counter = 0usize;

    // alias -> id of the saved server (existing or new)
    let mut ids: Vec<(String, String)> = Vec::new();
    let mut want: Vec<String> = aliases;
    let mut i = 0;
    while i < want.len() {
        let alias = want[i].clone();
        i += 1;
        if ids.iter().any(|(a, _)| *a == alias) {
            continue;
        }
        let Some(e) = all.iter().find(|e| e.alias == alias) else { continue };
        let user = e.user.clone().unwrap_or_else(|| "root".into());
        if let Some(p) = profiles.iter().find(|p| same(p, &e.host, e.port, &user)) {
            ids.push((alias, p.id.clone()));
            skipped += 1;
            continue;
        }
        counter += 1;
        let id = new_id(counter);
        ids.push((alias.clone(), id.clone()));
        // a jump host written as another alias in the file is imported with it
        for hop in e.proxy_jump.iter().flat_map(|j| j.split(',')).map(str::trim) {
            if all.iter().any(|x| x.alias == hop) && !want.iter().any(|w| w == hop) {
                want.push(hop.to_string());
            }
        }
        profiles.push(Profile {
            id,
            name: alias,
            host: e.host.clone(),
            port: e.port,
            user,
            auth: if e.identity_file.is_some() { "key".into() } else { "agent".into() },
            key_path: e.identity_file.clone(),
            jump: None,
            accent: None,
            meta: None,
        });
        added += 1;
    }

    // second pass: wire the jump chains (`a,b` means a, then b, then the target)
    for (alias, id) in ids.clone() {
        let Some(e) = all.iter().find(|e| e.alias == alias) else { continue };
        let Some(chain) = e.proxy_jump.clone() else { continue };
        if !profiles.iter().any(|p| p.id == id && p.jump.is_none()) {
            continue; // an existing server: leave its settings alone
        }
        let mut prev: Option<String> = None;
        for hop in chain.split(',').map(str::trim).filter(|h| !h.is_empty()) {
            let hop_id = match ids.iter().find(|(a, _)| a == hop) {
                Some((_, hid)) => hid.clone(),
                None => {
                    let (u, h, p) = literal_hop(hop);
                    let user = u.unwrap_or_else(|| e.user.clone().unwrap_or_else(|| "root".into()));
                    match profiles.iter().find(|x| same(x, &h, p, &user)) {
                        Some(x) => x.id.clone(),
                        None => {
                            counter += 1;
                            let hid = new_id(counter);
                            profiles.push(Profile { id: hid.clone(), name: hop.to_string(), host: h, port: p, user, auth: "agent".into(), key_path: None, jump: None, accent: None, meta: None });
                            added += 1;
                            hid
                        }
                    }
                }
            };
            // chain the hops: each one is reached through the one before it
            if let (Some(before), Some(p)) = (&prev, profiles.iter_mut().find(|p| p.id == hop_id)) {
                if p.jump.is_none() && p.id != *before {
                    p.jump = Some(before.clone());
                }
            }
            prev = Some(hop_id);
        }
        if let (Some(last), Some(p)) = (prev, profiles.iter_mut().find(|p| p.id == id)) {
            if last != id {
                p.jump = Some(last);
            }
        }
    }

    if added > 0 {
        write_profiles(&state, &profiles)?;
        notes.push("Servers with an IdentityFile sign in with that key file (enter its passphrase when you connect); the others use your SSH agent.".into());
    }
    Ok(Imported { added, skipped, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CFG: &str = r#"
# comment
Host bastion
    HostName bastion.example.com
    User admin
    Port 2222
    IdentityFile ~/.ssh/bastion_ed25519

Host web1 web2
    HostName %h.internal.example.com
    ProxyJump bastion

Host db
    HostName=10.0.0.5
    User "postgres"
    ProxyJump admin@gw.example.com:2200,bastion

Host *.dev !skip.dev
    User dev

Host vault
    Hostname vault.example.com
    ProxyJump none

Host *
    User deploy
    ServerAliveInterval 30
"#;

    fn find<'a>(e: &'a [HostEntry], a: &str) -> &'a HostEntry {
        e.iter().find(|x| x.alias == a).unwrap_or_else(|| panic!("no {a}"))
    }

    #[test]
    fn reads_concrete_hosts_and_skips_patterns() {
        let e = entries(CFG);
        let names: Vec<_> = e.iter().map(|x| x.alias.as_str()).collect();
        assert_eq!(names, ["bastion", "web1", "web2", "db", "vault"]);
    }

    #[test]
    fn first_value_wins_and_star_supplies_defaults() {
        let e = entries(CFG);
        assert_eq!(find(&e, "bastion").user.as_deref(), Some("admin"));
        assert_eq!(find(&e, "bastion").port, 2222);
        assert_eq!(find(&e, "web1").user.as_deref(), Some("deploy"));
        assert_eq!(find(&e, "web1").port, 22);
        assert_eq!(find(&e, "bastion").identity_file.as_deref(), Some("~/.ssh/bastion_ed25519"));
    }

    #[test]
    fn host_name_tokens_equals_signs_and_quotes() {
        let e = entries(CFG);
        assert_eq!(find(&e, "web2").host, "web2.internal.example.com");
        assert_eq!(find(&e, "db").host, "10.0.0.5");
        assert_eq!(find(&e, "db").user.as_deref(), Some("postgres"));
    }

    #[test]
    fn proxy_jump_is_kept_and_none_is_dropped() {
        let e = entries(CFG);
        assert_eq!(find(&e, "web1").proxy_jump.as_deref(), Some("bastion"));
        assert_eq!(find(&e, "vault").proxy_jump, None);
    }

    #[test]
    fn globs_and_negation() {
        assert!(glob("*.dev", "api.dev"));
        assert!(glob("web?", "web1"));
        assert!(!glob("web?", "web12"));
        assert!(glob("*", ""));
        let b = Block { patterns: vec!["*.dev".into(), "!skip.dev".into()], opts: vec![] };
        assert!(applies(&b, "api.dev"));
        assert!(!applies(&b, "skip.dev"));
    }

    #[test]
    fn jump_hops_written_as_addresses() {
        assert_eq!(literal_hop("admin@gw.example.com:2200"), (Some("admin".into()), "gw.example.com".into(), 2200));
        assert_eq!(literal_hop("gw.example.com"), (None, "gw.example.com".into(), 22));
        assert_eq!(literal_hop("u@[::1]"), (Some("u".into()), "[::1]".into(), 22));
    }

    #[test]
    fn empty_or_broken_files_give_nothing() {
        assert!(entries("").is_empty());
        assert!(entries("Host\nHostName x\n").is_empty());
    }
}
