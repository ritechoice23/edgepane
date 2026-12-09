//! Database explorer backend: MySQL / MariaDB and PostgreSQL reached through an SSH port-forward on the
//! connection that is already open, so the database port is never exposed and no second login is needed.
//!
//! * `db_detect` finds which engines the server has.
//! * `db_connect` signs in. On a server where the SSH user can use sudo, the first connection (once the user agrees)
//!   creates a localhost-only `edgepane_admin` account through the local socket with a random password that is never
//!   stored; every later session resets that password and uses it. Otherwise saved or typed credentials are used.
//! * Everything else (browse, query, edit, structure, users, tools) goes through one pooled session per
//!   server and engine. Results come back as text, so values are never mangled by type guessing.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{
    mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions, MySqlSslMode},
    postgres::{PgConnectOptions, PgPool, PgPoolOptions, PgSslMode},
    raw_sql, AssertSqlSafe, Column, Either, Row, TypeInfo,
};
use tauri::State;

use crate::{
    commands::{conn, AppState},
    dbsql::{self, Cell, Engine, Filter},
    ssh::{sq, Conn},
    store,
    vault::Secret,
};

type Res<T> = Result<T, String>;

const ADMIN: &str = "edgepane_admin";
const CELL_CAP: usize = 64 * 1024;

// ------------------------------------------------------------------ session

pub struct DbSession {
    engine: Engine,
    /// the user agreed to let the app use sudo on this server (it signed in with its own account)
    pub(crate) managed: bool,
    user: String,
    password: String,
    port: u16,
    version: String,
    default_db: String,
    tunnel: tokio::task::JoinHandle<()>,
    my: Option<MySqlPool>,
    pg: tokio::sync::Mutex<HashMap<String, PgPool>>,
    readonly: AtomicBool,
    /// editor tab -> server-side connection id of the statement it is running (for Cancel)
    running: Mutex<HashMap<String, i64>>,
}

#[derive(Default)]
pub struct DbState {
    sessions: Mutex<HashMap<(String, Engine), Arc<DbSession>>>,
}

impl DbState {
    fn get(&self, id: &str, e: Engine) -> Res<Arc<DbSession>> {
        self.sessions.lock().unwrap().get(&(id.to_string(), e)).cloned().ok_or_else(|| "DB_NOT_CONNECTED".to_string())
    }

    /// Close every database session that belongs to an SSH connection.
    pub async fn close_all(&self, id: &str) {
        let gone: Vec<Arc<DbSession>> = {
            let mut m = self.sessions.lock().unwrap();
            let keys: Vec<_> = m.keys().filter(|k| k.0 == id).cloned().collect();
            keys.into_iter().filter_map(|k| m.remove(&k)).collect()
        };
        for s in gone {
            s.close().await;
        }
    }
}

fn dberr(e: sqlx::Error) -> String {
    match e {
        sqlx::Error::Database(d) => d.message().to_string(),
        other => other.to_string(),
    }
}

#[derive(Serialize, Default, Clone)]
pub struct Col {
    pub(crate) name: String,
    ty: String,
    binary: bool,
}

#[derive(Serialize, Default)]
pub struct QSet {
    pub(crate) columns: Vec<Col>,
    pub(crate) rows: Vec<Vec<Option<String>>>,
    affected: u64,
    truncated: bool,
}

#[derive(Serialize)]
pub struct QOut {
    sets: Vec<QSet>,
    ms: u64,
}

fn cap(s: String) -> String {
    if s.len() <= CELL_CAP {
        return s;
    }
    let mut end = CELL_CAP;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [{} bytes in total]", &s[..end], s.len())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Valid UTF-8 without control characters (other than whitespace).
fn readable(b: &[u8]) -> bool {
    std::str::from_utf8(b).map(|s| !s.chars().any(|c| c.is_control() && !c.is_whitespace())).unwrap_or(false)
}

fn my_binary(ty: &str) -> bool {
    let t = ty.to_uppercase();
    t.contains("BLOB") || t.contains("BINARY")
}

/// One MySQL value (text protocol) as display text. `full` keeps binary data whole (exports).
fn my_cell(v: Option<&[u8]>, ty: &str, full: bool) -> Option<String> {
    let b = v?;
    if ty.eq_ignore_ascii_case("BIT") {
        return Some(b.iter().fold(0u64, |a, x| (a << 8) | *x as u64).to_string());
    }
    // MySQL reports some text (information_schema names, expressions) as BLOB/BINARY, so only treat
    // it as binary when the bytes are not readable text.
    if my_binary(ty) && !readable(b) {
        return Some(if full { format!("0x{}", hex(b)) } else { format!("0x{}{} ({} bytes)", hex(&b[..b.len().min(32)]), if b.len() > 32 { "…" } else { "" }, b.len()) });
    }
    Some(cap(String::from_utf8_lossy(b).into_owned()))
}

fn pg_cell(v: Option<String>, ty: &str, full: bool) -> Option<String> {
    let s = v?;
    match ty {
        "BOOL" => Some(if s == "t" { "true".into() } else { "false".into() }),
        "BYTEA" if !full => {
            let n = s.len().saturating_sub(2) / 2;
            Some(format!("{}{} ({n} bytes)", &s[..s.len().min(66)], if s.len() > 66 { "…" } else { "" }))
        }
        _ => Some(if full { s } else { cap(s) }),
    }
}

/// Run a (possibly multi-statement) script and collect each statement's rows, capped at `limit` rows per set.
macro_rules! gen_run {
    ($name:ident, $conn:ty, $get:expr) => {
        async fn $name(conn: &mut $conn, sql: String, limit: usize) -> Res<Vec<QSet>> {
            let mut sets = Vec::new();
            let mut cur = QSet::default();
            let mut stream = raw_sql(AssertSqlSafe(sql)).fetch_many(&mut *conn);
            while let Some(item) = stream.next().await {
                match item.map_err(dberr)? {
                    Either::Right(row) => {
                        if cur.columns.is_empty() {
                            cur.columns = row
                                .columns()
                                .iter()
                                .map(|c| {
                                    let ty = c.type_info().name().to_string();
                                    Col { name: c.name().to_string(), binary: my_binary(&ty) || ty == "BYTEA", ty }
                                })
                                .collect();
                        }
                        if cur.rows.len() >= limit {
                            cur.truncated = true;
                            break;
                        }
                        let get = $get;
                        cur.rows.push((0..cur.columns.len()).map(|i| get(&row, i, &cur.columns[i].ty)).collect());
                    }
                    Either::Left(done) => {
                        cur.affected = done.rows_affected();
                        sets.push(std::mem::take(&mut cur));
                    }
                }
            }
            if cur.truncated || !cur.rows.is_empty() || !cur.columns.is_empty() {
                sets.push(cur);
            }
            Ok(sets)
        }
    };
}

gen_run!(run_my, sqlx::MySqlConnection, |row: &sqlx::mysql::MySqlRow, i: usize, ty: &str| my_cell(row.try_get_unchecked::<Option<&[u8]>, _>(i).ok().flatten(), ty, false));
gen_run!(run_pg, sqlx::PgConnection, |row: &sqlx::postgres::PgRow, i: usize, ty: &str| pg_cell(row.try_get_unchecked::<Option<String>, _>(i).ok().flatten(), ty, false));

async fn open_my(port: u16, user: &str, pw: &str) -> Res<MySqlPool> {
    let opts = MySqlConnectOptions::new().host("127.0.0.1").port(port).username(user).password(pw).ssl_mode(MySqlSslMode::Disabled);
    MySqlPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(20))
        .after_connect(|c, _| {
            Box::pin(async move {
                raw_sql("SET SESSION sql_mode = REPLACE(@@sql_mode, 'NO_BACKSLASH_ESCAPES', '')").execute(&mut *c).await?;
                Ok(())
            })
        })
        .connect_with(opts)
        .await
        .map_err(dberr)
}

async fn open_pg(port: u16, user: &str, pw: &str, db: &str) -> Res<PgPool> {
    let opts = PgConnectOptions::new().host("127.0.0.1").port(port).username(user).password(pw).database(db).ssl_mode(PgSslMode::Disable).application_name("EdgePane");
    PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(20))
        .connect_with(opts)
        .await
        .map_err(dberr)
}

impl DbSession {
    async fn close(&self) {
        self.tunnel.abort();
        if let Some(p) = &self.my {
            p.close().await;
        }
        let pools: Vec<PgPool> = self.pg.lock().await.drain().map(|(_, p)| p).collect();
        for p in pools {
            p.close().await;
        }
    }

    /// Close every Postgres pool except the default one, so a DROP DATABASE is not blocked by our own connections.
    async fn release_pools(&self) {
        let gone: Vec<PgPool> = {
            let mut m = self.pg.lock().await;
            let keep = self.default_db.clone();
            let names: Vec<String> = m.keys().filter(|k| **k != keep).cloned().collect();
            names.into_iter().filter_map(|k| m.remove(&k)).collect()
        };
        for p in gone {
            p.close().await;
        }
    }

