//! One-click setup of the AI agents installed on this computer.
//!
//! Each supported agent (Claude Code, Codex, OpenCode, Gemini CLI, Cursor) keeps its tool-server list in
//! a small config file in the user's home folder. We add (or refresh) one entry named `edge-desktop`
//! pointing at the local agent server, and touch nothing else in the file. A copy of the original is kept
//! the first time we change a file. Files we cannot parse are left alone and reported.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Manager};

use crate::commands::Res;

const NAME: &str = "edge-desktop";

#[derive(Clone, Copy)]
enum Format {
    /// JSON file; the servers live in an object at `key` (top level).
    Json { key: &'static str, shape: Shape },
    Toml,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Claude,
    Cursor,
    Gemini,
    OpenCode,
}

struct Agent {
    id: &'static str,
    name: &'static str,
    /// Config file, relative to the home folder.
    file: &'static str,
    /// Folders (relative to home) whose presence means the agent is installed.
    markers: &'static [&'static str],
    /// Program names to look for on PATH.
    bins: &'static [&'static str],
    format: Format,
}

const AGENTS: &[Agent] = &[
    Agent { id: "claude", name: "Claude Code", file: ".claude.json", markers: &[".claude", ".claude.json"], bins: &["claude"], format: Format::Json { key: "mcpServers", shape: Shape::Claude } },
    Agent { id: "codex", name: "Codex", file: ".codex/config.toml", markers: &[".codex"], bins: &["codex"], format: Format::Toml },
    Agent { id: "opencode", name: "OpenCode", file: ".config/opencode/opencode.json", markers: &[".config/opencode", ".opencode"], bins: &["opencode"], format: Format::Json { key: "mcp", shape: Shape::OpenCode } },
    Agent { id: "gemini", name: "Gemini CLI", file: ".gemini/settings.json", markers: &[".gemini"], bins: &["gemini"], format: Format::Json { key: "mcpServers", shape: Shape::Gemini } },
    Agent { id: "cursor", name: "Cursor", file: ".cursor/mcp.json", markers: &[".cursor"], bins: &["cursor"], format: Format::Json { key: "mcpServers", shape: Shape::Cursor } },
];

fn entry(shape: Shape, url: &str, token: &str) -> Value {
    let headers = json!({ "Authorization": format!("Bearer {token}") });
    match shape {
        Shape::Claude => json!({ "type": "http", "url": url, "headers": headers }),
        Shape::Cursor => json!({ "url": url, "headers": headers }),
        Shape::Gemini => json!({ "httpUrl": url, "headers": headers }),
        Shape::OpenCode => json!({ "type": "remote", "url": url, "headers": headers, "enabled": true }),
    }
}

fn entry_url(shape: Shape, v: &Value) -> Option<&str> {
    v.get(if shape == Shape::Gemini { "httpUrl" } else { "url" })?.as_str()
}

// ---------------------------------------------------------------- JSON files

fn json_load(path: &Path) -> Result<Value, String> {
    match fs::read_to_string(path) {
        Ok(s) if s.trim().is_empty() => Ok(json!({})),
        Ok(s) => serde_json::from_str::<Value>(&s)
            .map_err(|_| format!("{} is not plain JSON, so it was left untouched", path.display()))
            .and_then(|v| if v.is_object() { Ok(v) } else { Err(format!("{} has an unexpected layout", path.display())) }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
    }
}

fn json_has(root: &Value, key: &str, shape: Shape, url: &str, token: &str) -> (bool, bool) {
    match root.get(key).and_then(|m| m.get(NAME)) {
        None => (false, false),
        Some(e) => {
            let same = entry_url(shape, e) == Some(url)
                && e.get("headers").and_then(|h| h.get("Authorization")).and_then(|v| v.as_str()) == Some(&format!("Bearer {token}"));
            (true, same)
        }
    }
}

fn json_put(root: &mut Value, key: &str, value: Value) {
    let obj = root.as_object_mut().expect("object root");
    let m = obj.entry(key.to_string()).or_insert_with(|| Value::Object(Map::new()));
    if !m.is_object() {
        *m = Value::Object(Map::new());
    }
    m.as_object_mut().unwrap().insert(NAME.to_string(), value);
}

fn json_remove(root: &mut Value, key: &str) -> bool {
    root.get_mut(key).and_then(|m| m.as_object_mut()).map(|m| m.remove(NAME).is_some()).unwrap_or(false)
}

// ---------------------------------------------------------------- TOML (Codex)

fn header(name: &str) -> String {
    format!("[mcp_servers.{name}]")
}

/// Line range of our table (and any of its sub-tables) in `text`.
fn toml_range(text: &str) -> Option<(usize, usize)> {
    let head = header(NAME);
    let sub = format!("[mcp_servers.{NAME}.");
    let lines: Vec<&str> = text.split('\n').collect();
    let start = lines.iter().position(|l| l.trim() == head)?;
    let mut end = lines.len();
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        let t = l.trim();
        if t.starts_with('[') && !t.starts_with(&sub) {
            end = i;
            break;
        }
    }
    Some((start, end))
}

