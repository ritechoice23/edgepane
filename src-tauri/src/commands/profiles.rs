use super::*;

// ----------------------------------------------------------------- shell

#[tauri::command]
pub async fn shell_open(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    term: String,
    cols: u32,
    rows: u32,
) -> Res<()> {
    conn(&state, &id)?.open_shell(app, term, cols, rows).await
}

#[tauri::command]
pub fn shell_input(state: State<'_, AppState>, id: String, term: String, data: String) -> Res<()> {
    conn(&state, &id)?.shell_send(&term, ShellCmd::Input(data.into_bytes()));
    Ok(())
}

#[tauri::command]
pub fn shell_resize(
    state: State<'_, AppState>,
    id: String,
    term: String,
    cols: u32,
    rows: u32,
) -> Res<()> {
    conn(&state, &id)?.shell_send(&term, ShellCmd::Resize(cols, rows));
    Ok(())
}

#[tauri::command]
pub fn shell_close(state: State<'_, AppState>, id: String, term: String) -> Res<()> {
    conn(&state, &id)?.shell_send(&term, ShellCmd::Close);
    Ok(())
}

// -------------------------------------------------------------- profiles

/// A saved server. No secrets: those are in the vault, keyed by `id`.
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    /// "password", "key" or "agent"
    pub(crate) auth: String,
    pub(crate) key_path: Option<String>,
    /// id of another saved server to connect through (a bastion)
    #[serde(default)]
    pub(crate) jump: Option<String>,
    /// the colour that tells this server apart on the desktop (a palette name; the page validates it)
    #[serde(default)]
    pub(crate) accent: Option<String>,
    /// what we last learned about the server (os, ip, ...)
    #[serde(default)]
    pub(crate) meta: Option<serde_json::Value>,
}

fn servers_path(state: &AppState) -> PathBuf {
    state.store.root().join("servers.json")
}

pub(crate) fn read_profiles(state: &AppState) -> Vec<Profile> {
    let text = std::fs::read_to_string(servers_path(state)).or_else(|_| std::fs::read_to_string(&state.legacy_profiles));
    let Ok(text) = text else { return Vec::new() };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    // servers.json is {"v":1,"servers":[..]}; the older profiles.json was a bare array
    let list = if v.is_array() { v } else { v["servers"].clone() };
    serde_json::from_value(list).unwrap_or_default()
}

pub(crate) fn write_profiles(state: &AppState, list: &[Profile]) -> Res<()> {
    let path = servers_path(state);
    let body = serde_json::to_string_pretty(&serde_json::json!({ "v": 1, "servers": list })).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn profiles_list(state: State<'_, AppState>) -> Vec<Profile> {
    read_profiles(&state)
}

#[tauri::command]
pub fn profile_save(state: State<'_, AppState>, mut profile: Profile) -> Res<()> {
    let _g = state.profiles_io.lock().unwrap();
    let mut list = read_profiles(&state);
    match list.iter_mut().find(|p| p.id == profile.id) {
        Some(p) => {
            if profile.meta.is_none() {
                profile.meta = p.meta.take();
            }
            *p = profile;
        }
        None => list.push(profile),
    }
    write_profiles(&state, &list)
}

#[tauri::command]
pub fn profile_meta(state: State<'_, AppState>, id: String, meta: serde_json::Value) -> Res<()> {
    let _g = state.profiles_io.lock().unwrap();
    let mut list = read_profiles(&state);
    if let Some(p) = list.iter_mut().find(|p| p.id == id) {
        p.meta = Some(meta);
        write_profiles(&state, &list)?;
    }
    Ok(())
}

/// Forget a server and everything saved for it (including its vault entry).
#[tauri::command]
pub fn profile_delete(state: State<'_, AppState>, id: String) -> Res<()> {
    let _g = state.profiles_io.lock().unwrap();
    let mut list = read_profiles(&state);
    list.retain(|p| p.id != id);
    // servers that went through the forgotten one connect directly again instead of failing
    for p in list.iter_mut().filter(|p| p.jump.as_deref() == Some(id.as_str())) {
        p.jump = None;
    }
    write_profiles(&state, &list)?;
    let _ = state.vault.remove(&id);
    Ok(())
}