    async fn pg_pool(&self, db: &str) -> Res<PgPool> {
        let db = if db.is_empty() { self.default_db.as_str() } else { db };
        let mut m = self.pg.lock().await;
        if let Some(p) = m.get(db) {
            return Ok(p.clone());
        }
        let p = open_pg(self.port, &self.user, &self.password, db).await?;
        m.insert(db.to_string(), p.clone());
        Ok(p)
    }

    pub(crate) fn require_write(&self) -> Res<()> {
        if self.readonly.load(Ordering::Relaxed) {
            Err("READONLY|This connection is read-only. Turn off read-only mode to make changes.".into())
        } else {
            Ok(())
        }
    }

    /// Run `sql` on a pooled connection with the right database / schema selected and read-only enforced
    /// by the server itself (not just by looking at the statement).
    pub(crate) async fn exec(&self, db: &str, schema: &str, sql: String, limit: usize, tab: Option<&str>) -> Res<Vec<QSet>> {
        let work = self.exec_inner(db, schema, sql, limit, tab);
        let out = tokio::time::timeout(Duration::from_secs(600), work).await.unwrap_or_else(|_| Err("The query ran for more than 10 minutes and was stopped".into()));
        if let Some(t) = tab {
            self.running.lock().unwrap().remove(t);
        }
        out
    }

    async fn exec_inner(&self, db: &str, schema: &str, sql: String, limit: usize, tab: Option<&str>) -> Res<Vec<QSet>> {
        let ro = self.readonly.load(Ordering::Relaxed);
        match self.engine {
            Engine::My => {
                let mut c = self.my.as_ref().ok_or("Not connected")?.acquire().await.map_err(dberr)?;
                let mode = if ro { "SET SESSION TRANSACTION READ ONLY" } else { "SET SESSION TRANSACTION READ WRITE" };
                raw_sql(mode).execute(&mut *c).await.map_err(dberr)?;
                if !db.is_empty() {
                    raw_sql(AssertSqlSafe(format!("USE {}", dbsql::ident(Engine::My, db)?))).execute(&mut *c).await.map_err(dberr)?;
                }
                if let Some(t) = tab {
                    if let Some(id) = backend_id(run_my(&mut c, "SELECT CONNECTION_ID()".into(), 1).await) {
                        self.running.lock().unwrap().insert(t.to_string(), id);
                    }
                }
                let r = run_my(&mut c, sql, limit).await;
                if r.is_err() {
                    let _ = raw_sql("ROLLBACK").execute(&mut *c).await;
                }
                r
            }
            Engine::Pg => {
                let pool = self.pg_pool(db).await?;
                let mut c = pool.acquire().await.map_err(dberr)?;
                let mode = if ro { "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY" } else { "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE" };
                raw_sql(mode).execute(&mut *c).await.map_err(dberr)?;
                let sp = if schema.is_empty() { "RESET search_path".to_string() } else { format!("SET search_path TO {}", dbsql::ident(Engine::Pg, schema)?) };
                raw_sql(AssertSqlSafe(sp)).execute(&mut *c).await.map_err(dberr)?;
                if let Some(t) = tab {
                    if let Some(id) = backend_id(run_pg(&mut c, "SELECT pg_backend_pid()".into(), 1).await) {
                        self.running.lock().unwrap().insert(t.to_string(), id);
                    }
                }
                let r = run_pg(&mut c, sql, limit).await;
                if r.is_err() {
                    let _ = raw_sql("ROLLBACK").execute(&mut *c).await;
                }
                r
            }
        }
    }

    /// Rows of the first result set (metadata queries).
    pub(crate) async fn rows(&self, db: &str, sql: String) -> Res<Vec<Vec<Option<String>>>> {
        Ok(self.exec(db, "", sql, 200_000, None).await?.into_iter().next().map(|s| s.rows).unwrap_or_default())
    }

    async fn cancel(&self, tab: &str) -> Res<()> {
        let Some(id) = self.running.lock().unwrap().get(tab).copied() else { return Ok(()) };
        match self.engine {
            Engine::My => {
                let mut c = self.my.as_ref().ok_or("Not connected")?.acquire().await.map_err(dberr)?;
                raw_sql(AssertSqlSafe(format!("KILL QUERY {id}"))).execute(&mut *c).await.map_err(dberr)?;
            }
            Engine::Pg => {
                let pool = self.pg_pool("").await?;
                let mut c = pool.acquire().await.map_err(dberr)?;
                raw_sql(AssertSqlSafe(format!("SELECT pg_cancel_backend({id})"))).execute(&mut *c).await.map_err(dberr)?;
            }
        }
        Ok(())
    }
}

fn backend_id(r: Res<Vec<QSet>>) -> Option<i64> {
    r.ok()?.into_iter().next()?.rows.into_iter().next()?.into_iter().next()?.and_then(|v| v.parse::<i64>().ok())
}

fn t(v: &Option<String>) -> String {
    v.clone().unwrap_or_default()
}
fn n(v: &Option<String>) -> i64 {
    v.as_deref().and_then(|s| s.trim().parse::<f64>().ok()).map(|f| f as i64).unwrap_or(0)
}
fn flag(v: &Option<String>) -> bool {
    matches!(v.as_deref(), Some("t") | Some("1") | Some("true") | Some("YES") | Some("yes"))
}

pub(crate) fn session(state: &AppState, id: &str, engine: &str) -> Res<(Arc<DbSession>, Engine)> {
    let e = Engine::parse(engine)?;
    Ok((state.db.get(id, e)?, e))
}

pub(crate) fn audit(state: &AppState, id: &str, action: &str, target: &str, ok: bool, detail: &str) {
    store::audit_for(state, id, "ui", "database", action, target, ok, detail, None);
}

// --------------------------------------------------------------- detection

#[derive(Serialize)]
pub struct Detected {
    engine: &'static str,
    label: &'static str,
    installed: bool,
    running: bool,
    version: String,
    port: u16,
    connected: bool,
    saved: bool,
}

#[derive(Serialize)]
pub struct DetectOut {
    engines: Vec<Detected>,
    /// the SSH user is root or can use sudo without asking for more
    can_manage: bool,
}

const DETECT: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin:/usr/libexec:/usr/local/bin"
for b in mariadb mysql; do p=$(command -v $b) && { echo "mysql_client=$p"; break; }; done
for b in mariadbd mysqld; do p=$(command -v $b) && { echo "mysql_server=$p"; break; }; done
p=$(command -v psql) && echo "pg_client=$p"
ls -d /usr/lib/postgresql/*/bin/postgres /usr/pgsql-*/bin/postgres 2>/dev/null | head -1 | sed 's/^/pg_server=/'
(pgrep -x mysqld || pgrep -x mariadbd) >/dev/null 2>&1 && echo mysql_running=1
pgrep -x postgres >/dev/null 2>&1 && echo pg_running=1
v=$( (mariadbd --version || mysqld --version || mysql --version) 2>/dev/null | head -1); echo "mysql_version=$v"
v=$( (psql --version) 2>/dev/null | head -1); echo "pg_version=$v"
"#;

