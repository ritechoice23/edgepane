//! Tauri commands. Everything remote is plain SSH exec, so any operation can
//! run under sudo when the user turns "Elevated" on.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::ssh::{sq, Conn, ConnectReq, KnownHosts, ShellCmd, MAX_JUMPS};
use crate::ssh::Auth;
use crate::store::{self, ConnMeta, Store};
use crate::vault::Vault;

pub(crate) type Res<T> = Result<T, String>;

pub struct AppState {
    conns: Mutex<HashMap<String, Arc<Conn>>>,
    meta: Mutex<HashMap<String, ConnMeta>>,
    /// background tasks (metric sampler) that live and die with a connection
    pub(crate) tasks: Mutex<HashMap<String, tauri::async_runtime::JoinHandle<()>>>,
    known: Arc<KnownHosts>,
    /// where servers.json lived before it moved into the data folder
    legacy_profiles: PathBuf,
    pub(crate) profiles_io: Mutex<()>,
    pub store: Arc<Store>,
    pub vault: Arc<Vault>,
    pub(crate) db: crate::db::DbState,
    /// how each live connection was made, so it can be made again when the link drops (memory only)
    reqs: Mutex<HashMap<String, ConnectReq>>,
    /// local port forwards that are running, keyed `connection|tunnel`
    pub(crate) tunnels: Mutex<HashMap<String, crate::tunnels::Running>>,
    transfers: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
}

