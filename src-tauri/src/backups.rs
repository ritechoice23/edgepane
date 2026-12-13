//! Backups of site folders and databases, made on the server itself with tools every Linux server has (tar, gzip and
//! the database's own dump command), kept in a folder on the server with a retention count, and optionally run by
//! cron so they happen while EdgePane is closed.
//!
//! A job is saved per server in `backups.json` in the data folder. A scheduled job is installed on the server as a
//! root-owned script plus a file in `/etc/cron.d`; both are removed again when the job is deleted. Every run writes
//! `last.status` next to its backups, which is how the app shows the result and raises a failure alert.

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, State};

use crate::commands::{conn, guard_path, safe_name, AppState, Res};
use crate::dbsql::Engine;
use crate::ssh::sq;
use crate::store::{self, Store};

const DEFAULT_DEST: &str = "/var/backups/edgepane";

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Db {
    /// "mysql" or "postgres"
    pub engine: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Schedule {
    /// "off", "hourly", "daily" or "weekly"
    pub kind: String,
    pub hour: u32,
    pub minute: u32,
    /// 0 = Sunday
    pub weekday: u32,
}

impl Default for Schedule {
    fn default() -> Self {
        Self { kind: "off".into(), hour: 2, minute: 30, weekday: 0 }
    }
}

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Job {
    /// assigned on first save; also the folder name of its backups
    pub id: String,
    pub name: String,
    /// absolute folders or files on the server
    pub paths: Vec<String>,
    pub databases: Vec<Db>,
    /// Docker volumes, saved from their data folder
    pub volumes: Vec<String>,
    /// folder on the server that holds the backups
    pub dest: String,
    /// how many backups to keep
    pub keep: u32,
    pub schedule: Schedule,
}

// ------------------------------------------------------------- validation

/// The cron expression for a schedule (`None` when the job only runs by hand).
fn cron_expr(s: &Schedule) -> Res<Option<String>> {
    if s.minute > 59 || s.hour > 23 || s.weekday > 6 {
        return Err("The schedule has a time that does not exist.".into());
    }
    Ok(match s.kind.as_str() {
        "off" => None,
        "hourly" => Some(format!("{} * * * *", s.minute)),
        "daily" => Some(format!("{} {} * * *", s.minute, s.hour)),
        "weekly" => Some(format!("{} {} * * {}", s.minute, s.hour, s.weekday)),
        _ => return Err("Unknown schedule".into()),
    })
}

/// Hours after which a scheduled job that has not reported is considered late.
fn late_after_hours(s: &Schedule) -> Option<i64> {
    match s.kind.as_str() {
        "hourly" => Some(3),
        "daily" => Some(36),
        "weekly" => Some(8 * 24),
        _ => None,
    }
}

fn clean_path(p: &str) -> Res<String> {
    let p = p.trim();
    if !p.starts_with('/') || p.chars().any(|c| c.is_control()) || p.len() > 400 {
        return Err(format!("“{p}” is not an absolute path on the server."));
    }
    if p.split('/').any(|x| x == "..") {
        return Err("Paths cannot contain “..”.".into());
    }
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return Err("Backing up the whole server (“/”) is not supported. Choose the folders you need.".into());
    }
    Ok(t.to_string())
}

/// Check a job and return the tidy version that is saved.
fn clean_job(mut j: Job) -> Res<Job> {
    j.name = j.name.trim().to_string();
    if j.name.is_empty() || j.name.chars().count() > 60 {
        return Err("Give the backup a name of up to 60 characters.".into());
    }
    let mut paths: Vec<String> = Vec::new();
    for p in j.paths.iter().filter(|p| !p.trim().is_empty()) {
        let c = clean_path(p)?;
        if !paths.contains(&c) {
            paths.push(c);
        }
    }
    let mut dbs: Vec<Db> = Vec::new();
    for d in &j.databases {
        let e = Engine::parse(&d.engine)?;
        if !safe_name(&d.name) || d.name.contains(':') || d.name.contains('@') {
            return Err(format!("“{}” is not a database name this can back up.", d.name));
        }
        let d = Db { engine: e.key().to_string(), name: d.name.clone() };
        if !dbs.contains(&d) {
            dbs.push(d);
        }
    }
    let mut vols: Vec<String> = Vec::new();
    for v in &j.volumes {
        if !crate::docker::valid_ref(v) {
            return Err(format!("“{v}” is not a Docker volume name this can back up."));
        }
        if !vols.contains(v) {
            vols.push(v.clone());
        }
    }
    if paths.is_empty() && dbs.is_empty() && vols.is_empty() {
        return Err("Choose at least one folder, database or Docker volume to back up.".into());
    }
    if paths.len() > 30 || dbs.len() > 30 || vols.len() > 30 {
        return Err("A backup can include up to 30 folders, 30 databases and 30 volumes.".into());
    }
    let dest = if j.dest.trim().is_empty() { DEFAULT_DEST.to_string() } else { clean_path(&j.dest)? };
    guard_path(&dest)?;
    if dest.contains(' ') || dest.contains('\'') {
        return Err("The backup folder cannot contain spaces or quotes.".into());
    }
    if paths.iter().any(|p| dest == *p || dest.starts_with(&format!("{p}/"))) {
        return Err("The backup folder is inside a folder being backed up, so every backup would include the last one. Choose a different folder.".into());
    }
    cron_expr(&j.schedule)?;
    j.paths = paths;
    j.databases = dbs;
    j.volumes = vols;
    j.dest = dest;
    j.keep = j.keep.clamp(1, 60);
    if j.id.is_empty() {
        j.id = new_id();
    } else if !valid_id(&j.id) {
        return Err("Invalid backup id".into());
    }
    Ok(j)
}