fn saved_id(state: &AppState, id: &str, e: Engine) -> Option<String> {
    state.meta_of(id).map(|m| format!("db:{}:{}", m.key, e.key()))
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct Creds {
    host: String,
    port: u16,
    user: String,
    password: String,
}

fn load_saved(state: &AppState, id: &str, e: Engine) -> Option<Creds> {
    let sid = saved_id(state, id, e)?;
    if !state.vault.status().unlocked {
        return None;
    }
    let s = state.vault.get(&sid).ok()??;
    serde_json::from_str(&s.password?).ok()
}

#[tauri::command]
pub async fn db_detect(state: State<'_, AppState>, id: String) -> Res<DetectOut> {
    let c = conn(&state, &id)?;
    let out = c.run(DETECT, false, None).await?;
    let kv: HashMap<&str, &str> = out.stdout.lines().filter_map(|l| l.split_once('=')).collect();
    let g = |k: &str| kv.get(k).copied().unwrap_or("").trim().to_string();
    let can_manage = c.is_root || c.run("true", true, None).await.map(|o| o.code == Some(0)).unwrap_or(false);
    let mut engines = Vec::new();
    for (e, label, client, server, running, ver, port) in [
        (Engine::My, "MySQL / MariaDB", "mysql_client", "mysql_server", "mysql_running", "mysql_version", 3306u16),
        (Engine::Pg, "PostgreSQL", "pg_client", "pg_server", "pg_running", "pg_version", 5432u16),
    ] {
        let installed = !g(client).is_empty() || !g(server).is_empty();
        let running = g(running) == "1";
        engines.push(Detected {
            engine: e.key(),
            label,
            installed: installed || running,
            running,
            version: g(ver),
            port,
            connected: state.db.get(&id, e).is_ok(),
            saved: load_saved(&state, &id, e).is_some(),
        });
    }
    Ok(DetectOut { engines, can_manage })
}

// -------------------------------------------------------------- bootstrap

fn random_password() -> String {
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut out = String::from("Ea1-");
    while out.len() < 36 {
        let mut b = [0u8; 1];
        getrandom::fill(&mut b).expect("system random source");
        // reject the bytes that would bias the choice
        if (b[0] as usize) < A.len() * (256 / A.len()) {
            out.push(A[b[0] as usize % A.len()] as char);
        }
    }
    out
}

const MY_PRELUDE: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin:/usr/libexec:/usr/local/bin"
M=$(command -v mariadb || command -v mysql) || { echo "The MySQL/MariaDB client is not installed on this server" >&2; exit 20; }
ARGS=""
if $M -N -B -e 'select 1' >/dev/null 2>&1; then :
elif [ -r /etc/mysql/debian.cnf ] && $M --defaults-file=/etc/mysql/debian.cnf -N -B -e 'select 1' >/dev/null 2>&1; then ARGS="--defaults-file=/etc/mysql/debian.cnf"
else echo "root cannot sign in over the local socket on this server" >&2; exit 21; fi
A="$M $ARGS"
"#;

fn my_script(tail: &str) -> String {
    format!("{MY_PRELUDE}{tail}")
}

fn my_bootstrap_script() -> String {
    my_script("INFO=$($A -N -B -e 'select @@port, version()' 2>/dev/null) || exit 22\necho \"INFO\t$INFO\"\nexec $A -N -B\n")
}

const PG_PRELUDE: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin:/usr/libexec:/usr/local/bin"
P=$(command -v psql) || { echo "The PostgreSQL client is not installed on this server" >&2; exit 20; }
cd /tmp 2>/dev/null
pg() { if command -v runuser >/dev/null 2>&1; then runuser -u postgres -- "$P" -X -At -v ON_ERROR_STOP=1 "$@"; else su postgres -s /bin/sh -c "\"$P\" -X -At -v ON_ERROR_STOP=1"; fi; }
"#;

fn pg_bootstrap_script() -> String {
    format!(
        "{PG_PRELUDE}INFO=$(pg <<'EOS'\nselect current_setting('port') || E'\\t' || current_setting('server_version');\nEOS\n) || {{ echo \"the postgres account cannot sign in locally\" >&2; exit 21; }}\necho \"INFO\t$INFO\"\npg\n"
    )
}

fn bootstrap_sql(e: Engine, pw: &str) -> String {
    match e {
        Engine::My => {
            let mut s = String::new();
            for host in ["127.0.0.1", "localhost"] {
                s.push_str(&format!(
                    "CREATE USER IF NOT EXISTS '{ADMIN}'@'{host}' IDENTIFIED BY '{pw}';\nALTER USER '{ADMIN}'@'{host}' IDENTIFIED BY '{pw}';\nGRANT ALL PRIVILEGES ON *.* TO '{ADMIN}'@'{host}' WITH GRANT OPTION;\n"
                ));
            }
            s.push_str("FLUSH PRIVILEGES;\n");
            s
        }
        Engine::Pg => format!(
            "DO $$ BEGIN IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '{ADMIN}') THEN CREATE ROLE {ADMIN} LOGIN SUPERUSER; END IF; END $$;\nALTER ROLE {ADMIN} WITH LOGIN SUPERUSER PASSWORD '{pw}';\n"
        ),
    }
}

fn remove_sql(e: Engine) -> String {
    match e {
        Engine::My => format!("DROP USER IF EXISTS '{ADMIN}'@'127.0.0.1';\nDROP USER IF EXISTS '{ADMIN}'@'localhost';\nFLUSH PRIVILEGES;\n"),
        Engine::Pg => format!("DROP ROLE IF EXISTS {ADMIN};\n"),
    }
}

fn admin_error(out: &crate::ssh::ExecOut) -> String {
    let err = out.stderr.trim();
    let low = err.to_lowercase();
    if low.contains("a password is required") || low.contains("not in the sudoers") || low.contains("may not run sudo") || low.contains("no tty present") {
        return "NEED_CREDENTIALS|The SSH user cannot use sudo without a password, so the app cannot sign in for you.".into();
    }
    match out.code {
        Some(21) => format!("NEED_CREDENTIALS|{}", err.lines().last().unwrap_or("The local sign-in is not available")),
        Some(20) => err.to_string(),
        _ if err.is_empty() => format!("The setup command failed (exit {:?})", out.code),
        _ => err.to_string(),
    }
}

/// Create (or reset) the `edgepane_admin` account through the local socket. Returns the engine's port and version.
async fn bootstrap(c: &Conn, e: Engine, pw: &str) -> Res<(u16, String)> {
    let script = if e == Engine::My { my_bootstrap_script() } else { pg_bootstrap_script() };
    let out = c.run(&script, true, Some(bootstrap_sql(e, pw).into_bytes())).await?;
    if out.code != Some(0) {
        return Err(admin_error(&out));
    }
    let info = out.stdout.lines().find_map(|l| l.strip_prefix("INFO\t")).ok_or("The server did not report its port")?;
    let mut it = info.split('\t');
    let port: u16 = it.next().and_then(|p| p.trim().parse().ok()).unwrap_or(0);
    let version = it.next().unwrap_or("").trim().to_string();
    if port == 0 {
        return Err("The database is not listening on TCP (skip-networking). Turn TCP on, or connect with the Credentials option.".into());
    }
    Ok((port, version))
}

// ----------------------------------------------------------------- connect

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ConnectOpts {
    /// the user agreed to let the app create its own account through sudo
    bootstrap: bool,
    host: String,
    port: u16,
    user: String,
    password: String,
    remember: bool,
}

fn info(s: &DbSession) -> Value {
    json!({
        "engine": s.engine.key(), "version": s.version, "user": s.user, "managed": s.managed,
        "readonly": s.readonly.load(Ordering::Relaxed), "defaultDb": s.default_db,
    })
}

#[tauri::command]
pub async fn db_connect(state: State<'_, AppState>, id: String, engine: String, opts: ConnectOpts) -> Res<Value> {
    let e = Engine::parse(&engine)?;
    if let Ok(s) = state.db.get(&id, e) {
        return Ok(info(&s));
    }
    let c = conn(&state, &id)?;

    // Who are we signing in as?
    let (host, port, user, password, managed, mut version) = if !opts.user.is_empty() {
        let port = if opts.port == 0 { if e == Engine::My { 3306 } else { 5432 } } else { opts.port };
        (if opts.host.trim().is_empty() { "127.0.0.1".to_string() } else { opts.host.trim().to_string() }, port, opts.user.clone(), opts.password.clone(), false, String::new())
    } else if let Some(s) = load_saved(&state, &id, e) {
        (s.host, s.port, s.user, s.password, false, String::new())
    } else if opts.bootstrap {
        let pw = random_password();
        let (port, version) = bootstrap(&c, e, &pw).await?;
        audit(&state, &id, &format!("Enabled automatic {} access", if e == Engine::My { "MySQL/MariaDB" } else { "PostgreSQL" }), ADMIN, true, "created a localhost-only admin account");
        ("127.0.0.1".to_string(), port, ADMIN.to_string(), pw, true, version)
    } else {
        let can = c.is_root || c.run("true", true, None).await.map(|o| o.code == Some(0)).unwrap_or(false);
        return Err(format!("NEED_SETUP|{}", if can { "auto" } else { "manual" }));
    };

    let (local, tunnel) = c.forward(host, port).await?;
    let default_db = if e == Engine::Pg { "postgres".to_string() } else { String::new() };
    let opened: Res<(Option<MySqlPool>, Option<PgPool>)> = async {
        Ok(match e {
            Engine::My => (Some(open_my(local, &user, &password).await?), None),
            Engine::Pg => (None, Some(open_pg(local, &user, &password, &default_db).await?)),
        })
    }
    .await;
    let (my, pg) = match opened {
        Ok(p) => p,
        Err(err) => {
            tunnel.abort();
            audit(&state, &id, "Database sign-in failed", &user, false, &err.chars().take(200).collect::<String>());
            return Err(err);
        }
    };
    // Version
    let version_sql = "SELECT VERSION()";
    let v = match (&my, &pg) {
        (Some(p), _) => {
            let mut cn = p.acquire().await.map_err(dberr)?;
            run_my(&mut cn, version_sql.into(), 1).await
        }
        (_, Some(p)) => {
            let mut cn = p.acquire().await.map_err(dberr)?;
            run_pg(&mut cn, version_sql.into(), 1).await
        }
        _ => Ok(vec![]),
    };
    if let Some(v) = v.ok().and_then(|s| s.into_iter().next()).and_then(|s| s.rows.into_iter().next()).and_then(|r| r.into_iter().next().flatten()) {
        version = v;
    }

    let mut pools = HashMap::new();
    if let Some(p) = pg {
        pools.insert(default_db.clone(), p);
    }
    let session = Arc::new(DbSession {
        engine: e,
        managed,
        user: user.clone(),
        password,
        port: local,
        version,
        default_db,
        tunnel,
        my,
        pg: tokio::sync::Mutex::new(pools),
        readonly: AtomicBool::new(true),
        running: Mutex::new(HashMap::new()),
    });
    // Remember typed credentials in the vault (when there is one and it is open).
    if !opts.user.is_empty() && opts.remember {
        if let (Some(sid), true) = (saved_id(&state, &id, e), state.vault.status().unlocked) {
            let creds = Creds { host: opts.host.trim().to_string(), port: opts.port, user: opts.user.clone(), password: opts.password.clone() };
            if let Ok(js) = serde_json::to_string(&creds) {
                let _ = state.vault.put(&sid, Secret { password: Some(js), ..Default::default() });
            }
        }
    }
    let out = info(&session);
    state.db.sessions.lock().unwrap().insert((id.clone(), e), session);
    audit(&state, &id, "Opened database connection", &user, true, if managed { "automatic account" } else { "saved or typed credentials" });
    Ok(out)
}

#[tauri::command]
pub async fn db_disconnect(state: State<'_, AppState>, id: String, engine: String) -> Res<()> {
    let e = Engine::parse(&engine)?;
    let s = state.db.sessions.lock().unwrap().remove(&(id.clone(), e));
    if let Some(s) = s {
        s.close().await;
    }
    Ok(())
}

/// Forget saved credentials for this server and engine.
#[tauri::command]
pub async fn db_forget_saved(state: State<'_, AppState>, id: String, engine: String) -> Res<()> {
    let e = Engine::parse(&engine)?;
    if let Some(sid) = saved_id(&state, &id, e) {
        state.vault.remove(&sid)?;
    }
    Ok(())
}

/// Drop the `edgepane_admin` account the app created (and close the session that uses it).
#[tauri::command]
pub async fn db_remove_access(state: State<'_, AppState>, id: String, engine: String) -> Res<()> {
    let e = Engine::parse(&engine)?;
    let s = state.db.sessions.lock().unwrap().remove(&(id.clone(), e));
    if let Some(s) = s {
        s.close().await;
    }
    let c = conn(&state, &id)?;
    let script = if e == Engine::My { my_script("exec $A -N -B\n") } else { format!("{PG_PRELUDE}pg\n") };
    let out = c.run(&script, true, Some(remove_sql(e).into_bytes())).await?;
    let ok = out.code == Some(0);
    audit(&state, &id, "Removed automatic database access", ADMIN, ok, "");
    if ok { Ok(()) } else { Err(admin_error(&out)) }
}

#[tauri::command]
pub async fn db_set_readonly(state: State<'_, AppState>, id: String, engine: String, readonly: bool) -> Res<()> {
    let (s, _) = session(&state, &id, &engine)?;
    s.readonly.store(readonly, Ordering::Relaxed);
    audit(&state, &id, if readonly { "Database set to read-only" } else { "Database opened for changes" }, &s.user, true, "");
    Ok(())
}

// ----------------------------------------------------------------- browsing

#[tauri::command]
pub async fn db_databases(state: State<'_, AppState>, id: String, engine: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    Ok(match e {
        Engine::My => {
            let rows = s
                .rows("", "SELECT s.schema_name, s.default_character_set_name, s.default_collation_name, \
                    (SELECT COUNT(*) FROM information_schema.tables t WHERE t.table_schema = s.schema_name), \
                    COALESCE((SELECT SUM(t.data_length + t.index_length) FROM information_schema.tables t WHERE t.table_schema = s.schema_name), 0) \
                    FROM information_schema.schemata s ORDER BY s.schema_name".into())
                .await?;
            Value::Array(rows.iter().map(|r| json!({ "name": t(&r[0]), "charset": t(&r[1]), "collation": t(&r[2]), "tables": n(&r[3]), "size": n(&r[4]) })).collect())
        }
        Engine::Pg => {
            let rows = s
                .rows("", "SELECT datname, pg_encoding_to_char(encoding), datcollate, pg_get_userbyid(datdba), \
                    CASE WHEN has_database_privilege(datname, 'CONNECT') THEN pg_database_size(datname) ELSE 0 END, has_database_privilege(datname, 'CONNECT') \
                    FROM pg_database WHERE NOT datistemplate ORDER BY datname".into())
                .await?;
            Value::Array(rows.iter().map(|r| json!({ "name": t(&r[0]), "charset": t(&r[1]), "collation": t(&r[2]), "owner": t(&r[3]), "size": n(&r[4]), "tables": Value::Null, "connectable": flag(&r[5]) })).collect())
        }
    })
}