impl AppState {
    pub fn new(dir: PathBuf, home: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let store = Arc::new(Store::new(&dir, &home));
        let vault = Arc::new(Vault::new(store.clone()));
        vault.try_auto_unlock();
        Self {
            conns: Mutex::new(HashMap::new()),
            meta: Mutex::new(HashMap::new()),
            tasks: Mutex::new(HashMap::new()),
            known: Arc::new(KnownHosts::load(store.clone(), dir.join("known_hosts.json"))),
            legacy_profiles: dir.join("profiles.json"),
            profiles_io: Mutex::new(()),
            store,
            vault,
            db: Default::default(),
            reqs: Mutex::new(HashMap::new()),
            tunnels: Mutex::new(HashMap::new()),
            transfers: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn req_of(&self, id: &str) -> Option<ConnectReq> {
        self.reqs.lock().unwrap().get(id).cloned()
    }

    /// Keep a sudo password set (or forgotten) while connected, so signing in again after a dropped link keeps it.
    pub(crate) fn remember_sudo(&self, id: &str, pw: Option<String>) {
        if let Some(r) = self.reqs.lock().unwrap().get_mut(id) {
            if let Some(old) = r.sudo_password.as_mut() {
                zeroize::Zeroize::zeroize(old);
            }
            r.sudo_password = pw;
        }
    }

    /// Keep the "Run as" user across a reconnect.
    pub(crate) fn remember_run_as(&self, id: &str, user: Option<String>) {
        if let Some(r) = self.reqs.lock().unwrap().get_mut(id) {
            r.run_as = user;
        }
    }

    pub(crate) fn known(&self) -> Arc<KnownHosts> {
        self.known.clone()
    }

    pub(crate) fn register_connection(&self, id: &str, conn: Conn, mut request: ConnectReq) {
        request.accept_fingerprint = None;
        self.reqs.lock().unwrap().insert(id.to_owned(), request);
        self.conns.lock().unwrap().insert(id.to_owned(), Arc::new(conn));
    }

    /// Swap in a fresh connection under the same id, so every open window keeps working after a reconnect.
    /// Returns false when the connection was closed on purpose in the meantime.
    pub(crate) fn replace_conn(&self, id: &str, conn: Conn) -> bool {
        let mut conns = self.conns.lock().unwrap();
        match conns.get_mut(id) {
            Some(slot) => {
                *slot = Arc::new(conn);
                true
            }
            None => false,
        }
    }

    pub fn meta_of(&self, id: &str) -> Option<ConnMeta> {
        self.meta.lock().unwrap().get(id).cloned()
    }

    /// Ids of every live connection.
    pub fn conn_ids(&self) -> Vec<String> {
        self.conns.lock().unwrap().keys().cloned().collect()
    }
}

pub(crate) fn conn(state: &AppState, id: &str) -> Res<Arc<Conn>> {
    state
        .conns
        .lock()
        .unwrap()
        .get(id)
        .cloned()
        .ok_or_else(|| "Not connected".to_string())
}

/// Reject empty/root-ish paths for destructive operations.
pub(crate) fn guard_path(path: &str) -> Res<()> {
    let parts = path.split('/').filter(|p| !p.is_empty() && *p != ".").count();
    if !path.starts_with('/') || parts < 2 || path.split('/').any(|p| p == "..") {
        return Err(format!(
            "Refusing to modify '{path}': use an absolute path at least two levels deep"
        ));
    }
    // System folders whose removal or move breaks the server; one level inside them is still blocked.
    const PROTECTED: &[&str] = &[
        "/usr/bin", "/usr/sbin", "/usr/lib", "/usr/lib64", "/usr/local", "/usr/share", "/usr/include",
        "/var/lib", "/var/log", "/var/run", "/var/spool", "/var/cache", "/etc/ssh", "/etc/systemd",
        "/etc/pam.d", "/etc/sudoers.d", "/etc/ssl", "/lib/modules", "/boot/grub", "/home/root",
    ];
    let clean = format!("/{}", path.split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/"));
    if PROTECTED.iter().any(|p| clean == *p) {
        return Err(format!("Refusing to modify '{path}': it is a system folder the server needs"));
    }
    Ok(())
}

pub(crate) fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 128
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "@:._+-".contains(c))
        && !s.starts_with('-')
}

mod files;
mod file_clipboard;
mod file_manager;
mod services;
mod packages;
mod profiles;
mod sudo;

pub use files::*;
pub use file_clipboard::*;
pub use file_manager::*;
pub use services::*;
pub use packages::*;
pub use profiles::*;
pub use sudo::*;

// --------------------------------------------------------------- session

#[derive(Serialize)]
pub struct Connected {
    id: String,
    user: String,
    is_root: bool,
    home: String,
    /// stable per-server key used for the audit log, snapshots and history
    key: String,
}

#[tauri::command]
pub async fn connect(app: AppHandle, state: State<'_, AppState>, mut req: ConnectReq) -> Res<Connected> {
    if let Some(j) = req.jump_id.clone().filter(|j| !j.is_empty()) {
        req.jump = Some(Box::new(jump_req(&state, &j, 1, &mut vec![])?));
    }
    open_session(&app, &state, req).await
}

/// What a saved server's secrets and settings turn into for signing in. Errors `VAULT_LOCKED` / `NO_SECRET`.
fn profile_auth(state: &AppState, p: &Profile) -> Res<(Auth, Option<String>)> {
    let secret = if state.vault.status().exists { state.vault.get(&p.id)?.unwrap_or_default() } else { Default::default() };
    let auth = match p.auth.as_str() {
        "agent" => Auth::Agent,
        "key" => {
            let passphrase = secret.passphrase.clone();
            match (&secret.key_pem, p.key_path.as_deref().filter(|k| !k.is_empty())) {
                (Some(pem), _) => Auth::KeyData { pem: pem.clone(), passphrase },
                (None, Some(path)) => Auth::Key { path: path.to_string(), passphrase },
                _ => return Err("NO_SECRET".into()),
            }
        }
        _ => match secret.password.clone() {
            Some(password) => Auth::Password { password },
            None => return Err("NO_SECRET".into()),
        },
    };
    // an agent server has no password of its own, so sudo works only when a sudo password was saved for it
    let sudo = if p.auth == "agent" { secret.sudo.clone() } else { secret.sudo.clone().or_else(|| secret.password.clone()) };
    Ok((auth, sudo))
}

/// The request for a saved server used as a bastion (and the bastions it goes through in turn).
fn jump_req(state: &AppState, id: &str, depth: usize, seen: &mut Vec<String>) -> Res<ConnectReq> {
    if depth > MAX_JUMPS {
        return Err(format!("Too many jump servers in a row (the limit is {MAX_JUMPS})."));
    }
    if seen.iter().any(|s| s == id) {
        return Err("The jump servers loop back on themselves. Remove one of the \"connect through\" links.".into());
    }
    seen.push(id.to_string());
    let p = read_profiles(state).into_iter().find(|p| p.id == id).ok_or("The jump server is no longer saved")?;
    let (auth, sudo_password) = profile_auth(state, &p).map_err(|e| if e == "NO_SECRET" { format!("JUMP_NO_SECRET|{}", p.name) } else { e })?;
    let jump = match p.jump.clone().filter(|j| !j.is_empty()) {
        Some(next) => Some(Box::new(jump_req(state, &next, depth + 1, seen)?)),
        None => None,
    };
    Ok(ConnectReq { host: p.host, port: p.port, user: p.user, auth, sudo_password, run_as: None, accept_fingerprint: None, jump_id: None, jump })
}

/// Connect to a saved server using what is stored for it (the vault supplies passwords and keys; the UI never
/// sees them). Errors `VAULT_LOCKED` / `NO_SECRET` tell the UI to ask for the master password / the login.
#[tauri::command]
pub async fn connect_saved(app: AppHandle, state: State<'_, AppState>, id: String, accept_fingerprint: Option<String>) -> Res<Connected> {
    let p = read_profiles(&state).into_iter().find(|p| p.id == id).ok_or("That server is no longer saved")?;
    let (auth, sudo_password) = profile_auth(&state, &p)?;
    let jump = match p.jump.clone().filter(|j| !j.is_empty()) {
        Some(j) => Some(Box::new(jump_req(&state, &j, 1, &mut vec![id.clone()])?)),
        None => None,
    };
    let req = ConnectReq { host: p.host, port: p.port, user: p.user, auth, sudo_password, run_as: None, accept_fingerprint, jump_id: None, jump };
    open_session(&app, &state, req).await
}

/// Pin the host key of a bastion the person just verified, so the connection can be retried.
#[tauri::command]
pub fn trust_jump_host(state: State<'_, AppState>, host: String, port: u16, fingerprint: String) -> Res<()> {
    crate::ssh::approve_offered_jump_key(&state.known, &host, port, &fingerprint)
}

async fn open_session(app: &AppHandle, state: &AppState, req: ConnectReq) -> Res<Connected> {
    let app = app.clone();
    let user = req.user.clone();
    let key = store::server_key(&req.user, &req.host, req.port);
    let label = format!("{}@{}", req.user, req.host);
    let remember = req.clone();
    let conn = Conn::connect(req, state.known.clone()).await?;
    let home = conn
        .run_ok("printf %s \"$HOME\"", false)
        .await
        .unwrap_or_else(|_| "/".into());
    let is_root = conn.is_root;
    let id = format!(
        "c{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    state.register_connection(&id, conn, remember);
    state.meta.lock().unwrap().insert(id.clone(), ConnMeta { key: key.clone(), label });
    store::audit_for(state, &id, "system", "session", "Connected", &key, true, "", None);
    crate::observe::start(&app, &id);
    crate::reconnect::start(&app, &id);
    crate::tunnels::autostart(&app, &id);
    Ok(Connected { id, user, is_root, home, key })
}

#[tauri::command]
pub async fn disconnect(app: AppHandle, state: State<'_, AppState>, id: String) -> Res<()> {
    crate::observe::forget(&app, &id);
    // stop the watcher first so closing on purpose is never mistaken for a lost connection
    if let Some(t) = state.tasks.lock().unwrap().remove(&crate::reconnect::task_key(&id)) {
        t.abort();
    }
    crate::tunnels::stop_all(&state, &id);
    state.db.close_all(&id).await;
    if let Some(t) = state.tasks.lock().unwrap().remove(&id) {
        t.abort();
    }
    if let Some(mut r) = state.reqs.lock().unwrap().remove(&id) {
        r.wipe();
    }
    if state.meta_of(&id).is_some() {
        store::audit_for(&state, &id, "system", "session", "Disconnected", "", true, "", None);
    }
    state.meta.lock().unwrap().remove(&id);
    let c = state.conns.lock().unwrap().remove(&id);
    if let Some(c) = c {
        c.disconnect().await;
    }
    Ok(())
}

#[tauri::command]
pub async fn system_info(state: State<'_, AppState>, id: String) -> Res<HashMap<String, String>> {
    let c = conn(&state, &id)?;
    let script = r#"
. /etc/os-release 2>/dev/null
echo "os=${PRETTY_NAME:-$(uname -s)}"
echo "kernel=$(uname -r)"
echo "host=$(hostname)"
echo "arch=$(uname -m)"
echo "uptime=$(uptime -p 2>/dev/null)"
echo "upsecs=$(cut -d. -f1 /proc/uptime 2>/dev/null)"
echo "since=$(uptime -s 2>/dev/null)"
echo "cpus=$(nproc 2>/dev/null)"
echo "load=$(cut -d' ' -f1-3 /proc/loadavg 2>/dev/null)"
echo "mem=$(free -m 2>/dev/null | awk '/Mem:/{print $3" / "$2" MB"}')"
echo "memPct=$(free 2>/dev/null | awk '/Mem:/{printf "%d", $3*100/$2}')"
echo "disk=$(df -h / 2>/dev/null | awk 'NR==2{print $3" / "$2}')"
echo "diskPct=$(df / 2>/dev/null | awk 'NR==2{gsub("%","",$5); print $5}')"
echo "ip=$(hostname -I 2>/dev/null | awk '{print $1}')"
for p in apt-get dnf yum pacman apk zypper; do command -v $p >/dev/null 2>&1 && { echo "pm=$p"; break; }; done
"#;
    let out = c.run_ok(script, false).await?;
    Ok(out
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.trim().to_string())))
        .collect())
}

