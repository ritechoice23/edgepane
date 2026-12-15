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
    sync::{mpsc, oneshot, watch},
};

use crate::commands::{conn, AppState, Res};
use crate::store::{self, now, AuditQuery};

#[cfg(windows)]
#[path = "agent_notifications.rs"]
mod native_notifications;

const DEFAULT_PORT: u16 = 47831;
const APPROVAL_SECS: u64 = 240;
const PROTOCOL: &str = "2025-11-25";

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
    #[cfg(target_os = "macos")]
    if let Some(window) = app.get_webview_window("main") {
        let handle = app.clone();
        window.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::Focused(true)) {
                let Some(id) = dock_request().lock().unwrap().take() else { return };
                if request_is_pending(&id) {
                    let _ = handle.emit("agent-approval-focus", id);
                }
            }
        });
    }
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
    sessions().lock().unwrap().clear();
    for entry in pending().lock().unwrap().values_mut() {
        entry.tx.take();
    }
    notify(app);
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
    client: String,
    inline: bool,
    since: i64,
    expires_at: i64,
}

#[derive(Clone)]
struct ClientSession {
    name: String,
    inline: bool,
    last_seen: i64,
}

impl ClientSession {
    fn is_active(&self, timestamp: i64) -> bool {
        self.last_seen > timestamp - 86_400
    }
}

#[derive(Clone)]
struct CallContext {
    session_id: String,
    client: ClientSession,
    prompts: Option<mpsc::UnboundedSender<Value>>,
    disconnected: watch::Receiver<()>,
    rpc_id: Value,
}

fn sessions() -> &'static Mutex<HashMap<String, ClientSession>> {
    static S: OnceLock<Mutex<HashMap<String, ClientSession>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

