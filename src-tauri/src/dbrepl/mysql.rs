use super::*;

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

pub(super) async fn my_facts(s: &DbSession) -> Res<MyFacts> {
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