#[derive(Serialize)]
pub struct MonProc {
    pid: u32,
    user: String,
    pri: String,
    ni: String,
    /// KiB
    virt: u64,
    /// KiB
    res: u64,
    state: String,
    mem: f64,
    threads: u32,
    /// cumulative CPU jiffies (user + system); the UI diffs two snapshots
    ticks: u64,
    cmd: String,
}

#[derive(Serialize)]
pub struct Snapshot {
    /// one row per `cpu` line of /proc/stat: user nice system idle iowait irq softirq steal
    cpu: Vec<Vec<u64>>,
    /// selected /proc/meminfo values in KiB
    mem: HashMap<String, u64>,
    load: Vec<String>,
    uptime: f64,
    hz: f64,
    procs: Vec<MonProc>,
}

/// Split off the next whitespace-delimited token.
fn take_token(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], &s[i..]),
        None => (s, ""),
    }
}

#[tauri::command]
pub async fn monitor_snapshot(state: State<'_, AppState>, id: String) -> Res<Snapshot> {
    let c = conn(&state, &id)?;
    let script = r#"
echo '@@STAT'; grep '^cpu' /proc/stat
echo '@@MEM'; grep -E '^(MemTotal|MemFree|MemAvailable|Buffers|Cached|SReclaimable|Shmem|SwapTotal|SwapFree):' /proc/meminfo
echo '@@LOAD'; cat /proc/loadavg
echo '@@UP'; cut -d' ' -f1 /proc/uptime
echo '@@HZ'; getconf CLK_TCK 2>/dev/null || echo 100
echo '@@PS'; ps -eo pid,user:24,pri,ni,vsz,rss,stat,pmem,nlwp,args -ww 2>/dev/null
echo '@@PST'; cat /proc/[0-9]*/stat 2>/dev/null
"#;
    let out = c.run_ok(script, false).await?;

    let mut sections: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut cur = "";
    for line in out.lines() {
        if let Some(name) = line.strip_prefix("@@") {
            cur = name;
            sections.entry(cur).or_default();
        } else if !cur.is_empty() {
            sections.entry(cur).or_default().push(line);
        }
    }
    let sec = |k: &str| sections.get(k).cloned().unwrap_or_default();

    let cpu = sec("STAT")
        .iter()
        .map(|l| l.split_whitespace().skip(1).take(8).filter_map(|n| n.parse().ok()).collect())
        .collect();

    let mem = sec("MEM")
        .iter()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.to_string(), v.split_whitespace().next()?.parse().ok()?))
        })
        .collect();

    let load = sec("LOAD")
        .first()
        .map(|l| l.split_whitespace().take(3).map(str::to_string).collect())
        .unwrap_or_default();
    let uptime = sec("UP").first().and_then(|l| l.trim().parse().ok()).unwrap_or(0.0);
    let hz = sec("HZ").first().and_then(|l| l.trim().parse().ok()).unwrap_or(100.0);

    // /proc/<pid>/stat: "pid (comm) state ..." where comm may contain spaces/parens.
    let mut ticks: HashMap<u32, u64> = HashMap::new();
    for l in sec("PST") {
        let Some(close) = l.rfind(')') else { continue };
        let Some(pid) = l.split_whitespace().next().and_then(|p| p.parse::<u32>().ok()) else { continue };
        let rest: Vec<&str> = l[close + 1..].split_whitespace().collect();
        if rest.len() > 12 {
            let ut: u64 = rest[11].parse().unwrap_or(0);
            let st: u64 = rest[12].parse().unwrap_or(0);
            ticks.insert(pid, ut + st);
        }
    }

    let mut procs = Vec::new();
    for l in sec("PS").into_iter().skip(1) {
        let mut rest = l;
        let mut f: Vec<&str> = Vec::with_capacity(9);
        for _ in 0..9 {
            let (t, r) = take_token(rest);
            f.push(t);
            rest = r;
        }
        let Ok(pid) = f[0].parse::<u32>() else { continue };
        procs.push(MonProc {
            pid,
            user: f[1].to_string(),
            pri: f[2].to_string(),
            ni: f[3].to_string(),
            virt: f[4].parse().unwrap_or(0),
            res: f[5].parse().unwrap_or(0),
            state: f[6].to_string(),
            mem: f[7].parse().unwrap_or(0.0),
            threads: f[8].parse().unwrap_or(1),
            ticks: ticks.get(&pid).copied().unwrap_or(0),
            cmd: rest.trim().to_string(),
        });
    }

    Ok(Snapshot { cpu, mem, load, uptime, hz, procs })
}

