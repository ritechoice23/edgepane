//! Replication at a glance for a connected MySQL / MariaDB or PostgreSQL server: whether replication is set up, what
//! the server's role is, how it is doing, how it is configured, and a few safe controls (start / stop a replica,
//! pause / resume replay on a standby, drop a replication slot nobody uses).
//!
//! Reading is split from judging: `my_facts` / `pg_facts` fetch rows, and `classify_my` / `classify_pg` turn them
//! into the answer the screen shows. The second half is plain functions, so it is tested without a server.

use std::collections::HashMap;

use serde::Serialize;
use tauri::State;

use crate::{
    commands::{conn, AppState},
    db::{audit, session, DbSession, QSet},
    dbsql::{self, Engine},
};

type Res<T> = Result<T, String>;
type Row = HashMap<String, String>;

/// Seconds behind before a replica is flagged.
const LAG_WARN: i64 = 30;
const LAG_ERR: i64 = 600;
const GIB: i64 = 1 << 30;

const NO_PRIVILEGE: &str = "This account cannot read replication state. On MySQL / MariaDB it needs the REPLICATION CLIENT (or REPLICATION SLAVE ADMIN) privilege; on PostgreSQL, the pg_monitor role.";

// ------------------------------------------------------------------- output

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Upstream {
    pub host: String,
    pub port: i64,
    /// MySQL: "IO Yes · SQL Yes"; PostgreSQL: the WAL receiver's status
    pub state: String,
    /// MySQL only: is each replication thread running
    pub io: Option<bool>,
    pub sql: Option<bool>,
    pub lag_secs: Option<i64>,
    pub position: String,
    /// PostgreSQL only: replay is paused
    pub paused: bool,
}

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Downstream {
    pub name: String,
    pub host: String,
    pub state: String,
    /// "sync", "async", "potential" (PostgreSQL)
    pub sync: String,
    pub lag_secs: Option<i64>,
    pub lag_bytes: Option<i64>,
}

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    pub name: String,
    /// "physical" or "logical"
    pub kind: String,
    pub active: bool,
    /// WAL the slot is holding back, in bytes
    pub retained_bytes: i64,
}

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct Kv {
    pub name: String,
    pub value: String,
}

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct Issue {
    /// "warn" or "error"
    pub level: String,
    /// stable identity of the problem, so a change of wording or numbers is not mistaken for a new problem
    pub code: String,
    pub text: String,
}

/// One thing the server is doing right now; `done` / `total` draw a progress bar when both are known.
#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub label: String,
    pub detail: String,
    pub done: Option<i64>,
    pub total: Option<i64>,
    /// "bytes" or "tables" (how to print done / total)
    pub unit: String,
}

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub items: Vec<Item>,
    /// changes received but not yet applied (replica / standby), or the furthest a replica is behind (primary)
    pub backlog_bytes: Option<i64>,
}

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReplInfo {
    pub engine: String,
    /// replication is set up in some form on this server
    pub configured: bool,
    /// "standalone", "primary", "replica" or "both"
    pub role: String,
    /// "none" (not configured), "ok", "warn" or "error"
    pub health: String,
    pub upstream: Option<Upstream>,
    pub downstream: Vec<Downstream>,
    pub slots: Vec<Slot>,
    pub publications: Vec<String>,
    pub subscriptions: Vec<String>,
    pub config: Vec<Kv>,
    pub issues: Vec<Issue>,
    /// why nothing is set up / what is missing
    pub hints: Vec<String>,
    pub activity: Activity,
}

fn issue(info: &mut ReplInfo, level: &str, code: impl Into<String>, text: String) {
    // server error text can quote data from the failing row, so keep only a short piece of it
    let text = if text.chars().count() > 300 { format!("{}…", text.chars().take(300).collect::<String>()) } else { text };
    info.issues.push(Issue { level: level.into(), code: code.into(), text });
}

fn finish(info: &mut ReplInfo) {
    info.role = match (info.upstream.is_some(), !info.downstream.is_empty()) {
        (true, true) => "both",
        (true, false) => "replica",
        (false, true) => "primary",
        _ => "standalone",
    }
    .into();
    info.configured = info.role != "standalone" || !info.publications.is_empty() || !info.subscriptions.is_empty();
    info.health = if !info.configured {
        "none"
    } else if info.issues.iter().any(|i| i.level == "error") {
        "error"
    } else if !info.issues.is_empty() {
        "warn"
    } else {
        "ok"
    }
    .into();
}

fn human(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    for (unit, size) in [("GB", 1024f64 * 1024.0 * 1024.0), ("MB", 1024.0 * 1024.0), ("KB", 1024.0)] {
        if b >= size {
            return format!("{:.1} {unit}", b / size);
        }
    }
    format!("{bytes} bytes")
}

fn secs(s: i64) -> String {
    if s >= 3600 {
        format!("{:.1} hours", s as f64 / 3600.0)
    } else if s >= 60 {
        format!("{} minutes", s / 60)
    } else {
        format!("{s} seconds")
    }
}

// --------------------------------------------------------------- row helpers

/// Result rows as column-name (lower case) -> value; SQL NULL is simply absent.
fn maps(set: &QSet) -> Vec<Row> {
    set.rows
        .iter()
        .map(|r| set.columns.iter().zip(r).filter_map(|(c, v)| v.as_ref().map(|v| (c.name.to_lowercase(), v.clone()))).collect())
        .collect()
}

/// First of `keys` present in the row (MySQL renamed Master/Slave columns to Source/Replica).
fn g(r: &Row, keys: &[&str]) -> String {
    keys.iter().find_map(|k| r.get(*k)).map(|v| v.trim().to_string()).unwrap_or_default()
}

fn gi(r: &Row, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|k| r.get(*k)).and_then(|v| v.trim().parse::<f64>().ok()).map(|f| f as i64)
}

// -------------------------------------------------------------------- MySQL

#[derive(Default, Debug)]
pub struct MyFacts {
    /// the `SHOW REPLICA STATUS` row; absent when the server follows nobody
    pub status: Option<Row>,
    /// `SHOW REPLICAS` rows (replicas that report themselves)
    pub replicas: Vec<Row>,
    /// client hosts currently running a binlog dump (replicas that are connected right now)
    pub dumps: Vec<String>,
    /// replication-related processes: id, user, host, command, time, state
    pub threads: Vec<Row>,
    pub vars: Vec<(String, String)>,
    /// "file:position" of the server's own binary log
    pub binlog: String,
}

const MY_VARS: [&str; 16] = [
    "server_id",
    "log_bin",
    "binlog_format",
    "gtid_mode",
    "gtid_strict_mode",
    "read_only",
    "super_read_only",
    "log_replica_updates",
    "log_slave_updates",
    "sync_binlog",
    "relay_log_recovery",
    "binlog_expire_logs_seconds",
    "expire_logs_days",
    "report_host",
    "rpl_semi_sync_master_enabled",
    "rpl_semi_sync_source_enabled",
];

