use super::*;

// --------------------------------------------------------------- control

pub(super) fn check_ids(ids: &[u32]) -> Res<()> {
    if ids.is_empty() || ids.len() > 200 {
        return Err("Pick at least one process".into());
    }
    Ok(())
}

fn id_list(ids: &[u32]) -> String {
    ids.iter().map(u32::to_string).collect::<Vec<_>>().join(" ")
}

fn target_names(id: &str, user: &str, ids: &[u32]) -> String {
    let mut names: Vec<String> = ids.iter().map(|i| recall(id, user, *i).map(|s| s.name).unwrap_or_else(|| format!("#{i}"))).collect();
    names.sort();
    names.dedup();
    names.join(", ")
}

/// start, stop, restart, reload (no downtime for cluster apps) or delete, for processes named by PM2 id.
#[tauri::command]
pub async fn pm2_action(state: State<'_, AppState>, id: String, user: String, ids: Vec<u32>, action: String) -> Res<()> {
    check_user(&user)?;
    check_ids(&ids)?;
    let verb = match action.as_str() {
        "start" | "stop" | "restart" | "reload" | "delete" => action.as_str(),
        _ => return Err("Unknown action".into()),
    };
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let r = exec(&c, &me, &user, &format!("command -v pm2 >/dev/null 2>&1 || {{ echo 'PM2 is not installed for this user.'; exit 1; }}\npm2 {verb} {} 2>&1", id_list(&ids))).await;
    audit(&state, &id, &format!("App {action}"), &format!("{user}: {}", target_names(&id, &user, &ids)), r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r.map(|_| ())
}

/// Change how many workers a cluster app runs.
#[tauri::command]
pub async fn pm2_scale(state: State<'_, AppState>, id: String, user: String, name: String, count: u32) -> Res<()> {
    check_user(&user)?;
    if !valid_proc_name(&name) {
        return Err("This app's name has characters PM2 cannot scale by. Delete it and start it again with another name.".into());
    }
    if count == 0 || count > 64 {
        return Err("Workers must be between 1 and 64".into());
    }
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let r = exec(&c, &me, &user, &format!("pm2 scale {} {count} 2>&1", sq(&name))).await;
    audit(&state, &id, "Scaled an app", &format!("{user}: {name} to {count}"), r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r.map(|_| ())
}

/// Empty the log files of some processes.
#[tauri::command]
pub async fn pm2_flush(state: State<'_, AppState>, id: String, user: String, ids: Vec<u32>) -> Res<()> {
    check_user(&user)?;
    check_ids(&ids)?;
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let r = exec(&c, &me, &user, &format!("pm2 flush {} 2>&1", id_list(&ids))).await;
    audit(&state, &id, "Emptied app logs", &format!("{user}: {}", target_names(&id, &user, &ids)), r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r.map(|_| ())
}

/// The last lines of one of the log files PM2 reported for a process.
#[tauri::command]
pub async fn pm2_logs(state: State<'_, AppState>, id: String, user: String, pm_id: u32, path: String, tail: u32) -> Res<String> {
    check_user(&user)?;
    let known = recall(&id, &user, pm_id).ok_or("Refresh the list first")?;
    if !known.logs.contains(&path) || !path.starts_with('/') {
        return Err("That is not a log file of this app".into());
    }
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let out = exec(&c, &me, &user, &format!("if [ -f {p} ]; then tail -n {} -- {p} 2>&1; else echo '(no log file yet)'; fi", tail.clamp(10, 2000), p = sq(&path))).await?;
    const MAX: usize = 400_000;
    if out.len() <= MAX {
        return Ok(out);
    }
    let mut start = out.len() - MAX;
    while !out.is_char_boundary(start) {
        start += 1;
    }
    Ok(out[start..].to_string())
}

/// Is PM2's daemon running for this account? Saving while it is not would overwrite the saved list with an empty one.
async fn daemon_running(c: &Conn, me: &Me, user: &str) -> Res<bool> {
    let out = exec(c, me, user, "PH=\"${PM2_HOME:-$H/.pm2}\"\nif [ -f \"$PH/pm2.pid\" ] && kill -0 \"$(cat \"$PH/pm2.pid\" 2>/dev/null)\" 2>/dev/null; then echo up; else echo down; fi").await?;
    Ok(out.trim() == "up")
}

/// Remember the running processes, so they come back after a reboot.
#[tauri::command]
pub async fn pm2_save(state: State<'_, AppState>, id: String, user: String) -> Res<()> {
    check_user(&user)?;
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    if !daemon_running(&c, &me, &user).await? {
        return Err("PM2 is not running, so there is nothing to save. Bring the saved apps back first.".into());
    }
    let r = exec(&c, &me, &user, "pm2 save --force 2>&1").await;
    audit(&state, &id, "Saved the PM2 process list", &user, r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r.map(|_| ())
}

/// Start the apps from the saved list (what happens at boot once startup is on).
#[tauri::command]
pub async fn pm2_resurrect(state: State<'_, AppState>, id: String, user: String) -> Res<()> {
    check_user(&user)?;
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let r = exec(&c, &me, &user, "pm2 resurrect 2>&1").await;
    audit(&state, &id, "Brought saved apps back", &user, r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r.map(|_| ())
}

/// Turn start-at-boot on or off: a root script that also keeps the running apps saved.
///
/// Root never runs the account's PM2 or Node: the service is written by `deploy::startup_script` with absolute paths
/// and `User=`, and only saving the running apps (which needs the account's own PM2) happens, as the account.
pub(super) fn startup_toggle(user: &str, enable: bool) -> String {
    // the account name was checked by the caller; a name that is not valid stops the script instead of running it
    let fail = |e: String| format!("echo {}; exit 1\n", sq(&e));
    let mut script = String::new();
    script += "command -v systemctl >/dev/null 2>&1 || { echo 'This server does not use systemd, so PM2 cannot be set to start at boot from here.'; exit 1; }\n";
    if enable {
        match deploy::startup_script(user) {
            Ok(s) => script += &format!("(\n{s}) || exit 1\n"),
            Err(e) => return fail(e),
        }
        // keep what runs now, but never replace a saved list with an empty one because PM2 was stopped
        let save = "command -v pm2 >/dev/null 2>&1 || exit 0\nPH=\"$H/.pm2\"; if [ -f \"$PH/pm2.pid\" ] && kill -0 \"$(cat \"$PH/pm2.pid\")\" 2>/dev/null; then pm2 save --force 2>&1; fi";
        script += &deploy::run_in(user, &format!("{}{save}", prelude(user)));
        script += "\n";
    } else {
        match deploy::unstartup_script(user) {
            Ok(s) => script += &s,
            Err(e) => return fail(e),
        }
    }
    script
}

/// Turn start-at-boot on or off for an account. Needs administrator rights.
#[tauri::command]
pub async fn pm2_startup(state: State<'_, AppState>, id: String, user: String, enable: bool) -> Res<String> {
    check_user(&user)?;
    let c = conn(&state, &id)?;
    let script = startup_toggle(&user, enable);
    let o = c.run_script(&script, true).await?;
    let text = strip_ansi(&format!("{}{}", o.stdout, o.stderr)).trim().to_string();
    let ok = o.code == Some(0);
    audit(&state, &id, if enable { "Turned on PM2 start at boot" } else { "Turned off PM2 start at boot" }, &user, ok, if ok { "" } else { &text });
    if ok {
        Ok(text)
    } else {
        Err(if text.is_empty() { fail_text(&o) } else { text })
    }
}

// ---------------------------------------------------------------- folder

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub exists: bool,
    /// the folder name, a good default for the app name
    pub name: String,
    pub has_package: bool,
    /// the npm scripts the project defines
    pub scripts: Vec<String>,
    /// the `main` file of package.json
    pub main: Option<String>,
    /// an ecosystem.config file in the folder
    pub ecosystem: Option<String>,
    /// a file that usually starts a Node app
    pub entry: Option<String>,
    pub git: bool,
    pub installed: bool,
}

pub(super) fn parse_project(out: &str) -> Project {
    let mut p = Project::default();
    for l in out.lines() {
        let Some((k, v)) = l.strip_prefix("@@").and_then(|r| r.split_once('|')) else { continue };
        let v = v.trim();
        match k {
            "exists" => p.exists = v == "1",
            "name" => p.name = v.to_string(),
            "pkg" => p.has_package = v == "1",
            "scripts" => p.scripts = v.split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
            "main" if !v.is_empty() => p.main = Some(v.to_string()),
            "eco" if !v.is_empty() => p.ecosystem = Some(v.to_string()),
            "entry" if !v.is_empty() => p.entry = Some(v.to_string()),
            "git" => p.git = v == "1",
            "modules" => p.installed = v == "1",
            _ => {}
        }
    }
    p
}

pub(super) fn project_script(dir: &str) -> String {
    format!(
        r#"D={}
if [ ! -d "$D" ]; then echo "@@exists|0"; exit 0; fi
cd "$D" 2>/dev/null || {{ echo "@@exists|0"; exit 0; }}
echo "@@exists|1"
echo "@@name|$(basename "$(pwd)")"
[ -d .git ] && echo "@@git|1"
[ -d node_modules ] && echo "@@modules|1"
echo "@@eco|$(ls ecosystem.config.js ecosystem.config.cjs ecosystem.config.mjs 2>/dev/null | head -n 1)"
echo "@@entry|$(ls server.js index.js app.js main.js dist/server.js dist/index.js dist/main.js 2>/dev/null | head -n 1)"
if [ -f package.json ]; then
  echo "@@pkg|1"
  command -v node >/dev/null 2>&1 && node -e 'try{{const p=require("./package.json");console.log("@@scripts|"+Object.keys(p.scripts||{{}}).join(","));console.log("@@main|"+(p.main||""))}}catch(e){{}}' 2>/dev/null
fi
true
"#,
        sq(dir)
    )
}

/// What is in a folder on the server, so the start form can offer the right defaults.
#[tauri::command]
pub async fn pm2_project(state: State<'_, AppState>, id: String, user: String, dir: String) -> Res<Project> {
    check_user(&user)?;
    if !valid_path(&dir) {
        return Err("Enter the full path of a folder, such as /var/www/app".into());
    }
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let script = project_script(&dir);
    Ok(parse_project(&exec(&c, &me, &user, &script).await?))
}
