use super::*;

// ------------------------------------------------------------------ jobs

/// Start an app from a folder that is already on the server.
#[tauri::command]
pub async fn pm2_start(app: AppHandle, state: State<'_, AppState>, id: String, job: String, user: String, dir: String, spec: AppSpec) -> Res<()> {
    check_user(&user)?;
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let script = deploy::app_steps(&spec, &dir, false)?;
    // what is run, and which variables are set (their names only, never their values)
    let names: Vec<&str> = spec.env.iter().map(|e| e.name.as_str()).collect();
    let detail = deploy::audit_text(&format!("start {}{}{}", spec.mode, spec.build.as_deref().map(|b| format!("; build: {b}")).unwrap_or_default(), if names.is_empty() { String::new() } else { format!("; variables: {}", names.join(" ")) }));
    audit(&state, &id, "Started an app", &format!("{user}: {} in {dir}", spec.name), true, &detail);
    let (full, sudo) = as_user(&me.user, &user, &script);
    tokio::spawn(async move { c.run_job(&app, &job, &full, sudo).await });
    Ok(())
}

/// Pull the latest code, rebuild and reload. Nothing changes when the pull does not apply.
#[tauri::command]
pub async fn pm2_redeploy(app: AppHandle, state: State<'_, AppState>, id: String, job: String, user: String, ids: Vec<u32>, install: bool, build: Option<String>) -> Res<()> {
    check_user(&user)?;
    check_ids(&ids)?;
    // every process of an app shares its folder; the first one decides which
    let first = recall(&id, &user, ids[0]).ok_or("Refresh the list first")?;
    if ids.iter().any(|i| recall(&id, &user, *i).is_none_or(|s| s.cwd != first.cwd)) {
        return Err("These processes do not run from the same folder".into());
    }
    let build = build.map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
    let script = deploy::redeploy_steps(&ids, &first.cwd, &first.name, install, build.as_deref())?;
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let detail = deploy::audit_text(&format!("install: {install}{}", build.as_deref().map(|b| format!("; build: {b}")).unwrap_or_default()));
    audit(&state, &id, "Redeployed an app", &format!("{user}: {}", first.name), true, &detail);
    let (full, sudo) = as_user(&me.user, &user, &script);
    tokio::spawn(async move { c.run_job(&app, &job, &full, sudo).await });
    Ok(())
}

/// Install PM2 (and Node.js, when you agree to it) for the signed-in account.
#[tauri::command]
pub async fn pm2_install(app: AppHandle, state: State<'_, AppState>, id: String, job: String, install_node: bool) -> Res<()> {
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let probe = format!("{}echo \"@@node|$(command -v node)\"\necho \"@@npm|$(command -v npm)\"\necho \"@@pm2|$(command -v pm2)\"\n", prelude(&me.user));
    let out = c.run_ok(&probe, false).await.unwrap_or_default();
    let find = |k: &str| out.lines().find_map(|l| l.strip_prefix(&format!("@@{k}|"))).unwrap_or("").trim().to_string();
    if !find("pm2").is_empty() {
        return Err("PM2 is already installed for this user".into());
    }
    let npm = find("npm");
    if (find("node").is_empty() || npm.is_empty()) && !install_node {
        return Err("Node.js is not installed on this server".into());
    }
    audit(&state, &id, "Installed PM2", &me.user, true, "");
    // npm from the user's own folder (nvm, Volta) installs without administrator rights; the system's needs them
    let own = !npm.is_empty() && !me.home.is_empty() && npm.starts_with(&format!("{}/", me.home.trim_end_matches('/')));
    let (script, sudo) = if own {
        (format!("{}echo 'Installing PM2...'\n{} 2>&1\ncommand -v pm2 >/dev/null 2>&1 || {{ echo 'PM2 did not install.'; exit 1; }}\necho \"PM2 $(pm2 -v | tail -n 1) is ready.\"\n", prelude(&me.user), deploy::pm2_install_cmd()), false)
    } else {
        (format!("set -e\n{}command -v pm2 >/dev/null 2>&1 && echo \"PM2 $(pm2 -v | tail -n 1) is ready.\"\n", deploy::ensure_runtime(&me.user, true)?), true)
    };
    tokio::spawn(async move { c.run_job(&app, &job, &script, sudo).await });
    Ok(())
}

// ---------------------------------------------------------------- alerts

/// The apps that need attention: PM2 gave up on them, or they keep crashing. One entry per app name, worst first.
pub fn alerts(procs: &[Proc]) -> Vec<(String, Option<(String, &'static str)>)> {
    let mut out: Vec<(String, Option<(String, &'static str)>)> = Vec::new();
    for p in procs {
        let want = match p.status.as_str() {
            "errored" => Some((format!("App {} has crashed and PM2 stopped restarting it", p.name), "crit")),
            "waiting restart" => Some((format!("App {} keeps crashing and restarting", p.name), "crit")),
            _ => None,
        };
        match out.iter_mut().find(|(n, _)| *n == p.name) {
            Some(slot) if slot.1.is_none() => slot.1 = want,
            Some(_) => {}
            None => out.push((p.name.clone(), want)),
        }
    }
    out
}

/// The signed-in account's apps for the alert check; `None` when PM2 is not there or not running.
pub async fn poll(id: &str, c: &Conn) -> Option<Vec<Proc>> {
    let me = me(id, c).await.ok()?;
    let l = list_for(id, c, &me, &me.user).await.ok()?;
    (!l.pm2.is_empty() && l.running).then_some(l.procs)
}
