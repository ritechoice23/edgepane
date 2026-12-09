//! Saved local port forwards. A tunnel listens on `127.0.0.1:<local port>` on this computer and carries every
//! connection through the SSH session to `<remote host>:<remote port>` as the server sees it, for example a
//! database or an admin panel that only listens on the server itself. Nothing is ever bound to the network.

use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{conn, AppState, Res};
use crate::store;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Tunnel {
    #[serde(default)]
    pub id: String,
    /// the server it belongs to (its stable key, like the audit log uses)
    pub server: String,
    pub name: String,
    /// 0 lets the system pick a free port each time
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
    /// start by itself whenever this server connects
    #[serde(default)]
    pub auto: bool,
}

pub struct Running {
    conn: String,
    tunnel: Tunnel,
    port: u16,
    handle: tokio::task::JoinHandle<()>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelState {
    pub id: String,
    pub port: u16,
}

fn io_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

fn path(state: &AppState) -> std::path::PathBuf {
    state.store.root().join("tunnels.json")
}

fn read_all(state: &AppState) -> Vec<Tunnel> {
    let Ok(text) = std::fs::read_to_string(path(state)) else { return Vec::new() };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    serde_json::from_value(v["tunnels"].clone()).unwrap_or_default()
}

fn write_all(state: &AppState, list: &[Tunnel]) -> Res<()> {
    let p = path(state);
    let body = serde_json::to_string_pretty(&json!({ "v": 1, "tunnels": list })).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

/// Reject what cannot work, with a message that says what to change.
pub fn validate(t: &Tunnel) -> Res<()> {
    if t.server.trim().is_empty() {
        return Err("Save the server first, then add tunnels to it.".into());
    }
    if t.name.trim().is_empty() || t.name.len() > 60 {
        return Err("Give the tunnel a name of up to 60 characters.".into());
    }
    let h = t.remote_host.trim();
    let ok_char = |c: char| c.is_ascii_alphanumeric() || ".-_:[]".contains(c);
    if h.is_empty() || h.len() > 253 || !h.chars().all(ok_char) {
        return Err("The remote address must be a host name or IP address, for example 127.0.0.1 or db.internal.".into());
    }
    if t.remote_port == 0 {
        return Err("Enter the remote port (1 to 65535).".into());
    }
    if t.local_port != 0 && t.local_port < 1024 {
        return Err("Use a local port of 1024 or higher, or 0 to pick a free one automatically.".into());
    }
    Ok(())
}

fn new_id() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("t{n}")
}

#[tauri::command]
pub fn tunnels_list(state: State<'_, AppState>, server: String) -> Vec<Tunnel> {
    read_all(&state).into_iter().filter(|t| t.server == server).collect()
}

#[tauri::command]
pub fn tunnel_save(state: State<'_, AppState>, mut tunnel: Tunnel) -> Res<Tunnel> {
    tunnel.name = tunnel.name.trim().to_string();
    tunnel.remote_host = tunnel.remote_host.trim().to_string();
    validate(&tunnel)?;
    let _g = io_lock().lock().unwrap();
    let mut list = read_all(&state);
    if tunnel.id.is_empty() {
        tunnel.id = new_id();
    }
    if tunnel.local_port != 0 {
        if let Some(o) = list.iter().find(|o| o.id != tunnel.id && o.server == tunnel.server && o.local_port == tunnel.local_port) {
            return Err(format!("Local port {} is already used by the tunnel \"{}\".", tunnel.local_port, o.name));
        }
    }
    match list.iter_mut().find(|o| o.id == tunnel.id) {
        Some(o) => *o = tunnel.clone(),
        None => list.push(tunnel.clone()),
    }
    write_all(&state, &list)?;
    Ok(tunnel)
}

#[tauri::command]
pub fn tunnel_delete(state: State<'_, AppState>, id: String) -> Res<()> {
    {
        let mut run = state.tunnels.lock().unwrap();
        let keys: Vec<String> = run.iter().filter(|(_, r)| r.tunnel.id == id).map(|(k, _)| k.clone()).collect();
        for k in keys {
            if let Some(r) = run.remove(&k) {
                r.handle.abort();
            }
        }
    }
    let _g = io_lock().lock().unwrap();
    let mut list = read_all(&state);
    list.retain(|t| t.id != id);
    write_all(&state, &list)
}

/// Which tunnels are running on this connection, and on which local port.
#[tauri::command]
pub fn tunnel_state(state: State<'_, AppState>, id: String) -> Vec<TunnelState> {
    state.tunnels.lock().unwrap().values().filter(|r| r.conn == id).map(|r| TunnelState { id: r.tunnel.id.clone(), port: r.port }).collect()
}

fn key(conn_id: &str, tunnel_id: &str) -> String {
    format!("{conn_id}|{tunnel_id}")
}

/// Open one tunnel. `bind` is the local port to take (0 = free one). Tries a few times when the port is still
/// being released by a tunnel that was just stopped.
async fn open(app: &AppHandle, conn_id: &str, t: Tunnel, bind: u16, tries: u32) -> Res<u16> {
    let st = app.state::<AppState>();
    let c = conn(&st, conn_id)?;
    let mut last = String::new();
    for i in 0..tries.max(1) {
        match c.forward_on(bind, t.remote_host.clone(), t.remote_port).await {
            Ok((port, handle)) => {
                let old = st.tunnels.lock().unwrap().insert(key(conn_id, &t.id), Running { conn: conn_id.into(), tunnel: t.clone(), port, handle });
                if let Some(o) = old {
                    o.handle.abort();
                }
                return Ok(port);
            }
            Err(e) => {
                last = e;
                if i + 1 < tries {
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                }
            }
        }
    }
    Err(last)
}

#[tauri::command]
pub async fn tunnel_start(app: AppHandle, state: State<'_, AppState>, id: String, tunnel: String) -> Res<u16> {
    if let Some(r) = state.tunnels.lock().unwrap().get(&key(&id, &tunnel)) {
        return Ok(r.port);
    }
    let t = read_all(&state).into_iter().find(|t| t.id == tunnel).ok_or("That tunnel no longer exists")?;
    let port = open(&app, &id, t.clone(), t.local_port, 1).await?;
    store::audit_for(&state, &id, "user", "tunnel", "Started tunnel", &t.name, true, &format!("127.0.0.1:{port} to {}:{}", t.remote_host, t.remote_port), None);
    Ok(port)
}

#[tauri::command]
pub fn tunnel_stop(state: State<'_, AppState>, id: String, tunnel: String) -> Res<()> {
    let r = state.tunnels.lock().unwrap().remove(&key(&id, &tunnel));
    if let Some(r) = r {
        r.handle.abort();
        store::audit_for(&state, &id, "user", "tunnel", "Stopped tunnel", &r.tunnel.name, true, "", None);
    }
    Ok(())
}

/// Close every tunnel of a connection (it is being closed).
pub fn stop_all(state: &AppState, conn_id: &str) {
    let mut run = state.tunnels.lock().unwrap();
    let keys: Vec<String> = run.iter().filter(|(_, r)| r.conn == conn_id).map(|(k, _)| k.clone()).collect();
    for k in keys {
        if let Some(r) = run.remove(&k) {
            r.handle.abort();
        }
    }
}

fn failed(app: &AppHandle, conn_id: &str, name: &str, error: &str) {
    let _ = app.emit("tunnel-error", json!({ "conn": conn_id, "name": name, "error": error }));
}

/// Start the tunnels marked "start automatically" for a server that just connected.
pub fn autostart(app: &AppHandle, conn_id: &str) {
    let (app, id) = (app.clone(), conn_id.to_string());
    tauri::async_runtime::spawn(async move {
        let st = app.state::<AppState>();
        let server = store::meta(&st, &id).key;
        for t in read_all(&st).into_iter().filter(|t| t.server == server && t.auto) {
            if let Err(e) = open(&app, &id, t.clone(), t.local_port, 1).await {
                failed(&app, &id, &t.name, &e);
            }
        }
    });
}

/// After a reconnect the old listeners point at a dead session: reopen each running tunnel on the same port.
pub fn resume(app: &AppHandle, conn_id: &str) {
    let st = app.state::<AppState>();
    let again: Vec<(Tunnel, u16)> = {
        let mut run = st.tunnels.lock().unwrap();
        let keys: Vec<String> = run.iter().filter(|(_, r)| r.conn == conn_id).map(|(k, _)| k.clone()).collect();
        keys.into_iter().filter_map(|k| run.remove(&k)).map(|r| { r.handle.abort(); (r.tunnel, r.port) }).collect()
    };
    if again.is_empty() {
        return;
    }
    let (app, id) = (app.clone(), conn_id.to_string());
    tauri::async_runtime::spawn(async move {
        for (t, port) in again {
            if let Err(e) = open(&app, &id, t.clone(), port, 5).await {
                failed(&app, &id, &t.name, &e);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> Tunnel {
        Tunnel { id: String::new(), server: "root@h_22".into(), name: "Postgres".into(), local_port: 15432, remote_host: "127.0.0.1".into(), remote_port: 5432, auto: false }
    }

    #[test]
    fn a_normal_tunnel_is_accepted() {
        assert!(validate(&t()).is_ok());
        let mut a = t();
        a.local_port = 0;
        a.remote_host = "db.internal".into();
        assert!(validate(&a).is_ok());
        a.remote_host = "[::1]".into();
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn bad_input_gets_a_helpful_message() {
        let mut a = t();
        a.server = " ".into();
        assert!(validate(&a).unwrap_err().contains("Save the server"));
        let mut a = t();
        a.name = "".into();
        assert!(validate(&a).is_err());
        let mut a = t();
        a.remote_host = "db host; rm -rf /".into();
        assert!(validate(&a).unwrap_err().contains("host name"));
        let mut a = t();
        a.remote_port = 0;
        assert!(validate(&a).is_err());
        let mut a = t();
        a.local_port = 80;
        assert!(validate(&a).unwrap_err().contains("1024"));
    }

    #[test]
    fn tunnels_round_trip_through_json() {
        let v = serde_json::to_value(t()).unwrap();
        assert_eq!(v["localPort"], 15432);
        assert_eq!(v["remoteHost"], "127.0.0.1");
        let back: Tunnel = serde_json::from_value(json!({ "server": "s", "name": "n", "localPort": 0, "remoteHost": "h", "remotePort": 1 })).unwrap();
        assert!(!back.auto && back.id.is_empty());
    }
}
