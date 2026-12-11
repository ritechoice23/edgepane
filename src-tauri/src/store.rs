//! Local data folder: audit log, config snapshots, drift baselines and preferences.
//!
//! Everything lives under one folder (default `~/EdgePane`, changeable in Preferences) as plain
//! JSON Lines / text so it can be read, backed up or synced without this app.
//!
//! ```text
//! <root>/manifest.json            folder id + format version (lets another machine recognise this folder)
//! <root>/servers.json             saved servers (no secrets)
//! <root>/vault.edgevault          encrypted passwords / keys / passphrases (see vault.rs)
//! <root>/known_hosts.json         trusted server fingerprints
//! <root>/settings.json            preferences
//! <root>/audit/YYYY-MM.edgelog     one JSON object per line (JSON Lines), one line per action, append-only
//! <root>/snapshots/<server>/      index.edgelog + <id>.snap (previous versions of edited config)
//! <root>/state/<server>/<ts>.json     drift fingerprints
//! <root>/exports/                 CSV / JSON exports
//! ```

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::commands::{conn, AppState, Res};

const MARKER: &str = ".edgepane";
const SUBDIRS: [&str; 6] = ["audit", "snapshots", "state", "exports", "queries", "history"];
/// Files directly under the root that belong to the data folder (moved with it).
const ROOT_FILES: [&str; 12] = ["settings.json", "README.txt", MARKER, "manifest.json", "servers.json", "known_hosts.json", "vault.edgevault", "vault.edgevault.bak", "tunnels.json", "alert_rules.json", "backups.json", "fleet.json"];
const SNAP_MAX_BYTES: usize = 1_000_000;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Days since 1970-01-01 → (year, month, day). Howard Hinnant's civil-from-days.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn ym(ts: i64) -> String {
    let (y, m, _) = civil(ts.div_euclid(86_400));
    format!("{y:04}-{m:02}")
}

pub fn ymd(ts: i64) -> String {
    let (y, m, d) = civil(ts.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// FNV-1a: only used for change detection and ids, never for security.
pub fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3))
}

pub fn server_key(user: &str, host: &str, port: u16) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect::<String>();
    format!("{}@{}_{}", clean(user), clean(&host.to_lowercase()), port)
}

#[derive(Clone)]
pub struct ConnMeta {
    pub key: String,
    pub label: String,
}

// -------------------------------------------------------------------- prefs

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Prefs {
    /// keep audit entries this many days (0 = forever)
    pub audit_days: u32,
    /// previous versions kept per file
    pub snapshot_keep: u32,
    /// check the connected servers in the background (alerts and live charts)
    pub sampling: bool,
    pub sample_secs: u32,
    pub disk_pct: u32,
    pub mem_pct: u32,
    pub load_per_cpu: f64,
    pub notify: bool,
    /// lock the credential vault after this many idle minutes (0 = never)
    pub vault_lock_mins: u32,
    /// keep the CPU, memory, disk and network samples in the data folder this many days (0 = this run only)
    pub history_days: u32,
    /// warn when the disk is predicted to be full within this many days (0 = off)
    pub forecast_days: u32,
    /// warn when failed SSH sign-ins in the last hour reach this many (0 = off)
    pub fail_logins: u32,
    /// remind about a pending restart once it has waited this many days (0 = off)
    pub reboot_days: u32,
    /// no pop-up messages for warnings between `quiet_from` and `quiet_to` (hours 0-23, this computer's clock)
    pub quiet: bool,
    pub quiet_from: u32,
    pub quiet_to: u32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            audit_days: 365,
            snapshot_keep: 30,
            sampling: true,
            sample_secs: 30,
            disk_pct: 90,
            mem_pct: 92,
            load_per_cpu: 2.0,
            notify: true,
            vault_lock_mins: 30,
            history_days: 7,
            forecast_days: 7,
            fail_logins: 50,
            reboot_days: 3,
            quiet: false,
            quiet_from: 22,
            quiet_to: 7,
        }
    }
}

