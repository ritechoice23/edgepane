//! Local agent interface: a small MCP (JSON-RPC over HTTP) server on 127.0.0.1 so an AI agent can
//! inspect and, with permission, operate the servers connected here.
//!
//! * off by default; requires a bearer token; only answers loopback requests without an `Origin`
//! * level `read`: read-only tools. `ask`: every change waits for approval in the app.
//!   `allow`: service actions and file writes run directly; arbitrary commands still ask
//! * every call is recorded in the activity log with source "agent"

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

use crate::commands::{conn, AppState, Res};
use crate::store::{self, now, AuditQuery};

const DEFAULT_PORT: u16 = 47831;
const APPROVAL_SECS: u64 = 300;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Cfg {
    enabled: bool,
    port: u16,
    /// read | ask | allow
    level: String,
    token: String,
}

impl Default for Cfg {
    fn default() -> Self {
        Self { enabled: false, port: DEFAULT_PORT, level: "read".into(), token: String::new() }
    }
}

fn cfg_cell() -> &'static Mutex<Cfg> {
    static C: OnceLock<Mutex<Cfg>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cfg::default()))
}
fn cfg_path() -> &'static Mutex<PathBuf> {
    static P: OnceLock<Mutex<PathBuf>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(PathBuf::new()))
}
fn server_cell() -> &'static Mutex<Option<tauri::async_runtime::JoinHandle<()>>> {
    static S: OnceLock<Mutex<Option<tauri::async_runtime::JoinHandle<()>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}
fn last_error() -> &'static Mutex<String> {
    static E: OnceLock<Mutex<String>> = OnceLock::new();
    E.get_or_init(|| Mutex::new(String::new()))
}
static RUNNING: AtomicBool = AtomicBool::new(false);

fn random_token() -> String {
    let mut b = [0u8; 24];
    if getrandom::fill(&mut b).is_err() {
        // Extremely unlikely; fall back to time-derived bytes rather than an empty token.
        let t = now() as u64 ^ 0x9e37_79b9_7f4a_7c15;
        b.iter_mut().enumerate().for_each(|(i, x)| *x = (t >> (i % 8 * 8)) as u8 ^ i as u8);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn save_cfg() {
    let c = cfg_cell().lock().unwrap().clone();
    let _ = fs::write(&*cfg_path().lock().unwrap(), serde_json::to_string_pretty(&c).unwrap_or_default());
}

/// Load the saved settings and start the server when it was left on.
pub fn init(app: &AppHandle) {
    if let Ok(dir) = app.path().app_data_dir() {
        let path = dir.join("agent.json");
        let mut c: Cfg = fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        if c.token.len() < 32 {
            c.token = random_token();
        }
        if !["read", "ask", "allow"].contains(&c.level.as_str()) {
            c.level = "read".into();
        }
        *cfg_path().lock().unwrap() = path;
        *cfg_cell().lock().unwrap() = c;
        save_cfg();
    }
    restart(app);
}

fn restart(app: &AppHandle) {
    if let Some(h) = server_cell().lock().unwrap().take() {
        h.abort();
    }
    RUNNING.store(false, Ordering::SeqCst);
    last_error().lock().unwrap().clear();
    let c = cfg_cell().lock().unwrap().clone();
    if !c.enabled {
        return;
    }
    let app = app.clone();
    let h = tauri::async_runtime::spawn(async move {
        let listener = match TcpListener::bind(("127.0.0.1", c.port)).await {
            Ok(l) => l,
            Err(e) => {
                *last_error().lock().unwrap() = format!("Cannot listen on port {}: {e}", c.port);
                return;
            }
        };
        RUNNING.store(true, Ordering::SeqCst);
        loop {
            let Ok((sock, _)) = listener.accept().await else { continue };
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(APPROVAL_SECS + 30), handle(app, sock)).await;
            });
        }
    });
    *server_cell().lock().unwrap() = Some(h);
}

// ------------------------------------------------------------------ approvals

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PendingInfo {
    id: String,
    tool: String,
    server: String,
    summary: String,
    detail: String,
    since: i64,
}

struct PendingEntry {
    info: PendingInfo,
    tx: Option<oneshot::Sender<bool>>,
}

