use super::*;

#[derive(Serialize)]
pub struct PathInfo {
    mode: String,
    owner: String,
    group: String,
    is_dir: bool,
}

#[tauri::command]
pub async fn path_info(state: State<'_, AppState>, id: String, path: String, sudo: bool) -> Res<PathInfo> {
    let out = conn(&state, &id)?.run_ok(&format!("stat -c '%a|%U|%G|%F' -- {}", sq(&path)), sudo).await?;
    let p: Vec<&str> = out.trim().splitn(4, '|').collect();
    if p.len() < 4 {
        return Err("Could not read permissions".into());
    }
    Ok(PathInfo { mode: p[0].into(), owner: p[1].into(), group: p[2].into(), is_dir: p[3].contains("directory") })
}

fn valid_owner(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

#[tauri::command]
pub async fn path_perms(
    state: State<'_, AppState>,
    id: String,
    path: String,
    mode: Option<String>,
    owner: Option<String>,
    group: Option<String>,
    recursive: bool,
    sudo: bool,
) -> Res<()> {
    // Same rule as delete: never touch the top of the filesystem.
    let depth = path.split('/').filter(|p| !p.is_empty()).count();
    if !path.starts_with('/') || depth < 2 || path.split('/').any(|p| p == "..") {
        return Err(format!("Refusing to change '{path}': use an absolute path at least two levels deep"));
    }
    let c = conn(&state, &id)?;
    let r = if recursive { "-R " } else { "" };
    let mut s = String::from("set -e\n");
    if let Some(m) = mode.as_deref().filter(|m| !m.is_empty()) {
        if !(3..=4).contains(&m.len()) || !m.chars().all(|c| ('0'..='7').contains(&c)) {
            return Err("Permissions must be an octal number like 644".into());
        }
        s.push_str(&format!("chmod {r}{m} -- {}\n", sq(&path)));
    }
    let (o, g) = (owner.unwrap_or_default(), group.unwrap_or_default());
    if !o.is_empty() || !g.is_empty() {
        if (!o.is_empty() && !valid_owner(&o)) || (!g.is_empty() && !valid_owner(&g)) {
            return Err("Invalid owner or group name".into());
        }
        s.push_str(&format!("chown {r}{o}:{g} -- {}\n", sq(&path)));
    }
    c.run_ok(&s, sudo).await.map(|_| ())
}
