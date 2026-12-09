//! Several servers at once: tags to tell servers apart, and actions that run on a selection of servers with a result
//! for each (a command, or package updates).

use std::collections::HashMap;
use std::fs;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{conn, AppState, Res};
use crate::store;

// ------------------------------------------------------------------ tags

/// Tidy a tag list: trimmed, lower-case, letters/digits/space/`-_.`, at most 24 characters, 8 tags, no repeats.
pub fn clean_tags(tags: &[String]) -> Res<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for t in tags.iter().map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()) {
        if t.chars().count() > 24 || !t.chars().all(|c| c.is_alphanumeric() || " -_.".contains(c)) {
            return Err(format!("“{t}” is not a usable tag. Use up to 24 letters, digits, spaces, dashes or dots."));
        }
        if !out.contains(&t) {
            out.push(t);
        }
    }
    if out.len() > 8 {
        return Err("A server can have up to 8 tags.".into());
    }
    Ok(out)
}

fn tags_io() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

fn read_tags(store: &store::Store) -> HashMap<String, Vec<String>> {
    let v: Value = fs::read_to_string(store.root().join("fleet.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    serde_json::from_value(v["tags"].clone()).unwrap_or_default()
}

/// Tags of every server, by server key (`user@host:port`).
#[tauri::command]
pub fn fleet_tags_get(state: State<'_, AppState>) -> HashMap<String, Vec<String>> {
    read_tags(&state.store)
}

#[tauri::command]
pub fn fleet_tags_set(state: State<'_, AppState>, server: String, tags: Vec<String>) -> Res<Vec<String>> {
    if server.trim().is_empty() || server.len() > 300 {
        return Err("Invalid server".into());
    }
    let tags = clean_tags(&tags)?;
    let _g = tags_io().lock().unwrap();
    let mut all = read_tags(&state.store);
    if tags.is_empty() {
        all.remove(&server);
    } else {
        all.insert(server, tags.clone());
    }
    let p = state.store.root().join("fleet.json");
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&json!({ "v": 1, "tags": all })).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(tags)
}

// ------------------------------------------------------------------ apply

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Result_ {
    job: String,
    id: String,
    label: String,
    ok: bool,
    code: Option<u32>,
    output: String,
    secs: u64,
}

/// The package upgrade command for a package manager, run non-interactively.
pub(crate) fn upgrade_cmd(pm: &str) -> Option<String> {
    Some(match pm {
        "apt-get" => "export DEBIAN_FRONTEND=noninteractive; apt-get update -q && apt-get -y -o Dpkg::Options::=--force-confold upgrade".into(),
        "dnf" | "yum" => format!("{pm} -y upgrade"),
        "pacman" => "pacman -Syu --noconfirm".into(),
        "apk" => "apk update && apk upgrade".into(),
        "zypper" => "zypper --non-interactive refresh && zypper --non-interactive update".into(),
        _ => return None,
    })
}

/// Keep the end of long output (that is where the error is).
fn tail(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &s[start..])
}

const MAX_SERVERS: usize = 50;

/// Run a command, or apply package updates, on every chosen server at the same time. Each server reports as it
/// finishes through a `fleet-result` event; `fleet-done` follows when all have. Returns how many were started.
#[tauri::command]
pub async fn fleet_apply(app: AppHandle, state: State<'_, AppState>, ids: Vec<String>, kind: String, command: String, sudo: bool, job: String) -> Res<usize> {
    if ids.is_empty() || ids.len() > MAX_SERVERS {
        return Err(format!("Choose between 1 and {MAX_SERVERS} servers."));
    }
    let mut ids = ids;
    ids.dedup();
    if kind != "command" && kind != "update" {
        return Err("Unknown action".into());
    }
    if kind == "command" && (command.trim().is_empty() || command.len() > 4000 || command.contains('\0')) {
        return Err("Enter a command of up to 4000 characters.".into());
    }
    let conns: Vec<(String, String, std::sync::Arc<crate::ssh::Conn>)> = ids.iter().map(|id| Ok((id.clone(), state.meta_of(id).map(|m| m.label).unwrap_or_default(), conn(&state, id)?))).collect::<Res<_>>()?;
    let n = conns.len();
    tokio::spawn(async move {
        let mut tasks = Vec::new();
        for (id, label, c) in conns {
            let (app, job, kind, command) = (app.clone(), job.clone(), kind.clone(), command.clone());
            tasks.push(tokio::spawn(async move {
                let started = Instant::now();
                let (cmd, limit) = if kind == "update" {
                    match crate::admin::detect_pm(&c).await.ok().and_then(|pm| upgrade_cmd(&pm)) {
                        Some(c) => (c, 1800),
                        None => (String::new(), 0),
                    }
                } else {
                    (command, 300)
                };
                let r = if cmd.is_empty() {
                    Err("No supported package manager was found on this server.".to_string())
                } else {
                    match tokio::time::timeout(Duration::from_secs(limit), c.run(&cmd, sudo || kind == "update", None)).await {
                        Ok(r) => r,
                        Err(_) => Err(format!("Stopped after {} minutes without finishing.", limit / 60)),
                    }
                };
                let (ok, code, output) = match r {
                    Ok(o) => (o.code == Some(0), o.code, tail(&format!("{}{}", o.stdout, if o.stderr.trim().is_empty() { String::new() } else { format!("\n{}", o.stderr) }), 20_000)),
                    Err(e) => (false, None, e),
                };
                let st = app.state::<AppState>();
                store::audit_for(&st, &id, "user", "fleet", if kind == "update" { "Applied package updates (fleet)" } else { "Ran a command (fleet)" }, &label, ok, &tail(if kind == "update" { "upgrade" } else { cmd.as_str() }, 200), None);
                let _ = app.emit("fleet-result", Result_ { job, id, label, ok, code, output, secs: started.elapsed().as_secs() });
            }));
        }
        for t in tasks {
            let _ = t.await;
        }
        let _ = app.emit("fleet-done", json!({ "job": job }));
    });
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_tidied_and_limited() {
        let t = |v: &[&str]| clean_tags(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(t(&[" Prod ", "web", "PROD", ""]).unwrap(), ["prod", "web"]);
        assert!(t(&["a;b"]).is_err());
        assert!(t(&["<script>"]).is_err());
        assert!(t(&["x".repeat(25).as_str()]).is_err());
        assert!(t(&["1", "2", "3", "4", "5", "6", "7", "8", "9"]).is_err());
        assert_eq!(t(&[]).unwrap(), Vec::<String>::new());
        assert_eq!(t(&["us-east 1", "eu_west.2"]).unwrap().len(), 2);
    }

    #[test]
    fn upgrade_commands_per_package_manager() {
        assert!(upgrade_cmd("apt-get").unwrap().contains("DEBIAN_FRONTEND=noninteractive"));
        assert_eq!(upgrade_cmd("dnf").unwrap(), "dnf -y upgrade");
        assert!(upgrade_cmd("pacman").unwrap().contains("--noconfirm"));
        assert!(upgrade_cmd("zypper").unwrap().contains("--non-interactive"));
        assert!(upgrade_cmd("pkg").is_none());
    }

    #[test]
    fn long_output_keeps_its_end() {
        assert_eq!(tail("short", 100), "short");
        let t = tail(&format!("{}END", "x".repeat(50)), 10);
        assert!(t.ends_with("END") && t.starts_with('…'));
        // never cut inside a multi-byte character
        assert!(tail(&"é".repeat(20), 7).len() <= 11);
    }
}