fn pending() -> &'static Mutex<HashMap<String, PendingEntry>> {
    static P: OnceLock<Mutex<HashMap<String, PendingEntry>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_list() -> Vec<PendingInfo> {
    let mut v: Vec<PendingInfo> = pending().lock().unwrap().values().map(|e| e.info.clone()).collect();
    v.sort_by_key(|p| p.since);
    v
}

fn notify(app: &AppHandle) {
    let _ = app.emit("agent-approval", pending_list());
}

/// Permission for a change. Returns Ok when it may run now.
async fn gate(app: &AppHandle, tool: &str, server: &str, summary: String, detail: String, always_ask: bool) -> Result<(), String> {
    let level = cfg_cell().lock().unwrap().level.clone();
    if level == "read" {
        return Err("Edge Desktop only allows read-only access for agents. The user can change this in the Agents app.".into());
    }
    if level == "allow" && !always_ask {
        return Ok(());
    }
    let id = random_token()[..12].to_string();
    let (tx, rx) = oneshot::channel();
    pending().lock().unwrap().insert(id.clone(), PendingEntry { info: PendingInfo { id: id.clone(), tool: tool.into(), server: server.into(), summary, detail, since: now() }, tx: Some(tx) });
    notify(app);
    let verdict = tokio::time::timeout(Duration::from_secs(APPROVAL_SECS), rx).await;
    pending().lock().unwrap().remove(&id);
    notify(app);
    match verdict {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err("The user declined this action.".into()),
        _ => Err("No answer from the user in time; the action was not run.".into()),
    }
}

// ------------------------------------------------------------------- protocol

fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn reply(status: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
}

async fn read_request(sock: &mut TcpStream) -> Option<(String, String, HashMap<String, String>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if buf.len() > 32_768 {
            return None;
        }
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let headers: HashMap<String, String> = lines.filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))).collect();
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > 1_000_000 {
        return None;
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    Some((method, path, headers, body))
}

async fn handle(app: AppHandle, sock: TcpStream) {
    let (token, port) = {
        let c = cfg_cell().lock().unwrap();
        (c.token.clone(), c.port)
    };
    serve(sock, token, port, |req| async move { rpc(&app, &req).await }).await;
}

