//! Keeps a server connection alive. When the SSH session ends without the person closing it (a network blip, a
//! reboot, a sleeping laptop), sign in again with the same request and swap the new session in under the same id,
//! so every open window carries on. Terminals end (a shell cannot survive its connection) and say so.

use std::time::Duration;

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::commands::{conn, AppState};
use crate::ssh::Conn;
use crate::store;

/// Give up after this many tries (about five minutes with the delays below).
const MAX_ATTEMPTS: u32 = 12;

/// Where the watcher's task handle is kept in `AppState::tasks` (the metric sampler uses the bare id).
pub fn task_key(id: &str) -> String {
    format!("{id}#watch")
}

/// Seconds to wait before try number `attempt` (1-based): quick at first, then every 30 seconds.
pub fn delay_secs(attempt: u32) -> u64 {
    match attempt {
        0 | 1 => 2,
        2 => 5,
        3 => 10,
        4 => 20,
        _ => 30,
    }
}

/// Errors that more tries cannot fix: a changed host key, or credentials the server no longer accepts.
fn fatal(e: &str) -> bool {
    e.starts_with("HOSTKEY_") || e.starts_with("JUMP_HOSTKEY_") || e.contains("Sign-in failed")
}

/// A sentence for the person instead of the internal error code.
fn plain(e: &str) -> String {
    if e.starts_with("HOSTKEY_MISMATCH") || e.starts_with("JUMP_HOSTKEY_MISMATCH") {
        "The server's host key changed, so EdgePane refused to reconnect.".into()
    } else if e.starts_with("HOSTKEY_UNKNOWN") || e.starts_with("JUMP_HOSTKEY_UNKNOWN") {
        "The server's host key is not trusted.".into()
    } else {
        e.to_string()
    }
}

pub fn start(app: &AppHandle, id: &str) {
    let (a, i) = (app.clone(), id.to_string());
    let handle = tauri::async_runtime::spawn(async move { run(a, i).await });
    app.state::<AppState>().tasks.lock().unwrap().insert(task_key(id), handle);
}

async fn run(app: AppHandle, id: String) {
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let st = app.state::<AppState>();
        let Ok(c) = conn(&st, &id) else { break };
        if !c.is_closed() {
            continue;
        }
        drop(c);
        if !recover(&app, &st, &id).await {
            break;
        }
    }
}

fn announce(app: &AppHandle, id: &str, label: &str, state: &str, attempt: u32, error: &str) {
    let _ = app.emit("conn-state", json!({ "id": id, "label": label, "state": state, "attempt": attempt, "max": MAX_ATTEMPTS, "error": error }));
}

pub(crate) async fn reconnect_once(st: &AppState, id: &str) -> Result<bool, String> {
    let Some(req) = st.req_of(id) else { return Ok(false) };
    let fresh = Conn::connect(req, st.known()).await?;
    Ok(st.replace_conn(id, fresh))
}

/// Try to bring the connection back. Returns true when it is back (the watcher keeps going), false to stop watching.
async fn recover(app: &AppHandle, st: &AppState, id: &str) -> bool {
    let m = store::meta(st, id);
    let mut last = String::new();
    for attempt in 1..=MAX_ATTEMPTS {
        announce(app, id, &m.label, "reconnecting", attempt, &plain(&last));
        tokio::time::sleep(Duration::from_secs(delay_secs(attempt))).await;
        if conn(st, id).is_err() {
            return false; // closed on purpose while waiting
        }
        match reconnect_once(st, id).await {
            Ok(false) => return false,
            Ok(true) => {
                st.db.close_all(id).await;
                crate::tunnels::resume(app, id);
                store::audit_for(st, id, "system", "session", "Reconnected", &m.key, true, &format!("after {attempt} {}", if attempt == 1 { "try" } else { "tries" }), None);
                announce(app, id, &m.label, "connected", attempt, "");
                return true;
            }
            Err(e) => {
                let stop = fatal(&e);
                last = e;
                if stop {
                    break;
                }
            }
        }
    }
    store::audit_for(st, id, "system", "session", "Connection lost", &m.key, false, &plain(&last), None);
    announce(app, id, &m.label, "lost", MAX_ATTEMPTS, &plain(&last));
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_start_quickly_then_settle() {
        assert_eq!(delay_secs(1), 2);
        assert!(delay_secs(2) > delay_secs(1));
        assert_eq!(delay_secs(5), 30);
        assert_eq!(delay_secs(MAX_ATTEMPTS), 30);
    }

    #[test]
    fn host_key_and_sign_in_errors_stop_the_retries() {
        assert!(fatal("HOSTKEY_MISMATCH|a|b"));
        assert!(fatal("JUMP_HOSTKEY_UNKNOWN|fp|h:22"));
        assert!(fatal("Sign-in failed: the user name or password was not accepted."));
        assert!(!fatal("Could not connect to h:22. Nothing is accepting SSH connections there."));
        assert!(!fatal("Timed out connecting to h:22"));
    }

    #[test]
    fn host_key_errors_read_as_sentences() {
        assert!(plain("HOSTKEY_MISMATCH|a|b").contains("changed"));
        assert_eq!(plain("Timed out connecting to h:22"), "Timed out connecting to h:22");
    }
}