/// Tables, views, routines, triggers (and events) of one database. Postgres groups them by schema.
#[tauri::command]
pub async fn db_tree(state: State<'_, AppState>, id: String, engine: String, db: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    match e {
        Engine::My => {
            let d = dbsql::lit(e, &db)?;
            let tables = s.rows(&db, format!("SELECT table_name, table_type, engine, table_rows, COALESCE(data_length + index_length, 0), table_comment FROM information_schema.tables WHERE table_schema = {d} ORDER BY table_name")).await?;
            let routines = s.rows(&db, format!("SELECT routine_name, routine_type FROM information_schema.routines WHERE routine_schema = {d} ORDER BY routine_name")).await.unwrap_or_default();
            let triggers = s.rows(&db, format!("SELECT trigger_name, event_object_table FROM information_schema.triggers WHERE trigger_schema = {d} ORDER BY trigger_name")).await.unwrap_or_default();
            let events = s.rows(&db, format!("SELECT event_name FROM information_schema.events WHERE event_schema = {d} ORDER BY event_name")).await.unwrap_or_default();
            Ok(json!({ "schemas": [{
                "name": db,
                "tables": tables.iter().map(|r| json!({ "name": t(&r[0]), "kind": if t(&r[1]).contains("VIEW") { "view" } else { "table" }, "engine": t(&r[2]), "rows": n(&r[3]), "size": n(&r[4]), "comment": t(&r[5]) })).collect::<Vec<_>>(),
                "routines": routines.iter().map(|r| json!({ "name": t(&r[0]), "kind": t(&r[1]) })).collect::<Vec<_>>(),
                "triggers": triggers.iter().map(|r| json!({ "name": t(&r[0]), "table": t(&r[1]) })).collect::<Vec<_>>(),
                "events": events.iter().map(|r| json!({ "name": t(&r[0]) })).collect::<Vec<_>>(),
            }] }))
        }
        Engine::Pg => {
            const NOT_SYS: &str = "n.nspname NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema'";
            let schemas = s.rows(&db, "SELECT nspname FROM pg_namespace n WHERE nspname NOT LIKE 'pg\\_%' AND nspname <> 'information_schema' ORDER BY nspname".into()).await?;
            let tables = s.rows(&db, format!("SELECT n.nspname, c.relname, c.relkind, c.reltuples::bigint, pg_total_relation_size(c.oid), COALESCE(obj_description(c.oid), '') FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r','v','m','p','f') AND {NOT_SYS} ORDER BY n.nspname, c.relname")).await?;
            let routines = s.rows(&db, format!("SELECT n.nspname, p.proname, CASE p.prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE p.prokind IN ('f','p') AND {NOT_SYS} ORDER BY n.nspname, p.proname")).await.unwrap_or_default();
            let triggers = s.rows(&db, format!("SELECT n.nspname, tg.tgname, c.relname FROM pg_trigger tg JOIN pg_class c ON c.oid = tg.tgrelid JOIN pg_namespace n ON n.oid = c.relnamespace WHERE NOT tg.tgisinternal AND {NOT_SYS} ORDER BY n.nspname, tg.tgname")).await.unwrap_or_default();
            let out: Vec<Value> = schemas
                .iter()
                .map(|sr| {
                    let name = t(&sr[0]);
                    let kind = |k: &str| match k {
                        "v" => "view",
                        "m" => "matview",
                        "f" => "foreign",
                        _ => "table",
                    };
                    json!({
                        "name": name,
                        "tables": tables.iter().filter(|r| t(&r[0]) == name).map(|r| json!({ "name": t(&r[1]), "kind": kind(&t(&r[2])), "rows": n(&r[3]).max(0), "size": n(&r[4]), "comment": t(&r[5]) })).collect::<Vec<_>>(),
                        "routines": routines.iter().filter(|r| t(&r[0]) == name).map(|r| json!({ "name": t(&r[1]), "kind": t(&r[2]) })).collect::<Vec<_>>(),
                        "triggers": triggers.iter().filter(|r| t(&r[0]) == name).map(|r| json!({ "name": t(&r[1]), "table": t(&r[2]) })).collect::<Vec<_>>(),
                        "events": [],
                    })
                })
                .collect();
            Ok(json!({ "schemas": out }))
        }
    }
}