pub fn classify_my(f: &MyFacts) -> ReplInfo {
    let var = |k: &str| f.vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or("");
    let mut info = ReplInfo { engine: "mysql".into(), ..Default::default() };
    info.config = f.vars.iter().map(|(n, v)| Kv { name: n.clone(), value: v.clone() }).collect();
    if !f.binlog.is_empty() {
        info.config.push(Kv { name: "binary log position".into(), value: f.binlog.clone() });
    }
    let log_bin = matches!(var("log_bin").to_uppercase().as_str(), "ON" | "1");

    if let Some(s) = &f.status {
        let host = g(s, &["source_host", "master_host"]);
        if !host.is_empty() {
            let io_s = g(s, &["replica_io_running", "slave_io_running"]);
            let sql_s = g(s, &["replica_sql_running", "slave_sql_running"]);
            let (io, sql) = (io_s == "Yes", sql_s == "Yes");
            let lag = gi(s, &["seconds_behind_source", "seconds_behind_master"]);
            let file = g(s, &["source_log_file", "master_log_file"]);
            let pos = g(s, &["read_source_log_pos", "read_master_log_pos"]);
            info.upstream = Some(Upstream {
                host,
                port: gi(s, &["source_port", "master_port"]).unwrap_or(0),
                state: format!("IO {} · SQL {}", if io_s.is_empty() { "?" } else { &io_s }, if sql_s.is_empty() { "?" } else { &sql_s }),
                io: Some(io),
                sql: Some(sql),
                lag_secs: lag,
                position: if file.is_empty() { String::new() } else { format!("{file}:{pos}") },
                paused: false,
            });
            if !io {
                if io_s == "Connecting" {
                    issue(&mut info, "warn", "io_connecting", "The IO thread is still trying to connect to the source.".into());
                } else {
                    issue(&mut info, "error", "io_stopped", "The IO thread is not running, so no new changes are arriving from the source.".into());
                }
            }
            if !sql {
                issue(&mut info, "error", "sql_stopped", "The SQL thread is not running, so changes that arrived are not being applied.".into());
            }
            for (code, label, keys) in [("io_error", "IO error", &["last_io_error"][..]), ("sql_error", "SQL error", &["last_sql_error"][..]), ("error", "Error", &["last_error"][..])] {
                let e = g(s, keys);
                if !e.is_empty() {
                    issue(&mut info, "error", code, format!("{label}: {e}"));
                }
            }
            if let Some(l) = lag {
                if l >= LAG_ERR {
                    issue(&mut info, "error", "lag", format!("The replica is {} behind the source.", secs(l)));
                } else if l >= LAG_WARN {
                    issue(&mut info, "warn", "lag", format!("The replica is {} behind the source.", secs(l)));
                }
            }
            if matches!(var("read_only").to_uppercase().as_str(), "OFF" | "0") {
                issue(&mut info, "warn", "read_only_off", "This replica accepts writes (read_only is off). A stray write can make it diverge from its source.".into());
            }
        }
    }

    if !f.replicas.is_empty() {
        for r in &f.replicas {
            let host = g(r, &["host"]);
            let port = g(r, &["port"]);
            info.downstream.push(Downstream {
                name: format!("server {}", g(r, &["server_id"])),
                host: if host.is_empty() { String::new() } else if port.is_empty() || port == "0" { host } else { format!("{host}:{port}") },
                state: "registered".into(),
                ..Default::default()
            });
        }
    } else {
        for h in &f.dumps {
            let host = h.rsplit_once(':').map(|(a, _)| a).unwrap_or(h).to_string();
            info.downstream.push(Downstream { name: "connected replica".into(), host, state: "connected".into(), ..Default::default() });
        }
    }

    info.activity = activity_my(f);
    finish(&mut info);
    if !info.configured {
        if !log_bin {
            info.hints.push("Binary logging is off, so this server cannot act as a primary. Enable log_bin (and a unique server_id) to allow replicas.".into());
        } else {
            info.hints.push("This server does not follow another one, and no replica is connected right now.".into());
            info.hints.push("Replicas appear here while they are connected. If one is stopped, it will not be listed.".into());
        }
    }
    info
}

fn host_of(h: &str) -> &str {
    h.rsplit_once(':').map(|(a, _)| a).unwrap_or(h)
}

fn activity_my(f: &MyFacts) -> Activity {
    let mut a = Activity::default();
    let mut replica = false;
    if let Some(s) = &f.status {
        if !g(s, &["source_host", "master_host"]).is_empty() {
            replica = true;
            for (label, keys) in [("IO thread", &["replica_io_state", "slave_io_state"][..]), ("SQL thread", &["replica_sql_running_state", "slave_sql_running_state"][..])] {
                let d = g(s, keys);
                if !d.is_empty() {
                    a.items.push(Item { label: label.into(), detail: d, ..Default::default() });
                }
            }
            let relay = g(s, &["relay_source_log_file", "relay_master_log_file"]);
            let read_file = g(s, &["source_log_file", "master_log_file"]);
            let (read, exec) = (gi(s, &["read_source_log_pos", "read_master_log_pos"]), gi(s, &["exec_source_log_pos", "exec_master_log_pos"]));
            // positions only compare within one file
            if let (false, true, Some(r), Some(e)) = (relay.is_empty(), relay == read_file, read, exec) {
                let behind = r.saturating_sub(e).max(0);
                a.backlog_bytes = Some(behind);
                a.items.push(Item {
                    label: "Applying what was received".into(),
                    detail: if behind == 0 { "Everything received has been applied".into() } else { format!("{} received but not yet applied", human(behind)) },
                    done: Some(e),
                    total: Some(r),
                    unit: "bytes".into(),
                });
            }
        }
    }
    for t in &f.threads {
        let cmd = g(t, &["command"]);
        let state = g(t, &["state"]);
        if cmd.starts_with("Binlog Dump") {
            let host = g(t, &["host"]);
            a.items.push(Item { label: format!("Sending binary log to {}", if host.is_empty() { "a replica" } else { host_of(&host) }), detail: state, ..Default::default() });
        } else if !replica && g(t, &["user"]) == "system user" {
            a.items.push(Item { label: "Background replication thread".into(), detail: state, ..Default::default() });
        }
    }
    a
}

async fn first_ok(s: &DbSession, sqls: &[&str]) -> Res<Vec<Row>> {
    let mut last = String::from("Not supported by this server");
    for sql in sqls {
        match s.exec("", "", sql.to_string(), 1000, None).await {
            Ok(sets) => return Ok(sets.first().map(maps).unwrap_or_default()),
            Err(e) => {
                let low = e.to_lowercase();
                if low.contains("access denied") || low.contains("privilege") || low.contains("permission denied") {
                    return Err(NO_PRIVILEGE.into());
                }
                if !low.contains("syntax") {
                    return Err(e);
                }
                last = e;
            }
        }
    }
    Err(last)
}

