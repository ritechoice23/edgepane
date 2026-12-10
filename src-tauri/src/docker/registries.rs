use super::*;

/// The registries this user is logged in to, read from the tool's config file (names only; no credentials leave the server).
pub(super) fn parse_registries(out: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(out).unwrap_or_default();
    let mut r: Vec<String> = v["auths"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    r.retain(|k| valid_registry(k));
    r.sort();
    r
}

pub(super) fn valid_registry(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:/-".contains(c))
}

pub(super) fn valid_user(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || "@._+-".contains(c))
}

#[tauri::command]
pub async fn docker_registries(state: State<'_, AppState>, id: String) -> Res<Vec<String>> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let out = c.run(r#"cat "$HOME/.docker/config.json" 2>/dev/null; true"#, a.sudo, None).await?;
    Ok(parse_registries(&out.stdout))
}

/// Log in to a registry. The password goes to the tool on its standard input, is not kept by EdgePane, and is never
/// written to the activity log. An empty registry means Docker Hub.
#[tauri::command]
pub async fn docker_login(state: State<'_, AppState>, id: String, registry: String, username: String, password: String) -> Res<String> {
    let registry = registry.trim();
    if (!registry.is_empty() && !valid_registry(registry)) || !valid_user(username.trim()) {
        return Err("Enter a valid registry address and user name.".into());
    }
    if password.is_empty() || password.len() > 2000 || password.contains(['\n', '\r', '\0']) {
        return Err("Enter the password or access token (one line).".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let cmd = format!("{} login -u {} --password-stdin {}", a.bin, sq(username.trim()), if registry.is_empty() { String::new() } else { sq(registry) });
    let r = c.run(&cmd, a.sudo, Some(format!("{password}
").into_bytes())).await;
    let ok = r.as_ref().is_ok_and(|o| o.code == Some(0));
    audit(&state, &id, "Logged in to a registry", if registry.is_empty() { "Docker Hub" } else { registry }, ok, username.trim());
    let o = r?;
    if o.code != Some(0) {
        let m = o.stderr.trim();
        return Err(if m.is_empty() { "The registry refused the login.".into() } else { m.lines().last().unwrap_or(m).to_string() });
    }
    Ok(o.stdout.lines().find(|l| l.to_lowercase().contains("succeeded")).unwrap_or("Logged in.").to_string())
}

#[tauri::command]
pub async fn docker_logout(state: State<'_, AppState>, id: String, registry: String) -> Res<()> {
    if !valid_registry(registry.trim()) {
        return Err("Invalid registry".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let r = dk(&c, &a, &format!("logout {}", sq(registry.trim()))).await;
    audit(&state, &id, "Logged out of a registry", registry.trim(), r.is_ok(), "");
    r.map(|_| ())
}