#[tauri::command]
pub async fn db_describe(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    match e {
        Engine::My => {
            let (d, tb) = (dbsql::lit(e, &db)?, dbsql::lit(e, &table)?);
            let cols = s.rows(&db, format!("SELECT column_name, column_type, is_nullable, column_default, column_key, extra, column_comment FROM information_schema.columns WHERE table_schema = {d} AND table_name = {tb} ORDER BY ordinal_position")).await?;
            let idx = s.rows(&db, format!("SELECT index_name, non_unique, GROUP_CONCAT(column_name ORDER BY seq_in_index SEPARATOR '|||'), index_type FROM information_schema.statistics WHERE table_schema = {d} AND table_name = {tb} GROUP BY index_name, non_unique, index_type ORDER BY index_name = 'PRIMARY' DESC, index_name")).await?;
            let fks = s.rows(&db, format!("SELECT k.constraint_name, GROUP_CONCAT(k.column_name ORDER BY k.ordinal_position SEPARATOR '|||'), k.referenced_table_schema, k.referenced_table_name, GROUP_CONCAT(k.referenced_column_name ORDER BY k.ordinal_position SEPARATOR '|||'), r.update_rule, r.delete_rule FROM information_schema.key_column_usage k JOIN information_schema.referential_constraints r ON r.constraint_schema = k.constraint_schema AND r.constraint_name = k.constraint_name AND r.table_name = k.table_name WHERE k.table_schema = {d} AND k.table_name = {tb} AND k.referenced_table_name IS NOT NULL GROUP BY k.constraint_name, k.referenced_table_schema, k.referenced_table_name, r.update_rule, r.delete_rule ORDER BY k.constraint_name")).await.unwrap_or_default();
            let ddl = s.rows(&db, format!("SHOW CREATE TABLE {}", dbsql::qualified(e, &db, "", &table)?)).await.ok().and_then(|r| r.into_iter().next()).and_then(|r| r.get(1).cloned().flatten()).unwrap_or_default();
            let split = |v: &Option<String>| t(v).split("|||").map(str::to_string).collect::<Vec<_>>();
            Ok(json!({
                "columns": cols.iter().map(|r| json!({ "name": t(&r[0]), "type": t(&r[1]), "nullable": t(&r[2]) == "YES", "default": r[3], "key": t(&r[4]), "extra": t(&r[5]), "comment": t(&r[6]) })).collect::<Vec<_>>(),
                "indexes": idx.iter().map(|r| json!({ "name": t(&r[0]), "unique": t(&r[1]) == "0", "primary": t(&r[0]) == "PRIMARY", "columns": split(&r[2]), "type": t(&r[3]) })).collect::<Vec<_>>(),
                "fks": fks.iter().map(|r| json!({ "name": t(&r[0]), "columns": split(&r[1]), "definition": format!("({}) → {}.{} ({})  on update {}, on delete {}", split(&r[1]).join(", "), t(&r[2]), t(&r[3]), split(&r[4]).join(", "), t(&r[5]).to_lowercase(), t(&r[6]).to_lowercase()) })).collect::<Vec<_>>(),
                "ddl": ddl,
            }))
        }
        Engine::Pg => {
            let schema = if schema.is_empty() { "public".to_string() } else { schema };
            let reg = dbsql::lit(e, &dbsql::qualified(e, &db, &schema, &table)?)?;
            let cols = s.rows(&db, format!("SELECT a.attname, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull, pg_get_expr(d.adbin, d.adrelid), \
                CASE WHEN EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY(i.indkey)) THEN 'PRI' ELSE '' END, \
                CASE WHEN a.attidentity <> '' THEN 'identity' WHEN a.attgenerated <> '' THEN 'generated' ELSE '' END, COALESCE(col_description(a.attrelid, a.attnum), '') \
                FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                WHERE a.attrelid = to_regclass({reg}) AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum")).await?;
            let idx = s.rows(&db, format!("SELECT i.relname, ix.indisunique, ix.indisprimary, am.amname, pg_get_indexdef(ix.indexrelid), \
                (SELECT string_agg(a.attname, '|||' ORDER BY k.ord) FROM unnest(ix.indkey) WITH ORDINALITY AS k(attnum, ord) JOIN pg_attribute a ON a.attrelid = ix.indrelid AND a.attnum = k.attnum) \
                FROM pg_index ix JOIN pg_class i ON i.oid = ix.indexrelid JOIN pg_am am ON am.oid = i.relam WHERE ix.indrelid = to_regclass({reg}) ORDER BY ix.indisprimary DESC, i.relname")).await?;
            let cons = s.rows(&db, format!("SELECT conname, contype, pg_get_constraintdef(oid) FROM pg_constraint WHERE conrelid = to_regclass({reg}) ORDER BY contype, conname")).await.unwrap_or_default();
            let kind = s.rows(&db, format!("SELECT c.relkind, COALESCE(pg_get_viewdef(c.oid, true), '') FROM pg_class c WHERE c.oid = to_regclass({reg})")).await.unwrap_or_default();
            let qn = dbsql::qualified(e, &db, &schema, &table)?;
            let ddl = if let Some(k) = kind.first().filter(|k| matches!(t(&k[0]).as_str(), "v" | "m")) {
                format!("CREATE {}VIEW {qn} AS\n{}", if t(&k[0]) == "m" { "MATERIALIZED " } else { "" }, t(&k[1]))
            } else {
                let mut lines: Vec<String> = cols
                    .iter()
                    .map(|r| {
                        let mut l = format!("  {} {}", dbsql::ident(e, &t(&r[0])).unwrap_or_default(), t(&r[1]));
                        if !flag(&r[2]) {
                            l.push_str(" NOT NULL");
                        }
                        if let Some(d) = &r[3] {
                            l.push_str(&format!(" DEFAULT {d}"));
                        }
                        l
                    })
                    .collect();
                for c in &cons {
                    lines.push(format!("  CONSTRAINT {} {}", dbsql::ident(e, &t(&c[0])).unwrap_or_default(), t(&c[2])));
                }
                let mut ddl = format!("CREATE TABLE {qn} (\n{}\n);", lines.join(",\n"));
                for r in idx.iter().filter(|r| !flag(&r[2])) {
                    ddl.push_str(&format!("\n{};", t(&r[4])));
                }
                ddl
            };
            let split = |v: &Option<String>| t(v).split("|||").filter(|x| !x.is_empty()).map(str::to_string).collect::<Vec<_>>();
            Ok(json!({
                "columns": cols.iter().map(|r| json!({ "name": t(&r[0]), "type": t(&r[1]), "nullable": flag(&r[2]), "default": r[3], "key": t(&r[4]), "extra": t(&r[5]), "comment": t(&r[6]) })).collect::<Vec<_>>(),
                "indexes": idx.iter().map(|r| json!({ "name": t(&r[0]), "unique": flag(&r[1]), "primary": flag(&r[2]), "type": t(&r[3]), "definition": t(&r[4]), "columns": split(&r[5]) })).collect::<Vec<_>>(),
                "fks": cons.iter().filter(|c| t(&c[1]) == "f").map(|c| json!({ "name": t(&c[0]), "columns": [], "definition": t(&c[2]) })).collect::<Vec<_>>(),
                "constraints": cons.iter().filter(|c| matches!(t(&c[1]).as_str(), "c" | "u")).map(|c| json!({ "name": t(&c[0]), "definition": t(&c[2]) })).collect::<Vec<_>>(),
                "ddl": ddl,
            }))
        }
    }
}