fn toml_section(text: &str) -> Option<String> {
    let (a, b) = toml_range(text)?;
    Some(text.split('\n').skip(a).take(b - a).collect::<Vec<_>>().join("\n"))
}

fn toml_block(url: &str, token: &str) -> String {
    format!("{}\nurl = \"{url}\"\nhttp_headers = {{ Authorization = \"Bearer {token}\" }}\n", header(NAME))
}

fn toml_remove(text: &str) -> String {
    let Some((a, b)) = toml_range(text) else { return text.to_string() };
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out: Vec<&str> = lines[..a].to_vec();
    out.extend_from_slice(&lines[b..]);
    out.join("\n")
}

fn toml_put(text: &str, url: &str, token: &str) -> String {
    let crlf = text.contains("\r\n");
    let clean = toml_remove(&text.replace("\r\n", "\n"));
    let mut out = clean.trim_end().to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&toml_block(url, token));
    if crlf { out.replace('\n', "\r\n") } else { out }
}

// ---------------------------------------------------------------- detection and writes

fn on_path(name: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else { return false };
    let exts: &[&str] = if cfg!(windows) { &["", ".exe", ".cmd", ".bat", ".ps1"] } else { &[""] };
    std::env::split_paths(&paths).any(|dir| exts.iter().any(|e| dir.join(format!("{name}{e}")).is_file()))
}

fn found(home: &Path, a: &Agent) -> bool {
    a.markers.iter().any(|m| home.join(m).exists()) || a.bins.iter().any(|b| on_path(b))
}