// -------------------------------------------------------------------- store

pub struct Store {
    pointer: PathBuf,
    root: RwLock<PathBuf>,
    prefs: RwLock<Prefs>,
    /// serialises appends and index rewrites
    io: Mutex<()>,
    default_root: PathBuf,
}

impl Store {
    pub fn new(app_dir: &Path, home: &Path) -> Self {
        let default_root = home.join("EdgePane");
        let pointer = app_dir.join("location.json");
        let root = fs::read_to_string(&pointer)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v["dir"].as_str().map(PathBuf::from))
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| default_root.clone());
        let store = Self { pointer, root: RwLock::new(root.clone()), prefs: RwLock::new(Prefs::default()), io: Mutex::new(()), default_root };
        // An unreachable custom folder (unplugged drive) must not stop the app from starting.
        if init_layout(&root).is_err() {
            *store.root.write().unwrap() = store.default_root.clone();
            let _ = init_layout(&store.default_root);
        }
        let p = store.read_prefs();
        *store.prefs.write().unwrap() = p;
        store
    }

    pub fn root(&self) -> PathBuf {
        self.root.read().unwrap().clone()
    }

    pub fn prefs(&self) -> Prefs {
        self.prefs.read().unwrap().clone()
    }

    fn read_prefs(&self) -> Prefs {
        fs::read_to_string(self.root().join("settings.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// `<root>/<kind>/<server>` (created on demand).
    pub fn dir(&self, kind: &str, server: &str) -> PathBuf {
        let d = self.root().join(kind).join(server);
        let _ = fs::create_dir_all(&d);
        d
    }

    pub fn append(&self, path: &Path, line: &str) -> std::io::Result<()> {
        let _g = self.io.lock().unwrap();
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        let mut f = fs::OpenOptions::new().create(true).append(true).open(path)?;
        f.write_all(line.as_bytes())?;
        f.write_all(b"\n")
    }

    // ----------------------------------------------------------------- audit

    pub fn audit(&self, a: &Audit) {
        if let Ok(line) = serde_json::to_string(a) {
            let _ = self.append(&self.root().join("audit").join(format!("{}.edgelog", ym(a.ts))), &line);
        }
    }

    pub fn audit_query(&self, q: &AuditQuery) -> Vec<Audit> {
        let dir = self.root().join("audit");
        let mut months: Vec<String> = fs::read_dir(&dir)
            .map(|rd| rd.filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".edgelog").map(String::from)).collect())
            .unwrap_or_default();
        months.sort_unstable_by(|a, b| b.cmp(a));
        let (lo, hi) = (q.since.map(ym), q.until.map(ym));
        let text = q.text.as_deref().map(str::to_lowercase).filter(|t| !t.is_empty());
        let limit = if q.limit == 0 { 500 } else { q.limit.min(20_000) };
        let mut out = Vec::new();
        'files: for m in months {
            if lo.as_ref().is_some_and(|l| m < *l) || hi.as_ref().is_some_and(|h| m > *h) {
                continue;
            }
            let Ok(body) = fs::read_to_string(dir.join(format!("{m}.edgelog"))) else { continue };
            for line in body.lines().rev() {
                let Ok(a) = serde_json::from_str::<Audit>(line) else { continue };
                if q.since.is_some_and(|s| a.ts < s) || q.until.is_some_and(|u| a.ts > u) {
                    continue;
                }
                if q.server.as_deref().is_some_and(|s| !s.is_empty() && s != a.server)
                    || q.category.as_deref().is_some_and(|c| !c.is_empty() && c != a.category)
                    || q.source.as_deref().is_some_and(|c| !c.is_empty() && c != a.source)
                {
                    continue;
                }
                if let Some(t) = &text {
                    if !format!("{} {} {} {}", a.action, a.target, a.detail, a.label).to_lowercase().contains(t) {
                        continue;
                    }
                }
                out.push(a);
                if out.len() >= limit {
                    break 'files;
                }
            }
        }
        out
    }

    // ------------------------------------------------------------- snapshots

    fn snap_index(&self, server: &str) -> Vec<Snap> {
        fs::read_to_string(self.dir("snapshots", server).join("index.edgelog"))
            .map(|b| b.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
            .unwrap_or_default()
    }

    /// Store `content` as a previous version unless it equals the newest one for that path.
    pub fn snap_put(&self, server: &str, kind: &str, path: &str, content: &str, reason: &str, sudo: bool) -> Option<String> {
        if content.len() > SNAP_MAX_BYTES {
            return None;
        }
        let hash = format!("{:016x}", fnv(content.as_bytes()));
        let dir = self.dir("snapshots", server);
        let mut all = self.snap_index(server);
        if let Some(last) = all.iter().rev().find(|s| s.kind == kind && s.path == path) {
            if last.hash == hash {
                return Some(last.id.clone());
            }
        }
        let ts = now();
        let id = format!("{ts}-{}", &hash[..8]);
        let _g = self.io.lock().unwrap();
        fs::write(dir.join(format!("{id}.snap")), content).ok()?;
        let snap = Snap { id: id.clone(), ts, server: server.into(), kind: kind.into(), path: path.into(), bytes: content.len(), reason: reason.into(), hash, sudo };
        all.push(snap);
        // Keep only the newest N per (kind, path).
        let keep = self.prefs().snapshot_keep.max(1) as usize;
        let mut seen: HashMap<(String, String), usize> = HashMap::new();
        let mut drop_ids = Vec::new();
        for s in all.iter().rev() {
            let n = seen.entry((s.kind.clone(), s.path.clone())).or_insert(0);
            *n += 1;
            if *n > keep {
                drop_ids.push(s.id.clone());
            }
        }
        if !drop_ids.is_empty() {
            all.retain(|s| !drop_ids.contains(&s.id));
            for d in &drop_ids {
                let _ = fs::remove_file(dir.join(format!("{d}.snap")));
            }
            let body: String = all.iter().filter_map(|s| serde_json::to_string(s).ok()).map(|l| l + "\n").collect();
            let _ = fs::write(dir.join("index.edgelog"), body);
        } else if let Ok(line) = serde_json::to_string(all.last().unwrap()) {
            let mut f = fs::OpenOptions::new().create(true).append(true).open(dir.join("index.edgelog")).ok()?;
            let _ = writeln!(f, "{line}");
        }
        Some(id)
    }

    pub fn snap_text(&self, server: &str, id: &str) -> Option<String> {
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return None;
        }
        fs::read_to_string(self.dir("snapshots", server).join(format!("{id}.snap"))).ok()
    }

    /// Delete audit months past retention, and trim old drift baselines.
    pub fn prune(&self) {
        let p = self.prefs();
        let root = self.root();
        let cutoff = |days: u32| now() - days as i64 * 86_400;
        if p.audit_days > 0 {
            let keep_from = ym(cutoff(p.audit_days));
            for e in fs::read_dir(root.join("audit")).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.strip_suffix(".edgelog").is_some_and(|m| m < keep_from.as_str()) {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        // history day files past retention (a day is one `YYYY-MM-DD.edgelog` file per server)
        let keep_day = ymd(cutoff(p.history_days));
        for srv in fs::read_dir(root.join("history")).into_iter().flatten().flatten() {
            for f in fs::read_dir(srv.path()).into_iter().flatten().flatten() {
                let n = f.file_name().to_string_lossy().to_string();
                if n.strip_suffix(".edgelog").is_some_and(|d| d < keep_day.as_str()) {
                    let _ = fs::remove_file(f.path());
                }
            }
        }
        for srv in fs::read_dir(root.join("state")).into_iter().flatten().flatten() {
            let mut files: Vec<_> = fs::read_dir(srv.path()).into_iter().flatten().flatten().map(|e| e.path()).collect();
            files.sort();
            let extra = files.len().saturating_sub(60);
            for f in files.into_iter().take(extra) {
                let _ = fs::remove_file(f);
            }
        }
    }
}

fn init_layout(root: &Path) -> std::io::Result<()> {
    fs::create_dir_all(root)?;
    for d in SUBDIRS {
        fs::create_dir_all(root.join(d))?;
    }
    let manifest = root.join("manifest.json");
    if !manifest.exists() {
        let id: String = {
            let mut b = [0u8; 8];
            let _ = getrandom::fill(&mut b);
            b.iter().map(|x| format!("{x:02x}")).collect()
        };
        let _ = fs::write(manifest, serde_json::json!({ "app": "edgepane", "format": 1, "folderId": id, "created": now() }).to_string());
    }
    let marker = root.join(MARKER);
    if !marker.exists() {
        fs::write(marker, "")?;
        let _ = fs::write(
            root.join("README.txt"),
            "EdgePane data folder.\n\naudit/      every action taken through EdgePane (.edgelog = JSON Lines: one JSON object per line, field v = schema version)\nsnapshots/  previous versions of config files you edited\nhistory/    CPU, memory, disk and network samples\nstate/      server fingerprints used to detect changes\nexports/    exports you created\nsettings.json  preferences\n\nSafe to back up or sync. Do not store secrets here: passwords are never written to this folder.\n",
        );
    }
    Ok(())
}

fn dir_usage(root: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => stack.push(e.path()),
                Ok(m) => {
                    bytes += m.len();
                    files += 1;
                }
                _ => {}
            }
        }
    }
    (bytes, files)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let dest = to.join(e.file_name());
        if e.metadata()?.is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else if !dest.exists() {
            fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------- types

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Audit {
    /// schema version of this record
    pub v: u8,
    pub ts: i64,
    pub server: String,
    pub label: String,
    /// ui | terminal | agent | system
    pub source: String,
    pub category: String,
    pub action: String,
    pub target: String,
    pub ok: bool,
    pub detail: String,
    pub snap: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

impl Default for Audit {
    fn default() -> Self {
        Self { v: 1, ts: 0, server: String::new(), label: String::new(), source: "ui".into(), category: String::new(), action: String::new(), target: String::new(), ok: true, detail: String::new(), snap: None, request_id: None, client: None }
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AuditQuery {
    pub server: Option<String>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub category: Option<String>,
    pub source: Option<String>,
    pub text: Option<String>,
    pub limit: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Snap {
    pub id: String,
    pub ts: i64,
    pub server: String,
    /// file | cron | keys
    pub kind: String,
    pub path: String,
    pub bytes: usize,
    pub reason: String,
    pub hash: String,
    pub sudo: bool,
}

// -------------------------------------------------------- shared helpers

pub fn meta(state: &AppState, id: &str) -> ConnMeta {
    state.meta_of(id).unwrap_or(ConnMeta { key: "unknown".into(), label: "unknown".into() })
}

/// Record an action from Rust code (snapshots, agent calls, system events).
#[allow(clippy::too_many_arguments)]
pub fn audit_for(state: &AppState, conn_id: &str, source: &str, category: &str, action: &str, target: &str, ok: bool, detail: &str, snap: Option<String>) {
    let m = meta(state, conn_id);
    state.store.audit(&Audit { v: 1, ts: now(), server: m.key, label: m.label, source: source.into(), category: category.into(), action: action.into(), target: target.into(), ok, detail: detail.into(), snap, ..Audit::default() });
}

/// Read the current remote content (when it exists) and keep it as a previous version.
/// Returns the snapshot id so the audit entry can link to it.
pub async fn capture(state: &AppState, conn_id: &str, kind: &str, path: &str, read_cmd: &str, sudo: bool, reason: &str) -> Option<String> {
    let c = conn(state, conn_id).ok()?;
    let o = c.run(read_cmd, sudo, None).await.ok()?;
    if o.code != Some(0) {
        return None;
    }
    state.store.snap_put(&meta(state, conn_id).key, kind, path, &o.stdout, reason, sudo)
}

// ---------------------------------------------------------------- commands

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataInfo {
    path: String,
    default_path: String,
    custom: bool,
    bytes: u64,
    files: u64,
}

fn info(s: &Store) -> DataInfo {
    let root = s.root();
    let (bytes, files) = dir_usage(&root);
    DataInfo { path: root.to_string_lossy().into(), default_path: s.default_root.to_string_lossy().into(), custom: root != s.default_root, bytes, files }
}

#[tauri::command]
pub async fn data_dir_get(state: State<'_, AppState>) -> Res<DataInfo> {
    let s = &state.store;
    Ok(tokio::task::spawn_blocking({
        let root = s.root();
        let default_path = s.default_root.to_string_lossy().to_string();
        let custom = root != s.default_root;
        move || {
            let (bytes, files) = dir_usage(&root);
            DataInfo { path: root.to_string_lossy().into(), default_path, custom, bytes, files }
        }
    })
    .await
    .map_err(|e| e.to_string())?)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    /// already an EdgePane data folder (for example one copied from another computer)
    existing: bool,
    has_vault: bool,
    servers: usize,
}

/// Look at a folder before switching to it, so the UI can say what will happen.
#[tauri::command]
pub async fn data_dir_probe(path: String) -> Res<Probe> {
    let p = PathBuf::from(path.trim());
    let servers = fs::read_to_string(p.join("servers.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["servers"].as_array().map(|a| a.len()))
        .unwrap_or(0);
    Ok(Probe { existing: p.join(MARKER).exists(), has_vault: p.join("vault.edgevault").exists(), servers })
}

/// Point the app at a new data folder. An empty `path` restores the default.
#[tauri::command]
pub async fn data_dir_set(state: State<'_, AppState>, path: String, move_existing: bool) -> Res<DataInfo> {
    let s = &state.store;
    // The unlocked secrets belong to the old folder's vault.
    state.vault.lock();
    let old = s.root();
    let mut target = if path.trim().is_empty() { s.default_root.clone() } else { PathBuf::from(path.trim()) };
    if !target.is_absolute() {
        return Err("Choose an absolute folder path".into());
    }
    // Picking a folder that already holds other files: use a subfolder so nothing gets mixed in.
    if target.is_dir() && !target.join(MARKER).exists() && fs::read_dir(&target).map(|mut d| d.next().is_some()).unwrap_or(false) {
        target = target.join("EdgePane");
    }
    if target == old {
        return Ok(info(s));
    }
    {
        let _g = s.io.lock().unwrap();
        init_layout(&target).map_err(|e| format!("Cannot use that folder: {e}"))?;
        let probe = target.join(".write-test");
        fs::write(&probe, b"ok").map_err(|e| format!("Folder is not writable: {e}"))?;
        let _ = fs::remove_file(probe);
        if move_existing && old.exists() {
            copy_tree(&old, &target).map_err(|e| format!("Could not copy existing data: {e}"))?;
            for d in SUBDIRS.iter().copied().chain(ROOT_FILES) {
                let p = old.join(d);
                let _ = if p.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) };
            }
            let _ = fs::remove_dir(&old);
        }
        if target == s.default_root {
            let _ = fs::remove_file(&s.pointer);
        } else {
            fs::write(&s.pointer, serde_json::json!({ "dir": target }).to_string()).map_err(|e| e.to_string())?;
        }
        *s.root.write().unwrap() = target.clone();
    }
    let p = s.read_prefs();
    *s.prefs.write().unwrap() = p;
    // A folder brought from another machine may remember this device's key: unlock silently.
    state.vault.try_auto_unlock();
    Ok(info(s))
}

#[tauri::command]
pub async fn prefs_get(state: State<'_, AppState>) -> Res<Prefs> {
    Ok(state.store.prefs())
}

#[tauri::command]
pub async fn prefs_set(state: State<'_, AppState>, prefs: Prefs) -> Res<Prefs> {
    let mut p = prefs;
    p.sample_secs = p.sample_secs.clamp(10, 3600);
    p.disk_pct = p.disk_pct.clamp(50, 100);
    p.mem_pct = p.mem_pct.clamp(50, 100);
    p.load_per_cpu = p.load_per_cpu.clamp(0.5, 50.0);
    p.snapshot_keep = p.snapshot_keep.clamp(1, 500);
    p.vault_lock_mins = p.vault_lock_mins.min(1440);
    p.history_days = p.history_days.min(365);
    p.forecast_days = p.forecast_days.min(90);
    p.fail_logins = p.fail_logins.min(100_000);
    p.reboot_days = p.reboot_days.min(90);
    p.quiet_from = p.quiet_from.min(23);
    p.quiet_to = p.quiet_to.min(23);
    let body = serde_json::to_string_pretty(&p).map_err(|e| e.to_string())?;
    fs::write(state.store.root().join("settings.json"), body).map_err(|e| e.to_string())?;
    *state.store.prefs.write().unwrap() = p.clone();
    Ok(p)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditIn {
    source: String,
    category: String,
    action: String,
    target: String,
    ok: bool,
    detail: String,
}

#[tauri::command]
pub async fn audit_append(state: State<'_, AppState>, id: String, entry: AuditIn) -> Res<()> {
    let source = if ["ui", "terminal", "system"].contains(&entry.source.as_str()) { entry.source } else { "ui".into() };
    let clip = |s: String, n: usize| s.chars().take(n).collect::<String>();
    audit_for(&state, &id, &source, &clip(entry.category, 32), &clip(entry.action, 120), &clip(entry.target, 400), entry.ok, &clip(entry.detail, 600), None);
    Ok(())
}

#[tauri::command]
pub async fn audit_query(state: State<'_, AppState>, query: AuditQuery) -> Res<Vec<Audit>> {
    // File scanning can be large: keep it off the async runtime.
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || store.audit_query(&query)).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn audit_export(state: State<'_, AppState>, query: AuditQuery, format: String) -> Res<String> {
    let rows = state.store.audit_query(&AuditQuery { limit: 20_000, ..query });
    let dir = state.store.root().join("exports");
    let _ = fs::create_dir_all(&dir);
    let stamp = ymd(now());
    let path = if format == "csv" {
        let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let mut out = String::from("time,server,source,category,action,target,ok,detail,request_id,client\n");
        for r in &rows {
            out.push_str(&format!("{},{},{},{},{},{},{},{},{},{}\n", r.ts, esc(&r.label), r.source, r.category, esc(&r.action), esc(&r.target), r.ok, esc(&r.detail), esc(r.request_id.as_deref().unwrap_or("")), esc(r.client.as_deref().unwrap_or(""))));
        }
        let p = dir.join(format!("audit-{stamp}-{}.csv", now()));
        fs::write(&p, out).map_err(|e| e.to_string())?;
        p
    } else {
        let out: String = rows.iter().filter_map(|r| serde_json::to_string(r).ok()).map(|l| l + "\n").collect();
        let p = dir.join(format!("audit-{stamp}-{}.jsonl", now()));
        fs::write(&p, out).map_err(|e| e.to_string())?;
        p
    };
    Ok(path.to_string_lossy().into())
}

#[tauri::command]
pub async fn snap_list(state: State<'_, AppState>, server: String, path: Option<String>) -> Res<Vec<Snap>> {
    let mut all = state.store.snap_index(&server);
    if let Some(p) = path.filter(|p| !p.is_empty()) {
        all.retain(|s| s.path == p);
    }
    all.reverse();
    Ok(all)
}

#[tauri::command]
pub async fn snap_read(state: State<'_, AppState>, server: String, snap: String) -> Res<String> {
    state.store.snap_text(&server, &snap).ok_or_else(|| "Snapshot not found".to_string())
}

/// Put a previous version back. The current content is snapshotted first, so a restore can be undone.
#[tauri::command]
pub async fn snap_restore(app: AppHandle, id: String, snap: String) -> Res<()> {
    let state = app.state::<AppState>();
    let key = meta(&state, &id).key;
    let s = state.store.snap_index(&key).into_iter().find(|s| s.id == snap).ok_or("Snapshot not found")?;
    let text = state.store.snap_text(&key, &snap).ok_or("Snapshot content is missing")?;
    let res = match s.kind.as_str() {
        "cron" => crate::admin::cron_write(state.clone(), id.clone(), s.path.clone(), text).await,
        "keys" => crate::security::ssh_keys_write(state.clone(), id.clone(), s.path.clone(), text).await,
        _ => crate::commands::write_text(state.clone(), id.clone(), s.path.clone(), text, s.sudo).await,
    };
    audit_for(&state, &id, "ui", "restore", &format!("Restore {}", s.path), &s.path, res.is_ok(), &format!("version from {}", ymd(s.ts)), Some(snap));
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("edge-test-{name}-{}", now()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn dates() {
        assert_eq!(ymd(0), "1970-01-01");
        assert_eq!(ymd(1_709_164_800), "2024-02-29");
        assert_eq!(ym(1_767_225_599), "2025-12");
        assert_eq!(ym(1_767_225_600), "2026-01");
    }

    #[test]
    fn keys_are_filesystem_safe() {
        assert_eq!(server_key("root", "Example.COM", 22), "root@example.com_22");
        assert!(!server_key("a/b", "../x", 22).contains('/'));
    }

    #[test]
    fn audit_roundtrip_filters_and_orders() {
        let base = tmp("audit");
        let s = Store::new(&base.join("app"), &base.join("home"));
        for (i, (cat, ok)) in [("service", true), ("files", true), ("service", false)].into_iter().enumerate() {
            s.audit(&Audit { ts: 1_700_000_000 + i as i64, server: "a".into(), category: cat.into(), action: format!("act{i}"), ok, ..Default::default() });
        }
        s.audit(&Audit { ts: 1_700_000_100, server: "b".into(), category: "service".into(), action: "other".into(), ..Default::default() });
        let all = s.audit_query(&AuditQuery { server: Some("a".into()), ..Default::default() });
        assert_eq!(all.iter().map(|a| a.action.as_str()).collect::<Vec<_>>(), ["act2", "act1", "act0"]);
        let svc = s.audit_query(&AuditQuery { server: Some("a".into()), category: Some("service".into()), limit: 1, ..Default::default() });
        assert_eq!(svc.len(), 1);
        assert_eq!(svc[0].action, "act2");
        let found = s.audit_query(&AuditQuery { text: Some("OTHER".into()), ..Default::default() });
        assert_eq!(found.len(), 1);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn snapshots_dedupe_and_trim() {
        let base = tmp("snap");
        let s = Store::new(&base.join("app"), &base.join("home"));
        let a = s.snap_put("srv", "file", "/etc/x", "one", "t", false).unwrap();
        assert_eq!(s.snap_put("srv", "file", "/etc/x", "one", "t", false).unwrap(), a);
        s.prefs.write().unwrap().snapshot_keep = 2;
        for (i, t) in ["two", "three", "four"].iter().enumerate() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.snap_put("srv", "file", "/etc/x", &format!("{t}{i}"), "t", false);
        }
        let idx = s.snap_index("srv");
        assert_eq!(idx.len(), 2);
        assert_eq!(s.snap_text("srv", &idx[1].id).unwrap(), "four2");
        assert!(s.snap_text("srv", "../x").is_none());
        let _ = fs::remove_dir_all(base);
    }
}