async fn my_facts(s: &DbSession) -> Res<MyFacts> {
    let status = first_ok(s, &["SHOW REPLICA STATUS", "SHOW SLAVE STATUS"]).await?.into_iter().next();
    let replicas = first_ok(s, &["SHOW REPLICAS", "SHOW SLAVE HOSTS"]).await.unwrap_or_default();
    let threads: Vec<Row> = s
        .exec("", "", "SELECT id, user, host, command, time, state FROM information_schema.processlist WHERE user = 'system user' OR command LIKE 'Binlog Dump%'".into(), 200, None)
        .await
        .ok()
        .and_then(|x| x.first().map(maps))
        .unwrap_or_default();
    let dumps = threads.iter().filter(|t| g(t, &["command"]).starts_with("Binlog Dump")).map(|t| g(t, &["host"])).collect();
    let list = MY_VARS.iter().map(|v| format!("'{v}'")).collect::<Vec<_>>().join(",");
    let mut vars: Vec<(String, String)> = s
        .rows("", format!("SHOW GLOBAL VARIABLES WHERE Variable_name IN ({list})"))
        .await?
        .into_iter()
        .filter_map(|r| {
            let mut it = r.into_iter();
            Some((it.next()??, it.next().flatten().unwrap_or_default()))
        })
        .collect();
    vars.sort_by_key(|(n, _)| MY_VARS.iter().position(|v| v == n).unwrap_or(usize::MAX));
    let binlog = first_ok(s, &["SHOW BINARY LOG STATUS", "SHOW MASTER STATUS"])
        .await
        .ok()
        .and_then(|r| r.into_iter().next())
        .map(|r| format!("{}:{}", g(&r, &["file"]), g(&r, &["position"])))
        .filter(|b| b != ":")
        .unwrap_or_default();
    Ok(MyFacts { status, replicas, dumps, threads, vars, binlog })
}

// --------------------------------------------------------------- PostgreSQL

#[derive(Default, Debug)]
pub struct PgFacts {
    pub in_recovery: bool,
    pub paused: bool,
    pub replay_lag_secs: Option<i64>,
    /// `pg_stat_wal_receiver`: status, host, port, received
    pub receiver: Option<Row>,
    /// `pg_stat_replication`: name, host, state, sync, lag_secs, lag_bytes
    pub standbys: Vec<Row>,
    /// `pg_replication_slots`: name, kind, active, retained
    pub slots: Vec<Row>,
    pub settings: Vec<(String, String)>,
    pub publications: Vec<String>,
    pub subscriptions: Vec<String>,
    /// bytes received but not yet replayed (standby)
    pub receive_backlog: Option<i64>,
    /// `pg_stat_progress_basebackup`: pid, phase, total, streamed
    pub basebackups: Vec<Row>,
    /// logical replication initial sync per subscription: name, ready, total
    pub sync: Vec<Row>,
    /// replication processes: type, state, wait, host
    pub workers: Vec<Row>,
}

const PG_SETTINGS: [&str; 10] = [
    "wal_level",
    "max_wal_senders",
    "max_replication_slots",
    "hot_standby",
    "synchronous_standby_names",
    "synchronous_commit",
    "archive_mode",
    "primary_slot_name",
    "max_slot_wal_keep_size",
    "wal_keep_size",
];

pub fn classify_pg(f: &PgFacts) -> ReplInfo {
    let setting = |k: &str| f.settings.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or("");
    let mut info = ReplInfo { engine: "postgres".into(), ..Default::default() };
    info.config = f.settings.iter().map(|(n, v)| Kv { name: n.clone(), value: v.clone() }).collect();
    info.publications = f.publications.clone();
    info.subscriptions = f.subscriptions.clone();

    if f.in_recovery {
        let (state, host, port, pos) = match &f.receiver {
            Some(r) => (g(r, &["status"]), g(r, &["host"]), gi(r, &["port"]).unwrap_or(0), g(r, &["received"])),
            None => ("not streaming".into(), String::new(), 0, String::new()),
        };
        info.upstream = Some(Upstream { host, port, state, io: None, sql: None, lag_secs: f.replay_lag_secs, position: pos, paused: f.paused });
        if f.receiver.is_none() {
            issue(&mut info, "warn", "no_receiver", "This standby has no streaming connection to a primary. It may be recovering from archived WAL only, or the primary is unreachable.".into());
        }
        if f.paused {
            issue(&mut info, "warn", "paused", "WAL replay is paused. The standby is not applying changes until you resume it.".into());
        }
        if let Some(l) = f.replay_lag_secs {
            if l >= LAG_ERR {
                issue(&mut info, "error", "lag", format!("The standby is {} behind the primary.", secs(l)));
            } else if l >= LAG_WARN {
                issue(&mut info, "warn", "lag", format!("The standby is {} behind the primary.", secs(l)));
            }
        }
    }

    for r in &f.standbys {
        let d = Downstream {
            name: g(r, &["name"]),
            host: g(r, &["host"]),
            state: g(r, &["state"]),
            sync: g(r, &["sync"]),
            lag_secs: gi(r, &["lag_secs"]),
            lag_bytes: gi(r, &["lag_bytes"]),
        };
        let who = if d.host.is_empty() { d.name.clone() } else { format!("{} ({})", d.name, d.host) };
        if d.state != "streaming" {
            issue(&mut info, "warn", format!("standby_state:{who}"), format!("Standby {who} is {}, not streaming.", if d.state.is_empty() { "in an unknown state" } else { &d.state }));
        }
        if let Some(l) = d.lag_secs {
            if l >= LAG_ERR {
                issue(&mut info, "error", format!("standby_lag:{who}"), format!("Standby {who} is {} behind.", secs(l)));
            } else if l >= LAG_WARN {
                issue(&mut info, "warn", format!("standby_lag:{who}"), format!("Standby {who} is {} behind.", secs(l)));
            }
        }
        info.downstream.push(d);
    }

    for r in &f.slots {
        let sl = Slot { name: g(r, &["name"]), kind: g(r, &["kind"]), active: matches!(g(r, &["active"]).as_str(), "t" | "true" | "1"), retained_bytes: gi(r, &["retained"]).unwrap_or(0) };
        if !sl.active {
            let level = if sl.retained_bytes >= 10 * GIB { "error" } else { "warn" };
            issue(&mut info, level, format!("slot:{}", sl.name), format!("Slot “{}” is not in use and is holding back {} of WAL. Drop it if nothing needs it, or the disk will keep filling.", sl.name, human(sl.retained_bytes)));
        }
        info.slots.push(sl);
    }

    info.activity = activity_pg(f, &info);
    finish(&mut info);
    if !info.configured {
        if setting("wal_level") == "minimal" {
            info.hints.push("wal_level is “minimal”, which does not allow standbys. Set it to “replica” (needs a restart).".into());
        } else {
            info.hints.push("This server does not follow another one, and no standby is connected.".into());
        }
        info.hints.push("Publications and subscriptions are only checked in the database this connection opens by default.".into());
    }
    info
}

