use super::*;

#[derive(Serialize)]
pub struct Entry {
    name: String,
    is_dir: bool,
    is_link: bool,
    size: u64,
    mtime: i64,
    mode: String,
    owner: String,
    group: String,
}

#[derive(Serialize)]
pub struct Listing {
    path: String,
    entries: Vec<Entry>,
}

#[tauri::command]
pub async fn list_dir(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<Listing> {
    let c = conn(&state, &id)?;
    let target = if path.is_empty() { "\"$HOME\"".to_string() } else { sq(&path) };
    // Canonical path on the first line, then NUL-separated GNU find records.
    let cmd = format!(
        "cd -- {target} && pwd -P && find . -mindepth 1 -maxdepth 1 -printf '%y%Y\\t%s\\t%T@\\t%m\\t%u\\t%g\\t%f\\0'"
    );
    let out = c.run_ok_ui(&cmd, sudo).await?;
    let (cwd, rest) = out.split_once('\n').unwrap_or((out.as_str(), ""));
    let mut entries: Vec<Entry> = rest
        .split('\0')
        .filter(|r| !r.is_empty())
        .filter_map(|r| {
            let f: Vec<&str> = r.splitn(7, '\t').collect();
            if f.len() < 7 {
                return None;
            }
            let ty = f[0].as_bytes();
            let is_link = ty.first() == Some(&b'l');
            let eff = if is_link { ty.get(1) } else { ty.first() };
            Some(Entry {
                name: f[6].to_string(),
                is_dir: eff == Some(&b'd'),
                is_link,
                size: f[1].parse().unwrap_or(0),
                mtime: f[2].parse::<f64>().unwrap_or(0.0) as i64,
                mode: f[3].to_string(),
                owner: f[4].to_string(),
                group: f[5].to_string(),
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(Listing { path: cwd.to_string(), entries })
}

const MAX_EDIT_BYTES: usize = 2 * 1024 * 1024;

#[tauri::command]
pub async fn read_text(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<String> {
    let c = conn(&state, &id)?;
    let o = c
        .run_ui(
            &format!("head -c {} -- {}", MAX_EDIT_BYTES + 1, sq(&path)),
            sudo,
            None,
        )
        .await?;
    if o.code != Some(0) {
        return Err(o.stderr.trim().to_string());
    }
    if o.stdout.len() > MAX_EDIT_BYTES {
        return Err("File is larger than 2 MB; download it instead".into());
    }
    if o.stdout.contains('\u{FFFD}') || o.stdout.contains('\0') {
        return Err("This looks like a binary file; download it instead".into());
    }
    Ok(o.stdout)
}

#[tauri::command]
pub async fn write_text(
    state: State<'_, AppState>,
    id: String,
    path: String,
    content: String,
    sudo: bool,
) -> Res<()> {
    let c = conn(&state, &id)?;
    // Keep the version being replaced so the edit can be reviewed and undone.
    store::capture(&state, &id, "file", &path, &format!("cat -- {}", sq(&path)), sudo, "before edit").await;
    let o = c
        .run_ui(&crate::ssh::atomic_write_script(&path), sudo, Some(content.into_bytes()))
        .await?;
    if o.code == Some(0) {
        Ok(())
    } else {
        Err(o.stderr.trim().to_string())
    }
}

#[tauri::command]
pub async fn make_dir(state: State<'_, AppState>, id: String, path: String, sudo: bool) -> Res<()> {
    conn(&state, &id)?
        .run_ok_ui(&format!("mkdir -p -- {}", sq(&path)), sudo)
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn delete_path(
    state: State<'_, AppState>,
    id: String,
    path: String,
    sudo: bool,
) -> Res<()> {
    guard_path(&path)?;
    conn(&state, &id)?
        .run_ok_ui(&format!("rm -rf -- {}", sq(&path)), sudo)
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn rename_path(
    state: State<'_, AppState>,
    id: String,
    from: String,
    to: String,
    sudo: bool,
) -> Res<()> {
    guard_path(&from)?;
    conn(&state, &id)?
        .run_ok_ui(&format!("mv -- {} {}", sq(&from), sq(&to)), sudo)
        .await
        .map(|_| ())
}

#[tauri::command]
pub async fn upload(
    state: State<'_, AppState>,
    id: String,
    local: String,
    remote: String,
    sudo: bool,
) -> Res<()> {
    conn(&state, &id)?.upload(&local, &remote, sudo).await
}

#[tauri::command]
pub async fn download(
    state: State<'_, AppState>,
    id: String,
    remote: String,
    local: String,
    sudo: bool,
) -> Res<()> {
    conn(&state, &id)?.download(&remote, &local, sudo).await
}