fn backup_once(path: &Path) {
    if !path.exists() {
        return;
    }
    let mut bak = path.as_os_str().to_owned();
    bak.push(".edge-desktop.bak");
    let bak = PathBuf::from(bak);
    if !bak.exists() {
        let _ = fs::copy(path, bak);
    }
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".edge-tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

#[derive(Serialize)]
pub struct Target {
    id: &'static str,
    name: &'static str,
    found: bool,
    /// Our entry is present and matches the current address and token.
    configured: bool,
    /// Our entry is present but out of date (the token or port changed).
    stale: bool,
    file: String,
    error: String,
}

fn inspect(home: &Path, a: &Agent, url: &str, token: &str) -> Target {
    let path = home.join(a.file);
    let mut t = Target { id: a.id, name: a.name, found: found(home, a), configured: false, stale: false, file: path.display().to_string(), error: String::new() };
    let (present, same) = match a.format {
        Format::Json { key, shape } => match json_load(&path) {
            Ok(v) => json_has(&v, key, shape, url, token),
            Err(e) => {
                t.error = e;
                (false, false)
            }
        },
        Format::Toml => match fs::read_to_string(&path).ok().and_then(|s| toml_section(&s.replace("\r\n", "\n"))) {
            Some(sec) => (true, sec.contains(&format!("\"{url}\"")) && sec.contains(&format!("Bearer {token}"))),
            None => (false, false),
        },
    };
    t.configured = present && same;
    t.stale = present && !same;
    if present {
        t.found = true;
    }
    t
}

fn apply(home: &Path, a: &Agent, url: &str, token: &str) -> Result<(), String> {
    let path = home.join(a.file);
    match a.format {
        Format::Json { key, shape } => {
            let mut v = json_load(&path)?;
            json_put(&mut v, key, entry(shape, url, token));
            backup_once(&path);
            write_atomic(&path, &serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?)
        }
        Format::Toml => {
            let text = fs::read_to_string(&path).unwrap_or_default();
            backup_once(&path);
            write_atomic(&path, &toml_put(&text, url, token))
        }
    }
}

fn unapply(home: &Path, a: &Agent) -> Result<bool, String> {
    let path = home.join(a.file);
    if !path.exists() {
        return Ok(false);
    }
    match a.format {
        Format::Json { key, .. } => {
            let mut v = json_load(&path)?;
            if !json_remove(&mut v, key) {
                return Ok(false);
            }
            backup_once(&path);
            write_atomic(&path, &serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?)?;
            Ok(true)
        }
        Format::Toml => {
            let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            if toml_range(&text.replace("\r\n", "\n")).is_none() {
                return Ok(false);
            }
            let crlf = text.contains("\r\n");
            let out = toml_remove(&text.replace("\r\n", "\n"));
            backup_once(&path);
            write_atomic(&path, &if crlf { out.replace('\n', "\r\n") } else { out })?;
            Ok(true)
        }
    }
}

fn home_of(app: &AppHandle) -> Res<PathBuf> {
    app.path().home_dir().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn agents_detect(app: AppHandle) -> Res<Vec<Target>> {
    let home = home_of(&app)?;
    let (url, token) = crate::agent::endpoint();
    Ok(AGENTS.iter().map(|a| inspect(&home, a, &url, &token)).collect())
}

#[derive(Serialize)]
pub struct Outcome {
    id: String,
    name: String,
    ok: bool,
    message: String,
}

/// Point the chosen agents (or every installed one when `ids` is empty) at the local agent server, turning
/// the server on first if it is off.
#[tauri::command]
pub async fn agents_configure(app: AppHandle, ids: Vec<String>) -> Res<Vec<Outcome>> {
    let home = home_of(&app)?;
    crate::agent::ensure_enabled(&app).await;
    let (url, token) = crate::agent::endpoint();
    let mut out = Vec::new();
    for a in AGENTS {
        if !ids.is_empty() && !ids.iter().any(|i| i == a.id) {
            continue;
        }
        if ids.is_empty() && !inspect(&home, a, &url, &token).found {
            continue;
        }
        let r = apply(&home, a, &url, &token);
        out.push(Outcome { id: a.id.into(), name: a.name.into(), ok: r.is_ok(), message: r.err().unwrap_or_else(|| "Ready. Restart the agent if it is already open.".into()) });
    }
    Ok(out)
}

#[tauri::command]
pub async fn agents_remove(app: AppHandle, ids: Vec<String>) -> Res<Vec<Outcome>> {
    let home = home_of(&app)?;
    let mut out = Vec::new();
    for a in AGENTS.iter().filter(|a| ids.is_empty() || ids.iter().any(|i| i == a.id)) {
        match unapply(&home, a) {
            Ok(true) => out.push(Outcome { id: a.id.into(), name: a.name.into(), ok: true, message: "Removed".into() }),
            Ok(false) => {}
            Err(e) => out.push(Outcome { id: a.id.into(), name: a.name.into(), ok: false, message: e }),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:47831/mcp";

    #[test]
    fn json_entry_is_added_without_touching_the_rest() {
        let mut v: Value = serde_json::from_str(r#"{"theme":"dark","mcpServers":{"other":{"url":"x"}}}"#).unwrap();
        json_put(&mut v, "mcpServers", entry(Shape::Claude, URL, "tok"));
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["mcpServers"]["other"]["url"], "x");
        assert_eq!(v["mcpServers"][NAME]["url"], URL);
        assert_eq!(json_has(&v, "mcpServers", Shape::Claude, URL, "tok"), (true, true));
        assert_eq!(json_has(&v, "mcpServers", Shape::Claude, URL, "new"), (true, false));
        assert!(json_remove(&mut v, "mcpServers"));
        assert!(v["mcpServers"].get(NAME).is_none());
        assert!(!json_remove(&mut v, "mcpServers"));
    }

    #[test]
    fn json_creates_missing_sections_and_uses_each_agents_shape() {
        let mut v = json!({});
        json_put(&mut v, "mcp", entry(Shape::OpenCode, URL, "t"));
        assert_eq!(v["mcp"][NAME]["type"], "remote");
        assert_eq!(v["mcp"][NAME]["headers"]["Authorization"], "Bearer t");
        assert_eq!(entry(Shape::Gemini, URL, "t")["httpUrl"], URL);
        assert_eq!(entry_url(Shape::Gemini, &entry(Shape::Gemini, URL, "t")), Some(URL));
    }

    #[test]
    fn broken_json_is_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("edge-conn-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        fs::write(&p, "{ // comment\n \"a\": 1 }").unwrap();
        assert!(json_load(&p).is_err());
        assert!(json_load(&dir.join("missing.json")).unwrap().is_object());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn toml_section_is_replaced_in_place_and_others_survive() {
        let text = "model = \"x\"\n\n[mcp_servers.keep]\ncommand = \"a\"\n\n[mcp_servers.edge-desktop]\nurl = \"old\"\n\n[mcp_servers.edge-desktop.env]\nA = \"1\"\n\n[other]\nb = 2\n";
        let out = toml_put(text, URL, "tok");
        assert!(out.contains("[mcp_servers.keep]\ncommand = \"a\""));
        assert!(out.contains("[other]\nb = 2"));
        assert!(!out.contains("url = \"old\""));
        assert!(!out.contains("edge-desktop.env"));
        assert_eq!(out.matches("[mcp_servers.edge-desktop]").count(), 1);
        assert!(out.contains(&format!("url = \"{URL}\"")));
        // Idempotent.
        assert_eq!(toml_put(&out, URL, "tok"), out);
    }

    #[test]
    fn toml_keeps_windows_line_endings_and_removes_cleanly() {
        let text = "model = \"x\"\r\n";
        let out = toml_put(text, URL, "t");
        assert!(out.contains("\r\n") && !out.replace("\r\n", "").contains('\n'));
        let back = toml_remove(&out.replace("\r\n", "\n"));
        assert!(!back.contains("edge-desktop"));
        assert!(back.contains("model"));
        assert!(toml_section("[a]\nb=1\n").is_none());
    }
}
