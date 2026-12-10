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

mod connect;
mod browse;
mod admin;
mod transfer;

pub use connect::*;
pub use browse::*;
pub use admin::*;
pub use transfer::*;

// --------------------------------------------------------------- session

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
