use super::*;

// ---------------------------------------------------------------- images

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub id: String,
    pub repo: String,
    pub tag: String,
    pub size: String,
    pub created: String,
    /// not tagged: left behind by a newer pull or a build
    pub dangling: bool,
}

pub(super) fn parse_images(out: &str) -> Vec<Image> {
    json_lines(out)
        .iter()
        .map(|j| {
            let (repo, tag) = (text(j, "Repository"), text(j, "Tag"));
            Image { id: text(j, "ID").trim_start_matches("sha256:").chars().take(12).collect(), repo: repo.to_string(), tag: tag.to_string(), size: text(j, "Size").to_string(), created: text(j, "CreatedSince").to_string(), dangling: repo == "<none>" || repo.is_empty() }
        })
        .filter(|i| !i.id.is_empty())
        .collect()
}

#[tauri::command]
pub async fn docker_images(state: State<'_, AppState>, id: String) -> Res<Vec<Image>> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    Ok(parse_images(&dk(&c, &a, "images --format '{{json .}}'").await?))
}

/// Download an image; progress streams to the window as the `run` job.
#[tauri::command]
pub async fn docker_pull(app: AppHandle, state: State<'_, AppState>, id: String, image: String, run: String) -> Res<()> {
    if !valid_image(&image) {
        return Err("That is not a valid image name. Use something like nginx:1.27.".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    audit(&state, &id, "Pulled an image", &image, true, "");
    let script = format!("{} pull {}", a.bin, sq(&image));
    tokio::spawn(async move { c.run_job(&app, &run, &script, a.sudo).await });
    Ok(())
}

#[tauri::command]
pub async fn docker_image_remove(state: State<'_, AppState>, id: String, image: String) -> Res<()> {
    if !valid_image(&image) {
        return Err("Invalid image".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let r = dk(&c, &a, &format!("rmi {}", sq(&image))).await;
    audit(&state, &id, "Removed an image", &image, r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r.map(|_| ())
}

// -------------------------------------------------- volumes and networks

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    pub name: String,
    pub driver: String,
    /// no container uses it
    pub unused: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
}

#[derive(Serialize, Default)]
pub struct Storage {
    pub volumes: Vec<Volume>,
    pub networks: Vec<Network>,
}

pub(super) fn parse_volumes(all: &str, unused: &str) -> Vec<Volume> {
    let free: Vec<&str> = unused.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    json_lines(all).iter().map(|j| Volume { name: text(j, "Name").to_string(), driver: text(j, "Driver").to_string(), unused: free.contains(&text(j, "Name")) }).filter(|v| !v.name.is_empty()).collect()
}

pub(super) fn parse_networks(out: &str) -> Vec<Network> {
    json_lines(out).iter().map(|j| Network { id: text(j, "ID").chars().take(12).collect(), name: text(j, "Name").to_string(), driver: text(j, "Driver").to_string(), scope: text(j, "Scope").to_string() }).filter(|n| !n.name.is_empty()).collect()
}

#[tauri::command]
pub async fn docker_storage(state: State<'_, AppState>, id: String) -> Res<Storage> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let all = dk(&c, &a, "volume ls --format '{{json .}}'").await?;
    let unused = dk(&c, &a, "volume ls -f dangling=true --format '{{.Name}}'").await.unwrap_or_default();
    let nets = dk(&c, &a, "network ls --format '{{json .}}'").await.unwrap_or_default();
    Ok(Storage { volumes: parse_volumes(&all, &unused), networks: parse_networks(&nets) })
}

// --------------------------------------------------------------- cleanup

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CleanupItem {
    pub name: String,
    pub detail: String,
}

pub(super) fn cleanup_list_cmd(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "containers" => "ps -a -f status=exited -f status=created -f status=dead --format '{{json .}}'",
        "images" => "images -f dangling=true --format '{{json .}}'",
        "volumes" => "volume ls -f dangling=true --format '{{json .}}'",
        _ => return None,
    })
}

pub(super) fn parse_cleanup(kind: &str, out: &str) -> Vec<CleanupItem> {
    match kind {
        "containers" => parse_containers(out).into_iter().map(|c| CleanupItem { name: c.name, detail: format!("{} · {}", c.image, c.status) }).collect(),
        "images" => parse_images(out).into_iter().map(|i| CleanupItem { name: i.id, detail: format!("{} · {}", i.size, i.created) }).collect(),
        _ => parse_volumes(out, out).into_iter().map(|v| CleanupItem { name: v.name, detail: "not used by any container; its data is deleted for good".into() }).collect(),
    }
}

async fn cleanup_items(c: &Conn, a: &Access, kind: &str) -> Res<Vec<CleanupItem>> {
    let cmd = cleanup_list_cmd(kind).ok_or("Unknown kind")?;
    Ok(parse_cleanup(kind, &dk(c, a, cmd).await?))
}

/// What a cleanup would remove: stopped containers, untagged images, or volumes no container uses.
#[tauri::command]
pub async fn docker_cleanup_preview(state: State<'_, AppState>, id: String, kind: String) -> Res<Vec<CleanupItem>> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    cleanup_items(&c, &a, &kind).await
}

/// Remove the given items. The list is checked again first, so anything that has been started or taken into use
/// since the preview is left alone. Returns how many were removed.
#[tauri::command]
pub async fn docker_cleanup(state: State<'_, AppState>, id: String, kind: String, names: Vec<String>) -> Res<usize> {
    if names.is_empty() || names.len() > 500 || !names.iter().all(|n| valid_ref(n)) {
        return Err("Nothing valid to remove.".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let now = cleanup_items(&c, &a, &kind).await?;
    let todo: Vec<&str> = names.iter().map(String::as_str).filter(|n| now.iter().any(|i| i.name == *n)).collect();
    if todo.is_empty() {
        return Ok(0);
    }
    let verb = match kind.as_str() {
        "containers" => "rm",
        "images" => "rmi",
        _ => "volume rm",
    };
    let args = todo.iter().map(|n| sq(n)).collect::<Vec<_>>().join(" ");
    let r = dk(&c, &a, &format!("{verb} {args}")).await;
    audit(&state, &id, &format!("Removed unused {kind}"), &format!("{} items", todo.len()), r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r.map(|_| todo.len())
}
