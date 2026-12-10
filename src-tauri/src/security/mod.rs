//! Security: firewall (UFW / firewalld), users, groups, SSH keys, sign-in activity and file permissions.
//!
//! Everything is plain SSH + standard Linux tools, run under sudo. Every value that reaches a shell is
//! validated here first, and anything that could lock the operator out (closing SSH, removing their own
//! admin rights, disabling their own account) is refused or guarded on the server side, not just in the UI.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::admin::fail_text;
use crate::commands::{conn, safe_name, AppState, Res};
use crate::ssh::{sq, Conn};

mod activity;
mod fail2ban;
mod firewall;
mod permissions;
mod users;

pub use activity::*;
pub use fail2ban::*;
pub use firewall::*;
pub use permissions::*;
pub use users::*;

fn friendly(t: String) -> String {
    if t.contains("a password is required") || t.contains("no tty present") || t.contains("incorrect password") || t.contains("not in the sudoers") {
        "This needs administrator access. Sign in as root, or connect with a sudo password.".into()
    } else {
        t
    }
}

/// Run a script under sudo; a non-zero exit becomes the error text.
async fn sh(c: &Conn, script: &str, stdin: Option<Vec<u8>>) -> Res<String> {
    let o = c.run(script, true, stdin).await?;
    if o.code == Some(0) { Ok(o.stdout) } else { Err(friendly(fail_text(&o))) }
}

async fn whoami(c: &Conn) -> Res<String> {
    Ok(c.run_ok("id -un", false).await?.trim().to_string())
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn valid_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0] == b'_')
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn valid_addr(s: &str) -> bool {
    let (ip, prefix) = match s.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (s, None),
    };
    let Ok(addr) = ip.parse::<std::net::IpAddr>() else { return false };
    match prefix {
        None => true,
        Some(p) => p.parse::<u8>().map(|n| n <= if addr.is_ipv4() { 32 } else { 128 }).unwrap_or(false),
    }
}

/// "80", "8000-8100", "80,443" -> canonical parts (`-` ranges). Empty input is allowed (any port).
fn port_parts(s: &str) -> Res<Vec<String>> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(vec![]);
    }
    let one = |t: &str| t.parse::<u32>().ok().filter(|n| (1..=65535).contains(n));
    let mut out = Vec::new();
    for part in s.split(',') {
        let part = part.trim().replace(':', "-");
        let ok = match part.split_once('-') {
            Some((a, b)) => matches!((one(a), one(b)), (Some(a), Some(b)) if a < b),
            None => one(&part).is_some(),
        };
        if !ok {
            return Err(format!("'{part}' is not a valid port. Use 80, 8000-8100 or 80,443."));
        }
        out.push(part);
    }
    if out.len() > 15 {
        return Err("Too many ports in one rule".into());
    }
    Ok(out)
}