fn activity_pg(f: &PgFacts, info: &ReplInfo) -> Activity {
    let mut a = Activity::default();
    if f.in_recovery {
        if let Some(b) = f.receive_backlog {
            a.backlog_bytes = Some(b);
            a.items.push(Item {
                label: "Applying received WAL".into(),
                detail: if b == 0 { "Everything received has been replayed".into() } else { format!("{} received but not yet replayed", human(b)) },
                ..Default::default()
            });
        }
    } else {
        a.backlog_bytes = info.downstream.iter().filter_map(|d| d.lag_bytes).max();
    }
    for d in info.downstream.iter().filter(|d| d.state != "streaming" && !d.state.is_empty()) {
        let who = if d.host.is_empty() { d.name.clone() } else { format!("{} ({})", d.name, d.host) };
        a.items.push(Item {
            label: format!("Standby {who}"),
            detail: format!("{}{}", d.state, d.lag_bytes.filter(|b| *b > 0).map(|b| format!(" · {} behind", human(b))).unwrap_or_default()),
            ..Default::default()
        });
    }
    for b in &f.basebackups {
        let total = gi(b, &["total"]).filter(|t| *t > 0);
        a.items.push(Item { label: format!("Base backup (process {})", g(b, &["pid"])), detail: g(b, &["phase"]), done: gi(b, &["streamed"]), total, unit: "bytes".into() });
    }
    for r in &f.sync {
        let (ready, total) = (gi(r, &["ready"]).unwrap_or(0), gi(r, &["total"]).unwrap_or(0));
        a.items.push(Item {
            label: format!("Subscription {}", g(r, &["name"])),
            detail: if ready >= total { "All tables are in sync".into() } else { format!("{ready} of {total} tables copied") },
            done: Some(ready),
            total: Some(total),
            unit: "tables".into(),
        });
    }
    for w in &f.workers {
        let mut d = vec![g(w, &["state"]), g(w, &["wait"]), g(w, &["host"])];
        d.retain(|x| !x.is_empty());
        a.items.push(Item { label: g(w, &["type"]), detail: d.join(" · "), ..Default::default() });
    }
    a
}

const DIFF_BASE: &str = "CASE WHEN pg_is_in_recovery() THEN pg_last_wal_replay_lsn() ELSE pg_current_wal_lsn() END";

async fn pg_facts(s: &DbSession) -> Res<PgFacts> {
    let one = |r: Vec<Vec<Option<String>>>| r.into_iter().next();
    let in_recovery = one(s.rows("", "SELECT pg_is_in_recovery()::text".into()).await?).and_then(|r| r.into_iter().next().flatten()).map(|v| v == "true").unwrap_or(false);
    let mut f = PgFacts { in_recovery, ..Default::default() };

    if in_recovery {
        if let Some(r) = one(
            s.rows(
                "",
                "SELECT pg_is_wal_replay_paused()::text, COALESCE(CASE WHEN pg_last_wal_receive_lsn() = pg_last_wal_replay_lsn() THEN 0 ELSE EXTRACT(EPOCH FROM now() - pg_last_xact_replay_timestamp()) END, 0)::bigint::text".into(),
            )
            .await?,
        ) {
            f.paused = r.first().cloned().flatten().as_deref() == Some("true");
            f.replay_lag_secs = r.get(1).cloned().flatten().and_then(|v| v.parse().ok());
        }
        let recv = |cols: &str| format!("SELECT status, {cols} FROM pg_stat_wal_receiver");
        let sets = match s.exec("", "", recv("COALESCE(sender_host, '') AS host, COALESCE(sender_port::text, '') AS port, COALESCE(received_lsn::text, '') AS received"), 10, None).await {
            Ok(x) => x,
            // before PostgreSQL 11 the sender is only inside conninfo
            Err(_) => s.exec("", "", recv("'' AS host, '' AS port, COALESCE(received_lsn::text, '') AS received"), 10, None).await?,
        };
        f.receiver = sets.first().map(maps).and_then(|m| m.into_iter().next());
    }

    if in_recovery {
        f.receive_backlog = s
            .rows("", "SELECT COALESCE(pg_wal_lsn_diff(pg_last_wal_receive_lsn(), pg_last_wal_replay_lsn()), 0)::bigint::text".into())
            .await
            .ok()
            .and_then(one)
            .and_then(|r| r.into_iter().next().flatten())
            .and_then(|v| v.parse().ok());
    }
    let tolerant = |r: Res<Vec<QSet>>| r.ok().and_then(|x| x.first().map(maps)).unwrap_or_default();
    // PostgreSQL 13+
    f.basebackups = tolerant(s.exec("", "", "SELECT pid::text AS pid, COALESCE(phase, '') AS phase, COALESCE(backup_total, 0)::text AS total, COALESCE(backup_streamed, 0)::text AS streamed FROM pg_stat_progress_basebackup".into(), 100, None).await);
    f.sync = tolerant(s.exec("", "", "SELECT s.subname AS name, (count(*) FILTER (WHERE r.srsubstate IN ('r', 's')))::text AS ready, count(*)::text AS total FROM pg_subscription s JOIN pg_subscription_rel r ON r.srsubid = s.oid GROUP BY s.subname ORDER BY 1".into(), 100, None).await);
    // PostgreSQL 10+
    f.workers = tolerant(s.exec("", "", "SELECT backend_type AS type, COALESCE(state, '') AS state, CASE WHEN wait_event IS NULL THEN '' ELSE wait_event_type || ': ' || wait_event END AS wait, COALESCE(client_addr::text, '') AS host FROM pg_stat_activity WHERE backend_type IN ('walsender', 'walreceiver', 'logical replication launcher', 'logical replication worker', 'logical replication apply worker') ORDER BY 1, 4".into(), 100, None).await);

    let standbys = format!(
        "SELECT COALESCE(application_name, '') AS name, COALESCE(client_addr::text, '') AS host, COALESCE(state, '') AS state, COALESCE(sync_state, '') AS sync, COALESCE(EXTRACT(EPOCH FROM replay_lag)::bigint, 0) AS lag_secs, COALESCE(pg_wal_lsn_diff({DIFF_BASE}, replay_lsn)::bigint, 0) AS lag_bytes FROM pg_stat_replication ORDER BY 1, 2"
    );
    f.standbys = s.exec("", "", standbys, 1000, None).await?.first().map(maps).unwrap_or_default();

    let slots = format!(
        "SELECT slot_name AS name, slot_type AS kind, active::text AS active, COALESCE(pg_wal_lsn_diff({DIFF_BASE}, restart_lsn)::bigint, 0) AS retained FROM pg_replication_slots ORDER BY 1"
    );
    f.slots = s.exec("", "", slots, 1000, None).await?.first().map(maps).unwrap_or_default();

    let list = PG_SETTINGS.iter().map(|v| format!("'{v}'")).collect::<Vec<_>>().join(",");
    f.settings = s
        .rows("", format!("SELECT name, setting FROM pg_settings WHERE name IN ({list})"))
        .await?
        .into_iter()
        .filter_map(|r| {
            let mut it = r.into_iter();
            Some((it.next()??, it.next().flatten().unwrap_or_default()))
        })
        .collect();
    f.settings.sort_by_key(|(n, _)| PG_SETTINGS.iter().position(|v| v == n).unwrap_or(usize::MAX));

    let names = |r: Vec<Vec<Option<String>>>| r.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect::<Vec<_>>();
    f.publications = names(s.rows("", "SELECT pubname FROM pg_publication ORDER BY 1".into()).await.unwrap_or_default());
    f.subscriptions = names(s.rows("", "SELECT subname FROM pg_subscription ORDER BY 1".into()).await.unwrap_or_default());
    Ok(f)
}

