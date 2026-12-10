use super::*;

// ------------------------------------------------------------- detection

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

// ------------------------------------------------------------- bootstrap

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

pub(super) fn my_script(tail: &str) -> String {
    format!("{MY_PRELUDE}{tail}")
}

fn my_bootstrap_script() -> String {
    my_script("INFO=$($A -N -B -e 'select @@port, version()' 2>/dev/null) || exit 22\necho \"INFO\t$INFO\"\nexec $A -N -B\n")
}

pub(super) const PG_PRELUDE: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin:/usr/libexec:/usr/local/bin"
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

// --------------------------------------------------------------- connect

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
    fn admin_errors_are_classified() {
        let o = |code, err: &str| crate::ssh::ExecOut { stdout: String::new(), stderr: err.into(), code };
        assert!(admin_error(&o(Some(1), "sudo: a password is required")).starts_with("NEED_CREDENTIALS|"));
        assert!(admin_error(&o(Some(21), "root cannot sign in")).starts_with("NEED_CREDENTIALS|"));
        assert_eq!(admin_error(&o(Some(20), "client missing")), "client missing");
    }
}
