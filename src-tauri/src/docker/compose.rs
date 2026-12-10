use super::*;

// --------------------------------------------------------------- compose

/// The folder and files a Compose project was started from, read back from its containers' labels.
pub(super) fn parse_compose_target(out: &str) -> Option<(String, Vec<String>)> {
    let line = out.lines().find(|l| l.contains('|') && !l.starts_with('|'))?;
    let (dir, files) = line.split_once('|')?;
    let ok = |p: &str| p.starts_with('/') && !p.contains("..") && !p.chars().any(|c| c.is_control());
    ok(dir.trim()).then(|| (dir.trim().to_string(), files.split(',').map(str::trim).filter(|f| ok(f)).map(String::from).collect()))
}

pub(super) fn compose_script(a: &Access, project: &str, dir: &str, files: &[String], action: &str) -> Option<String> {
    let verb = match action {
        "up" => "up -d",
        "down" => "down",
        "restart" => "restart",
        "pull" => "pull",
        "stop" => "stop",
        "start" => "start",
        "validate" => "config -q",
        _ => return None,
    };
    let tool = match a.compose.as_deref()? {
        "legacy" => "docker-compose".to_string(),
        _ => format!("{} compose", a.bin),
    };
    let fs: String = files.iter().map(|f| format!(" -f {}", sq(f))).collect();
    Some(format!("cd {} || exit 1\n{} -p {}{} {}", sq(dir), tool, sq(project), fs, verb))
}

/// Run up, down, restart, pull, stop or start for a whole Compose project. Output streams as the `run` job.
#[tauri::command]
pub async fn docker_compose(app: AppHandle, state: State<'_, AppState>, id: String, project: String, action: String, run: String) -> Res<()> {
    if !valid_ref(&project) {
        return Err("Invalid project name".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    if a.compose.is_none() {
        return Err("Docker Compose is not installed on this server.".into());
    }
    let (dir, files) = compose_target(&c, &a, &project).await?;
    let script = compose_script(&a, &project, &dir, &files, &action).ok_or("Unknown action")?;
    audit(&state, &id, &format!("Compose {action}"), &project, true, "");
    tokio::spawn(async move { c.run_job(&app, &run, &script, a.sudo).await });
    Ok(())
}

// --------------------------------------------------------- compose files

#[derive(Serialize)]
pub struct ComposeFiles {
    pub dir: String,
    pub files: Vec<String>,
}

async fn compose_target(c: &Conn, a: &Access, project: &str) -> Res<(String, Vec<String>)> {
    let q = format!("ps -a --filter label=com.docker.compose.project={} --format '{{{{.Label \"com.docker.compose.project.working_dir\"}}}}|{{{{.Label \"com.docker.compose.project.config_files\"}}}}'", sq(project));
    parse_compose_target(&dk(c, a, &q).await?).ok_or_else(|| "Could not find where this project was started from.".to_string())
}

/// Where a Compose project's files are, so they can be opened in the editor.
#[tauri::command]
pub async fn docker_compose_files(state: State<'_, AppState>, id: String, project: String) -> Res<ComposeFiles> {
    if !valid_ref(&project) {
        return Err("Invalid project name".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let (dir, files) = compose_target(&c, &a, &project).await?;
    Ok(ComposeFiles { dir, files })
}

// ----------------------------------------------------------------- build

/// An absolute folder path made only of plain characters (no `..`, no control characters, no quotes).
fn plain_dir(p: &str) -> bool {
    p.starts_with('/') && p.len() < 400 && !p.split('/').any(|s| s == "..") && !p.chars().any(|c| c.is_control() || "'\"\\".contains(c))
}

fn plain_file(s: &str) -> bool {
    !s.is_empty() && s.len() < 100 && !s.starts_with('.') && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub(super) fn build_script(a: &Access, context: &str, tag: &str, dockerfile: &str) -> Res<String> {
    if !plain_dir(context) {
        return Err("Enter the full path of the folder that holds the Dockerfile, for example /srv/app.".into());
    }
    if !tag.is_empty() && !valid_image(tag) {
        return Err("The image name is not valid. Use something like myapp:1.0.".into());
    }
    if !dockerfile.is_empty() && !plain_file(dockerfile) {
        return Err("The Dockerfile name is not valid.".into());
    }
    let mut s = format!("cd {} || exit 1
", sq(context));
    s.push_str(&format!("{} build", a.bin));
    if !tag.is_empty() {
        s.push_str(&format!(" -t {}", sq(tag)));
    }
    if !dockerfile.is_empty() {
        s.push_str(&format!(" -f {}", sq(dockerfile)));
    }
    s.push_str(" .");
    Ok(s)
}

/// Build an image from a folder on the server. Output streams as the `run` job.
#[tauri::command]
pub async fn docker_build(app: AppHandle, state: State<'_, AppState>, id: String, context: String, tag: String, dockerfile: String, run: String) -> Res<()> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let script = build_script(&a, context.trim(), tag.trim(), dockerfile.trim())?;
    audit(&state, &id, "Built an image", if tag.trim().is_empty() { context.trim() } else { tag.trim() }, true, context.trim());
    tokio::spawn(async move { c.run_job(&app, &run, &script, a.sudo).await });
    Ok(())
}