// ----------------------------------------------------------------- commands

#[tauri::command]
pub async fn db_replication(state: State<'_, AppState>, id: String, engine: String) -> Res<ReplInfo> {
    let (s, e) = session(&state, &id, &engine)?;
    Ok(match e {
        Engine::My => classify_my(&my_facts(&s).await?),
        Engine::Pg => classify_pg(&pg_facts(&s).await?),
    })
}

/// The statements for a control. MySQL returns two spellings: the current one first, the pre-8.0.22 one second.
pub fn op_sql(e: Engine, op: &str, arg: &str) -> Res<Vec<String>> {
    match (e, op) {
        (Engine::My, "start" | "stop") => {
            let part = match arg {
                "" => "",
                "io" => " IO_THREAD",
                "sql" => " SQL_THREAD",
                _ => return Err("Unknown replication thread".into()),
            };
            let verb = op.to_uppercase();
            Ok(vec![format!("{verb} REPLICA{part}"), format!("{verb} SLAVE{part}")])
        }
        (Engine::Pg, "pause") => Ok(vec!["SELECT pg_wal_replay_pause()".into()]),
        (Engine::Pg, "resume") => Ok(vec!["SELECT pg_wal_replay_resume()".into()]),
        (Engine::Pg, "drop_slot") => {
            if arg.is_empty() {
                return Err("Choose a slot".into());
            }
            Ok(vec![format!("SELECT pg_drop_replication_slot({})", dbsql::lit(e, arg)?)])
        }
        _ => Err(format!("“{op}” is not available for this database")),
    }
}

