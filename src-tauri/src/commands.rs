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
        }
    }

    pub(crate) fn req_of(&self, id: &str) -> Option<ConnectReq> {
        self.reqs.lock().unwrap().get(id).cloned()
    }

    pub(crate) fn known(&self) -> Arc<KnownHosts> {
        self.known.clone()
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

// ------------------------------------------------------------------ session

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
    Ok(ConnectReq { host: p.host, port: p.port, user: p.user, auth, sudo_password, accept_fingerprint: None, jump_id: None, jump })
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
    let req = ConnectReq { host: p.host, port: p.port, user: p.user, auth, sudo_password, accept_fingerprint, jump_id: None, jump };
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
    let mut remember = req.clone();
    remember.accept_fingerprint = None;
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
    state.conns.lock().unwrap().insert(id.clone(), Arc::new(conn));
    state.meta.lock().unwrap().insert(id.clone(), ConnMeta { key: key.clone(), label });
    state.reqs.lock().unwrap().insert(id.clone(), remember);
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

// -------------------------------------------------------------------- files

#[derive(Serialize)]
pub struct Entry {
    name: String,
    is_dir: bool,
    is_link: bool,
    size: u64,
    mtime: i64,
    mode: String,
    owner: String,
    group: String,
}

#[derive(Serialize)]
pub struct Listing {
    path: String,
    entries: Vec<Entry>,
}

#[tauri::command]
pub async fn list_dir(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<Listing> {
    let c = conn(&state, &id)?;
    let target = if path.is_empty() { "\"$HOME\"".to_string() } else { sq(&path) };
    // Canonical path on the first line, then NUL-separated GNU find records.
    let cmd = format!(
        "cd -- {target} && pwd -P && find . -mindepth 1 -maxdepth 1 -printf '%y%Y\\t%s\\t%T@\\t%m\\t%u\\t%g\\t%f\\0'"
    );
    let out = c.run_ok(&cmd, sudo).await?;
    let (cwd, rest) = out.split_once('\n').unwrap_or((out.as_str(), ""));
    let mut entries: Vec<Entry> = rest
        .split('\0')
        .filter(|r| !r.is_empty())
        .filter_map(|r| {
            let f: Vec<&str> = r.splitn(7, '\t').collect();
            if f.len() < 7 {
                return None;
            }
            let ty = f[0].as_bytes();
            let is_link = ty.first() == Some(&b'l');
            let eff = if is_link { ty.get(1) } else { ty.first() };
            Some(Entry {
                name: f[6].to_string(),
                is_dir: eff == Some(&b'd'),
                is_link,
                size: f[1].parse().unwrap_or(0),
                mtime: f[2].parse::<f64>().unwrap_or(0.0) as i64,
                mode: f[3].to_string(),
                owner: f[4].to_string(),
                group: f[5].to_string(),
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(Listing { path: cwd.to_string(), entries })
}

const MAX_EDIT_BYTES: usize = 2 * 1024 * 1024;

#[tauri::command]
pub async fn read_text(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<String> {
    let c = conn(&state, &id)?;
    let o = c
        .run(
            &format!("head -c {} -- {}", MAX_EDIT_BYTES + 1, sq(&path)),
            sudo,
            None,
        )
        .await?;
    if o.code != Some(0) {
        return Err(o.stderr.trim().to_string());
    }
    if o.stdout.len() > MAX_EDIT_BYTES {
        return Err("File is larger than 2 MB; download it instead".into());
    }
    if o.stdout.contains('\u{FFFD}') || o.stdout.contains('\0') {
        return Err("This looks like a binary file; download it instead".into());
    }
    Ok(o.stdout)
}

#[tauri::command]
pub async fn write_text(
    state: State<'_, AppState>,
    id: String,
    path: String,
    content: String,
    sudo: bool,
) -> Res<()> {
    let c = conn(&state, &id)?;
    // Keep the version being replaced so the edit can be reviewed and undone.
    store::capture(&state, &id, "file", &path, &format!("cat -- {}", sq(&path)), sudo, "before edit").await;
    let o = c
        .run(&crate::ssh::atomic_write_script(&path), sudo, Some(content.into_bytes()))
        .await?;
    if o.code == Some(0) {
        Ok(())
    } else {
        Err(o.stderr.trim().to_string())
    }
}

#[tauri::command]
pub async fn make_dir(state: State<'_, AppState>, id: String, path: String, sudo: bool) -> Res<()> {
    conn(&state, &id)?
        .run_ok(&format!("mkdir -p -- {}", sq(&path)), sudo)
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn delete_path(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<()> {
    guard_path(&path)?;
    conn(&state, &id)?
        .run_ok(&format!("rm -rf -- {}", sq(&path)), sudo)
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn rename_path(
    state: State<'_, AppState>,
    id: String,
    from: String,
    to: String,
    sudo: bool,
) -> Res<()> {
    guard_path(&from)?;
    conn(&state, &id)?
        .run_ok(&format!("mv -- {} {}", sq(&from), sq(&to)), sudo)
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn upload(
    state: State<'_, AppState>,
    id: String,
    local: String,
    remote: String,
    sudo: bool,
) -> Res<()> {
    conn(&state, &id)?.upload(&local, &remote, sudo).await
}

#[tauri::command]
pub async fn download(
    state: State<'_, AppState>,
    id: String,
    remote: String,
    local: String,
    sudo: bool,
) -> Res<()> {
    conn(&state, &id)?.download(&remote, &local, sudo).await
}

// ----------------------------------------------------------------- services

#[derive(Serialize)]
pub struct Service {
    unit: String,
    active: String,
    sub: String,
    enabled: String,
    description: String,
}

#[tauri::command]
pub async fn services_list(state: State<'_, AppState>, id: String) -> Res<Vec<Service>> {
    let c = conn(&state, &id)?;
    let out = c
        .run_ok(
            "systemctl list-units --type=service --all --no-legend --no-pager --plain; echo '@@@'; systemctl list-unit-files --type=service --no-legend --no-pager",
            false,
        )
        .await?;
    let (units, files) = out.split_once("@@@").unwrap_or((out.as_str(), ""));
    let enabled: HashMap<&str, &str> = files
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?, it.next()?))
        })
        .collect();
    let mut list: Vec<Service> = units
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let unit = it.next()?;
            let load = it.next()?;
            let active = it.next()?;
            let sub = it.next()?;
            if load == "not-found" {
                return None;
            }
            Some(Service {
                unit: unit.to_string(),
                active: active.to_string(),
                sub: sub.to_string(),
                enabled: enabled.get(unit).copied().unwrap_or("").to_string(),
                description: it.collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    list.sort_by(|a, b| a.unit.cmp(&b.unit));
    Ok(list)
}

#[tauri::command]
pub async fn service_action(
    state: State<'_, AppState>,
    id: String,
    unit: String,
    action: String,
) -> Res<()> {
    if !safe_name(&unit)
        || !["start", "stop", "restart", "reload", "enable", "disable"].contains(&action.as_str())
    {
        return Err("Invalid service or action".into());
    }
    conn(&state, &id)?
        .run_ok(&format!("systemctl {action} {}", sq(&unit)), true)
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn service_logs(state: State<'_, AppState>, id: String, unit: String) -> Res<String> {
    if !safe_name(&unit) {
        return Err("Invalid service".into());
    }
    let c = conn(&state, &id)?;
    let cmd = format!("journalctl -u {} -n 300 --no-pager 2>&1", sq(&unit));
    let plain = c.run(&cmd, false, None).await?;
    if plain.stdout.trim().is_empty() || plain.stdout.contains("not seeing messages") {
        let o = c.run(&cmd, true, None).await?;
        if !o.stdout.trim().is_empty() {
            return Ok(o.stdout);
        }
    }
    Ok(plain.stdout)
}

// ----------------------------------------------------------------- packages

// The package list lives in catalog.json (embedded below; a copy in the data folder overrides it).
const BUILTIN_CATALOG: &str = include_str!("../catalog.json");

fn pm_index(pm: &str) -> Option<usize> {
    match pm {
        "apt-get" => Some(0),
        "dnf" | "yum" => Some(1),
        "pacman" => Some(2),
        "apk" => Some(3),
        "zypper" => Some(4),
        _ => None,
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Pkgs {
    apt: String,
    dnf: String,
    pacman: String,
    apk: String,
    zypper: String,
}

impl Pkgs {
    fn get(&self, idx: usize) -> &str {
        [&self.apt, &self.dnf, &self.pacman, &self.apk, &self.zypper][idx]
    }
}

#[derive(Deserialize, Clone)]
struct VariantDef {
    label: String,
    #[serde(default)]
    pkgs: Pkgs,
}

#[derive(Deserialize, Clone)]
struct AppDef {
    id: String,
    label: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    cat: String,
    /// Id of the app this is an add-on of (PHP extensions); shown inside that app, not as its own card.
    #[serde(default)]
    parent: String,
    #[serde(default)]
    pkgs: Pkgs,
    /// Installable versions of the same software (PHP 8.1, 8.2, ...), each with its own package.
    #[serde(default)]
    variants: Vec<VariantDef>,
}

#[derive(Deserialize)]
struct CatalogFile {
    #[serde(default)]
    revision: String,
    apps: Vec<AppDef>,
}

/// Package names end up in shell scripts, so a catalog is only accepted when every name is a plain
/// package name. Anything else (a typo, or something hostile in a hand-edited file) rejects the file.
fn catalog_valid(f: &CatalogFile) -> bool {
    let ok = |p: &Pkgs| [&p.apt, &p.dnf, &p.pacman, &p.apk, &p.zypper].iter().all(|n| n.is_empty() || safe_name(n));
    !f.apps.is_empty() && f.apps.iter().all(|a| !a.id.is_empty() && ok(&a.pkgs) && a.variants.iter().all(|v| ok(&v.pkgs)))
}

/// The package list: `catalog.json` in the data folder when it is present and valid, else the built-in one.
fn load_catalog(root: &std::path::Path) -> (CatalogFile, &'static str) {
    if let Ok(text) = std::fs::read_to_string(root.join("catalog.json")) {
        if let Ok(f) = serde_json::from_str::<CatalogFile>(&text) {
            if catalog_valid(&f) {
                return (f, "custom");
            }
        }
    }
    (serde_json::from_str(BUILTIN_CATALOG).expect("built-in catalog.json is valid"), "built-in")
}

#[derive(Serialize)]
pub struct VariantInfo {
    label: String,
    package: String,
    installed: bool,
    version: Option<String>,
    /// offered by the configured repositories
    available: bool,
}

#[derive(Serialize)]
pub struct AppInfo {
    id: String,
    label: String,
    desc: String,
    package: String,
    cat: String,
    parent: String,
    installed: bool,
    /// Version of the installed package, when installed.
    version: Option<String>,
    variants: Vec<VariantInfo>,
}

#[derive(Serialize)]
pub struct Catalog {
    pm: String,
    /// "built-in", or "custom" when a catalog.json in the data folder is in use
    source: String,
    revision: String,
    apps: Vec<AppInfo>,
}

#[tauri::command]
pub async fn apps_catalog(state: State<'_, AppState>, id: String) -> Res<Catalog> {
    let c = conn(&state, &id)?;
    let pm = c
        .run_ok(
            "for p in apt-get dnf yum pacman apk zypper; do command -v $p >/dev/null 2>&1 && { echo $p; break; }; done",
            false,
        )
        .await?
        .trim()
        .to_string();
    let idx = pm_index(&pm).ok_or("No supported package manager found (apt, dnf, yum, pacman, apk, zypper)")?;
    let (file, source) = load_catalog(&state.store.root());

    // Per package manager: is it installed, what version, and is it offered by the repositories.
    let (test, ver, avail) = match idx {
        0 => (
            "dpkg-query -W -f='${Status}' \"$p\" 2>/dev/null | grep -q 'install ok installed'",
            "dpkg-query -W -f='${Version}' \"$p\" 2>/dev/null",
            "apt-cache show \"$p\" >/dev/null 2>&1",
        ),
        1 => (
            "rpm -q \"$p\" >/dev/null 2>&1",
            "rpm -q --qf '%{VERSION}-%{RELEASE}' \"$p\" 2>/dev/null",
            "dnf -q list --available \"$p\" >/dev/null 2>&1 || dnf -q list --installed \"$p\" >/dev/null 2>&1",
        ),
        2 => (
            "pacman -Qq \"$p\" >/dev/null 2>&1",
            "pacman -Q \"$p\" 2>/dev/null | cut -d' ' -f2",
            "pacman -Si \"$p\" >/dev/null 2>&1",
        ),
        3 => (
            "apk info -e \"$p\" >/dev/null 2>&1",
            "apk list -I \"$p\" 2>/dev/null | head -1 | cut -d' ' -f1 | sed \"s/^$p-//\"",
            "apk search -e \"$p\" 2>/dev/null | grep -q .",
        ),
        _ => (
            "rpm -q \"$p\" >/dev/null 2>&1",
            "rpm -q --qf '%{VERSION}-%{RELEASE}' \"$p\" 2>/dev/null",
            "true",
        ),
    };
    let mut names: Vec<&str> = Vec::new();
    let mut variant_names: Vec<&str> = Vec::new();
    for a in &file.apps {
        if !a.pkgs.get(idx).is_empty() {
            names.push(a.pkgs.get(idx));
        }
        for v in &a.variants {
            if !v.pkgs.get(idx).is_empty() {
                names.push(v.pkgs.get(idx));
                variant_names.push(v.pkgs.get(idx));
            }
        }
    }
    names.sort_unstable();
    names.dedup();
    variant_names.sort_unstable();
    variant_names.dedup();
    // The trailing `true`s matter: a for loop exits with its last command's status, so without them a
    // final package that is not installed makes the whole check "fail" and nothing shows as installed.
    let mut script = format!("for p in {}; do if {}; then echo \"I|$p|$({})\"; fi; done; true", names.join(" "), test, ver);
    if !variant_names.is_empty() {
        script += &format!("\nfor p in {}; do if {}; then echo \"A|$p\"; fi; done; true", variant_names.join(" "), avail);
    }
    let out = c.run_ok(&script, false).await.unwrap_or_default();
    let mut installed: std::collections::HashMap<&str, &str> = Default::default();
    let mut available: std::collections::HashSet<&str> = Default::default();
    for l in out.lines() {
        let mut it = l.splitn(3, '|');
        match (it.next(), it.next(), it.next()) {
            (Some("I"), Some(p), v) => {
                installed.insert(p, v.unwrap_or("").trim());
            }
            (Some("A"), Some(p), _) => {
                available.insert(p);
            }
            _ => {}
        }
    }
    let ver_of = |p: &str| installed.get(p).filter(|v| !v.is_empty()).map(|v| v.to_string());

    let apps = file
        .apps
        .iter()
        .filter_map(|a| {
            let variants: Vec<VariantInfo> = a
                .variants
                .iter()
                .filter(|v| !v.pkgs.get(idx).is_empty())
                .map(|v| {
                    let p = v.pkgs.get(idx);
                    VariantInfo {
                        label: v.label.clone(),
                        package: p.into(),
                        installed: installed.contains_key(p),
                        version: ver_of(p),
                        available: installed.contains_key(p) || available.contains(p),
                    }
                })
                .collect();
            let default = a.pkgs.get(idx);
            // Listed when this package manager has a package for it, or for one of its versions.
            if default.is_empty() && variants.is_empty() {
                return None;
            }
            let installed_any = installed.contains_key(default) || variants.iter().any(|v| v.installed);
            let version = ver_of(default).or_else(|| variants.iter().find(|v| v.installed).and_then(|v| v.version.clone()));
            Some(AppInfo {
                id: a.id.clone(),
                label: a.label.clone(),
                desc: a.desc.clone(),
                cat: a.cat.clone(),
                parent: a.parent.clone(),
                package: default.into(),
                installed: installed_any,
                version,
                variants,
            })
        })
        .collect();
    Ok(Catalog { pm, source: source.into(), revision: file.revision, apps })
}

#[tauri::command]
pub async fn app_install(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    job: String,
    pm: String,
    packages: Vec<String>,
) -> Res<()> {
    if packages.is_empty() || !packages.iter().all(|p| safe_name(p)) {
        return Err("Invalid package name".into());
    }
    let idx = pm_index(&pm).ok_or("Unsupported package manager")?;
    let pk = packages.iter().map(|p| sq(p)).collect::<Vec<_>>().join(" ");
    let cmd = match idx {
        0 => format!("export DEBIAN_FRONTEND=noninteractive; apt-get update -y && apt-get install -y {pk}"),
        1 => format!("{pm} install -y {pk}"),
        2 => format!("pacman -Sy --noconfirm {pk}"),
        3 => format!("apk add {pk}"),
        _ => format!("zypper --non-interactive install {pk}"),
    };
    let c = conn(&state, &id)?;
    tokio::spawn(async move { c.run_job(&app, &job, &cmd, true).await });
    Ok(())
}

#[tauri::command]
pub async fn app_remove(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    job: String,
    pm: String,
    packages: Vec<String>,
) -> Res<()> {
    if packages.is_empty() || !packages.iter().all(|p| safe_name(p)) {
        return Err("Invalid package name".into());
    }
    let idx = pm_index(&pm).ok_or("Unsupported package manager")?;
    let pk = packages.iter().map(|p| sq(p)).collect::<Vec<_>>().join(" ");
    let cmd = match idx {
        0 => format!("export DEBIAN_FRONTEND=noninteractive; apt-get remove -y {pk} && apt-get autoremove -y"),
        1 => format!("{pm} remove -y {pk}"),
        2 => format!("pacman -Rs --noconfirm {pk}"),
        3 => format!("apk del {pk}"),
        _ => format!("zypper --non-interactive remove {pk}"),
    };
    let c = conn(&state, &id)?;
    tokio::spawn(async move { c.run_job(&app, &job, &cmd, true).await });
    Ok(())
}

// -------------------------------------------------------------------- shell

#[tauri::command]
pub async fn shell_open(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    term: String,
    cols: u32,
    rows: u32,
) -> Res<()> {
    conn(&state, &id)?.open_shell(app, term, cols, rows).await
}

#[tauri::command]
pub fn shell_input(state: State<'_, AppState>, id: String, term: String, data: String) -> Res<()> {
    conn(&state, &id)?.shell_send(&term, ShellCmd::Input(data.into_bytes()));
    Ok(())
}

#[tauri::command]
pub fn shell_resize(
    state: State<'_, AppState>,
    id: String,
    term: String,
    cols: u32,
    rows: u32,
) -> Res<()> {
    conn(&state, &id)?.shell_send(&term, ShellCmd::Resize(cols, rows));
    Ok(())
}

#[tauri::command]
pub fn shell_close(state: State<'_, AppState>, id: String, term: String) -> Res<()> {
    conn(&state, &id)?.shell_send(&term, ShellCmd::Close);
    Ok(())
}

// ----------------------------------------------------------------- profiles

/// A saved server. No secrets: those are in the vault, keyed by `id`.
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    /// "password", "key" or "agent"
    pub(crate) auth: String,
    pub(crate) key_path: Option<String>,
    /// id of another saved server to connect through (a bastion)
    #[serde(default)]
    pub(crate) jump: Option<String>,
    /// what we last learned about the server (os, ip, ...)
    #[serde(default)]
    pub(crate) meta: Option<serde_json::Value>,
}

fn servers_path(state: &AppState) -> PathBuf {
    state.store.root().join("servers.json")
}

pub(crate) fn read_profiles(state: &AppState) -> Vec<Profile> {
    let text = std::fs::read_to_string(servers_path(state)).or_else(|_| std::fs::read_to_string(&state.legacy_profiles));
    let Ok(text) = text else { return Vec::new() };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    // servers.json is {"v":1,"servers":[..]}; the older profiles.json was a bare array
    let list = if v.is_array() { v } else { v["servers"].clone() };
    serde_json::from_value(list).unwrap_or_default()
}

pub(crate) fn write_profiles(state: &AppState, list: &[Profile]) -> Res<()> {
    let path = servers_path(state);
    let body = serde_json::to_string_pretty(&serde_json::json!({ "v": 1, "servers": list })).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn profiles_list(state: State<'_, AppState>) -> Vec<Profile> {
    read_profiles(&state)
}

#[tauri::command]
pub fn profile_save(state: State<'_, AppState>, mut profile: Profile) -> Res<()> {
    let _g = state.profiles_io.lock().unwrap();
    let mut list = read_profiles(&state);
    match list.iter_mut().find(|p| p.id == profile.id) {
        Some(p) => {
            if profile.meta.is_none() {
                profile.meta = p.meta.take();
            }
            *p = profile;
        }
        None => list.push(profile),
    }
    write_profiles(&state, &list)
}

#[tauri::command]
pub fn profile_meta(state: State<'_, AppState>, id: String, meta: serde_json::Value) -> Res<()> {
    let _g = state.profiles_io.lock().unwrap();
    let mut list = read_profiles(&state);
    if let Some(p) = list.iter_mut().find(|p| p.id == id) {
        p.meta = Some(meta);
        write_profiles(&state, &list)?;
    }
    Ok(())
}

/// Forget a server and everything saved for it (including its vault entry).
#[tauri::command]
pub fn profile_delete(state: State<'_, AppState>, id: String) -> Res<()> {
    let _g = state.profiles_io.lock().unwrap();
    let mut list = read_profiles(&state);
    list.retain(|p| p.id != id);
    // servers that went through the forgotten one connect directly again instead of failing
    for p in list.iter_mut().filter(|p| p.jump.as_deref() == Some(id.as_str())) {
        p.jump = None;
    }
    write_profiles(&state, &list)?;
    let _ = state.vault.remove(&id);
    Ok(())
}

#[cfg(test)]
mod catalog_tests {
    use super::*;

    #[test]
    fn builtin_catalog_is_valid_and_has_variants() {
        let f: CatalogFile = serde_json::from_str(BUILTIN_CATALOG).unwrap();
        assert!(catalog_valid(&f));
        let php = f.apps.iter().find(|a| a.id == "php").unwrap();
        assert!(php.variants.iter().any(|v| v.pkgs.get(0) == "php8.3-fpm"));
    }

    #[test]
    fn catalog_with_unsafe_package_name_is_rejected() {
        let f: CatalogFile = serde_json::from_str(r#"{"apps":[{"id":"x","label":"X","pkgs":{"apt":"git; rm -rf /"}}]}"#).unwrap();
        assert!(!catalog_valid(&f));
        let g: CatalogFile = serde_json::from_str(r#"{"apps":[{"id":"x","label":"X","variants":[{"label":"v","pkgs":{"dnf":"$(id)"}}]}]}"#).unwrap();
        assert!(!catalog_valid(&g));
    }
}

/// The only page the app opens in the browser for itself: where releases are published.
const RELEASES_URL: &str = "https://github.com/ritechoice23/edgepane/releases/latest";

/// Open the releases page in the default browser (for installing by hand when an in-app update cannot finish).
#[tauri::command]
pub fn open_release_page(app: tauri::AppHandle) -> Res<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(RELEASES_URL, None::<&str>).map_err(|e| e.to_string())
}