enum Decision {
    Approved(&'static str),
    Declined(&'static str),
    Cancelled,
}

struct PendingEntry {
    info: PendingInfo,
    session_id: String,
    rpc_id: Value,
    tx: Option<oneshot::Sender<Decision>>,
    deadline: tokio::time::Instant,
}

fn pending() -> &'static Mutex<HashMap<String, PendingEntry>> {
    static P: OnceLock<Mutex<HashMap<String, PendingEntry>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_snapshot(entries: &HashMap<String, PendingEntry>) -> Vec<PendingInfo> {
    let mut list: Vec<_> = entries.values()
        .filter(|entry| entry.tx.is_some() && entry.deadline > tokio::time::Instant::now())
        .map(|entry| entry.info.clone())
        .collect();
    list.sort_by(|a, b| a.since.cmp(&b.since).then_with(|| a.id.cmp(&b.id)));
    list
}

fn notify(app: &AppHandle) {
    let entries = pending().lock().unwrap();
    let snapshot = pending_snapshot(&entries);
    let _ = app.emit("agent-approval", &snapshot);
    #[cfg(windows)]
    native_notifications::retain_pending(app, snapshot.into_iter().map(|info| info.id).collect());
}

fn decide(id: &str, session: Option<&str>, decision: Decision) -> Res<()> {
    let mut entries = pending().lock().unwrap();
    let entry = entries.get_mut(id)
        .filter(|entry| entry.deadline > tokio::time::Instant::now())
        .filter(|entry| session.is_none_or(|session| !session.is_empty() && entry.session_id == session))
        .ok_or("This approval is no longer pending.")?;
    entry.tx.take().ok_or("This approval has already been answered.")?
        .send(decision).map_err(|_| "The agent is no longer waiting for this approval.".into())
}

#[derive(Clone)]
struct Action {
    id: String,
    server: store::ConnMeta,
    client: String,
    target: String,
    category: &'static str,
}

impl Action {
    fn new(state: &AppState, conn_id: &str, ctx: &CallContext, category: &'static str, target: String) -> Self {
        Self { id: random_token(), server: store::meta(state, conn_id), client: ctx.client.name.clone(), target, category }
    }

    fn record(&self, app: &AppHandle, action: &str, ok: bool, detail: &str) {
        app.state::<AppState>().store.audit(&store::Audit {
            ts: now(), server: self.server.key.clone(), label: self.server.label.clone(),
            source: "agent".into(), category: self.category.into(), action: action.into(),
            target: self.target.clone(), ok, detail: detail.into(),
            request_id: Some(self.id.clone()), client: Some(self.client.clone()),
            ..Default::default()
        });
        let _ = app.emit("agent-activity", ());
    }
}

fn inline_prompt(info: &PendingInfo) -> Value {
    let mut message = format!("{}\nServer: {}\nAgent: {}", info.summary, info.server, info.client);
    if !info.detail.is_empty() {
        message.push_str("\n\n");
        message.push_str(&info.detail);
    }
    json!({
        "jsonrpc": "2.0", "id": info.id, "method": "elicitation/create",
        "params": { "mode": "form", "message": message, "requestedSchema": {
            "type": "object", "properties": {}
        }}
    })
}

fn dismiss_inline(ctx: &CallContext, id: &str, reason: &str) {
    if let Some(prompts) = &ctx.prompts {
        let _ = prompts.send(json!({
            "jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": { "requestId": id, "reason": reason }
        }));
    }
}

async fn gate(app: &AppHandle, ctx: &CallContext, action: &Action, tool: &str, summary: String, detail: String, always_ask: bool) -> Res<()> {
    let level = cfg_cell().lock().unwrap().level.clone();
    if level == "read" {
        let error = "EdgePane is set to Look only. Change agent access in EdgePane before requesting changes.";
        action.record(app, "Blocked by agent access settings", false, error);
        return Err(error.into());
    }
    if level == "allow" && !always_ask {
        return Ok(());
    }

    let (tx, rx) = oneshot::channel();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(APPROVAL_SECS);
    let mut info = PendingInfo {
        id: action.id.clone(), tool: tool.into(), server: action.server.label.clone(),
        summary, detail, client: action.client.clone(), inline: ctx.prompts.is_some(),
        since: now(), expires_at: now() + APPROVAL_SECS as i64,
    };
    {
        let mut entries = pending().lock().unwrap();
        if entries.len() >= 64 {
            action.record(app, "Could not request approval", false, "Too many approvals are pending.");
            return Err("Too many EdgePane approvals are pending.".into());
        }
        entries.insert(action.id.clone(), PendingEntry {
            info: info.clone(), session_id: ctx.session_id.clone(), rpc_id: ctx.rpc_id.clone(), tx: Some(tx), deadline,
        });
    }
    action.record(app, "Waiting for approval", true, "");
    if let Some(prompts) = &ctx.prompts {
        if prompts.send(inline_prompt(&info)).is_err() {
            info.inline = false;
            if let Some(entry) = pending().lock().unwrap().get_mut(&action.id) {
                entry.info.inline = false;
            }
        }
    }
    notify(app);
    if !info.inline {
        request_attention(app, &info);
    }

    let mut disconnected = ctx.disconnected.clone();
    let mut rx = rx;
    let mut show_fallback = info.inline;
    let fallback_at = tokio::time::Instant::now() + Duration::from_secs(15);
    let decision = loop {
        tokio::select! {
            biased;
            _ = disconnected.changed() => break Decision::Cancelled,
            result = &mut rx => break result.unwrap_or(Decision::Cancelled),
            _ = tokio::time::sleep_until(fallback_at), if show_fallback => {
                show_fallback = false;
                if let Some(entry) = pending().lock().unwrap().get_mut(&action.id) {
                    entry.info.inline = false;
                }
                notify(app);
                request_attention(app, &info);
            }
            _ = tokio::time::sleep_until(deadline) => {
                pending().lock().unwrap().remove(&action.id);
                notify(app);
                dismiss_inline(ctx, &action.id, "The approval expired.");
                action.record(app, "Approval expired", false, "The action did not run.");
                return Err("Approval expired. The action did not run.".into());
            }
        }
    };
    pending().lock().unwrap().remove(&action.id);
    notify(app);
    if matches!(decision, Decision::Approved("EdgePane") | Decision::Declined("EdgePane")) {
        dismiss_inline(ctx, &action.id, "The decision was made in EdgePane.");
    }

    let can_run = {
        let cfg = cfg_cell().lock().unwrap();
        cfg.enabled && cfg.level != "read"
    };
    match decision {
        Decision::Approved(surface) if can_run => {
            action.record(app, "Approved", true, surface);
            Ok(())
        }
        Decision::Declined(surface) => {
            action.record(app, "Declined", false, surface);
            Err("The user declined the action. It did not run.".into())
        }
        _ => {
            action.record(app, "Approval cancelled", false, "The request ended or agent access changed.");
            Err("Approval was cancelled. The action did not run.".into())
        }
    }
}

#[cfg(target_os = "macos")]
fn dock_request() -> &'static Mutex<Option<String>> {
    static REQUEST: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    REQUEST.get_or_init(|| Mutex::new(None))
}

#[cfg(any(windows, target_os = "macos"))]
fn request_is_pending(id: &str) -> bool {
    pending().lock().unwrap().get(id).is_some_and(|entry| {
        entry.tx.is_some() && entry.deadline > tokio::time::Instant::now()
    })
}

fn request_attention(app: &AppHandle, info: &PendingInfo) {
    if let Some(window) = app.get_webview_window("main") {
        if !window.is_focused().unwrap_or(false) {
            #[cfg(target_os = "macos")]
            { *dock_request().lock().unwrap() = Some(info.id.clone()); }
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
            #[cfg(windows)]
            native_notifications::show(app, info.id.clone());
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = info;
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
    serve(sock, token, port, |req, ctx| async move { rpc(&app, &req, &ctx).await }).await;
}

/// One HTTP exchange: checks who is asking, then hands the JSON-RPC body to `dispatch`.
async fn serve<F, Fut>(mut sock: TcpStream, token: String, port: u16, dispatch: F)
where
    F: FnOnce(Value, CallContext) -> Fut,
    Fut: std::future::Future<Output = Option<Value>> + Send + 'static,
{
    let Some((method, path, headers, body)) = read_request(&mut sock).await else { return };
    let host_ok = headers.get("host").is_some_and(|h| *h == format!("127.0.0.1:{port}") || *h == format!("localhost:{port}"));
    let reject = if !host_ok || headers.contains_key("origin") {
        Some(reply("403 Forbidden", r#"{"error":"forbidden"}"#))
    } else if !headers.get("authorization").is_some_and(|a| ct_eq(a, &format!("Bearer {token}"))) {
        Some(reply("401 Unauthorized", r#"{"error":"missing or wrong bearer token"}"#))
    } else if method != "POST" || !(path == "/mcp" || path == "/") {
        Some(reply("405 Method Not Allowed", r#"{"error":"POST /mcp"}"#))
    } else {
        None
    };
    if let Some(out) = reject {
        let _ = sock.write_all(&out).await;
        return;
    }

    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        let _ = sock.write_all(&reply("400 Bad Request", r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}}"#)).await;
        return;
    };
    let initializing = req["method"] == "initialize" && req.get("id").is_some();
    let session_id = if initializing { random_token() } else { headers.get("mcp-session-id").cloned().unwrap_or_default() };
    let client = {
        let mut sessions = sessions().lock().unwrap();
        let timestamp = now();
        if initializing {
            sessions.retain(|_, client| client.is_active(timestamp));
            if sessions.len() >= 128 {
                if let Some(oldest) = sessions.iter().min_by_key(|(_, c)| c.last_seen).map(|(id, _)| id.clone()) {
                    sessions.remove(&oldest);
                }
            }
            let name = req["params"]["clientInfo"]["name"].as_str().unwrap_or("AI agent");
            sessions.insert(session_id.clone(), ClientSession {
                name: name.chars().filter(|c| !c.is_control()).take(80).collect(),
                inline: supports_inline(&req["params"]["capabilities"]["elicitation"]),
                last_seen: timestamp,
            });
        }
        sessions.get_mut(&session_id).filter(|c| c.is_active(timestamp)).map(|c| {
            c.last_seen = timestamp;
            c.clone()
        })
    };
    if !initializing && headers.contains_key("mcp-session-id") && client.is_none() {
        let _ = sock.write_all(&reply("404 Not Found", r#"{"error":"MCP session expired. Send a new initialize request."}"#)).await;
        return;
    }

    // An inline decision is a new POST on the same authenticated MCP session.
    if req.get("method").is_none() {
        if let Some(id) = req["id"].as_str().filter(|_| client.is_some()) {
            let decision = match req["result"]["action"].as_str() {
                Some("accept") => Some(Decision::Approved("AI conversation")),
                Some("decline") => Some(Decision::Declined("AI conversation")),
                Some("cancel") => Some(Decision::Cancelled),
                _ => None,
            };
            if let Some(decision) = decision {
                let _ = decide(id, Some(&session_id), decision);
            }
        }
        let _ = sock.write_all(&reply("202 Accepted", "")).await;
        return;
    }

    if req["method"] == "notifications/cancelled" && client.is_some() {
        let mut entries = pending().lock().unwrap();
        for entry in entries.values_mut().filter(|entry| entry.session_id == session_id && entry.rpc_id == req["params"]["requestId"]) {
            if let Some(tx) = entry.tx.take() {
                let _ = tx.send(Decision::Cancelled);
            }
        }
    }
    let client = client.unwrap_or(ClientSession { name: "AI agent".into(), inline: false, last_seen: now() });
    let stream = req["method"] == "tools/call" && client.inline
        && headers.get("accept").is_some_and(|accept| accept.split(',').any(|m| m.trim() == "text/event-stream"));
    let (prompts, mut messages) = mpsc::unbounded_channel();
    // Dropping this sender cancels pending approval when the caller goes away.
    // Once approved, dispatch continues independently of the HTTP connection.
    let (_connected, disconnected) = watch::channel(());
    let ctx = CallContext { session_id: session_id.clone(), client, prompts: stream.then_some(prompts), disconnected, rpc_id: req["id"].clone() };
    if stream && sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n").await.is_err() {
        return;
    }

    let mut result = tokio::spawn(dispatch(req, ctx));
    let (mut reader, mut writer) = sock.split();
    let mut extra = [0u8; 1];
    loop {
        tokio::select! {
            biased;
            Some(prompt) = messages.recv(), if stream => {
                if writer.write_all(sse(&prompt).as_bytes()).await.is_err() {
                    break;
                }
            }
            finished = &mut result => {
                if let Ok(response) = finished {
                    let out = match response {
                        Some(response) if stream => sse(&response).into_bytes(),
                        Some(response) if initializing => {
                            let body = response.to_string();
                            format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nMcp-Session-Id: {session_id}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
                        }
                        Some(response) => reply("200 OK", &response.to_string()),
                        None => reply("202 Accepted", ""),
                    };
                    let _ = writer.write_all(&out).await;
                }
                break;
            }
            _ = reader.read(&mut extra) => break,
        }
    }
    let _ = writer.shutdown().await;
}

fn supports_inline(capability: &Value) -> bool {
    capability.as_object().is_some_and(|modes| modes.is_empty() || modes.contains_key("form"))
}

fn sse(message: &Value) -> String {
    format!("event: message\ndata: {message}\n\n")
}

async fn rpc(app: &AppHandle, req: &Value, ctx: &CallContext) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req["method"].as_str().unwrap_or("");
    let ok = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    match method {
        "initialize" => {
            let protocol = match req["params"]["protocolVersion"].as_str() {
                Some("2025-03-26") => "2025-03-26",
                Some("2025-06-18") => "2025-06-18",
                _ => PROTOCOL,
            };
            ok(json!({ "protocolVersion": protocol, "capabilities": { "tools": {} }, "serverInfo": { "name": "edgepane", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Inspect and operate connected EdgePane servers. Start with list_servers. Review changes in your AI client when prompted, or in EdgePane. For a running job, use agent_job_status with the returned job ID." }))
        }
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({ "tools": tool_defs() })),
        "tools/call" => {
            let name = req["params"]["name"].as_str().unwrap_or("");
            let (text, is_error) = match call_tool(app, ctx, name, &req["params"]["arguments"]).await {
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
        { "name": "list_servers", "description": "List the servers currently connected in EdgePane.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "server_overview", "description": "Health summary: CPU/memory/disk, failed services, recent errors, pending updates.", "inputSchema": { "type": "object", "properties": { "server": server } } },
        { "name": "list_services", "description": "List systemd services and their state.", "inputSchema": { "type": "object", "properties": { "server": server } } },
        { "name": "service_logs", "description": "Last 300 journal lines of one service.", "inputSchema": { "type": "object", "properties": { "server": server, "unit": { "type": "string" } }, "required": ["unit"] } },
        { "name": "search_logs", "description": "Search the system journal or a known log file.", "inputSchema": { "type": "object", "properties": { "server": server, "unit": { "type": "string" }, "priority": { "type": "integer", "description": "3 = errors and worse, 4 = warnings and worse" }, "since": { "type": "string", "enum": ["15m", "1h", "6h", "24h", "7d", "boot"] }, "text": { "type": "string" }, "lines": { "type": "integer" }, "file": { "type": "string", "description": "e.g. /var/log/nginx/error.log" } } } },
        { "name": "recent_activity", "description": "What was done through EdgePane recently (by the user, an agent, or the system).", "inputSchema": { "type": "object", "properties": { "server": server, "since_minutes": { "type": "integer" }, "limit": { "type": "integer" } } } },
        { "name": "detect_changes", "description": "Differences between the server now and how it looked N minutes ago: packages, users, ports, services, config files.", "inputSchema": { "type": "object", "properties": { "server": server, "since_minutes": { "type": "integer" } } } },
        { "name": "read_file", "description": "Read a text file (max 2 MB). Secrets such as private keys and /etc/shadow are refused.", "inputSchema": { "type": "object", "properties": { "server": server, "path": { "type": "string" } }, "required": ["path"] } },
        { "name": "service_action", "description": "Start, stop, restart or reload a service. May need the user's approval.", "inputSchema": { "type": "object", "properties": { "server": server, "unit": { "type": "string" }, "action": { "type": "string", "enum": ["start", "stop", "restart", "reload", "enable", "disable"] } }, "required": ["unit", "action"] } },
        { "name": "write_file", "description": "Replace a file's content (the previous version is kept). Needs the user's approval unless they allowed direct changes.", "inputSchema": { "type": "object", "properties": { "server": server, "path": { "type": "string" }, "content": { "type": "string" }, "sudo": { "type": "boolean" } }, "required": ["path", "content"] } },
        { "name": "agent_job_status", "description": "Check a previously approved EdgePane job without running it again.", "inputSchema": { "type": "object", "properties": { "job_id": { "type": "string" } }, "required": ["job_id"] } },
        { "name": "package_diagnostics", "description": "Read disk capacity, APT lock holders and pending systemd jobs without sudo or approval.", "inputSchema": { "type": "object", "properties": { "server": server } } },
        { "name": "install_package", "description": "After one approval, install a package on an APT server and optionally verify a systemd unit. Use agent_job_status if the install is still running.", "inputSchema": { "type": "object", "properties": { "server": server, "package": { "type": "string" }, "verify_unit": { "type": "string" } }, "required": ["package"] } },
        { "name": "run_command", "description": "Run a shell command. Always needs the user's approval.", "inputSchema": { "type": "object", "properties": { "server": server, "command": { "type": "string" }, "sudo": { "type": "boolean" } }, "required": ["command"] } }
    ])
}

// ---------------------------------------------------------------------- tools

fn resolve(app: &AppHandle, server: Option<&str>) -> Result<String, String> {
    let st = app.state::<AppState>();
    let ids = st.conn_ids();
    if let Some(server) = server.filter(|server| !server.is_empty()) {
        return ids.iter().find(|id| id.as_str() == server)
            .or_else(|| ids.iter().find(|id| st.meta_of(id).is_some_and(|meta| {
                meta.key == server || meta.label.eq_ignore_ascii_case(server)
            })))
            .cloned()
            .ok_or_else(|| format!("No connected server matches '{server}'."));
    }
    let mut seen = std::collections::HashSet::new();
    let mut unique = ids.into_iter().filter(|id| st.meta_of(id).is_some_and(|meta| seen.insert(meta.key)));
    match (unique.next(), unique.next()) {
        (Some(id), None) => Ok(id),
        (None, _) => Err("No server is connected in EdgePane.".into()),
        _ => Err("Several servers are connected: pass `server` (see list_servers).".into()),
    }
}

/// Files EdgePane itself keeps secrets and scripts in: a website's saved token, its variables and the scripts that
/// run as its account, plus the credential files tools leave in a home folder. An agent may neither read nor change them.
fn protected(path: &str) -> Result<(), String> {
    let p = path.to_lowercase();
    let name = p.rsplit('/').next().unwrap_or("");
    let hidden = p.starts_with("/var/lib/edgepane/") || p == "/var/lib/edgepane"
        || p.contains("/.pm2/") || p.contains("/.config/gh/")
        || matches!(name, ".git-credentials" | ".netrc" | ".npmrc" | ".pgpass" | ".my.cnf" | "edgepane-cred");
    if hidden || name.starts_with("edgepane-cred.") || !p.starts_with('/') || p.contains("..") {
        Err("That file holds a website's token, variables or deploy scripts, so agents cannot use it.".into())
    } else {
        Ok(())
    }
}

/// Paths that hold secrets and are never handed to an agent.
fn readable(path: &str) -> Result<(), String> {
    protected(path)?;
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

async fn call_tool(app: &AppHandle, ctx: &CallContext, name: &str, args: &Value) -> Result<String, String> {
    let st = app.state::<AppState>();
    if name == "list_servers" {
        let mut seen = std::collections::HashSet::new();
        let list: Vec<Value> = st.conn_ids().iter().filter_map(|i| st.meta_of(i))
            .filter(|m| seen.insert(m.key.clone()))
            .map(|m| json!({ "server": m.label, "key": m.key })).collect();
        return json_text(&list);
    }
    if name == "agent_job_status" {
        return job_status(&ctx.session_id, &s(args, "job_id"));
    }
    if matches!(name, "install_package" | "run_command") && ctx.session_id.is_empty() {
        return Err("Initialize an MCP session and include its Mcp-Session-Id header to start a job.".into());
    }
    let id = resolve(app, args["server"].as_str())?;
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
        "package_diagnostics" => {
            let c = conn(&st, &id)?;
            let result = c.run_ok(PACKAGE_DIAGNOSTICS, false).await;
            store::audit_for(&st, &id, "agent", "software", "Read package diagnostics", "", result.is_ok(), "", None);
            result
        }
        "service_action" => {
            let (unit, verb) = (s(args, "unit"), s(args, "action"));
            if !crate::commands::safe_name(&unit) || !["start", "stop", "restart", "reload", "enable", "disable"].contains(&verb.as_str()) {
                return Err("Invalid service or action.".into());
            }
            let action = Action::new(&st, &id, ctx, "services", unit.clone());
            let command = format!("systemctl {verb} {}", crate::ssh::sq(&unit));
            gate(app, ctx, &action, name, format!("Run {verb} for {unit} as root"), command, false).await?;
            action.record(app, "Running service action", true, &verb);
            let result = crate::commands::service_action(app.state::<AppState>(), id, unit.clone(), verb.clone()).await;
            action.record(app, if result.is_ok() { "Service action completed" } else { "Service action failed" }, result.is_ok(), result.as_ref().err().map_or(verb.as_str(), String::as_str));
            result.map(|_| format!("{verb} {unit}: done"))
        }
        "write_file" => {
            let (path, content, sudo) = (s(args, "path"), s(args, "content"), args["sudo"].as_bool().unwrap_or(false));
            if content.len() > 1_000_000 {
                return Err("Content is too large.".into());
            }
            protected(&path)?;
            let action = Action::new(&st, &id, ctx, "files", path.clone());
            let elevation = if sudo { " with sudo" } else { "" };
            gate(app, ctx, &action, name, format!("Write {path}{elevation} ({} bytes)", content.len()), clip(&content, 4000), false).await?;
            action.record(app, "Writing file", true, "");
            let result = crate::commands::write_text(app.state::<AppState>(), id, path, content, sudo).await;
            action.record(app, if result.is_ok() { "Edited file" } else { "File edit failed" }, result.is_ok(), result.as_ref().err().map_or("", String::as_str));
            result.map(|_| "File written. The previous version is kept in EdgePane under Activity > File versions.".into())
        }
        "install_package" => {
            let package = s(args, "package");
            let unit = s(args, "verify_unit");
            if !safe_apt_package(&package) || (!unit.is_empty() && !safe_service_unit(&unit)) {
                return Err("Invalid package or systemd unit name.".into());
            }
            let mut cmd = crate::commands::apt_install_command(&format!("'{package}'"));
            cmd.push_str(&format!(" && dpkg-query -W '{package}'"));
            if !unit.is_empty() {
                cmd.push_str(&format!(" && systemctl is-active '{unit}'"));
            }
            let action = Action::new(&st, &id, ctx, "software", package.clone());
            gate(app, ctx, &action, name, format!("Install {package} as root"), cmd.clone(), true).await?;
            start_job(app, &id, &ctx.session_id, action, cmd, true).await
        }
        "run_command" => {
            let (cmd, sudo) = (s(args, "command"), args["sudo"].as_bool().unwrap_or(false));
            if cmd.trim().is_empty() || cmd.len() > 8000 {
                return Err("Command is empty or too long.".into());
            }
            let action = Action::new(&st, &id, ctx, "agent", "Shell command".into());
            let elevation = if sudo { " as root" } else { "" };
            gate(app, ctx, &action, name, format!("Run a shell command{elevation}"), cmd.clone(), true).await?;
            start_job(app, &id, &ctx.session_id, action, cmd, sudo).await
        }
        _ => Err(format!("Unknown tool '{name}'")),
    }
}

const PACKAGE_DIAGNOSTICS: &str = r#"printf 'Disk capacity\n'
df -h / /var /boot
printf '\nPackage locks visible to this account\n'
if command -v lslocks >/dev/null; then
  lslocks -n -o PID,COMMAND,PATH | grep -E '/var/(lib/(dpkg|apt/lists)|cache/apt/archives)/lock' || true
fi
printf '\nPackage manager processes\n'
ps -eo pid,ppid,stat,etime,comm | grep -E '[[:space:]](apt|apt-get|dpkg|unattended-upgr)$' || true
printf '\nSystemd jobs\n'
if command -v systemctl >/dev/null; then systemctl list-jobs --no-pager || true; fi"#;

fn safe_apt_package(value: &str) -> bool {
    (2..=128).contains(&value.len())
        && value.as_bytes().first().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".+-".contains(&b))
        && !value.ends_with(['-', '+'])
}

fn safe_service_unit(value: &str) -> bool {
    value.len() <= 200 && value.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b".+:@_-".contains(&b))
}

struct AgentJob {
    session_id: String,
    started: i64,
    updated: i64,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    result: Option<Res<String>>,
}

fn jobs() -> &'static Mutex<HashMap<String, AgentJob>> {
    static JOBS: OnceLock<Mutex<HashMap<String, AgentJob>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn append_tail(buffer: &mut Vec<u8>, bytes: &[u8], limit: usize) {
    if bytes.len() >= limit {
        buffer.clear();
        buffer.extend_from_slice(&bytes[bytes.len() - limit..]);
    } else {
        let overflow = (buffer.len() + bytes.len()).saturating_sub(limit);
        buffer.drain(..overflow);
        buffer.extend_from_slice(bytes);
    }
}

fn output_tail(output: &[u8]) -> String {
    String::from_utf8_lossy(&output[output.len().saturating_sub(2000)..]).into_owned()
}

fn job_status(session_id: &str, id: &str) -> Res<String> {
    let timestamp = now();
    let sessions = sessions().lock().unwrap();
    let unavailable = "This job ID is unknown or has expired.";
    if !sessions.get(session_id).is_some_and(|session| session.is_active(timestamp)) {
        return Err(unavailable.into());
    }
    let jobs = jobs().lock().unwrap();
    let job = jobs.get(id)
        .filter(|job| job.session_id == session_id && (job.result.is_none() || job.updated > timestamp - 3_600))
        .ok_or(unavailable)?;
    if let Some(result) = &job.result {
        return result.clone();
    }
    json_text(&json!({
        "job_id": id, "status": "running", "elapsed_seconds": now() - job.started,
        "stdout_tail": output_tail(&job.stdout), "stderr_tail": output_tail(&job.stderr)
    }))
}

async fn start_job(app: &AppHandle, conn_id: &str, session_id: &str, action: Action, cmd: String, sudo: bool) -> Res<String> {
    let state = app.state::<AppState>();
    let c = conn(&state, conn_id).inspect_err(|error| action.record(app, "Could not start job", false, error))?;
    let id = action.id.clone();
    {
        let mut jobs = jobs().lock().unwrap();
        jobs.retain(|_, job| job.result.is_none() || job.updated > now() - 3_600);
        if jobs.len() >= 128 {
            let oldest = jobs.iter().filter(|(_, job)| job.result.is_some()).min_by_key(|(_, job)| job.started).map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                jobs.remove(&oldest);
            } else {
                action.record(app, "Could not start job", false, "Too many agent jobs are running.");
                return Err("Too many agent jobs are running.".into());
            }
        }
        jobs.insert(id.clone(), AgentJob { session_id: session_id.into(), started: now(), updated: now(), stdout: Vec::new(), stderr: Vec::new(), result: None });
    }

    let app = app.clone();
    let (done, finished) = oneshot::channel();
    action.record(&app, "Running", true, "");
    tokio::spawn(async move {
        let (line, input) = c.wrap(&cmd, sudo);
        let exit = c.exec_with(&line, (!input.is_empty()).then_some(input), |stream, bytes| {
            if let Some(job) = jobs().lock().unwrap().get_mut(&action.id) {
                match stream {
                    crate::ssh::Stream::Out => append_tail(&mut job.stdout, bytes, 60_000),
                    crate::ssh::Stream::Err => append_tail(&mut job.stderr, bytes, 20_000),
                }
                job.updated = now();
            }
        }).await;

        let (ok, title, detail) = {
            let mut jobs = jobs().lock().unwrap();
            let job = jobs.get_mut(&action.id).expect("running job is retained");
            let result = match exit {
                Ok(code) => {
                    let stdout = String::from_utf8_lossy(&job.stdout);
                    let stderr = String::from_utf8_lossy(&job.stderr);
                    let displayed_code = code.map_or_else(|| "unknown".into(), |code| code.to_string());
                    let message = format!("Job {}\nExit code: {displayed_code}\n--- stdout\n{stdout}\n--- stderr\n{stderr}", action.id);
                    if code == Some(0) {
                        (Ok(message), "Succeeded", "Exit code 0".into())
                    } else {
                        let busy = stderr.contains("Could not get lock") || stderr.contains("Unable to acquire the dpkg") || stdout.contains("Waiting for cache lock");
                        let detail = if busy { format!("Package manager is busy. Exit code {displayed_code}") } else { format!("Exit code {displayed_code}") };
                        (Err(message), "Failed", detail)
                    }
                }
                Err(error) => (
                    Err(format!("Job {}: {error}. Remote exit status unknown.", action.id)),
                    "Connection error",
                    "The remote exit status is unknown.".into(),
                ),
            };
            job.updated = now();
            job.stdout = Vec::new();
            job.stderr = Vec::new();
            let (result, title, detail) = result;
            let ok = result.is_ok();
            job.result = Some(result);
            (ok, title, detail)
        };
        action.record(&app, title, ok, &detail);
        let _ = done.send(());
    });

    let _ = tokio::time::timeout(Duration::from_secs(5), finished).await;
    job_status(session_id, &id)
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
    Ok(pending_snapshot(&pending().lock().unwrap()))
}

#[tauri::command]
pub async fn agent_decide(app: AppHandle, id: String, approve: bool) -> Res<()> {
    let decision = if approve { Decision::Approved("EdgePane") } else { Decision::Declined("EdgePane") };
    let result = decide(&id, None, decision);
    notify(&app);
    result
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
            serve(sock, token, port, |req, _| async move {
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

    #[tokio::test]
    async fn approval_is_session_bound_and_only_applies_once() {
        let id = random_token();
        let (tx, rx) = oneshot::channel();
        pending().lock().unwrap().insert(id.clone(), PendingEntry {
            info: PendingInfo {
                id: id.clone(), tool: "run_command".into(), server: "Test server".into(),
                summary: "Run a test command".into(), detail: "true".into(), client: "Test client".into(),
                inline: true, since: now(), expires_at: now() + 10,
            },
            session_id: "test-session".into(), rpc_id: json!(2), tx: Some(tx),
            deadline: tokio::time::Instant::now() + Duration::from_secs(10),
        });
        assert!(decide(&id, Some("different-session"), Decision::Approved("AI conversation")).is_err());
        assert!(decide(&id, Some("test-session"), Decision::Approved("AI conversation")).is_ok());
        assert!(decide(&id, None, Decision::Declined("EdgePane")).is_err());
        assert!(matches!(rx.await.unwrap(), Decision::Approved("AI conversation")));
        pending().lock().unwrap().remove(&id);
    }

    #[test]
    fn job_output_requires_the_original_active_session() {
        let owner = random_token();
        let other = random_token();
        let id = random_token();
        let client = ClientSession { name: "Test client".into(), inline: true, last_seen: now() };
        {
            let mut sessions = sessions().lock().unwrap();
            sessions.insert(owner.clone(), client.clone());
            sessions.insert(other.clone(), client);
        }
        jobs().lock().unwrap().insert(id.clone(), AgentJob {
            session_id: owner.clone(), started: now(), updated: now(),
            stdout: b"test output".to_vec(), stderr: Vec::new(), result: None,
        });
        assert!(job_status(&owner, &id).unwrap().contains("test output"));
        assert!(job_status(&other, &id).is_err());
        assert!(job_status("", &id).is_err());

        jobs().lock().unwrap().get_mut(&id).unwrap().result = Some(Ok("finished".into()));
        assert_eq!(job_status(&owner, &id).unwrap(), "finished");
        assert!(job_status(&other, &id).is_err());

        sessions().lock().unwrap().get_mut(&owner).unwrap().last_seen = now() - 86_400;
        assert!(job_status(&owner, &id).is_err());
        {
            let mut sessions = sessions().lock().unwrap();
            sessions.remove(&owner);
            sessions.remove(&other);
        }
        assert!(job_status(&owner, &id).is_err());
        jobs().lock().unwrap().remove(&id);
    }

    #[tokio::test]
    async fn inline_approval_recovers_after_reinitializing_a_stale_session() {
        use tokio::io::{AsyncBufReadExt, BufReader};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let request_id = random_token();
        let id = request_id.clone();
        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (sock, _) = listener.accept().await.unwrap();
                let id = id.clone();
                tokio::spawn(serve(sock, TOKEN.to_string(), port, move |req, ctx| async move {
                    if req["method"] == "initialize" {
                        return Some(json!({ "id": req["id"], "result": {} }));
                    }
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
                    let info = PendingInfo {
                        id: id.clone(), tool: "install_package".into(), server: "Test server".into(),
                        summary: "Install a test package as root".into(), detail: "apt-get install test-package".into(),
                        client: ctx.client.name.clone(), inline: true, since: now(), expires_at: now() + 10,
                    };
                    let (tx, rx) = oneshot::channel();
                    pending().lock().unwrap().insert(id.clone(), PendingEntry {
                        info: info.clone(), session_id: ctx.session_id, rpc_id: req["id"].clone(), tx: Some(tx), deadline,
                    });
                    ctx.prompts.unwrap().send(inline_prompt(&info)).unwrap();
                    let decision = tokio::time::timeout(Duration::from_secs(5), rx).await.unwrap().unwrap();
                    assert!(matches!(decision, Decision::Approved("AI conversation")));
                    pending().lock().unwrap().remove(&id);
                    Some(json!({ "id": req["id"], "result": "test job finished" }))
                }));
            }
        });
        let auth = format!("Authorization: Bearer {TOKEN}\r\n");
        let stale = random_token();
        let stale_headers = format!("{auth}Mcp-Session-Id: {stale}\r\nAccept: application/json, text/event-stream\r\n");
        let call_body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call"}"#;
        let mut rejected = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        rejected.write_all(post(port, &stale_headers, call_body).as_bytes()).await.unwrap();
        let mut rejected_result = String::new();
        tokio::time::timeout(Duration::from_secs(5), rejected.read_to_string(&mut rejected_result)).await.unwrap().unwrap();
        assert!(rejected_result.starts_with("HTTP/1.1 404 Not Found\r\n"));

        let mut init = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{"elicitation":{"form":{}}},"clientInfo":{"name":"Test client"}}}"#;
        init.write_all(post(port, &auth, req).as_bytes()).await.unwrap();
        let mut init_result = String::new();
        tokio::time::timeout(Duration::from_secs(5), init.read_to_string(&mut init_result)).await.unwrap().unwrap();
        let session = init_result.lines().find_map(|line| line.strip_prefix("Mcp-Session-Id: ")).unwrap();
        assert_ne!(session, stale);
        let headers = format!("{auth}Mcp-Session-Id: {session}\r\nAccept: application/json, text/event-stream\r\n");
        let mut call = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        call.write_all(post(port, &headers, call_body).as_bytes()).await.unwrap();
        let mut call = BufReader::new(call);
        let mut line = String::new();
        let prompt = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                line.clear();
                assert!(call.read_line(&mut line).await.unwrap() > 0);
                if let Some(data) = line.strip_prefix("data: ") {
                    break serde_json::from_str::<Value>(data).unwrap();
                }
            }
        }).await.unwrap();
        assert_eq!(prompt["method"], "elicitation/create");
        assert_eq!(prompt["id"], request_id);
        assert!(prompt["params"]["message"].as_str().unwrap().contains("apt-get install test-package"));
        let mut answer = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let answer_body = json!({ "jsonrpc": "2.0", "id": request_id, "result": { "action": "accept", "content": {} } });
        answer.write_all(post(port, &headers, &answer_body.to_string()).as_bytes()).await.unwrap();
        let mut result = String::new();
        tokio::time::timeout(Duration::from_secs(5), call.read_to_string(&mut result)).await.unwrap().unwrap();
        assert!(result.contains("test job finished"));
        server.await.unwrap();
        sessions().lock().unwrap().remove(session);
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
    fn edgepane_state_and_credential_files_are_off_limits() {
        for p in ["/var/lib/edgepane/deploy/shop/cred", "/var/lib/edgepane/deploy/shop/env", "/var/lib/edgepane/deploy/shop/run.sh", "/home/a/.git-credentials", "/home/a/.netrc", "/home/a/.npmrc", "/home/a/.pm2/dump.pm2", "/tmp/edgepane-cred.x1", "/var/lib/EdgePane/deploy/x/cred"] {
            assert!(protected(p).is_err(), "{p}");
            assert!(readable(p).is_err(), "{p}");
        }
        for p in ["/var/www/shop/index.html", "/etc/nginx/sites-enabled/shop.conf", "/var/lib/edgepaneish/x"] {
            assert!(protected(p).is_ok(), "{p}");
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
    fn apt_package_names_cannot_be_opts_or_removal_requests() {
        for value in ["fail2ban", "libstdc++6", "nginx-common"] {
            assert!(safe_apt_package(value));
        }
        for value in ["nginx-", "nginx+", "--quiet", "nginx=1", "nginx*"] {
            assert!(!safe_apt_package(value));
        }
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