/// DDL text of a view, routine or trigger (for the structure tab of non-table objects).
#[tauri::command]
pub async fn db_object_source(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, kind: String, name: String) -> Res<String> {
    let (s, e) = session(&state, &id, &engine)?;
    match (e, kind.as_str()) {
        (Engine::My, "PROCEDURE" | "FUNCTION") => {
            let sql = format!("SHOW CREATE {kind} {}", dbsql::qualified(e, &db, "", &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.get(2).cloned().flatten()).unwrap_or_default())
        }
        (Engine::My, "trigger") => {
            let sql = format!("SHOW CREATE TRIGGER {}", dbsql::qualified(e, &db, "", &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.get(2).cloned().flatten()).unwrap_or_default())
        }
        (Engine::My, "event") => {
            let sql = format!("SHOW CREATE EVENT {}", dbsql::qualified(e, &db, "", &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.get(3).cloned().flatten()).unwrap_or_default())
        }
        (Engine::Pg, "PROCEDURE" | "FUNCTION") => {
            let sql = format!("SELECT pg_get_functiondef(p.oid) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE n.nspname = {} AND p.proname = {} LIMIT 1", dbsql::lit(e, if schema.is_empty() { "public" } else { &schema })?, dbsql::lit(e, &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.into_iter().next().flatten()).unwrap_or_default())
        }
        (Engine::Pg, "trigger") => {
            let sql = format!("SELECT pg_get_triggerdef(tg.oid) FROM pg_trigger tg JOIN pg_class c ON c.oid = tg.tgrelid JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = {} AND tg.tgname = {} LIMIT 1", dbsql::lit(e, if schema.is_empty() { "public" } else { &schema })?, dbsql::lit(e, &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.into_iter().next().flatten()).unwrap_or_default())
        }
        _ => Err("No source is available for that object".into()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowsReq {
    db: String,
    #[serde(default)]
    schema: String,
    table: String,
    #[serde(default)]
    filters: Vec<Filter>,
    sort_col: Option<String>,
    #[serde(default)]
    sort_desc: bool,
    #[serde(default)]
    offset: u64,
    limit: u64,
}

#[tauri::command]
pub async fn db_rows(state: State<'_, AppState>, id: String, engine: String, req: RowsReq) -> Res<QOut> {
    let (s, e) = session(&state, &id, &engine)?;
    let sql = dbsql::rows_sql(e, &req.db, &req.schema, &req.table, &req.filters, req.sort_col.as_deref().filter(|c| !c.is_empty()).map(|c| (c, req.sort_desc)), req.offset, req.limit.clamp(1, 10_000))?;
    let started = Instant::now();
    let sets = s.exec(&req.db, &req.schema, sql, 10_000, None).await?;
    Ok(QOut { sets, ms: started.elapsed().as_millis() as u64 })
}

#[tauri::command]
pub async fn db_count(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String, filters: Vec<Filter>) -> Res<i64> {
    let (s, e) = session(&state, &id, &engine)?;
    let sql = format!("SELECT COUNT(*) FROM {}{}", dbsql::qualified(e, &db, &schema, &table)?, dbsql::where_clause(e, &filters)?);
    Ok(s.rows(&db, sql).await?.first().map(|r| n(&r[0])).unwrap_or(0))
}

// ------------------------------------------------------------------- query

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryReq {
    #[serde(default)]
    db: String,
    #[serde(default)]
    schema: String,
    sql: String,
    #[serde(default)]
    tab: String,
    #[serde(default)]
    limit: usize,
    #[serde(default)]
    confirmed: bool,
}

/// Run SQL typed by the user. Writes are refused in read-only mode, and risky statements need `confirmed`.
#[tauri::command]
pub async fn db_query(state: State<'_, AppState>, id: String, engine: String, req: QueryReq) -> Res<QOut> {
    let (s, e) = session(&state, &id, &engine)?;
    let v = dbsql::classify(&req.sql, e);
    if !v.read_only {
        s.require_write()?;
        if let (Some(why), false) = (&v.danger, req.confirmed) {
            return Err(format!("CONFIRM|This statement {why}."));
        }
    }
    if e == Engine::Pg && !v.read_only {
        let low = req.sql.to_lowercase();
        if low.contains("drop") && low.contains("database") {
            s.release_pools().await;
        }
    }
    let started = Instant::now();
    let tab = (!req.tab.is_empty()).then_some(req.tab.as_str());
    let r = s.exec(&req.db, &req.schema, req.sql.clone(), if req.limit == 0 { 1000 } else { req.limit.min(100_000) }, tab).await;
    if !v.read_only {
        let target = if req.db.is_empty() { s.user.clone() } else { req.db.clone() };
        audit(&state, &id, &format!("Ran SQL: {}", v.verbs.join(", ").to_uppercase()), &target, r.is_ok(), &r.as_ref().err().map(|x| x.chars().take(160).collect::<String>()).unwrap_or_default());
    }
    Ok(QOut { sets: r?, ms: started.elapsed().as_millis() as u64 })
}

#[tauri::command]
pub async fn db_cancel(state: State<'_, AppState>, id: String, engine: String, tab: String) -> Res<()> {
    let (s, _) = session(&state, &id, &engine)?;
    s.cancel(&tab).await
}

/// The statements for a structure or user action, for the UI to show before they run.
#[tauri::command]
pub async fn db_build(engine: String, kind: String, args: Value) -> Res<Vec<String>> {
    dbsql::build(Engine::parse(&engine)?, &kind, &args)
}

// ------------------------------------------------------------- row editing

#[derive(Deserialize)]
pub struct KeyVal {
    col: String,
    cell: Cell,
}

fn key_where(e: Engine, key: &[KeyVal]) -> Res<String> {
    if key.is_empty() {
        return Err("This table has no primary key, so its rows cannot be edited safely".into());
    }
    let mut parts = Vec::new();
    for k in key {
        let c = dbsql::ident(e, &k.col)?;
        parts.push(match &k.cell {
            Cell::Null => format!("{c} IS NULL"),
            other => format!("{c} = {}", dbsql::cell_sql(e, other)?),
        });
    }
    Ok(parts.join(" AND "))
}

fn key_names(key: &[KeyVal]) -> String {
    key.iter().map(|k| k.col.as_str()).collect::<Vec<_>>().join(", ")
}

#[tauri::command]
pub async fn db_row_update(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String, key: Vec<KeyVal>, changes: Vec<KeyVal>) -> Res<u64> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    if changes.is_empty() {
        return Ok(0);
    }
    let sets = changes.iter().map(|c| Ok(format!("{} = {}", dbsql::ident(e, &c.col)?, dbsql::cell_sql(e, &c.cell)?))).collect::<Res<Vec<_>>>()?.join(", ");
    let sql = format!("UPDATE {} SET {} WHERE {}{}", dbsql::qualified(e, &db, &schema, &table)?, sets, key_where(e, &key)?, if e == Engine::My { " LIMIT 1" } else { "" });
    let r = s.exec(&db, &schema, sql, 1, None).await;
    audit(&state, &id, "Edited a row", &format!("{db}.{table}"), r.is_ok(), &format!("columns: {}; key: {}", changes.iter().map(|c| c.col.as_str()).collect::<Vec<_>>().join(", "), key_names(&key)));
    Ok(r?.first().map(|x| x.affected).unwrap_or(0))
}

#[tauri::command]
pub async fn db_row_insert(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String, values: Vec<KeyVal>) -> Res<u64> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    let q = dbsql::qualified(e, &db, &schema, &table)?;
    let sql = if values.is_empty() {
        if e == Engine::My { format!("INSERT INTO {q} () VALUES ()") } else { format!("INSERT INTO {q} DEFAULT VALUES") }
    } else {
        let cols = values.iter().map(|v| dbsql::ident(e, &v.col)).collect::<Res<Vec<_>>>()?.join(", ");
        let vals = values.iter().map(|v| dbsql::cell_sql(e, &v.cell)).collect::<Res<Vec<_>>>()?.join(", ");
        format!("INSERT INTO {q} ({cols}) VALUES ({vals})")
    };
    let r = s.exec(&db, &schema, sql, 1, None).await;
    audit(&state, &id, "Added a row", &format!("{db}.{table}"), r.is_ok(), "");
    Ok(r?.first().map(|x| x.affected).unwrap_or(0))
}

#[tauri::command]
pub async fn db_row_delete(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String, keys: Vec<Vec<KeyVal>>) -> Res<u64> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    if keys.is_empty() {
        return Ok(0);
    }
    let q = dbsql::qualified(e, &db, &schema, &table)?;
    let mut sql = String::from(if e == Engine::My { "START TRANSACTION;\n" } else { "BEGIN;\n" });
    for k in &keys {
        sql.push_str(&format!("DELETE FROM {q} WHERE {}{};\n", key_where(e, k)?, if e == Engine::My { " LIMIT 1" } else { "" }));
    }
    sql.push_str("COMMIT;");
    let r = s.exec(&db, &schema, sql, 1, None).await;
    audit(&state, &id, "Deleted rows", &format!("{db}.{table}"), r.is_ok(), &format!("{} row(s) by {}", keys.len(), keys.first().map(|k| key_names(k)).unwrap_or_default()));
    let sets = r?;
    Ok(sets.iter().map(|x| x.affected).sum())
}

// ----------------------------------------------------- users & server tools

#[tauri::command]
pub async fn db_users(state: State<'_, AppState>, id: String, engine: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    Ok(match e {
        Engine::My => {
            let r = s.rows("", "SELECT User, Host, plugin FROM mysql.user ORDER BY User, Host".into()).await?;
            Value::Array(r.iter().map(|r| json!({ "user": t(&r[0]), "host": t(&r[1]), "plugin": t(&r[2]) })).collect())
        }
        Engine::Pg => {
            let r = s.rows("", "SELECT rolname, rolsuper, rolcreatedb, rolcreaterole, rolcanlogin, rolconnlimit, COALESCE(rolvaliduntil::text, '') FROM pg_roles WHERE rolname NOT LIKE 'pg\\_%' ORDER BY rolname".into()).await?;
            Value::Array(r.iter().map(|r| json!({ "user": t(&r[0]), "superuser": flag(&r[1]), "createdb": flag(&r[2]), "createrole": flag(&r[3]), "login": flag(&r[4]), "connLimit": n(&r[5]), "validUntil": t(&r[6]) })).collect())
        }
    })
}

#[tauri::command]
pub async fn db_grants(state: State<'_, AppState>, id: String, engine: String, user: String, host: String) -> Res<Vec<String>> {
    let (s, e) = session(&state, &id, &engine)?;
    match e {
        Engine::My => {
            let sql = format!("SHOW GRANTS FOR {}@{}", dbsql::lit(e, &user)?, dbsql::lit(e, if host.is_empty() { "%" } else { &host })?);
            Ok(s.rows("", sql).await?.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect())
        }
        Engine::Pg => {
            let u = dbsql::lit(e, &user)?;
            let mut out = Vec::new();
            for r in s.rows("", format!("SELECT d.datname, concat_ws(', ', CASE WHEN has_database_privilege({u}, d.datname, 'CONNECT') THEN 'CONNECT' END, CASE WHEN has_database_privilege({u}, d.datname, 'CREATE') THEN 'CREATE' END, CASE WHEN has_database_privilege({u}, d.datname, 'TEMPORARY') THEN 'TEMPORARY' END) FROM pg_database d WHERE NOT d.datistemplate ORDER BY 1")).await? {
                if !t(&r[1]).is_empty() {
                    out.push(format!("{} ON DATABASE {}", t(&r[1]), t(&r[0])));
                }
            }
            for r in s.rows("", format!("SELECT table_schema, table_name, string_agg(privilege_type, ', ' ORDER BY privilege_type) FROM information_schema.role_table_grants WHERE grantee = {u} GROUP BY 1, 2 ORDER BY 1, 2")).await.unwrap_or_default() {
                out.push(format!("{} ON {}.{}", t(&r[2]), t(&r[0]), t(&r[1])));
            }
            for r in s.rows("", format!("SELECT b.rolname FROM pg_auth_members m JOIN pg_roles b ON b.oid = m.roleid JOIN pg_roles r ON r.oid = m.member WHERE r.rolname = {u} ORDER BY 1")).await.unwrap_or_default() {
                out.push(format!("MEMBER OF {}", t(&r[0])));
            }
            Ok(out)
        }
    }
}

