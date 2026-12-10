use super::*;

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

pub(super) async fn pg_facts(s: &DbSession) -> Res<PgFacts> {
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
