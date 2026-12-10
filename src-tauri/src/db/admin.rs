use super::*;

// -------------------------------------------------- users & server tools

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

// ------------------------------------------------------ backup & restore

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