#[tauri::command]
pub async fn db_processes(state: State<'_, AppState>, id: String, engine: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    let r = match e {
        Engine::My => s.rows("", "SELECT id, user, host, COALESCE(db, ''), command, time, COALESCE(state, ''), COALESCE(LEFT(info, 500), '') FROM information_schema.processlist ORDER BY time DESC".into()).await?,
        Engine::Pg => s.rows("", "SELECT pid, COALESCE(usename, ''), COALESCE(client_addr::text, ''), COALESCE(datname, ''), COALESCE(state, ''), COALESCE(EXTRACT(EPOCH FROM (now() - query_start))::bigint, 0), COALESCE(wait_event, ''), left(COALESCE(query, ''), 500) FROM pg_stat_activity WHERE pid <> pg_backend_pid() AND backend_type = 'client backend' ORDER BY query_start NULLS LAST".into()).await?,
    };
    Ok(Value::Array(r.iter().map(|r| json!({ "id": n(&r[0]), "user": t(&r[1]), "host": t(&r[2]), "db": t(&r[3]), "state": t(&r[4]), "secs": n(&r[5]), "detail": t(&r[6]), "info": t(&r[7]) })).collect()))
}

#[tauri::command]
pub async fn db_kill(state: State<'_, AppState>, id: String, engine: String, pid: i64) -> Res<()> {
    let (s, e) = session(&state, &id, &engine)?;
    let sql = if e == Engine::My { format!("KILL {pid}") } else { format!("SELECT pg_terminate_backend({pid})") };
    let r = s.exec("", "", sql, 1, None).await;
    audit(&state, &id, "Ended a database process", &pid.to_string(), r.is_ok(), "");
    r.map(|_| ())
}

#[tauri::command]
pub async fn db_variables(state: State<'_, AppState>, id: String, engine: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    let (vars, status) = match e {
        Engine::My => ("SHOW GLOBAL VARIABLES".to_string(), "SHOW GLOBAL STATUS".to_string()),
        Engine::Pg => (
            "SELECT name, setting, COALESCE(unit, ''), short_desc FROM pg_settings ORDER BY name".to_string(),
            "SELECT datname, numbackends, xact_commit, xact_rollback, blks_read, blks_hit, tup_returned, tup_fetched, tup_inserted, tup_updated, tup_deleted FROM pg_stat_database WHERE datname IS NOT NULL ORDER BY datname".to_string(),
        ),
    };
    let one = |sets: Vec<QSet>| sets.into_iter().next().unwrap_or_default();
    let (a, b) = (one(s.exec("", "", vars, 20_000, None).await?), one(s.exec("", "", status, 20_000, None).await?));
    Ok(json!({ "variables": a, "status": b }))
}

// ------------------------------------------------------------ files: export

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReq {
    db: String,
    #[serde(default)]
    schema: String,
    table: String,
    format: String,
    path: String,
    #[serde(default)]
    filters: Vec<Filter>,
}

/// Write a whole table (or the filtered part of it) to a local file as CSV, JSON or SQL INSERTs.
#[tauri::command]
pub async fn db_export_table(state: State<'_, AppState>, id: String, engine: String, req: ExportReq) -> Res<u64> {
    use std::io::Write;
    let (s, e) = session(&state, &id, &engine)?;
    if !matches!(req.format.as_str(), "csv" | "json" | "sql" | "xlsx") {
        return Err("Unknown export format".into());
    }
    let q = dbsql::qualified(e, &req.db, &req.schema, &req.table)?;
    let sql = format!("SELECT * FROM {q}{}", dbsql::where_clause(e, &req.filters)?);
    let file = std::fs::File::create(&req.path).map_err(|x| format!("Cannot write the file: {x}"))?;
    let mut w = std::io::BufWriter::new(file);
    let mut count = 0u64;
    let mut cols: Vec<(String, String)> = Vec::new();
    let mut first = true;
    let mut xrows: Vec<Vec<Option<String>>> = Vec::new();
    macro_rules! each_row {
        ($row:expr, $cells:expr) => {{
            let cells: Vec<Option<String>> = $cells;
            if first {
                match req.format.as_str() {
                    "csv" => writeln!(w, "{}", cols.iter().map(|c| dbsql::csv_field(&c.0)).collect::<Vec<_>>().join(",")).map_err(|x| x.to_string())?,
                    "json" => write!(w, "[").map_err(|x| x.to_string())?,
                    _ => {}
                }
                first = false;
            }
            match req.format.as_str() {
                "xlsx" => {
                    if xrows.len() >= crate::xlsx::MAX_ROWS {
                        return Err(format!("Excel sheets hold at most {} rows. Export as CSV instead, or add a filter.", crate::xlsx::MAX_ROWS));
                    }
                    xrows.push(cells);
                }
                "csv" => writeln!(w, "{}", cells.iter().map(|c| c.as_deref().map(dbsql::csv_field).unwrap_or_default()).collect::<Vec<_>>().join(",")).map_err(|x| x.to_string())?,
                "json" => {
                    let obj: serde_json::Map<String, Value> = cols.iter().zip(&cells).map(|(c, v)| (c.0.clone(), v.clone().map(Value::String).unwrap_or(Value::Null))).collect();
                    write!(w, "{}\n{}", if count == 0 { "" } else { "," }, Value::Object(obj)).map_err(|x| x.to_string())?
                }
                _ => {
                    let names = cols.iter().map(|c| dbsql::ident(e, &c.0)).collect::<Res<Vec<_>>>()?.join(", ");
                    let vals = cells.iter().map(|c| match c { Some(v) => dbsql::lit(e, v), None => Ok("NULL".to_string()) }).collect::<Res<Vec<_>>>()?.join(", ");
                    writeln!(w, "INSERT INTO {q} ({names}) VALUES ({vals});").map_err(|x| x.to_string())?
                }
            }
            count += 1;
        }};
    }
    match e {
        Engine::My => {
            let mut c = s.my.as_ref().ok_or("Not connected")?.acquire().await.map_err(dberr)?;
            raw_sql(AssertSqlSafe(format!("USE {}", dbsql::ident(e, &req.db)?))).execute(&mut *c).await.map_err(dberr)?;
            let mut stream = raw_sql(AssertSqlSafe(sql)).fetch(&mut *c);
            while let Some(row) = stream.next().await {
                let row = row.map_err(dberr)?;
                if cols.is_empty() {
                    cols = row.columns().iter().map(|c| (c.name().to_string(), c.type_info().name().to_string())).collect();
                }
                let cells = (0..cols.len()).map(|i| my_cell(row.try_get_unchecked::<Option<&[u8]>, _>(i).ok().flatten(), &cols[i].1, true)).collect();
                each_row!(row, cells);
            }
        }
        Engine::Pg => {
            let pool = s.pg_pool(&req.db).await?;
            let mut c = pool.acquire().await.map_err(dberr)?;
            let mut stream = raw_sql(AssertSqlSafe(sql)).fetch(&mut *c);
            while let Some(row) = stream.next().await {
                let row = row.map_err(dberr)?;
                if cols.is_empty() {
                    cols = row.columns().iter().map(|c| (c.name().to_string(), c.type_info().name().to_string())).collect();
                }
                let cells = (0..cols.len()).map(|i| pg_cell(row.try_get_unchecked::<Option<String>, _>(i).ok().flatten(), &cols[i].1, true)).collect();
                each_row!(row, cells);
            }
        }
    }
    if req.format == "json" {
        write!(w, "{}]\n", if first { "" } else { "\n" }).map_err(|x| x.to_string())?;
    }
    if req.format == "xlsx" {
        let names: Vec<String> = cols.iter().map(|c| c.0.clone()).collect();
        let types: Vec<String> = cols.iter().map(|c| c.1.clone()).collect();
        w.write_all(&crate::xlsx::build(&names, &types, &xrows)?).map_err(|x| x.to_string())?;
    }
    w.flush().map_err(|x| x.to_string())?;
    audit(&state, &id, "Exported a table", &format!("{}.{}", req.db, req.table), true, &format!("{count} rows as {}", req.format));
    Ok(count)
}

