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

mod mysql;
mod postgres;
mod log;

pub use mysql::*;
pub use postgres::*;
pub use log::*;

// ---------------------------------------------------------------- output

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

// ----------------------------------------------------------- row helpers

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

// -------------------------------------------------------------- commands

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