/// One HTTP exchange: checks who is asking, then hands the JSON-RPC body to `dispatch`.
async fn serve<F, Fut>(mut sock: TcpStream, token: String, port: u16, dispatch: F)
where
    F: FnOnce(Value) -> Fut,
    Fut: std::future::Future<Output = Option<Value>>,
{
    let Some((method, path, headers, body)) = read_request(&mut sock).await else { return };
    let host_ok = headers.get("host").is_some_and(|h| *h == format!("127.0.0.1:{port}") || *h == format!("localhost:{port}"));
    // A web page must never be able to drive this, so anything that looks like a browser request is refused.
    let out = if !host_ok || headers.contains_key("origin") {
        reply("403 Forbidden", r#"{"error":"forbidden"}"#)
    } else if !headers.get("authorization").is_some_and(|a| ct_eq(a, &format!("Bearer {token}"))) {
        reply("401 Unauthorized", r#"{"error":"missing or wrong bearer token"}"#)
    } else if method != "POST" || !(path == "/mcp" || path == "/") {
        reply("405 Method Not Allowed", r#"{"error":"POST /mcp"}"#)
    } else {
        match serde_json::from_slice::<Value>(&body) {
            Ok(req) => match dispatch(req).await {
                Some(resp) => reply("200 OK", &resp.to_string()),
                None => reply("202 Accepted", ""),
            },
            Err(_) => reply("400 Bad Request", r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}}"#),
        }
    };
    let _ = sock.write_all(&out).await;
    let _ = sock.shutdown().await;
}

async fn rpc(app: &AppHandle, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?; // notifications carry no id and get no body
    let method = req["method"].as_str().unwrap_or("");
    let ok = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    match method {
        "initialize" => ok(json!({ "protocolVersion": "2025-03-26", "capabilities": { "tools": {} }, "serverInfo": { "name": "edge-desktop", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Inspect and operate the servers connected in Edge Desktop. Start with list_servers. Changes may need the user's approval in the app." })),
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({ "tools": tool_defs() })),
        "tools/call" => {
            let name = req["params"]["name"].as_str().unwrap_or("").to_string();
            let args = req["params"]["arguments"].clone();
            let (text, is_error) = match call_tool(app, &name, &args).await {
                Ok(t) => (t, false),
                Err(e) => (e, true),
            };
            ok(json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
        }
        _ => Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "method not found" } })),
    }
}

fn tool_defs() -> Value {
    let server = json!({ "type": "string", "description": "Server label from list_servers (optional when only one is connected)" });
    json!([
        { "name": "list_servers", "description": "List the servers currently connected in Edge Desktop.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "server_overview", "description": "Health summary: CPU/memory/disk, failed services, recent errors, pending updates.", "inputSchema": { "type": "object", "properties": { "server": server } } },
        { "name": "list_services", "description": "List systemd services and their state.", "inputSchema": { "type": "object", "properties": { "server": server } } },
        { "name": "service_logs", "description": "Last 300 journal lines of one service.", "inputSchema": { "type": "object", "properties": { "server": server, "unit": { "type": "string" } }, "required": ["unit"] } },
        { "name": "search_logs", "description": "Search the system journal or a known log file.", "inputSchema": { "type": "object", "properties": { "server": server, "unit": { "type": "string" }, "priority": { "type": "integer", "description": "3 = errors and worse, 4 = warnings and worse" }, "since": { "type": "string", "enum": ["15m", "1h", "6h", "24h", "7d", "boot"] }, "text": { "type": "string" }, "lines": { "type": "integer" }, "file": { "type": "string", "description": "e.g. /var/log/nginx/error.log" } } } },
        { "name": "recent_activity", "description": "What was done through Edge Desktop recently (by the user, an agent, or the system).", "inputSchema": { "type": "object", "properties": { "server": server, "since_minutes": { "type": "integer" }, "limit": { "type": "integer" } } } },
        { "name": "detect_changes", "description": "Differences between the server now and how it looked N minutes ago: packages, users, ports, services, config files.", "inputSchema": { "type": "object", "properties": { "server": server, "since_minutes": { "type": "integer" } } } },
        { "name": "read_file", "description": "Read a text file (max 2 MB). Secrets such as private keys and /etc/shadow are refused.", "inputSchema": { "type": "object", "properties": { "server": server, "path": { "type": "string" } }, "required": ["path"] } },
        { "name": "service_action", "description": "Start, stop, restart or reload a service. May need the user's approval.", "inputSchema": { "type": "object", "properties": { "server": server, "unit": { "type": "string" }, "action": { "type": "string", "enum": ["start", "stop", "restart", "reload", "enable", "disable"] } }, "required": ["unit", "action"] } },
        { "name": "write_file", "description": "Replace a file's content (the previous version is kept). Needs the user's approval unless they allowed direct changes.", "inputSchema": { "type": "object", "properties": { "server": server, "path": { "type": "string" }, "content": { "type": "string" }, "sudo": { "type": "boolean" } }, "required": ["path", "content"] } },
        { "name": "run_command", "description": "Run a shell command. Always needs the user's approval.", "inputSchema": { "type": "object", "properties": { "server": server, "command": { "type": "string" }, "sudo": { "type": "boolean" } }, "required": ["command"] } }
    ])
}

// ---------------------------------------------------------------------- tools

fn resolve(app: &AppHandle, server: Option<&str>) -> Result<String, String> {
    let st = app.state::<AppState>();
    let ids = st.conn_ids();
    match server.filter(|s| !s.is_empty()) {
        None if ids.len() == 1 => Ok(ids[0].clone()),
        None if ids.is_empty() => Err("No server is connected in Edge Desktop.".into()),
        None => Err("Several servers are connected: pass `server` (see list_servers).".into()),
        Some(s) => ids
            .into_iter()
            .find(|id| st.meta_of(id).is_some_and(|m| *id == s || m.key == s || m.label.eq_ignore_ascii_case(s)))
            .ok_or_else(|| format!("No connected server matches '{s}'.")),
    }
}

/// Paths that hold secrets and are never handed to an agent.
fn readable(path: &str) -> Result<(), String> {
    let p = path.to_lowercase();
    let name = p.rsplit('/').next().unwrap_or("");
    let secret = p.starts_with("/etc/shadow") || p.starts_with("/etc/gshadow") || p.starts_with("/etc/ssl/private") || p.contains("/.ssh/id_") || p.contains("/proc/")
        || name.ends_with(".pem") || name.ends_with(".key") || name == ".env" || name.starts_with(".env.") || name == "id_rsa" || name == "id_ed25519" || name.ends_with(".kdbx");
    if secret || !p.starts_with('/') || p.contains("..") {
        Err("That file may contain secrets, so it is not available to agents.".into())
    } else {
        Ok(())
    }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}\n… (truncated)", s.chars().take(n).collect::<String>()) }
}

fn s(args: &Value, k: &str) -> String {
    args[k].as_str().unwrap_or("").to_string()
}

fn json_text<T: Serialize>(v: &T) -> Result<String, String> {
    serde_json::to_string_pretty(v).map_err(|e| e.to_string())
}

async fn call_tool(app: &AppHandle, name: &str, args: &Value) -> Result<String, String> {
    let st = app.state::<AppState>();
    if name == "list_servers" {
        let list: Vec<Value> = st.conn_ids().iter().filter_map(|i| st.meta_of(i)).map(|m| json!({ "server": m.label, "key": m.key })).collect();
        return json_text(&list);
    }
    let id = resolve(app, args["server"].as_str())?;
    let label = store::meta(&st, &id).label;
    let read = |what: &str, target: &str| store::audit_for(&st, &id, "agent", "agent", &format!("Read {what}"), target, true, "", None);

    match name {
        "server_overview" => {
            read("server overview", "");
            json_text(&crate::observe::overview(app.state::<AppState>(), id.clone()).await?)
        }
        "list_services" => {
            read("service list", "");
            json_text(&crate::commands::services_list(app.state::<AppState>(), id.clone()).await?)
        }
        "service_logs" => {
            let unit = s(args, "unit");
            read("service logs", &unit);
            crate::commands::service_logs(app.state::<AppState>(), id.clone(), unit).await.map(|t| clip(&t, 60_000))
        }
        "search_logs" => {
            let q: crate::observe::LogQ = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            read("logs", &s(args, "unit"));
            crate::observe::logs_query(app.state::<AppState>(), id.clone(), q).await.map(|t| clip(&t, 60_000))
        }
        "recent_activity" => {
            read("recent activity", "");
            let mins = args["since_minutes"].as_i64().unwrap_or(60).clamp(1, 60 * 24 * 30);
            let limit = args["limit"].as_u64().unwrap_or(50).clamp(1, 200) as usize;
            let rows = st.store.audit_query(&AuditQuery { server: Some(store::meta(&st, &id).key), since: Some(now() - mins * 60), limit, ..Default::default() });
            json_text(&rows)
        }
        "detect_changes" => {
            read("detected changes", "");
            let mins = args["since_minutes"].as_i64().unwrap_or(60).clamp(1, 60 * 24 * 30);
            let r = crate::observe::changes(app.state::<AppState>(), id.clone(), Some(now() - mins * 60), false).await?;
            json_text(&r)
        }
        "read_file" => {
            let path = s(args, "path");
            readable(&path)?;
            read("file", &path);
            crate::commands::read_text(app.state::<AppState>(), id.clone(), path, false).await
        }
        "service_action" => {
            let (unit, action) = (s(args, "unit"), s(args, "action"));
            let summary = format!("{action} {unit} on {label}");
            gate(app, name, &label, summary.clone(), String::new(), false).await.inspect_err(|e| store::audit_for(&st, &id, "agent", "agent", &format!("Declined: {summary}"), &unit, false, e, None))?;
            let r = crate::commands::service_action(app.state::<AppState>(), id.clone(), unit.clone(), action.clone()).await;
            store::audit_for(&st, &id, "agent", "services", &format!("{} {}", action, unit.trim_end_matches(".service")), &unit, r.is_ok(), &r.clone().err().unwrap_or_default(), None);
            r.map(|_| format!("{action} {unit}: done"))
        }
        "write_file" => {
            let (path, content, sudo) = (s(args, "path"), s(args, "content"), args["sudo"].as_bool().unwrap_or(false));
            if content.len() > 1_000_000 {
                return Err("Content is too large.".into());
            }
            let summary = format!("write {path} on {label} ({} characters)", content.len());
            gate(app, name, &label, summary.clone(), clip(&content, 1500), false).await.inspect_err(|e| store::audit_for(&st, &id, "agent", "agent", &format!("Declined: {summary}"), &path, false, e, None))?;
            let r = crate::commands::write_text(app.state::<AppState>(), id.clone(), path.clone(), content.clone(), sudo).await;
            store::audit_for(&st, &id, "agent", "files", "Edited file", &path, r.is_ok(), &r.clone().err().unwrap_or(format!("{} characters", content.len())), None);
            r.map(|_| "File written. The previous version is kept in Edge Desktop under Activity > File versions.".to_string())
        }
        "run_command" => {
            let (cmd, sudo) = (s(args, "command"), args["sudo"].as_bool().unwrap_or(false));
            if cmd.trim().is_empty() || cmd.len() > 8000 {
                return Err("Command is empty or too long.".into());
            }
            let summary = format!("run a command on {label}{}", if sudo { " as root" } else { "" });
            gate(app, name, &label, summary.clone(), cmd.clone(), true).await.inspect_err(|e| store::audit_for(&st, &id, "agent", "agent", &format!("Declined: {summary}"), &clip(&cmd, 300), false, e, None))?;
            let c = conn(&st, &id)?;
            let o = c.run(&cmd, sudo, None).await;
            let (ok, detail) = match &o {
                Ok(o) => (o.code == Some(0), format!("exit {}", o.code.map_or("?".into(), |c| c.to_string()))),
                Err(e) => (false, e.clone()),
            };
            store::audit_for(&st, &id, "agent", "agent", "Ran a command", &clip(&cmd, 300), ok, &detail, None);
            let o = o?;
            Ok(format!("exit code: {:?}\n--- stdout\n{}\n--- stderr\n{}", o.code, clip(&o.stdout, 60_000), clip(&o.stderr, 20_000)))
        }
        _ => Err(format!("Unknown tool '{name}'")),
    }
}

// ------------------------------------------------------------------- commands

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    enabled: bool,
    port: u16,
    level: String,
    token: String,
    running: bool,
    error: String,
    url: String,
}

fn info() -> AgentInfo {
    let c = cfg_cell().lock().unwrap().clone();
    AgentInfo { enabled: c.enabled, port: c.port, level: c.level, token: c.token, running: RUNNING.load(Ordering::SeqCst), error: last_error().lock().unwrap().clone(), url: format!("http://127.0.0.1:{}/mcp", c.port) }
}

#[tauri::command]
pub async fn agent_get() -> Res<AgentInfo> {
    Ok(info())
}

#[tauri::command]
pub async fn agent_set(app: AppHandle, enabled: bool, port: u16, level: String) -> Res<AgentInfo> {
    if !["read", "ask", "allow"].contains(&level.as_str()) {
        return Err("Unknown access level".into());
    }
    if port < 1024 {
        return Err("Use a port of 1024 or higher".into());
    }
    {
        let mut c = cfg_cell().lock().unwrap();
        c.enabled = enabled;
        c.port = port;
        c.level = level;
    }
    save_cfg();
    restart(&app);
    // Give the listener a moment to bind so the answer reflects reality.
    tokio::time::sleep(Duration::from_millis(150)).await;
    Ok(info())
}

#[tauri::command]
pub async fn agent_rotate_token(app: AppHandle) -> Res<AgentInfo> {
    cfg_cell().lock().unwrap().token = random_token();
    save_cfg();
    restart(&app);
    tokio::time::sleep(Duration::from_millis(150)).await;
    Ok(info())
}

#[tauri::command]
pub async fn agent_pending() -> Res<Vec<PendingInfo>> {
    Ok(pending_list())
}

#[tauri::command]
pub async fn agent_decide(app: AppHandle, id: String, approve: bool) -> Res<()> {
    let tx = pending().lock().unwrap().get_mut(&id).and_then(|e| e.tx.take());
    if let Some(tx) = tx {
        let _ = tx.send(approve);
    }
    notify(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Send one raw HTTP request to `serve` over a real socket; returns (status line, body).
    async fn exchange(token: &str, request: impl Fn(u16) -> String) -> (String, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = token.to_string();
        let server = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            serve(sock, token, port, |req| async move {
                (req["method"] == "ping").then(|| json!({ "jsonrpc": "2.0", "id": req["id"], "result": {} })).or_else(|| (req["method"] != "notify").then(|| json!({ "echo": true })))
            })
            .await;
        });
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = request(port);
        c.write_all(req.as_bytes()).await.unwrap();
        let mut out = String::new();
        tokio::time::timeout(Duration::from_secs(3), c.read_to_string(&mut out)).await.unwrap_or_else(|_| panic!("no answer to: {req:?}")).unwrap();
        server.await.unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
        (head.lines().next().unwrap_or("").to_string(), body.to_string())
    }

    fn post(port: u16, extra: &str, body: &str) -> String {
        format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len())
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";

    #[tokio::test]
    async fn http_requires_the_token() {
        let (st, _) = exchange(TOKEN, |p| post(p, "", "{}")).await;
        assert!(st.contains("401"), "{st}");
        let (st, _) = exchange(TOKEN, |p| post(p, "Authorization: Bearer nope\r\n", "{}")).await;
        assert!(st.contains("401"), "{st}");
        let (st, body) = exchange(TOKEN, |p| post(p, &format!("Authorization: Bearer {TOKEN}\r\n"), r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#)).await;
        assert!(st.contains("200"), "{st}");
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["id"], 7);
    }

    #[tokio::test]
    async fn http_rejects_browsers_and_odd_requests() {
        let auth = format!("Authorization: Bearer {TOKEN}\r\n");
        // a web page (Origin header) can never reach it, even with a leaked token
        let (st, _) = exchange(TOKEN, |p| post(p, &format!("{auth}Origin: https://evil.example\r\n"), "{}")).await;
        assert!(st.contains("403"), "{st}");
        // DNS rebinding: wrong Host header
        let (st, _) = exchange(TOKEN, |p| format!("POST /mcp HTTP/1.1\r\nHost: evil.example:{p}\r\n{auth}Content-Length: 2\r\n\r\n{{}}")).await;
        assert!(st.contains("403"), "{st}");
        // only POST /mcp
        let (st, _) = exchange(TOKEN, |p| format!("GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\n{auth}\r\n")).await;
        assert!(st.contains("405"), "{st}");
        let (st, _) = exchange(TOKEN, |p| post(p, &auth, "not json")).await;
        assert!(st.contains("400"), "{st}");
        // notifications (no response body) are acknowledged with 202
        let (st, body) = exchange(TOKEN, |p| post(p, &auth, r#"{"jsonrpc":"2.0","method":"notify"}"#)).await;
        assert!(st.contains("202") && body.is_empty(), "{st}");
    }

    #[test]
    fn secrets_are_not_readable() {
        for p in ["/etc/shadow", "/etc/shadow-", "/root/.ssh/id_rsa", "/home/a/.ssh/id_ed25519", "/srv/app/.env", "/srv/app/.env.production", "/etc/ssl/private/x", "/x/cert.pem", "/proc/1/environ", "rel/path", "/etc/../etc/shadow"] {
            assert!(readable(p).is_err(), "{p}");
        }
        for p in ["/etc/nginx/nginx.conf", "/var/log/syslog", "/home/a/.ssh/authorized_keys", "/srv/app/environment.js"] {
            assert!(readable(p).is_ok(), "{p}");
        }
    }

    #[test]
    fn token_compare_and_shape() {
        assert!(ct_eq("abc", "abc") && !ct_eq("abc", "abd") && !ct_eq("abc", "abcd"));
        let t = random_token();
        assert_eq!(t.len(), 48);
        assert_ne!(t, random_token());
    }

    #[test]
    fn tool_list_is_well_formed() {
        let defs = tool_defs();
        let names: Vec<&str> = defs.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"run_command") && names.contains(&"list_servers"));
        assert!(defs.as_array().unwrap().iter().all(|t| t["inputSchema"]["type"] == "object"));
    }
}

/// Address and token an agent needs to connect.
pub fn endpoint() -> (String, String) {
    let i = info();
    (i.url, i.token)
}

/// Turn the agent server on (keeping its port and access level) when it is off.
pub async fn ensure_enabled(app: &AppHandle) {
    let was_off = {
        let mut c = cfg_cell().lock().unwrap();
        let off = !c.enabled;
        c.enabled = true;
        off
    };
    if was_off {
        save_cfg();
        restart(app);
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}