#[tauri::command]
pub async fn kill_process(
    state: State<'_, AppState>,
    id: String,
    pid: u32,
    signal: String,
    sudo: bool,
) -> Res<()> {
    if !["TERM", "KILL", "HUP", "INT", "STOP", "CONT", "USR1", "USR2"].contains(&signal.as_str()) {
        return Err("Unsupported signal".into());
    }
    if pid <= 1 {
        return Err("Refusing to signal PID 0/1".into());
    }
    conn(&state, &id)?
        .run_ok(&format!("kill -{signal} {pid}"), sudo)
        .await
        .map(|_| ())
}

/// The only page the app opens in the browser for itself: where releases are published.
const RELEASES_URL: &str = "https://github.com/ritechoice23/edgepane/releases/latest";

/// Open the releases page in the default browser (for installing by hand when an in-app update cannot finish).
#[tauri::command]
pub fn open_release_page(app: tauri::AppHandle) -> Res<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(RELEASES_URL, None::<&str>).map_err(|e| e.to_string())
}

/// Whether this install can replace itself. On Linux only an AppImage can; a .deb or .rpm belongs to the package manager.
#[tauri::command]
pub fn self_update_supported() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("APPIMAGE").is_some()
}

/// Start the freshly installed version. Windows' installer does this itself; macOS and Linux leave the old process running.
#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) {
    app.restart()
}