/// Save text produced in the UI (a query result as CSV / JSON / SQL) to a local file.
#[tauri::command]
pub async fn db_write_file(path: String, content: String) -> Res<()> {
    std::fs::write(&path, content).map_err(|x| format!("Cannot write the file: {x}"))
}

/// Save rows already in the UI (the current page or a query result) as an Excel workbook.
#[tauri::command]
pub async fn db_write_xlsx(path: String, columns: Vec<String>, types: Vec<String>, rows: Vec<Vec<Option<String>>>) -> Res<()> {
    let bytes = crate::xlsx::build(&columns, &types, &rows)?;
    std::fs::write(&path, bytes).map_err(|x| format!("Cannot write the file: {x}"))
}

#[derive(Serialize)]
pub struct CsvHead {
    rows: Vec<Vec<String>>,
    total: usize,
}

/// First rows of a CSV file, so the user can check the delimiter and the columns before importing.
#[tauri::command]
pub async fn db_csv_head(path: String, delimiter: String) -> Res<CsvHead> {
    let text = std::fs::read_to_string(&path).map_err(|x| format!("Cannot read the file: {x}"))?;
    let rows = dbsql::parse_csv(&text, delimiter.chars().next().unwrap_or(','));
    Ok(CsvHead { total: rows.len(), rows: rows.into_iter().take(8).collect() })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReq {
    db: String,
    #[serde(default)]
    schema: String,
    table: String,
    path: String,
    delimiter: String,
    has_header: bool,
    /// target column for each CSV column, in file order; an empty name skips that CSV column
    columns: Vec<String>,
    #[serde(default)]
    empty_as_null: bool,
}

/// Insert the rows of a CSV file into a table, in one transaction.
#[tauri::command]
pub async fn db_import_csv(state: State<'_, AppState>, id: String, engine: String, req: ImportReq) -> Res<u64> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    let text = std::fs::read_to_string(&req.path).map_err(|x| format!("Cannot read the file: {x}"))?;
    let mut rows = dbsql::parse_csv(&text, req.delimiter.chars().next().unwrap_or(','));
    if req.has_header && !rows.is_empty() {
        rows.remove(0);
    }
    let picks: Vec<(usize, &String)> = req.columns.iter().enumerate().filter(|(_, c)| !c.is_empty()).collect();
    if picks.is_empty() {
        return Err("Choose at least one column to import".into());
    }
    let q = dbsql::qualified(e, &req.db, &req.schema, &req.table)?;
    let names = picks.iter().map(|(_, c)| dbsql::ident(e, c)).collect::<Res<Vec<_>>>()?.join(", ");
    let mut sql = String::from(if e == Engine::My { "START TRANSACTION;\n" } else { "BEGIN;\n" });
    for chunk in rows.chunks(200) {
        let mut tuples = Vec::new();
        for r in chunk {
            let vals = picks
                .iter()
                .map(|(i, _)| match r.get(*i) {
                    Some(v) if !(req.empty_as_null && v.is_empty()) => dbsql::lit(e, v),
                    _ => Ok("NULL".to_string()),
                })
                .collect::<Res<Vec<_>>>()?;
            tuples.push(format!("({})", vals.join(", ")));
        }
        sql.push_str(&format!("INSERT INTO {q} ({names}) VALUES {};\n", tuples.join(", ")));
    }
    sql.push_str("COMMIT;");
    let total = rows.len() as u64;
    let r = s.exec(&req.db, &req.schema, sql, 1, None).await;
    audit(&state, &id, "Imported CSV", &format!("{}.{}", req.db, req.table), r.is_ok(), &format!("{total} rows"));
    r?;
    Ok(total)
}

// ------------------------------------------------------- backup & restore

/// The script that writes a dump of one database (or all, when `db` is empty) to its standard output. It ends in
/// `exec`, so run it on its own or inside a subshell. Used by the backup app too.
pub(crate) fn dump_script(e: Engine, db: &str) -> String {
    match e {
        Engine::My => my_script(&format!(
            "D=$(command -v mariadb-dump || command -v mysqldump) || {{ echo 'mysqldump is not installed on this server' >&2; exit 20; }}\nexec $D $ARGS --single-transaction --routines --triggers --events {}\n",
            if db.is_empty() { "--all-databases".to_string() } else { format!("--databases {}", sq(db)) }
        )),
        Engine::Pg => format!(
            "{PG_PRELUDE}D=$(command -v {}) || {{ echo '{} is not installed on this server' >&2; exit 20; }}
command -v runuser >/dev/null 2>&1 || {{ echo 'runuser is not available on this server' >&2; exit 20; }}
exec runuser -u postgres -- \"$D\" {}
",
            if db.is_empty() { "pg_dumpall" } else { "pg_dump" },
            if db.is_empty() { "pg_dumpall" } else { "pg_dump" },
            if db.is_empty() { String::new() } else { sq(db) },
        ),
    }
}

/// The script that feeds standard input (a dump, gunzipped first when `gz`) into a database.
pub(crate) fn restore_script(e: Engine, db: &str, gz: bool) -> String {
    let feed = if gz { "gunzip -c | " } else { "" };
    match e {
        Engine::My => my_script(&format!("{feed}$A {}\n", if db.is_empty() { String::new() } else { sq(db) })),
        Engine::Pg => format!("{PG_PRELUDE}{feed}pg -d {}\n", if db.is_empty() { "postgres".to_string() } else { sq(db) }),
    }
}

/// Back up one database (or all of them) to a local `.sql` file. Runs on the server as root, through the local socket.
#[tauri::command]
pub async fn db_backup(state: State<'_, AppState>, id: String, engine: String, db: String, path: String) -> Res<()> {
    let e = Engine::parse(&engine)?;
    let c = conn(&state, &id)?;
    let target = if db.is_empty() { "all databases".to_string() } else { db.clone() };
    let script = dump_script(e, &db);
    let r = c.pipe_out(&script, &path, true).await.map_err(|x| if x.is_empty() { "The backup failed".to_string() } else { x });
    audit(&state, &id, "Backed up a database", &target, r.is_ok(), &path.rsplit(['\\', '/']).next().unwrap_or("").to_string());
    r
}

/// Restore a `.sql` (or `.sql.gz`) file into a database (or let the file choose, when it creates its own).
#[tauri::command]
pub async fn db_restore(state: State<'_, AppState>, id: String, engine: String, db: String, path: String) -> Res<()> {
    let e = Engine::parse(&engine)?;
    let c = conn(&state, &id)?;
    let script = restore_script(e, &db, path.to_lowercase().ends_with(".gz"));
    let r = c.pipe_in(&path, &script, true).await.map_err(|x| if x.is_empty() { "The restore failed".to_string() } else { x });
    audit(&state, &id, "Restored a database", &if db.is_empty() { "from the file".to_string() } else { db }, r.is_ok(), &path.rsplit(['\\', '/']).next().unwrap_or("").to_string());
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_long_and_varied() {
        let a = random_password();
        let b = random_password();
        assert_eq!(a.len(), 36);
        assert_ne!(a, b);
        assert!(a.starts_with("Ea1-"));
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    }

    #[test]
    fn bootstrap_sql_names_both_hosts_and_never_escapes_the_literal() {
        let sql = bootstrap_sql(Engine::My, "Ea1-abc");
        assert!(sql.contains("'edgepane_admin'@'127.0.0.1'") && sql.contains("'edgepane_admin'@'localhost'"));
        assert!(bootstrap_sql(Engine::Pg, "Ea1-abc").contains("PASSWORD 'Ea1-abc'"));
        assert!(remove_sql(Engine::My).contains("DROP USER IF EXISTS"));
    }

    #[test]
    fn cells() {
        assert_eq!(my_cell(None, "INT", false), None);
        assert_eq!(my_cell(Some(b"12"), "INT", false).as_deref(), Some("12"));
        assert_eq!(my_cell(Some(&[0, 5]), "BIT", false).as_deref(), Some("5"));
        assert_eq!(my_cell(Some(&[1, 2, 3]), "BLOB", false).as_deref(), Some("0x010203 (3 bytes)"));
        assert_eq!(my_cell(Some(b"app"), "VARBINARY", false).as_deref(), Some("app"));
        assert_eq!(my_cell(Some(&[1, 2, 3]), "VARBINARY", true).as_deref(), Some("0x010203"));
        assert_eq!(pg_cell(Some("t".into()), "BOOL", false).as_deref(), Some("true"));
        assert_eq!(pg_cell(Some("\\x0102".into()), "BYTEA", false).as_deref(), Some("\\x0102 (2 bytes)"));
        let long = "é".repeat(CELL_CAP);
        assert!(cap(long).ends_with("bytes in total]"));
    }

    #[test]
    fn admin_errors_are_classified() {
        let o = |code, err: &str| crate::ssh::ExecOut { stdout: String::new(), stderr: err.into(), code };
        assert!(admin_error(&o(Some(1), "sudo: a password is required")).starts_with("NEED_CREDENTIALS|"));
        assert!(admin_error(&o(Some(21), "root cannot sign in")).starts_with("NEED_CREDENTIALS|"));
        assert_eq!(admin_error(&o(Some(20), "client missing")), "client missing");
    }
}