fn new_id() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("b{:x}", t / 1000)
}

/// Ids are used in file names (including `/etc/cron.d`, which ignores names with dots), so keep them plain.
fn valid_id(id: &str) -> bool {
    id.len() >= 2 && id.len() <= 40 && id.starts_with('b') && id.chars().all(|c| c.is_ascii_hexdigit() || c == 'b')
}

fn valid_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 15 && b[8] == b'-' && b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit())
}

fn plain_file_name(s: &str) -> bool {
    !s.is_empty() && s.len() < 120 && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// `vol-<name>.tar.gz`
fn vol_file(v: &str) -> String {
    format!("vol-{v}.tar.gz")
}

/// `db-<engine>-<name>.sql.gz`
fn db_file(d: &Db) -> String {
    format!("db-{}-{}.sql.gz", d.engine, d.name)
}

// -------------------------------------------------------- server scripts

/// The whole backup as one shell script: it works when run by hand through EdgePane and as the cron job.
fn backup_script(j: &Job) -> String {
    let mut s = String::from("#!/bin/sh\n# written by EdgePane\nPATH=\"$PATH:/usr/sbin:/usr/local/sbin:/usr/local/bin\"\numask 077\n");
    s.push_str(&format!("J={}\nKEEP={}\nSTAMP=$(date +%Y%m%d-%H%M%S)\nT0=$(date +%s)\nD=\"$J/$STAMP\"\nFAIL=0\nMSG=\"\"\n", sq(&format!("{}/{}", j.dest, j.id)), j.keep));
    s.push_str("fail() { FAIL=1; MSG=\"$MSG $1;\"; echo \"FAILED: $1\" >&2; }\n");
    s.push_str("mkdir -p \"$J\" && chmod 700 \"$J\" && mkdir \"$D\" || { echo \"Cannot create $D\" >&2; exit 1; }\n");
    s.push_str(&format!("printf 'job: %s\\nwhen: %s\\nhost: %s\\n' {} \"$STAMP\" \"$(hostname)\" > \"$D/manifest.txt\"\n", sq(&j.name)));
    if !j.paths.is_empty() {
        let list: Vec<String> = j.paths.iter().map(|p| sq(p.trim_start_matches('/'))).collect();
        s.push_str(&format!(
            "echo 'Backing up folders…'\ntar -czpf \"$D/files.tar.gz\" -C / --ignore-failed-read {} 2>\"$D/files.err\"\nrc=$?\n[ $rc -le 1 ] || fail \"folders: tar exited with $rc ($(head -c 200 \"$D/files.err\" | tr '\\n|' '  '))\"\n[ -s \"$D/files.tar.gz\" ] || fail \"folders: nothing was archived\"\nrm -f \"$D/files.err\"\n",
            list.join(" ")
        ));
        s.push_str(&format!("printf 'folders: %s\\n' {} >> \"$D/manifest.txt\"\n", sq(&j.paths.join(", "))));
    }
    for (i, d) in j.databases.iter().enumerate() {
        let e = Engine::parse(&d.engine).unwrap_or(Engine::My);
        let file = db_file(d);
        s.push_str(&format!("echo 'Backing up database {}…'\n", d.name.replace('\'', "")));
        s.push_str(&format!(
            "( ( {} ) 2>\"$D/db{i}.err\"; echo $? > \"$D/db{i}.rc\" ) | gzip -c > \"$D/{file}\"\n[ \"$(cat \"$D/db{i}.rc\" 2>/dev/null)\" = 0 ] || fail \"database {}: $(head -c 200 \"$D/db{i}.err\" | tr '\\n|' '  ')\"\nrm -f \"$D/db{i}.err\" \"$D/db{i}.rc\"\n",
            crate::db::dump_script(e, &d.name),
            d.name
        ));
        s.push_str(&format!("printf 'database: %s %s\\n' {} {} >> \"$D/manifest.txt\"\n", sq(&d.engine), sq(&d.name)));
    }
    if !j.volumes.is_empty() {
        s.push_str("DK=$(command -v docker || command -v podman)\n");
    }
    for (i, v) in j.volumes.iter().enumerate() {
        let file = vol_file(v);
        s.push_str(&format!(
            "echo 'Backing up Docker volume {v}…'\nMP=$(\"$DK\" volume inspect -f '{{{{.Mountpoint}}}}' {q} 2>/dev/null)\nif [ -n \"$MP\" ] && [ -d \"$MP\" ]; then\n  tar -czpf \"$D/{file}\" -C \"$MP\" . 2>\"$D/vol{i}.err\"; rc=$?\n  [ $rc -le 1 ] || fail \"volume {v}: tar exited with $rc ($(head -c 200 \"$D/vol{i}.err\" | tr '\\n|' '  '))\"\n  rm -f \"$D/vol{i}.err\"\nelse\n  fail \"volume {v}: not found\"\nfi\nprintf 'volume: %s\\n' {q} >> \"$D/manifest.txt\"\n",
            q = sq(v)
        ));
    }
    s.push_str(concat!(
        "BYTES=$(( $(du -sk \"$D\" 2>/dev/null | cut -f1) * 1024 ))\nSECS=$(( $(date +%s) - T0 ))\n",
        "if [ \"$FAIL\" = 0 ]; then\n",
        "  ls -1d \"$J\"/2???????-?????? 2>/dev/null | sort -r | tail -n +$((KEEP+1)) | while read -r old; do rm -rf -- \"$old\"; done\n",
        "  printf '%s|ok|%s|%s|Backup finished\\n' \"$(date +%s)\" \"$BYTES\" \"$SECS\" > \"$J/last.status\"\n",
        "  echo \"Done: $BYTES bytes in $SECS s\"\n",
        "else\n",
        "  rm -rf -- \"$D\"\n",
        "  printf '%s|fail|0|%s|%s\\n' \"$(date +%s)\" \"$SECS\" \"$(echo \"$MSG\" | head -c 300)\" > \"$J/last.status\"\n",
        "  exit 1\n",
        "fi\n"
    ));
    s
}

/// Put a root-owned file in place without ever leaving a half-written one: written to a temporary name, then moved.
fn install_cmd(path: &str, mode: &str) -> String {
    format!("umask 077; cat > {t} && chmod {mode} {t} && mv -f {t} {p}", t = sq(&format!("{path}.new")), p = sq(path))
}

fn script_path(id: &str) -> String {
    format!("/usr/local/sbin/edgepane-backup-{id}.sh")
}

fn cron_path(id: &str) -> String {
    format!("/etc/cron.d/edgepane-backup-{id}")
}

fn cron_file(j: &Job, expr: &str) -> String {
    format!("# Managed by EdgePane: backup \"{}\". Change it in the Backups app.\nSHELL=/bin/sh\nPATH=/usr/local/sbin:/usr/local/bin:/sbin:/bin:/usr/sbin:/usr/bin\n{expr} root {} >/dev/null 2>&1\n", j.name.replace(['"', '\n', '\r'], ""), script_path(&j.id))
}

fn list_script(j: &Job) -> String {
    format!(
        "J={}\nfor d in $(ls -1d \"$J\"/2???????-?????? 2>/dev/null | sort -r); do echo \"@@B|$(basename \"$d\")|$(du -sk \"$d\" | cut -f1)|$(ls -1 \"$d\" | grep -v '^\\.' | tr '\\n' ',')\"; done\n",
        sq(&format!("{}/{}", j.dest, j.id))
    )
}

fn status_script(jobs: &[Job]) -> String {
    let mut s = String::new();
    for j in jobs {
        s.push_str(&format!(
            "echo \"@@S|{id}|$(cat {st} 2>/dev/null)\"\n[ -f {cr} ] && echo \"@@C|{id}\"\n",
            id = j.id,
            st = sq(&format!("{}/{}/last.status", j.dest, j.id)),
            cr = sq(&cron_path(&j.id))
        ));
    }
    s
}

fn restore_script(j: &Job, stamp: &str, files: bool, dbs: &[Db], vols: &[String], to_original: bool) -> Res<String> {
    if !valid_stamp(stamp) {
        return Err("Invalid backup".into());
    }
    let mut s = format!("D={}\n[ -d \"$D\" ] || {{ echo 'That backup no longer exists' >&2; exit 1; }}\nPATH=\"$PATH:/usr/sbin:/usr/local/sbin:/usr/local/bin\"\n", sq(&format!("{}/{}/{stamp}", j.dest, j.id)));
    if (files && j.paths.is_empty()) || (!files && dbs.is_empty() && vols.is_empty()) {
        return Err("Choose an available backup item to restore".into());
    }
    // Check the entire selection before replacing any live data.
    let mut archives = Vec::new();
    if files {
        archives.push("files.tar.gz".to_owned());
    }
    archives.extend(dbs.iter().map(db_file));
    archives.extend(vols.iter().map(|v| vol_file(v)));
    for archive in archives {
        s.push_str(&format!("A=\"$D\"/{}\n[ -f \"$A\" ] && [ ! -L \"$A\" ] && [ -r \"$A\" ] || {{ echo 'Missing or unreadable backup item' >&2; exit 1; }}\ngzip -t -- \"$A\" || exit 1\n", sq(&archive)));
    }
    if !to_original && (files || !vols.is_empty()) {
        s.push_str(&format!("RESTORE=$(mktemp -d /tmp/edgepane-restore-{stamp}.XXXXXXXX) || exit 1\n"));
    }
    if files {
        if to_original {
            s.push_str("echo 'Restoring folders over the originals.'\ntar -xzpf \"$D/files.tar.gz\" -C / || exit 1\n");
        } else {
            s.push_str("O=\"$RESTORE/files\"\nmkdir -m 700 \"$O\" || exit 1\necho \"Restoring folders into $O...\"\ntar -xzpf \"$D/files.tar.gz\" -C \"$O\" || exit 1\necho \"Files are in $O. Copy what you need back.\"\n");
        }
    }
    for d in dbs {
        if !j.databases.contains(d) {
            return Err(format!("{} is not part of this backup", d.name));
        }
        let e = Engine::parse(&d.engine)?;
        s.push_str(&format!("echo 'Restoring database {}…'\n", d.name));
        if e == Engine::Pg {
            // a plain pg_dump does not create the database
            s.push_str(&format!("( {} ) <<'EOS' >/dev/null 2>&1\nSELECT 'CREATE DATABASE \"{}\"' WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = '{}')\\gexec\nEOS\n", crate::db::restore_script(e, "postgres", false), d.name, d.name));
        }
        s.push_str(&format!("( {} ) < \"$D/{}\" || exit 1\n", crate::db::restore_script(e, if e == Engine::Pg { &d.name } else { "" }, true), db_file(d)));
    }
    if !vols.is_empty() {
        s.push_str("DK=$(command -v docker || command -v podman)\n");
    }
    for v in vols {
        if !j.volumes.contains(v) {
            return Err(format!("{v} is not part of this backup"));
        }
        let file = vol_file(v);
        if to_original {
            s.push_str(&format!("echo 'Restoring volume {v} over its current data…'\nMP=$(\"$DK\" volume inspect -f '{{{{.Mountpoint}}}}' {q} 2>/dev/null)\n[ -n \"$MP\" ] && [ -d \"$MP\" ] || {{ echo 'The volume does not exist on this server' >&2; exit 1; }}\ntar -xzpf \"$D/{file}\" -C \"$MP\" || exit 1\n", q = sq(v)));
        } else {
            s.push_str(&format!("O=\"$RESTORE/volume-{v}\"\nmkdir -m 700 \"$O\" || exit 1\ntar -xzpf \"$D/{file}\" -C \"$O\" || exit 1\necho \"Volume {v} is in $O.\"\n"));
        }
    }
    s.push_str("echo 'Restore finished.'\n");
    Ok(s)
}

// -------------------------------------------------------------- storage

fn io() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

fn file(store: &Store) -> PathBuf {
    store.root().join("backups.json")
}

pub fn jobs_of(store: &Store, key: &str) -> Vec<Job> {
    let all: Value = fs::read_to_string(file(store)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    serde_json::from_value(all["servers"][key].clone()).unwrap_or_default()
}

fn save_jobs(store: &Store, key: &str, jobs: &[Job]) -> Res<()> {
    let p = file(store);
    let mut all: Value = fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if !all["servers"].is_object() {
        all = json!({ "v": 1, "servers": {} });
    }
    all["servers"][key] = serde_json::to_value(jobs).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

fn key_of(state: &AppState, id: &str) -> Res<String> {
    state.meta_of(id).map(|m| m.key).ok_or_else(|| "Not connected".to_string())
}

fn find(state: &AppState, id: &str, job: &str) -> Res<Job> {
    jobs_of(&state.store, &key_of(state, id)?).into_iter().find(|j| j.id == job).ok_or_else(|| "That backup is not set up any more".to_string())
}

fn audit(state: &AppState, id: &str, action: &str, target: &str, ok: bool, detail: &str) {
    store::audit_for(state, id, "user", "backups", action, target, ok, detail, None);
}

// ---------------------------------------------------------------- status

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// unix seconds of the last run
    pub at: i64,
    pub ok: bool,
    pub bytes: u64,
    pub secs: u64,
    pub message: String,
}

fn parse_status(line: &str) -> Option<Status> {
    let p: Vec<&str> = line.trim().splitn(5, '|').collect();
    if p.len() < 5 {
        return None;
    }
    Some(Status { at: p[0].parse().ok()?, ok: p[1] == "ok", bytes: p[2].parse().unwrap_or(0), secs: p[3].parse().unwrap_or(0), message: p[4].trim().to_string() })
}

/// `(statuses, scheduled)` for each job id, from the output of `status_script`.
fn parse_statuses(out: &str) -> std::collections::HashMap<String, (Option<Status>, bool)> {
    let mut m: std::collections::HashMap<String, (Option<Status>, bool)> = std::collections::HashMap::new();
    for l in out.lines() {
        if let Some(r) = l.strip_prefix("@@S|") {
            if let Some((id, rest)) = r.split_once('|') {
                m.entry(id.to_string()).or_default().0 = parse_status(rest);
            }
        } else if let Some(id) = l.strip_prefix("@@C|") {
            m.entry(id.trim().to_string()).or_default().1 = true;
        }
    }
    m
}

/// The alert (if any) a job's latest status calls for, and whether an existing alert stays on. A failed run is
/// critical; a scheduled job that has not reported for far longer than its schedule is a warning.
pub fn want_for(j: &Job, st: Option<&Status>, now: i64) -> (Option<(String, &'static str)>, bool) {
    let Some(st) = st else { return (None, false) };
    if !st.ok {
        let why = if st.message.is_empty() { "see the Backups app".to_string() } else { st.message.clone() };
        return (Some((format!("Backup “{}” failed: {why}", j.name), "crit")), true);
    }
    if let Some(h) = late_after_hours(&j.schedule) {
        let late = now - st.at > h * 3600;
        return (late.then(|| (format!("Backup “{}” has not run for {} hours", j.name, (now - st.at) / 3600), "warn")), late);
    }
    (None, false)
}

/// What the alert checker needs: read every job's status from the server.
pub async fn read_statuses(c: &crate::ssh::Conn, jobs: &[Job]) -> Option<std::collections::HashMap<String, (Option<Status>, bool)>> {
    if jobs.is_empty() {
        return None;
    }
    let out = c.run(&status_script(jobs), true, None).await.ok().filter(|o| o.code == Some(0))?.stdout;
    Some(parse_statuses(&out))
}

// -------------------------------------------------------------- commands

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    #[serde(flatten)]
    pub job: Job,
    pub status: Option<Status>,
    /// the cron job is installed on the server
    pub scheduled: bool,
}

#[tauri::command]
pub async fn backup_jobs(state: State<'_, AppState>, id: String) -> Res<Vec<JobView>> {
    let jobs = jobs_of(&state.store, &key_of(&state, &id)?);
    let st = match conn(&state, &id) {
        Ok(c) => read_statuses(&c, &jobs).await.unwrap_or_default(),
        Err(_) => Default::default(),
    };
    Ok(jobs
        .into_iter()
        .map(|j| {
            let (status, scheduled) = st.get(&j.id).cloned().unwrap_or_default();
            JobView { job: j, status, scheduled }
        })
        .collect())
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Discovered {
    pub paths: Vec<String>,
    pub databases: Vec<Db>,
    pub has_cron: bool,
}

const DISCOVER: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin:/usr/libexec:/usr/local/bin"
{ grep -rhoE '^[[:space:]]*root[[:space:]]+[^;]+;' /etc/nginx/sites-enabled /etc/nginx/conf.d 2>/dev/null | awk '{print $2}' | tr -d ';'
  grep -rhoE '^[[:space:]]*DocumentRoot[[:space:]]+.+' /etc/apache2/sites-enabled /etc/httpd/conf.d 2>/dev/null | awk '{print $2}' | tr -d '"'
} | sort -u | while read -r p; do [ -d "$p" ] && echo "@@P|$p"; done
for p in /etc/nginx /etc/apache2 /etc/letsencrypt /var/www; do [ -d "$p" ] && echo "@@P|$p"; done
[ -d /etc/cron.d ] && echo "@@CRON"
M=$(command -v mariadb || command -v mysql)
if [ -n "$M" ]; then
  A="$M"; $M -N -B -e 'select 1' >/dev/null 2>&1 || { [ -r /etc/mysql/debian.cnf ] && A="$M --defaults-file=/etc/mysql/debian.cnf"; }
  $A -N -B -e 'show databases' 2>/dev/null | grep -vE '^(information_schema|performance_schema|mysql|sys)$' | sed 's/^/@@D|mysql|/'
fi
P=$(command -v psql)
if [ -n "$P" ] && command -v runuser >/dev/null 2>&1; then
  (cd /tmp; runuser -u postgres -- "$P" -X -At -c "select datname from pg_database where not datistemplate and datname <> 'postgres'" 2>/dev/null) | sed 's/^/@@D|postgres|/'
fi
"#;

fn parse_discovered(out: &str) -> Discovered {
    let mut d = Discovered::default();
    for l in out.lines() {
        if let Some(p) = l.strip_prefix("@@P|") {
            let p = p.trim();
            if clean_path(p).is_ok() && !d.paths.iter().any(|x| x == p) {
                d.paths.push(p.to_string());
            }
        } else if let Some(r) = l.strip_prefix("@@D|") {
            if let Some((e, n)) = r.split_once('|') {
                let n = n.trim();
                if safe_name(n) && !n.contains([':', '@']) {
                    d.databases.push(Db { engine: e.into(), name: n.into() });
                }
            }
        } else if l.starts_with("@@CRON") {
            d.has_cron = true;
        }
    }
    d.paths.truncate(40);
    d.databases.truncate(60);
    d
}

/// Folders and databases that look worth backing up on this server, for the picker.
#[tauri::command]
pub async fn backup_discover(state: State<'_, AppState>, id: String) -> Res<Discovered> {
    let c = conn(&state, &id)?;
    let o = c.run(DISCOVER, true, None).await?;
    Ok(parse_discovered(&o.stdout))
}

/// Save a backup job, and install or remove its schedule on the server to match.
#[tauri::command]
pub async fn backup_save(state: State<'_, AppState>, id: String, job: Job) -> Res<Job> {
    let key = key_of(&state, &id)?;
    let job = clean_job(job)?;
    let expr = cron_expr(&job.schedule)?;
    let c = conn(&state, &id)?;
    if let Some(expr) = &expr {
        let probe = c.run("[ -d /etc/cron.d ] && echo yes", true, None).await?;
        if !probe.stdout.contains("yes") {
            return Err("cron is not installed on this server, so a schedule cannot be set. Install cron from the Software app, or choose “Only when I press Run”.".into());
        }
        let r1 = c.run(&install_cmd(&script_path(&job.id), "700"), true, Some(backup_script(&job).into_bytes())).await?;
        let r2 = c.run(&install_cmd(&cron_path(&job.id), "644"), true, Some(cron_file(&job, expr).into_bytes())).await?;
        if r1.code != Some(0) || r2.code != Some(0) {
            let why = format!("{}{}", r1.stderr, r2.stderr);
            audit(&state, &id, "Scheduled a backup", &job.name, false, why.trim());
            return Err(format!("The schedule could not be installed: {}", why.trim()));
        }
    } else {
        let _ = c.run(&format!("rm -f {} {}", sq(&cron_path(&job.id)), sq(&script_path(&job.id))), true, None).await;
    }
    let _g = io().lock().unwrap();
    let mut jobs = jobs_of(&state.store, &key);
    match jobs.iter_mut().find(|j| j.id == job.id) {
        Some(j) => *j = job.clone(),
        None => jobs.push(job.clone()),
    }
    save_jobs(&state.store, &key, &jobs)?;
    audit(&state, &id, "Saved a backup", &job.name, true, expr.as_deref().unwrap_or("manual"));
    Ok(job)
}

/// Remove a job and its schedule. The backups already made stay on the server.
#[tauri::command]
pub async fn backup_delete(state: State<'_, AppState>, id: String, job: String) -> Res<()> {
    let key = key_of(&state, &id)?;
    let j = find(&state, &id, &job)?;
    let c = conn(&state, &id)?;
    let _ = c.run(&format!("rm -f {} {}", sq(&cron_path(&j.id)), sq(&script_path(&j.id))), true, None).await;
    let _g = io().lock().unwrap();
    let mut jobs = jobs_of(&state.store, &key);
    jobs.retain(|x| x.id != job);
    save_jobs(&state.store, &key, &jobs)?;
    audit(&state, &id, "Deleted a backup job", &j.name, true, "existing backups were kept");
    Ok(())
}

/// Run a backup now. Output streams to the window as the `job` events.
#[tauri::command]
pub async fn backup_run(app: AppHandle, state: State<'_, AppState>, id: String, job: String, run: String) -> Res<()> {
    let j = find(&state, &id, &job)?;
    let c = conn(&state, &id)?;
    audit(&state, &id, "Ran a backup", &j.name, true, "");
    let script = backup_script(&j);
    tokio::spawn(async move { c.run_job(&app, &run, &script, true).await });
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub stamp: String,
    pub kb: u64,
    pub files: Vec<String>,
}

fn parse_items(out: &str) -> Vec<Item> {
    out.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.strip_prefix("@@B|")?.splitn(3, '|').collect();
            (p.len() == 3 && valid_stamp(p[0])).then(|| Item { stamp: p[0].into(), kb: p[1].trim().parse().unwrap_or(0), files: p[2].split(',').filter(|f| plain_file_name(f)).map(String::from).collect() })
        })
        .collect()
}

#[tauri::command]
pub async fn backup_list(state: State<'_, AppState>, id: String, job: String) -> Res<Vec<Item>> {
    let j = find(&state, &id, &job)?;
    let c = conn(&state, &id)?;
    let out = c.run_ok(&list_script(&j), true).await?;
    Ok(parse_items(&out))
}

/// Delete one backup from the server.
#[tauri::command]
pub async fn backup_remove(state: State<'_, AppState>, id: String, job: String, stamp: String) -> Res<()> {
    if !valid_stamp(&stamp) {
        return Err("Invalid backup".into());
    }
    let j = find(&state, &id, &job)?;
    let c = conn(&state, &id)?;
    let r = c.run_ok(&format!("rm -rf -- {}", sq(&format!("{}/{}/{stamp}", j.dest, j.id))), true).await.map(|_| ());
    audit(&state, &id, "Deleted a backup", &format!("{} {stamp}", j.name), r.is_ok(), "");
    r
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReq {
    pub files: bool,
    pub databases: Vec<Db>,
    pub volumes: Vec<String>,
    /// put the folders back over the originals instead of into a new folder under /tmp
    pub to_original: bool,
}

/// Restore from one backup. Output streams as the `job` events.
#[tauri::command]
pub async fn backup_restore(app: AppHandle, state: State<'_, AppState>, id: String, job: String, stamp: String, req: RestoreReq, run: String) -> Res<()> {
    let j = find(&state, &id, &job)?;
    let script = restore_script(&j, &stamp, req.files, &req.databases, &req.volumes, req.to_original)?;
    let c = conn(&state, &id)?;
    let what = format!("{}{}{}", if req.files { "folders" } else { "" }, req.databases.iter().map(|d| format!(" {}", d.name)).collect::<String>(), req.volumes.iter().map(|v| format!(" volume:{v}")).collect::<String>());
    audit(&state, &id, if req.to_original { "Restored a backup over the originals" } else { "Restored a backup" }, &format!("{} {stamp}", j.name), true, what.trim());
    tokio::spawn(async move { c.run_job(&app, &run, &script, true).await });
    Ok(())
}

/// Copy one file of a backup to this computer.
#[tauri::command]
pub async fn backup_download(state: State<'_, AppState>, id: String, job: String, stamp: String, name: String, path: String) -> Res<()> {
    if !valid_stamp(&stamp) || !plain_file_name(&name) {
        return Err("Invalid backup file".into());
    }
    let j = find(&state, &id, &job)?;
    let c = conn(&state, &id)?;
    let r = c.pipe_out(&format!("cat {}", sq(&format!("{}/{}/{stamp}/{name}", j.dest, j.id))), &path, true).await;
    audit(&state, &id, "Downloaded a backup file", &format!("{} {name}", j.name), r.is_ok(), "");
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job {
            id: "b1f".into(),
            name: "Shop".into(),
            paths: vec!["/var/www/shop".into(), "/etc/nginx".into()],
            databases: vec![Db { engine: "mysql".into(), name: "shop_db".into() }, Db { engine: "postgres".into(), name: "reports".into() }],
            volumes: vec![],
            dest: "/var/backups/edgepane".into(),
            keep: 7,
            schedule: Schedule { kind: "daily".into(), hour: 3, minute: 15, weekday: 0 },
        }
    }

    #[test]
    fn schedules_become_cron_lines() {
        let s = |kind: &str| Schedule { kind: kind.into(), hour: 3, minute: 15, weekday: 2 };
        assert_eq!(cron_expr(&s("off")).unwrap(), None);
        assert_eq!(cron_expr(&s("hourly")).unwrap().as_deref(), Some("15 * * * *"));
        assert_eq!(cron_expr(&s("daily")).unwrap().as_deref(), Some("15 3 * * *"));
        assert_eq!(cron_expr(&s("weekly")).unwrap().as_deref(), Some("15 3 * * 2"));
        assert!(cron_expr(&Schedule { hour: 24, ..s("daily") }).is_err());
        assert!(cron_expr(&Schedule { minute: 60, ..s("daily") }).is_err());
        assert!(cron_expr(&s("every 5 minutes; rm -rf /")).is_err());
    }

    #[test]
    fn jobs_are_validated_and_tidied() {
        let ok = clean_job(Job { paths: vec![" /var/www/shop/ ".into(), "/var/www/shop".into(), "".into()], keep: 500, ..job() }).unwrap();
        assert_eq!(ok.paths, ["/var/www/shop"]);
        assert_eq!(ok.keep, 60);
        let fresh = clean_job(Job { id: String::new(), ..job() }).unwrap();
        assert!(valid_id(&fresh.id));
        let bad = |f: &dyn Fn(&mut Job)| {
            let mut j = job();
            f(&mut j);
            clean_job(j).is_err()
        };
        assert!(bad(&|j| j.name = "  ".into()));
        assert!(bad(&|j| j.paths = vec!["relative/path".into()]));
        assert!(bad(&|j| j.paths = vec!["/var/../etc".into()]));
        assert!(bad(&|j| j.paths = vec!["/".into()]));
        assert!(bad(&|j| j.paths = vec!["/a\nb".into()]));
        assert!(bad(&|j| j.databases = vec![Db { engine: "mysql".into(), name: "x;drop".into() }]));
        assert!(bad(&|j| j.databases = vec![Db { engine: "oracle".into(), name: "x".into() }]));
        assert!(bad(&|j| { j.paths.clear(); j.databases.clear(); }));
        assert!(bad(&|j| j.dest = "/var".into()));
        assert!(bad(&|j| j.dest = "/var/www/shop/backups".into()));
        assert!(bad(&|j| j.dest = "/var/my backups".into()));
        assert!(bad(&|j| j.id = "../../x".into()));
    }

    #[test]
    fn the_script_quotes_everything_and_prunes_only_after_success() {
        let mut j = job();
        j.paths = vec!["/srv/it's here".into()];
        let s = backup_script(&j);
        assert!(s.contains("'srv/it'\\''s here'"));
        assert!(s.contains("J='/var/backups/edgepane/b1f'"));
        assert!(s.contains("KEEP=7"));
        assert!(s.contains("db-mysql-shop_db.sql.gz"));
        assert!(s.contains("db-postgres-reports.sql.gz"));
        // pruning is inside the success branch, before the failure branch
        let ok = s.find("if [ \"$FAIL\" = 0 ]").unwrap();
        let prune = s.find("tail -n +$((KEEP+1))").unwrap();
        let els = s.find("\nelse\n").unwrap();
        assert!(ok < prune && prune < els);
        assert!(s.contains("rm -rf -- \"$D\""));
    }

    #[test]
    fn the_script_is_valid_shell() {
        // a syntax check with a real shell where there is one (CI and Linux/macOS machines)
        if cfg!(unix) {
            let dir = std::env::temp_dir().join(format!("edgepane-bk-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("b.sh");
            std::fs::write(&p, backup_script(&job())).unwrap();
            let st = std::process::Command::new("sh").arg("-n").arg(&p).status().unwrap();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(st.success());
        }
    }

    #[test]
    #[cfg(unix)]
    fn restore_failure_and_retry_use_independent_directories() {
        let root = tempfile::tempdir().unwrap();
        let stamp = "20260101-020000";
        let job = Job { dest: ".".into(), ..job() };
        let folder = root.path().join(&job.id).join(stamp);
        std::fs::create_dir_all(&folder).unwrap();
        let archive = folder.join("files.tar.gz");
        let script = restore_script(&job, stamp, true, &[], &[], false).unwrap()
            .replace("/tmp/edgepane-restore-", "./edgepane-restore-");
        let run = || std::process::Command::new("sh").current_dir(root.path())
            .args(["-c", &script]).output().unwrap();
        assert!(!run().status.success());
        std::fs::write(&archive, b"damaged").unwrap();
        assert!(!run().status.success());
        std::fs::write(root.path().join("sample.txt"), b"original").unwrap();
        assert!(std::process::Command::new("tar").current_dir(root.path())
            .arg("-czf").arg(&archive).arg("sample.txt").status().unwrap().success());
        std::fs::write(root.path().join("sample.txt"), b"live").unwrap();
        for _ in 0..2 {
            let output = run();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        }
        let restores: Vec<_> = std::fs::read_dir(root.path()).unwrap().flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("edgepane-restore-")).collect();
        assert_eq!(restores.len(), 2);
        for entry in restores {
            assert_eq!(std::fs::read(entry.path().join("files/sample.txt")).unwrap(), b"original");
        }
        assert_eq!(std::fs::read(root.path().join("sample.txt")).unwrap(), b"live");
    }

    #[test]
    fn restore_defaults_to_a_new_folder_and_checks_what_it_restores() {
        let j = job();
        let safe = restore_script(&j, "20260101-020000", true, &[], &[], false).unwrap();
        assert!(safe.contains("mktemp -d /tmp/edgepane-restore-20260101-020000.XXXXXXXX"));
        assert!(safe.find("gzip -t").unwrap() < safe.find("tar -xzpf").unwrap());
        assert!(restore_script(&j, "20260101-020000", false, &[], &[], false).is_err());
        assert!(!safe.contains("-C / "));
        let over = restore_script(&j, "20260101-020000", true, &[], &[], true).unwrap();
        assert!(over.contains("-C / "));
        let db = restore_script(&j, "20260101-020000", false, &[Db { engine: "postgres".into(), name: "reports".into() }], &[], false).unwrap();
        assert!(db.contains("db-postgres-reports.sql.gz") && db.contains("CREATE DATABASE"));
        assert!(restore_script(&j, "20260101-020000", false, &[Db { engine: "mysql".into(), name: "other".into() }], &[], false).is_err());
        assert!(restore_script(&j, "../../etc", true, &[], &[], false).is_err());
        assert!(restore_script(&j, "20260101-020000; id", true, &[], &[], false).is_err());
    }

    #[test]
    fn status_lines_and_alerts() {
        let st = parse_status("1700000000|ok|2048|12|Backup finished").unwrap();
        assert_eq!((st.at, st.ok, st.bytes, st.secs), (1_700_000_000, true, 2048, 12));
        let bad = parse_status("1700000000|fail|0|3|database shop: access denied").unwrap();
        assert!(!bad.ok);
        assert!(parse_status("garbage").is_none());
        assert!(parse_status("").is_none());

        let j = job();
        let (fire, hold) = want_for(&j, Some(&bad), 1_700_000_100);
        assert!(hold && fire.as_ref().unwrap().0.contains("access denied") && fire.unwrap().1 == "crit");
        // fine and recent: quiet; fine but a day and a half old on a daily job: late
        assert_eq!(want_for(&j, Some(&st), 1_700_003_600), (None, false));
        let (late, hold) = want_for(&j, Some(&st), 1_700_000_000 + 40 * 3600);
        assert!(hold && late.unwrap().0.contains("has not run"));
        // a manual job is never late, and no status means nothing to say
        let manual = Job { schedule: Schedule::default(), ..job() };
        assert_eq!(want_for(&manual, Some(&st), 1_800_000_000), (None, false));
        assert_eq!(want_for(&j, None, 1_800_000_000), (None, false));
    }

    #[test]
    fn status_output_for_many_jobs() {
        let m = parse_statuses("@@S|b1|1700000000|ok|10|1|Backup finished\n@@C|b1\n@@S|b2|\n");
        assert!(m["b1"].0.is_some() && m["b1"].1);
        assert!(m["b2"].0.is_none() && !m["b2"].1);
    }

    #[test]
    fn listing_and_discovery_output_is_filtered() {
        let items = parse_items("@@B|20260102-020000|2048|files.tar.gz,db-mysql-shop.sql.gz,manifest.txt,\n@@B|bad|1|x\n@@B|20260101-020000|1|../evil,files.tar.gz,\n");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].files, ["files.tar.gz", "db-mysql-shop.sql.gz", "manifest.txt"]);
        assert_eq!(items[1].files, ["files.tar.gz"]);
        let d = parse_discovered("@@P|/var/www/a\n@@P|/var/www/a\n@@P|relative\n@@P|/x/../y\n@@D|mysql|shop\n@@D|mysql|bad name\n@@D|postgres|reports\n@@CRON\n");
        assert_eq!(d.paths, ["/var/www/a"]);
        assert_eq!(d.databases.len(), 2);
        assert!(d.has_cron);
    }

    #[test]
    fn install_and_cron_files() {
        let j = job();
        let c = cron_file(&Job { name: "A \"b\"\nrm -rf /".into(), ..job() }, "15 3 * * *");
        // a name cannot add a line of its own to the cron file
        assert!(c.lines().count() == 4 && c.lines().next().unwrap().starts_with('#') && c.contains("15 3 * * * root /usr/local/sbin/edgepane-backup-b1f.sh"));
        assert!(install_cmd(&script_path(&j.id), "700").contains("mv -f"));
        assert!(!cron_path(&j.id).rsplit('/').next().unwrap().contains('.')); // cron.d ignores names with dots
    }

    #[test]
    fn ids_and_stamps() {
        assert!(valid_id(&new_id()));
        assert!(valid_stamp("20260101-020000"));
        assert!(!valid_stamp("2026010-1020000"));
        assert!(!valid_stamp("20260101-02000a"));
        assert!(plain_file_name("db-mysql-shop.sql.gz"));
        assert!(!plain_file_name("../x") && !plain_file_name(".hidden") && !plain_file_name("a b"));
    }

    #[test]
    fn volumes_are_backed_up_and_restored() {
        let mut j = job();
        j.volumes = vec!["shop_data".into(), "cache-1".into()];
        let s = backup_script(&j);
        assert!(s.contains("DK=$(command -v docker || command -v podman)"));
        assert!(s.contains("volume inspect -f '{{.Mountpoint}}' 'shop_data'"));
        assert!(s.contains("vol-shop_data.tar.gz") && s.contains("vol-cache-1.tar.gz"));
        assert!(!backup_script(&job()).contains("volume inspect"));
        let safe = restore_script(&j, "20260101-020000", false, &[], &["shop_data".into()], false).unwrap();
        assert!(safe.contains("mktemp -d") && safe.contains("$RESTORE/volume-shop_data") && !safe.contains("-C \"$MP\""));
        let over = restore_script(&j, "20260101-020000", false, &[], &["shop_data".into()], true).unwrap();
        assert!(over.contains("-C \"$MP\""));
        assert!(restore_script(&j, "20260101-020000", false, &[], &["other".into()], false).is_err());
        let mut bad = j.clone();
        bad.volumes = vec!["a;b".into()];
        assert!(clean_job(bad).is_err());
        let mut only = job();
        only.paths.clear();
        only.databases.clear();
        assert!(clean_job(only.clone()).is_err());
        only.volumes = vec!["data".into()];
        assert!(clean_job(only).is_ok());
    }
}