#[tauri::command]
pub async fn db_replication_op(state: State<'_, AppState>, id: String, engine: String, op: String, arg: String) -> Res<()> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    let sqls = op_sql(e, &op, &arg)?;
    let r = run_op(&s, e, &op, &arg, &sqls).await;
    let what = match (e, op.as_str()) {
        (Engine::My, "start") => "Started replication",
        (Engine::My, "stop") => "Stopped replication",
        (Engine::Pg, "pause") => "Paused WAL replay",
        (Engine::Pg, "resume") => "Resumed WAL replay",
        _ => "Dropped a replication slot",
    };
    audit(&state, &id, what, &arg, r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r
}

async fn run_op(s: &DbSession, e: Engine, op: &str, arg: &str, sqls: &[String]) -> Res<()> {
    if e == Engine::Pg && op == "drop_slot" {
        // never drop a slot a standby or subscriber is using
        let q = format!("SELECT active::text FROM pg_replication_slots WHERE slot_name = {}", dbsql::lit(e, arg)?);
        match s.rows("", q).await?.into_iter().next().and_then(|r| r.into_iter().next().flatten()) {
            None => return Err("That slot no longer exists".into()),
            Some(a) if a == "true" => return Err("That slot is in use right now, so it was not dropped".into()),
            _ => {}
        }
    }
    let mut last = String::new();
    for sql in sqls {
        match s.exec("", "", sql.clone(), 1, None).await {
            Ok(_) => return Ok(()),
            Err(err) if err.to_lowercase().contains("syntax") => last = err,
            Err(err) => return Err(err),
        }
    }
    Err(last)
}

// ---------------------------------------------------------------- server log

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct LogLine {
    /// as the server wrote it, normalised to `YYYY-MM-DDTHH:MM:SS` (the server's own clock and zone)
    pub time: String,
    /// "info", "warn" or "error"
    pub level: String,
    pub text: String,
}

#[derive(Serialize, Default, Debug)]
pub struct LogOut {
    pub lines: Vec<LogLine>,
    /// set when the log could not be read or had nothing about replication
    pub note: String,
}

/// Read the database's own log from the places a Linux server keeps it (systemd journal, then the usual files) and keep
/// only replication-related lines. The script takes no input, so nothing from the app is ever put into a command.
const MY_LOG: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin"
{
  journalctl --no-pager -q -o short-iso -n 3000 -u mysql -u mysqld -u mariadb 2>/dev/null
  for f in /var/log/mysql/error.log /var/log/mysqld.log /var/log/mariadb/mariadb.log /var/log/mysql/mysql.log; do [ -r "$f" ] && tail -n 3000 "$f"; done
} 2>/dev/null | grep -aiE 'replica|slave|replicat|binlog|gtid|relay[ -]?log|master|wsrep|\[Repl\]' | tail -n 300
"#;

const PG_LOG: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin"
{
  journalctl --no-pager -q -o short-iso -n 3000 -u 'postgresql*' 2>/dev/null
  for f in $(ls -t /var/log/postgresql/*.log /var/lib/pgsql/data/log/*.log /var/lib/pgsql/*/data/log/*.log /var/lib/postgresql/*/main/log/*.log 2>/dev/null | head -2); do [ -r "$f" ] && tail -n 3000 "$f"; done
} 2>/dev/null | grep -aiE 'walreceiver|wal receiver|wal sender|walsender|streaming|replication|standby|recovery|promot|timeline|logical replication|replication slot' | tail -n 300
"#;

/// `YYYY-MM-DD` at the start, all ASCII (so slicing the `str` there is always on a character boundary).
fn is_date(b: &[u8]) -> bool {
    b.len() >= 10 && b[..10].iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

/// `HH:MM:SS` at the start, all ASCII.
fn is_clock(b: &[u8]) -> bool {
    b.len() >= 8 && b[..8].iter().enumerate().all(|(i, c)| if i == 2 || i == 5 { *c == b':' } else { c.is_ascii_digit() })
}

/// Split one log line into (time, message). Understands the systemd journal (`short-iso`), the MySQL / MariaDB error
/// log and the PostgreSQL log; anything else gets an empty time.
pub fn parse_log_line(line: &str) -> (String, String) {
    let line = line.trim();
    let mut it = line.splitn(3, ' ');
    let (a, b, c) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
    // log lines can contain anything a user managed to get logged, so every check here is on ASCII bytes first
    if is_date(a.as_bytes()) {
        // PostgreSQL: "2026-12-09 10:00:00.123 UTC [123] LOG:  ..."
        if a.len() == 10 && is_clock(b.as_bytes()) {
            // an abbreviated zone name (UTC, CET…) follows the time
            let msg = match c.split_once(' ') {
                Some((z, rest)) if (2..=5).contains(&z.len()) && z.bytes().all(|x| x.is_ascii_uppercase()) => rest,
                _ => c,
            };
            return (format!("{a}T{}", &b[..8]), msg.to_string());
        }
        // journal / MySQL: "2026-12-09T10:00:00+0000 host proc[1]: msg" or "2026-12-09T10:00:00.12Z 5 [Warning] ..."
        if a.len() >= 19 && a.as_bytes()[10] == b'T' && is_clock(&a.as_bytes()[11..]) {
            let rest = [b, c].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" ");
            // journal lines carry "host unit[pid]: " before the message
            let rest = match rest.split_once("]: ") {
                Some((head, msg)) if head.contains('[') && !head.contains(' ') || head.split(' ').count() == 2 => msg.to_string(),
                _ => rest,
            };
            return (a[..19].to_string(), rest);
        }
    }
    (String::new(), line.to_string())
}

fn log_level(text: &str) -> &'static str {
    let l = text.to_lowercase();
    if l.contains("[error]") || l.contains("error:") || l.contains("fatal") || l.contains("panic") || l.contains(" error ") || l.contains("failed") {
        "error"
    } else if l.contains("[warning]") || l.contains("warning") || l.contains("terminating") || l.contains("could not") {
        "warn"
    } else {
        "info"
    }
}

/// Parsed, de-duplicated (the journal and the file often hold the same line), oldest first, newest 80.
pub fn parse_log(out: &str) -> Vec<LogLine> {
    let mut seen = std::collections::HashSet::new();
    let mut lines: Vec<LogLine> = out
        .lines()
        .filter_map(|l| {
            let (time, text) = parse_log_line(l);
            if time.is_empty() || text.is_empty() {
                return None;
            }
            let text: String = text.chars().take(400).collect();
            seen.insert((time.clone(), text.clone())).then(|| LogLine { level: log_level(&text).into(), time, text })
        })
        .collect();
    lines.sort_by(|a, b| a.time.cmp(&b.time));
    let skip = lines.len().saturating_sub(80);
    lines.split_off(skip)
}

#[tauri::command]
pub async fn db_replication_log(state: State<'_, AppState>, id: String, engine: String) -> Res<LogOut> {
    // Only for a database the user has signed in to here. Administrator rights (sudo) are used only when the user agreed
    // to let the app act as an administrator on this server; a session that signed in with its own credentials reads
    // the log with the SSH user's ordinary rights.
    let (s, e) = session(&state, &id, &engine)?;
    let c = conn(&state, &id)?;
    let out = c.run(if e == Engine::My { MY_LOG } else { PG_LOG }, s.managed, None).await?;
    let lines = parse_log(&out.stdout);
    let note = if !lines.is_empty() {
        String::new()
    } else if !s.managed {
        "This connection signed in with its own credentials, so the log is read without administrator rights and may not be readable by the SSH user.".into()
    } else if out.stderr.to_lowercase().contains("password") || out.stderr.to_lowercase().contains("sudo") {
        "The server log could not be read: the SSH user needs to be root or able to use sudo without a password.".into()
    } else {
        "No replication lines were found in the server log (or the log is somewhere this app does not look).".into()
    };
    Ok(LogOut { lines, note })
}

// -------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, &str)]) -> Row {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn vars(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn mysql_standalone_without_binlog_says_why() {
        let i = classify_my(&MyFacts { vars: vars(&[("log_bin", "OFF"), ("server_id", "1")]), ..Default::default() });
        assert!(!i.configured);
        assert_eq!(i.role, "standalone");
        assert_eq!(i.health, "none");
        assert!(i.hints[0].contains("Binary logging is off"));
    }

    #[test]
    fn mysql_standalone_with_binlog_is_still_not_configured() {
        let i = classify_my(&MyFacts { vars: vars(&[("log_bin", "ON")]), ..Default::default() });
        assert!(!i.configured);
        assert!(i.hints[0].contains("no replica is connected"));
    }

    #[test]
    fn mysql_healthy_replica_uses_new_column_names() {
        let s = row(&[
            ("source_host", "10.0.0.5"),
            ("source_port", "3306"),
            ("replica_io_running", "Yes"),
            ("replica_sql_running", "Yes"),
            ("seconds_behind_source", "2"),
            ("source_log_file", "bin.000007"),
            ("read_source_log_pos", "1543"),
        ]);
        let i = classify_my(&MyFacts { status: Some(s), vars: vars(&[("log_bin", "ON"), ("read_only", "ON")]), ..Default::default() });
        assert_eq!(i.role, "replica");
        assert_eq!(i.health, "ok");
        let u = i.upstream.unwrap();
        assert_eq!((u.host.as_str(), u.port, u.lag_secs), ("10.0.0.5", 3306, Some(2)));
        assert_eq!(u.position, "bin.000007:1543");
        assert!(i.issues.is_empty());
    }

    #[test]
    fn mysql_replica_with_stopped_thread_and_error_is_an_error() {
        // MariaDB / pre-8.0.22 spelling, NULL lag (absent)
        let s = row(&[
            ("master_host", "db1"),
            ("master_port", "3306"),
            ("slave_io_running", "No"),
            ("slave_sql_running", "Yes"),
            ("last_io_error", "error connecting to master 'repl@db1:3306' - retry-time: 60"),
        ]);
        let i = classify_my(&MyFacts { status: Some(s), vars: vars(&[("read_only", "ON")]), ..Default::default() });
        assert_eq!(i.health, "error");
        assert_eq!(i.upstream.as_ref().unwrap().lag_secs, None);
        assert!(i.issues.iter().any(|x| x.text.contains("IO thread is not running")));
        assert!(i.issues.iter().any(|x| x.text.starts_with("IO error:") && x.text.contains("retry-time")));
    }

    #[test]
    fn mysql_connecting_thread_is_only_a_warning() {
        let s = row(&[("source_host", "db1"), ("replica_io_running", "Connecting"), ("replica_sql_running", "Yes")]);
        let i = classify_my(&MyFacts { status: Some(s), vars: vars(&[("read_only", "ON")]), ..Default::default() });
        assert_eq!(i.health, "warn");
    }

    #[test]
    fn mysql_lag_thresholds_and_writable_replica() {
        let mk = |lag: &str| row(&[("source_host", "db1"), ("replica_io_running", "Yes"), ("replica_sql_running", "Yes"), ("seconds_behind_source", lag)]);
        let w = classify_my(&MyFacts { status: Some(mk("45")), vars: vars(&[("read_only", "ON")]), ..Default::default() });
        assert_eq!(w.health, "warn");
        let e = classify_my(&MyFacts { status: Some(mk("900")), vars: vars(&[("read_only", "ON")]), ..Default::default() });
        assert_eq!(e.health, "error");
        assert!(e.issues[0].text.contains("15 minutes"));
        let rw = classify_my(&MyFacts { status: Some(mk("0")), vars: vars(&[("read_only", "OFF")]), ..Default::default() });
        assert!(rw.issues.iter().any(|x| x.text.contains("read_only is off")));
    }

    #[test]
    fn mysql_primary_from_registered_replicas_or_binlog_dumps() {
        let a = classify_my(&MyFacts { replicas: vec![row(&[("server_id", "2"), ("host", "10.0.0.6"), ("port", "3306")])], ..Default::default() });
        assert_eq!(a.role, "primary");
        assert_eq!(a.downstream[0].host, "10.0.0.6:3306");
        let b = classify_my(&MyFacts { dumps: vec!["10.0.0.7:49211".into()], ..Default::default() });
        assert_eq!(b.role, "primary");
        assert_eq!(b.downstream[0].host, "10.0.0.7");
    }

    #[test]
    fn mysql_chain_is_both() {
        let s = row(&[("source_host", "db1"), ("replica_io_running", "Yes"), ("replica_sql_running", "Yes"), ("seconds_behind_source", "0")]);
        let i = classify_my(&MyFacts { status: Some(s), dumps: vec!["10.0.0.9:1".into()], vars: vars(&[("read_only", "ON")]), ..Default::default() });
        assert_eq!(i.role, "both");
    }

    #[test]
    fn pg_healthy_standby() {
        let f = PgFacts {
            in_recovery: true,
            replay_lag_secs: Some(0),
            receiver: Some(row(&[("status", "streaming"), ("host", "10.0.0.5"), ("port", "5432"), ("received", "0/3000060")])),
            ..Default::default()
        };
        let i = classify_pg(&f);
        assert_eq!((i.role.as_str(), i.health.as_str()), ("replica", "ok"));
        assert_eq!(i.upstream.unwrap().host, "10.0.0.5");
    }

    #[test]
    fn pg_standby_without_receiver_or_paused_warns() {
        let f = PgFacts { in_recovery: true, paused: true, ..Default::default() };
        let i = classify_pg(&f);
        assert_eq!(i.health, "warn");
        assert_eq!(i.issues.len(), 2);
        assert!(i.upstream.unwrap().paused);
    }

    #[test]
    fn pg_primary_with_lagging_standby_and_inactive_slot() {
        let f = PgFacts {
            standbys: vec![
                row(&[("name", "walreceiver"), ("host", "10.0.0.6"), ("state", "streaming"), ("sync", "async"), ("lag_secs", "1"), ("lag_bytes", "0")]),
                row(&[("name", "dr"), ("host", "10.0.0.7"), ("state", "catchup"), ("sync", "async"), ("lag_secs", "700"), ("lag_bytes", "999")]),
            ],
            slots: vec![
                row(&[("name", "dr_slot"), ("kind", "physical"), ("active", "true"), ("retained", "0")]),
                row(&[("name", "old_slot"), ("kind", "physical"), ("active", "false"), ("retained", "12884901888")]),
            ],
            ..Default::default()
        };
        let i = classify_pg(&f);
        assert_eq!((i.role.as_str(), i.health.as_str()), ("primary", "error"));
        assert_eq!(i.downstream.len(), 2);
        assert!(i.issues.iter().any(|x| x.text.contains("catchup")));
        assert!(i.issues.iter().any(|x| x.level == "error" && x.text.contains("old_slot") && x.text.contains("12.0 GB")));
        assert!(!i.issues.iter().any(|x| x.text.contains("dr_slot")));
    }

    #[test]
    fn pg_standalone_minimal_wal_level_explains_itself() {
        let i = classify_pg(&PgFacts { settings: vars(&[("wal_level", "minimal")]), ..Default::default() });
        assert!(!i.configured);
        assert!(i.hints[0].contains("minimal"));
    }

    #[test]
    fn pg_logical_only_counts_as_configured() {
        let i = classify_pg(&PgFacts { publications: vec!["pub_all".into()], ..Default::default() });
        assert!(i.configured);
        assert_eq!(i.role, "standalone");
        assert_eq!(i.health, "ok");
    }

    #[test]
    fn controls_build_the_right_statements() {
        assert_eq!(op_sql(Engine::My, "stop", "").unwrap(), ["STOP REPLICA", "STOP SLAVE"]);
        assert_eq!(op_sql(Engine::My, "start", "sql").unwrap(), ["START REPLICA SQL_THREAD", "START SLAVE SQL_THREAD"]);
        assert!(op_sql(Engine::My, "start", "x; DROP DATABASE y").is_err());
        assert_eq!(op_sql(Engine::Pg, "pause", "").unwrap(), ["SELECT pg_wal_replay_pause()"]);
        assert_eq!(op_sql(Engine::Pg, "drop_slot", "it's").unwrap(), ["SELECT pg_drop_replication_slot('it''s')"]);
        assert!(op_sql(Engine::Pg, "drop_slot", "").is_err());
        assert!(op_sql(Engine::Pg, "stop", "").is_err());
        assert!(op_sql(Engine::My, "pause", "").is_err());
    }

    #[test]
    fn issues_carry_stable_codes() {
        let s = row(&[("source_host", "db1"), ("replica_io_running", "Yes"), ("replica_sql_running", "Yes"), ("seconds_behind_source", "45")]);
        let a = classify_my(&MyFacts { status: Some(s.clone()), vars: vars(&[("read_only", "ON")]), ..Default::default() });
        let mut s2 = s;
        s2.insert("seconds_behind_source".into(), "70".into());
        let b = classify_my(&MyFacts { status: Some(s2), vars: vars(&[("read_only", "ON")]), ..Default::default() });
        assert_eq!(a.issues[0].code, "lag");
        assert_eq!(b.issues[0].code, "lag");
        assert_ne!(a.issues[0].text, b.issues[0].text);
    }

    #[test]
    fn mysql_activity_shows_threads_and_apply_backlog() {
        let s = row(&[
            ("source_host", "db1"),
            ("replica_io_running", "Yes"),
            ("replica_sql_running", "Yes"),
            ("replica_io_state", "Waiting for source to send event"),
            ("replica_sql_running_state", "Replica has read all relay log; waiting for more updates"),
            ("relay_source_log_file", "bin.000007"),
            ("source_log_file", "bin.000007"),
            ("read_source_log_pos", "5000"),
            ("exec_source_log_pos", "3500"),
        ]);
        let t = row(&[("command", "Binlog Dump GTID"), ("host", "10.0.0.8:50111"), ("state", "Source has sent all binlog to replica; waiting for more updates")]);
        let i = classify_my(&MyFacts { status: Some(s), threads: vec![t], vars: vars(&[("read_only", "ON")]), ..Default::default() });
        let a = i.activity;
        assert_eq!(a.backlog_bytes, Some(1500));
        assert_eq!(a.items.len(), 4);
        let apply = a.items.iter().find(|x| x.label == "Applying what was received").unwrap();
        assert_eq!((apply.done, apply.total), (Some(3500), Some(5000)));
        assert!(a.items.iter().any(|x| x.label == "Sending binary log to 10.0.0.8"));
    }

    #[test]
    fn mysql_backlog_is_skipped_when_relay_is_in_another_file() {
        let s = row(&[("source_host", "db1"), ("replica_io_running", "Yes"), ("replica_sql_running", "Yes"), ("relay_source_log_file", "bin.000006"), ("source_log_file", "bin.000007"), ("read_source_log_pos", "10"), ("exec_source_log_pos", "999")]);
        let i = classify_my(&MyFacts { status: Some(s), vars: vars(&[("read_only", "ON")]), ..Default::default() });
        assert_eq!(i.activity.backlog_bytes, None);
    }

    #[test]
    fn pg_activity_shows_progress() {
        let f = PgFacts {
            in_recovery: true,
            receiver: Some(row(&[("status", "streaming"), ("host", "p"), ("port", "5432")])),
            receive_backlog: Some(2048),
            basebackups: vec![row(&[("pid", "77"), ("phase", "streaming database files"), ("total", "1000"), ("streamed", "250")])],
            sync: vec![row(&[("name", "sub1"), ("ready", "3"), ("total", "10")])],
            workers: vec![row(&[("type", "walreceiver"), ("state", "active"), ("wait", "Client: WalReceiverMain")])],
            ..Default::default()
        };
        let a = classify_pg(&f).activity;
        assert_eq!(a.backlog_bytes, Some(2048));
        let bb = a.items.iter().find(|x| x.label.starts_with("Base backup")).unwrap();
        assert_eq!((bb.done, bb.total, bb.unit.as_str()), (Some(250), Some(1000), "bytes"));
        let sub = a.items.iter().find(|x| x.label == "Subscription sub1").unwrap();
        assert_eq!(sub.detail, "3 of 10 tables copied");
        assert!(a.items.iter().any(|x| x.label == "walreceiver" && x.detail.contains("WalReceiverMain")));
    }

    #[test]
    fn pg_primary_backlog_is_the_furthest_standby() {
        let f = PgFacts {
            standbys: vec![
                row(&[("name", "a"), ("state", "streaming"), ("lag_bytes", "100")]),
                row(&[("name", "b"), ("host", "10.0.0.2"), ("state", "catchup"), ("lag_bytes", "9000")]),
            ],
            ..Default::default()
        };
        let a = classify_pg(&f).activity;
        assert_eq!(a.backlog_bytes, Some(9000));
        assert!(a.items.iter().any(|x| x.label == "Standby b (10.0.0.2)" && x.detail.starts_with("catchup")));
    }

    #[test]
    fn log_lines_from_every_source_parse() {
        let (t, m) = parse_log_line("2026-12-09T10:00:01+0000 db1 mysqld[812]: Replica I/O thread: connected to source");
        assert_eq!((t.as_str(), m.as_str()), ("2026-12-09T10:00:01", "Replica I/O thread: connected to source"));
        let (t, m) = parse_log_line("2026-12-09T10:00:02.123456Z 7 [Warning] [MY-010897] [Repl] Storing MySQL user name in the connection metadata repository is not secure");
        assert_eq!(t, "2026-12-09T10:00:02");
        assert!(m.starts_with("7 [Warning]"));
        let (t, m) = parse_log_line("2026-12-09 10:00:03.456 UTC [101] LOG:  started streaming WAL from primary at 0/3000000 on timeline 1");
        assert_eq!(t, "2026-12-09T10:00:03");
        assert!(m.starts_with("[101] LOG:  started streaming"));
        assert_eq!(parse_log_line("no time here").0, "");
    }

    #[test]
    fn log_is_deduplicated_sorted_and_levelled() {
        let out = "2026-12-09T10:00:05+0000 db1 mysqld[1]: [ERROR] Replica SQL thread stopped\n\
                   2026-12-09T10:00:01+0000 db1 mysqld[1]: Replica I/O thread: connected\n\
                   2026-12-09T10:00:05+0000 db1 mysqld[1]: [ERROR] Replica SQL thread stopped\n\
                   garbage line without a time\n";
        let l = parse_log(out);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].time, "2026-12-09T10:00:01");
        assert_eq!(l[1].level, "error");
        assert_eq!(l[0].level, "info");
    }

    #[test]
    fn hostile_log_lines_never_panic() {
        for line in [
            "2026-12-09 10é:00:03 x",
            "2026-12-09 éééééééééé UTC y",
            "2026-12-09Téééééééééé z",
            "2026-12-09T10:00:0é+0000 host p[1]: m",
            "2026-12-09T",
            "2026-12-09",
            "2026-12-09 10:00",
            "ééééééééééééééééééééé",
            "",
            "\u{0}\u{1}\u{2}",
            "2026-12-09T10:00:00Z",
        ] {
            let _ = parse_log_line(line);
            let _ = parse_log(line);
        }
        assert_eq!(parse_log_line("2026-12-09T10:00:00Z").0, "2026-12-09T10:00:00");
    }

    #[test]
    fn long_server_errors_are_capped_and_huge_numbers_do_not_overflow() {
        let long = "x".repeat(5000);
        let s = row(&[("source_host", "db1"), ("replica_io_running", "Yes"), ("replica_sql_running", "Yes"), ("last_sql_error", &long), ("relay_source_log_file", "b"), ("source_log_file", "b"), ("read_source_log_pos", "9223372036854775807"), ("exec_source_log_pos", "-9223372036854775808")]);
        let i = classify_my(&MyFacts { status: Some(s), vars: vars(&[("read_only", "ON")]), ..Default::default() });
        assert!(i.issues.iter().all(|x| x.text.chars().count() <= 301));
        assert_eq!(i.activity.backlog_bytes, Some(i64::MAX));
    }
}
