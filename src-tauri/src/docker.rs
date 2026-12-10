//! Containers, images, Compose projects, volumes and networks on a server that runs Docker (or Podman, which takes the
//! same commands). Everything runs the container tool over the existing SSH connection and reads its own JSON output,
//! so nothing is installed on the server and nothing is parsed out of tables.
//!
//! Anything that removes data (containers, images, volumes) first lists exactly what will go; the removal then only
//! touches names from that list that are still unused at that moment.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, State};

use crate::commands::{conn, AppState, Res};
use crate::ssh::{sq, Conn};
use crate::store;

// ------------------------------------------------------------- detection

/// How to reach the container tool on one connection, found once and remembered.
#[derive(Clone, Debug, PartialEq)]
pub struct Access {
    pub bin: String,
    pub sudo: bool,
    /// "plugin" (`docker compose`), "legacy" (`docker-compose`) or none
    pub compose: Option<String>,
}

fn cache() -> &'static Mutex<HashMap<String, Access>> {
    static C: OnceLock<Mutex<HashMap<String, Access>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub installed: bool,
    pub bin: String,
    pub version: String,
    /// the tool is there but this user may not use it (and sudo did not help)
    pub denied: bool,
    /// the tool is there but did not answer; the reason
    pub error: String,
    pub sudo: bool,
    pub compose: bool,
}

const DETECT: &str = r#"bin=""
for b in docker podman; do command -v $b >/dev/null 2>&1 && { bin=$b; break; }; done
[ -z "$bin" ] && { echo '@@none'; exit 0; }
echo "@@bin|$bin"
echo "@@ver|$($bin --version 2>/dev/null | head -n1)"
e=$($bin ps -q 2>&1 >/dev/null) && echo '@@ok' || case "$e" in *ermission*|*denied*) echo '@@denied';; *) echo "@@err|$(echo "$e" | head -n1)";; esac
if $bin compose version >/dev/null 2>&1; then echo '@@compose|plugin'; elif command -v docker-compose >/dev/null 2>&1; then echo '@@compose|legacy'; fi
true"#;

#[derive(Debug, Default, PartialEq)]
struct Detected {
    bin: String,
    version: String,
    ok: bool,
    denied: bool,
    error: String,
    compose: Option<String>,
}

fn parse_detect(out: &str) -> Detected {
    let mut d = Detected::default();
    for l in out.lines() {
        if let Some(v) = l.strip_prefix("@@bin|") {
            d.bin = v.trim().to_string();
        } else if let Some(v) = l.strip_prefix("@@ver|") {
            d.version = v.trim().to_string();
        } else if l == "@@ok" {
            d.ok = true;
        } else if l == "@@denied" {
            d.denied = true;
        } else if let Some(v) = l.strip_prefix("@@err|") {
            d.error = v.trim().to_string();
        } else if let Some(v) = l.strip_prefix("@@compose|") {
            d.compose = Some(v.trim().to_string());
        }
    }
    d
}

/// Find the container tool and whether it needs sudo; remember the answer for this connection.
async fn detect(id: &str, c: &Conn) -> Res<Status> {
    let mut d = parse_detect(&c.run_ok(DETECT, false).await?);
    let mut sudo = false;
    if d.bin.is_empty() {
        return Ok(Status::default());
    }
    if d.denied {
        // not in the docker group: try again with administrator rights
        if let Ok(o) = c.run(&format!("{} ps -q", d.bin), true, None).await {
            if o.code == Some(0) {
                d.denied = false;
                d.ok = true;
                sudo = true;
            }
        }
    }
    let ready = d.ok && !d.denied;
    if ready {
        cache().lock().unwrap().insert(id.to_string(), Access { bin: d.bin.clone(), sudo, compose: d.compose.clone() });
    } else {
        cache().lock().unwrap().remove(id);
    }
    Ok(Status { installed: true, bin: d.bin, version: d.version, denied: d.denied, error: d.error, sudo, compose: d.compose.is_some() })
}

async fn access(id: &str, c: &Conn) -> Res<Access> {
    if let Some(a) = cache().lock().unwrap().get(id).cloned() {
        return Ok(a);
    }
    let s = detect(id, c).await?;
    if !s.installed {
        return Err("Docker is not installed on this server.".into());
    }
    if s.denied {
        return Err("This user is not allowed to use Docker. Add it to the docker group, or sign in as an administrator.".into());
    }
    if !s.error.is_empty() {
        return Err(format!("Docker did not answer: {}", s.error));
    }
    cache().lock().unwrap().get(id).cloned().ok_or_else(|| "Docker is not available.".into())
}

async fn dk(c: &Conn, a: &Access, args: &str) -> Res<String> {
    c.run_ok(&format!("{} {}", a.bin, args), a.sudo).await
}

fn audit(state: &AppState, id: &str, action: &str, target: &str, ok: bool, detail: &str) {
    store::audit_for(state, id, "user", "docker", action, target, ok, detail, None);
}

// --------------------------------------------------------------- names

/// A container, volume or image id/name: letters, digits and `_ . -`, starting with a letter or digit.
pub fn valid_ref(s: &str) -> bool {
    let mut ch = s.chars();
    s.len() <= 128 && ch.next().is_some_and(|c| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// An image reference such as `nginx:1.27`, `ghcr.io/org/app:tag` or `repo@sha256:...`.
pub fn valid_image(s: &str) -> bool {
    s.len() <= 256 && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._/:@-".contains(c))
}

fn json_lines(out: &str) -> Vec<Value> {
    out.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).collect()
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

// ------------------------------------------------------------ containers

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// running, exited, restarting, paused, created ...
    pub state: String,
    pub status: String,
    pub ports: String,
    pub created: String,
    /// Compose project it belongs to
    pub project: Option<String>,
    /// healthy, unhealthy or starting, when the image defines a health check
    pub health: Option<String>,
}

fn health_of(status: &str) -> Option<String> {
    let s = status.to_lowercase();
    if s.contains("(unhealthy)") {
        Some("unhealthy".into())
    } else if s.contains("(healthy)") {
        Some("healthy".into())
    } else if s.contains("health: starting") {
        Some("starting".into())
    } else {
        None
    }
}

/// A label from either shape the tools print: `a=b,c=d` (Docker) or an object (Podman).
fn label(v: &Value, key: &str) -> Option<String> {
    match &v["Labels"] {
        Value::String(s) => s.split(',').find_map(|kv| kv.strip_prefix(&format!("{key}=")).map(String::from)),
        Value::Object(m) => m.get(key).and_then(|x| x.as_str()).map(String::from),
        _ => None,
    }
}

fn first_name(v: &Value) -> String {
    match &v["Names"] {
        Value::String(s) => s.split(',').next().unwrap_or("").trim_start_matches('/').to_string(),
        Value::Array(a) => a.first().and_then(|x| x.as_str()).unwrap_or("").trim_start_matches('/').to_string(),
        _ => String::new(),
    }
}

fn parse_containers(out: &str) -> Vec<Container> {
    let mut v: Vec<Container> = json_lines(out)
        .iter()
        .filter_map(|j| {
            let name = first_name(j);
            if name.is_empty() {
                return None;
            }
            let status = text(j, "Status").to_string();
            Some(Container {
                id: text(j, "ID").chars().take(12).collect(),
                name,
                image: text(j, "Image").to_string(),
                state: text(j, "State").to_lowercase(),
                health: health_of(&status),
                status,
                ports: text(j, "Ports").to_string(),
                created: text(j, "CreatedAt").split(" +").next().unwrap_or("").to_string(),
                project: label(j, "com.docker.compose.project").filter(|p| valid_ref(p)),
            })
        })
        .collect();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

#[tauri::command]
pub async fn docker_status(state: State<'_, AppState>, id: String) -> Res<Status> {
    let c = conn(&state, &id)?;
    detect(&id, &c).await
}

async fn list_containers(c: &Conn, a: &Access) -> Res<Vec<Container>> {
    Ok(parse_containers(&dk(c, a, "ps -a --no-trunc --format '{{json .}}'").await?))
}

#[tauri::command]
pub async fn docker_containers(state: State<'_, AppState>, id: String) -> Res<Vec<Container>> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    list_containers(&c, &a).await
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stat {
    pub name: String,
    pub cpu: f64,
    pub mem: f64,
    pub mem_usage: String,
}

fn pct(s: &str) -> f64 {
    s.trim().trim_end_matches('%').parse().unwrap_or(0.0)
}

fn parse_stats(out: &str) -> Vec<Stat> {
    json_lines(out)
        .iter()
        .filter_map(|j| {
            let name = if text(j, "Name").is_empty() { text(j, "Container") } else { text(j, "Name") };
            (!name.is_empty()).then(|| Stat { name: name.trim_start_matches('/').to_string(), cpu: pct(text(j, "CPUPerc")), mem: pct(text(j, "MemPerc")), mem_usage: text(j, "MemUsage").split(" / ").next().unwrap_or("").to_string() })
        })
        .collect()
}

/// CPU and memory of the running containers right now.
#[tauri::command]
pub async fn docker_stats(state: State<'_, AppState>, id: String) -> Res<Vec<Stat>> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    Ok(parse_stats(&dk(&c, &a, "stats --no-stream --format '{{json .}}'").await?))
}

#[tauri::command]
pub async fn docker_action(state: State<'_, AppState>, id: String, name: String, action: String) -> Res<()> {
    if !valid_ref(&name) {
        return Err("Invalid container name".into());
    }
    let verb = match action.as_str() {
        "start" | "stop" | "restart" | "pause" => action.as_str(),
        "unpause" => "unpause",
        // a running container has to be stopped first; there is no force option on purpose
        "remove" => "rm",
        _ => return Err("Unknown action".into()),
    };
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let r = dk(&c, &a, &format!("{verb} {}", sq(&name))).await;
    audit(&state, &id, &format!("Container {action}"), &name, r.is_ok(), r.as_ref().err().map(String::as_str).unwrap_or(""));
    r.map(|_| ())
}

/// The last lines of a container's log, newest at the bottom.
#[tauri::command]
pub async fn docker_logs(state: State<'_, AppState>, id: String, name: String, tail: u32) -> Res<String> {
    if !valid_ref(&name) {
        return Err("Invalid container name".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let out = dk(&c, &a, &format!("logs --tail {} --timestamps {} 2>&1", tail.clamp(10, 2000), sq(&name))).await?;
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

/// The command that opens a shell inside a container; the Terminal app types it in.
#[tauri::command]
pub async fn docker_exec_cmd(state: State<'_, AppState>, id: String, name: String) -> Res<String> {
    if !valid_ref(&name) {
        return Err("Invalid container name".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    audit(&state, &id, "Opened a shell in a container", &name, true, "");
    Ok(exec_cmd(&a, &name))
}

fn exec_cmd(a: &Access, name: &str) -> String {
    format!("{}{} exec -it {} sh -c {}", if a.sudo { "sudo " } else { "" }, a.bin, sq(name), sq("command -v bash >/dev/null 2>&1 && exec bash || exec sh"))
}

// --------------------------------------------------------------- inspect

#[derive(Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Mount {
    pub kind: String,
    pub source: String,
    pub dest: String,
    pub rw: bool,
}

#[derive(Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Inspect {
    pub name: String,
    pub image: String,
    pub created: String,
    pub started: String,
    pub command: String,
    pub restart_policy: String,
    pub restart_count: u64,
    /// `KEY=value`, with the value hidden when the name suggests a secret
    pub env: Vec<String>,
    pub mounts: Vec<Mount>,
    pub networks: Vec<String>,
    pub ports: Vec<String>,
}

pub(crate) const SECRET_WORDS: [&str; 8] = ["pass", "secret", "token", "key", "pwd", "credential", "auth", "private"];

fn mask_env(kv: &str) -> String {
    match kv.split_once('=') {
        Some((k, _)) if SECRET_WORDS.iter().any(|w| k.to_lowercase().contains(w)) => format!("{k}=••••••••"),
        _ => kv.to_string(),
    }
}

fn summarize(v: &Value) -> Option<Inspect> {
    let o = v.as_array().map_or(v, |a| a.first().unwrap_or(&Value::Null));
    if !o.is_object() {
        return None;
    }
    let s = |p: &Value| p.as_str().unwrap_or("").to_string();
    let cfg = &o["Config"];
    let cmd: Vec<String> = ["Entrypoint", "Cmd"].iter().flat_map(|k| cfg[*k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from))).collect();
    let mut ports: Vec<String> = o["NetworkSettings"]["Ports"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| match v.as_array().and_then(|a| a.first()) {
                    Some(h) => format!("{}:{} → {}", s(&h["HostIp"]), s(&h["HostPort"]), k),
                    None => k.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    ports.sort();
    let mut networks: Vec<String> = o["NetworkSettings"]["Networks"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    networks.sort();
    Some(Inspect {
        name: s(&o["Name"]).trim_start_matches('/').to_string(),
        image: s(&cfg["Image"]),
        created: s(&o["Created"]),
        started: s(&o["State"]["StartedAt"]),
        command: cmd.join(" "),
        restart_policy: s(&o["HostConfig"]["RestartPolicy"]["Name"]),
        restart_count: o["RestartCount"].as_u64().unwrap_or(0),
        env: cfg["Env"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(mask_env).collect(),
        mounts: o["Mounts"].as_array().into_iter().flatten().map(|m| Mount { kind: s(&m["Type"]), source: if m["Type"] == "volume" { s(&m["Name"]) } else { s(&m["Source"]) }, dest: s(&m["Destination"]), rw: m["RW"].as_bool().unwrap_or(true) }).collect(),
        networks,
        ports,
    })
}

#[tauri::command]
pub async fn docker_inspect(state: State<'_, AppState>, id: String, name: String) -> Res<Inspect> {
    if !valid_ref(&name) {
        return Err("Invalid container name".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let out = dk(&c, &a, &format!("inspect {}", sq(&name))).await?;
    let v: Value = serde_json::from_str(&out).map_err(|e| format!("Could not read the details: {e}"))?;
    summarize(&v).ok_or_else(|| "No details for this container.".into())
}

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

fn parse_images(out: &str) -> Vec<Image> {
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

// ------------------------------------------------- volumes and networks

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

fn parse_volumes(all: &str, unused: &str) -> Vec<Volume> {
    let free: Vec<&str> = unused.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    json_lines(all).iter().map(|j| Volume { name: text(j, "Name").to_string(), driver: text(j, "Driver").to_string(), unused: free.contains(&text(j, "Name")) }).filter(|v| !v.name.is_empty()).collect()
}

fn parse_networks(out: &str) -> Vec<Network> {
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

fn cleanup_list_cmd(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "containers" => "ps -a -f status=exited -f status=created -f status=dead --format '{{json .}}'",
        "images" => "images -f dangling=true --format '{{json .}}'",
        "volumes" => "volume ls -f dangling=true --format '{{json .}}'",
        _ => return None,
    })
}

fn parse_cleanup(kind: &str, out: &str) -> Vec<CleanupItem> {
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

// --------------------------------------------------------------- compose

/// The folder and files a Compose project was started from, read back from its containers' labels.
fn parse_compose_target(out: &str) -> Option<(String, Vec<String>)> {
    let line = out.lines().find(|l| l.contains('|') && !l.starts_with('|'))?;
    let (dir, files) = line.split_once('|')?;
    let ok = |p: &str| p.starts_with('/') && !p.contains("..") && !p.chars().any(|c| c.is_control());
    ok(dir.trim()).then(|| (dir.trim().to_string(), files.split(',').map(str::trim).filter(|f| ok(f)).map(String::from).collect()))
}

fn compose_script(a: &Access, project: &str, dir: &str, files: &[String], action: &str) -> Option<String> {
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

// ----------------------------------------------------------- compose files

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

// ------------------------------------------------------------------ build

/// An absolute folder path made only of plain characters (no `..`, no control characters, no quotes).
fn plain_dir(p: &str) -> bool {
    p.starts_with('/') && p.len() < 400 && !p.split('/').any(|s| s == "..") && !p.chars().any(|c| c.is_control() || "'\"\\".contains(c))
}

fn plain_file(s: &str) -> bool {
    !s.is_empty() && s.len() < 100 && !s.starts_with('.') && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn build_script(a: &Access, context: &str, tag: &str, dockerfile: &str) -> Res<String> {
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

// ------------------------------------------------------------- registries

/// The registries this user is logged in to, read from the tool's config file (names only; no credentials leave the server).
fn parse_registries(out: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(out).unwrap_or_default();
    let mut r: Vec<String> = v["auths"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
    r.retain(|k| valid_registry(k));
    r.sort();
    r
}

fn valid_registry(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:/-".contains(c))
}

fn valid_user(s: &str) -> bool {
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

// ------------------------------------------------------------------ swarm

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub id: String,
    pub name: String,
    pub mode: String,
    /// running/wanted, for example 2/3
    pub replicas: String,
    pub image: String,
    pub ports: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub id: String,
    pub name: String,
    pub status: String,
    pub availability: String,
    pub role: String,
}

#[derive(Serialize, Default)]
pub struct Swarm {
    pub active: bool,
    /// this node can manage the swarm (services and nodes are only listed on a manager)
    pub manager: bool,
    pub services: Vec<Service>,
    pub nodes: Vec<Node>,
}

fn parse_swarm_state(out: &str) -> (bool, bool) {
    let mut p = out.trim().split('|');
    (p.next() == Some("active"), p.next() == Some("true"))
}

fn parse_services(out: &str) -> Vec<Service> {
    json_lines(out).iter().map(|j| Service { id: text(j, "ID").chars().take(12).collect(), name: text(j, "Name").into(), mode: text(j, "Mode").into(), replicas: text(j, "Replicas").into(), image: text(j, "Image").into(), ports: text(j, "Ports").into() }).filter(|s| !s.name.is_empty()).collect()
}

fn parse_nodes(out: &str) -> Vec<Node> {
    json_lines(out)
        .iter()
        .map(|j| Node { id: text(j, "ID").chars().take(12).collect(), name: text(j, "Hostname").into(), status: text(j, "Status").into(), availability: text(j, "Availability").into(), role: if text(j, "ManagerStatus").is_empty() { "worker".into() } else { text(j, "ManagerStatus").to_lowercase() } })
        .filter(|n| !n.name.is_empty())
        .collect()
}

/// The swarm this server belongs to, if any: its services and nodes.
#[tauri::command]
pub async fn docker_swarm(state: State<'_, AppState>, id: String) -> Res<Swarm> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let info = dk(&c, &a, "info --format '{{.Swarm.LocalNodeState}}|{{.Swarm.ControlAvailable}}'").await.unwrap_or_default();
    let (active, manager) = parse_swarm_state(&info);
    if !active || !manager {
        return Ok(Swarm { active, manager, ..Default::default() });
    }
    let services = parse_services(&dk(&c, &a, "service ls --format '{{json .}}'").await?);
    let nodes = parse_nodes(&dk(&c, &a, "node ls --format '{{json .}}'").await.unwrap_or_default());
    Ok(Swarm { active, manager, services, nodes })
}

/// Scale, restart (a rolling update with the same image) or remove a service.
#[tauri::command]
pub async fn docker_service_action(state: State<'_, AppState>, id: String, name: String, action: String, replicas: Option<u32>) -> Res<()> {
    if !valid_ref(&name) {
        return Err("Invalid service name".into());
    }
    let cmd = match (action.as_str(), replicas) {
        ("scale", Some(n)) if n <= 1000 => format!("service scale {}={n}", sq(&name)),
        ("scale", _) => return Err("Enter a number of replicas from 0 to 1000.".into()),
        ("restart", _) => format!("service update --force {}", sq(&name)),
        ("remove", _) => format!("service rm {}", sq(&name)),
        _ => return Err("Unknown action".into()),
    };
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let r = dk(&c, &a, &cmd).await;
    audit(&state, &id, &format!("Service {action}"), &name, r.is_ok(), &replicas.map(|n| n.to_string()).unwrap_or_default());
    r.map(|_| ())
}

#[tauri::command]
pub async fn docker_service_logs(state: State<'_, AppState>, id: String, name: String, tail: u32) -> Res<String> {
    if !valid_ref(&name) {
        return Err("Invalid service name".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    dk(&c, &a, &format!("service logs --tail {} --timestamps {} 2>&1", tail.clamp(10, 2000), sq(&name))).await
}

// ---------------------------------------------------------------- alerts

/// What the alert for one container should do: a container that keeps restarting, or fails its health check.
pub fn want_for(c: &Container) -> (Option<(String, &'static str)>, bool) {
    if c.state == "restarting" {
        return (Some((format!("Container {} keeps restarting", c.name), "crit")), true);
    }
    if c.health.as_deref() == Some("unhealthy") {
        return (Some((format!("Container {} is unhealthy", c.name), "warn")), true);
    }
    (None, false)
}

/// The containers on this server for the alert check; `None` when Docker is absent or unusable.
pub async fn poll(id: &str, c: &Conn) -> Option<Vec<Container>> {
    let a = access(id, c).await.ok()?;
    list_containers(c, &a).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = r#"{"ID":"4f1a2b3c4d5e6f708192","Names":"web","Image":"nginx:1.27","State":"running","Status":"Up 3 hours (healthy)","Ports":"0.0.0.0:80->80/tcp","CreatedAt":"2026-12-01 10:00:00 +0000 UTC","Labels":"com.docker.compose.project=shop,com.docker.compose.service=web"}
{"ID":"aaaabbbbcccc1111","Names":"db","Image":"postgres:16","State":"restarting","Status":"Restarting (1) 5 seconds ago","Ports":"","CreatedAt":"2026-12-01 10:00:00 +0000 UTC","Labels":""}
not json
{"ID":"x","Names":"","Image":"i","State":"running"}"#;

    #[test]
    fn containers_parse_and_sort() {
        let c = parse_containers(PS);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].name.as_str(), c[0].id.as_str()), ("db", "aaaabbbbcccc"));
        assert_eq!(c[1].project.as_deref(), Some("shop"));
        assert_eq!(c[1].health.as_deref(), Some("healthy"));
        assert_eq!(c[1].created, "2026-12-01 10:00:00");
    }

    #[test]
    fn podman_shapes_are_read() {
        let c = parse_containers(r#"{"ID":"abc123abc123abc","Names":["api"],"Image":"x","State":"running","Status":"Up","Labels":{"com.docker.compose.project":"stack"}}"#);
        assert_eq!((c[0].name.as_str(), c[0].project.as_deref()), ("api", Some("stack")));
    }

    #[test]
    fn project_labels_are_checked() {
        let c = parse_containers(r#"{"ID":"a","Names":"n","Image":"i","State":"running","Labels":"com.docker.compose.project=a;rm -rf /"}"#);
        assert_eq!(c[0].project, None);
    }

    #[test]
    fn names_are_validated() {
        for ok in ["web", "my-app_1.2", "4f1a2b3c4d5e"] {
            assert!(valid_ref(ok), "{ok}");
        }
        for bad in ["", "-rf", "a b", "a;b", "$(x)", "a/b", "../x", &"a".repeat(129)] {
            assert!(!valid_ref(bad), "{bad}");
        }
        assert!(valid_image("nginx:1.27") && valid_image("ghcr.io/org/app:v1") && valid_image("repo@sha256:abc"));
        assert!(!valid_image("-v /:/x") && !valid_image("a b") && !valid_image("a;b") && !valid_image("$(id)") && !valid_image(""));
    }

    #[test]
    fn alerts_for_restarting_and_unhealthy() {
        let c = parse_containers(PS);
        let db = want_for(&c[0]);
        assert_eq!(db.0.as_ref().map(|x| x.1), Some("crit"));
        assert!(db.0.unwrap().0.contains("db") && db.1);
        assert_eq!(want_for(&c[1]), (None, false));
        let mut sick = c[1].clone();
        sick.health = Some("unhealthy".into());
        assert_eq!(want_for(&sick).0.map(|x| x.1), Some("warn"));
        // a stopped container is not an alert by itself
        sick.health = None;
        sick.state = "exited".into();
        assert_eq!(want_for(&sick), (None, false));
    }

    #[test]
    fn detection_output() {
        let d = parse_detect("@@bin|docker\n@@ver|Docker version 27.0.1, build abc\n@@ok\n@@compose|plugin\n");
        assert!(d.ok && !d.denied && d.compose.as_deref() == Some("plugin") && d.bin == "docker");
        assert!(parse_detect("@@bin|docker\n@@denied\n").denied);
        assert_eq!(parse_detect("@@bin|docker\n@@err|Cannot connect to the Docker daemon\n").error, "Cannot connect to the Docker daemon");
        assert_eq!(parse_detect("@@none\n").bin, "");
    }

    #[test]
    fn stats_parse() {
        let s = parse_stats(r#"{"Name":"web","CPUPerc":"0.52%","MemUsage":"12.5MiB / 1.9GiB","MemPerc":"0.64%"}"#);
        assert_eq!(s, vec![Stat { name: "web".into(), cpu: 0.52, mem: 0.64, mem_usage: "12.5MiB".into() }]);
    }

    #[test]
    fn inspect_hides_secrets_and_lists_mounts() {
        let v: Value = serde_json::from_str(
            r#"[{"Name":"/web","Created":"2026-12-01T10:00:00Z","RestartCount":3,
            "State":{"StartedAt":"2026-12-01T10:00:05Z"},
            "HostConfig":{"RestartPolicy":{"Name":"unless-stopped"}},
            "Config":{"Image":"nginx:1.27","Entrypoint":["/docker-entrypoint.sh"],"Cmd":["nginx","-g","daemon off;"],"Env":["PATH=/usr/bin","DB_PASSWORD=hunter2","API_KEY=abc","MODE=prod"]},
            "Mounts":[{"Type":"volume","Name":"data","Source":"/var/lib/docker/volumes/data/_data","Destination":"/data","RW":true},{"Type":"bind","Source":"/srv/site","Destination":"/usr/share/nginx/html","RW":false}],
            "NetworkSettings":{"Networks":{"shop_default":{}},"Ports":{"80/tcp":[{"HostIp":"0.0.0.0","HostPort":"8080"}],"443/tcp":null}}}]"#,
        )
        .unwrap();
        let i = summarize(&v).unwrap();
        assert_eq!((i.name.as_str(), i.restart_policy.as_str(), i.restart_count), ("web", "unless-stopped", 3));
        assert!(i.env.contains(&"DB_PASSWORD=••••••••".to_string()) && i.env.contains(&"API_KEY=••••••••".to_string()) && i.env.contains(&"MODE=prod".to_string()));
        assert!(!i.env.iter().any(|e| e.contains("hunter2")));
        assert_eq!(i.mounts[0].source, "data");
        assert!(!i.mounts[1].rw);
        assert_eq!(i.ports, vec!["0.0.0.0:8080 → 80/tcp", "443/tcp"]);
        assert_eq!(i.command, "/docker-entrypoint.sh nginx -g daemon off;");
        assert!(summarize(&Value::Null).is_none());
    }

    #[test]
    fn images_volumes_networks() {
        let im = parse_images(r#"{"ID":"sha256:0123456789abcdef","Repository":"nginx","Tag":"1.27","Size":"188MB","CreatedSince":"2 weeks ago"}
{"ID":"deadbeefdead","Repository":"<none>","Tag":"<none>","Size":"5MB","CreatedSince":"1 day ago"}"#);
        assert_eq!((im[0].id.as_str(), im[0].dangling, im[1].dangling), ("0123456789ab", false, true));
        let v = parse_volumes("{\"Name\":\"data\",\"Driver\":\"local\"}\n{\"Name\":\"old\",\"Driver\":\"local\"}", "old\n");
        assert_eq!((v[0].unused, v[1].unused), (false, true));
        let n = parse_networks(r#"{"ID":"abcdef0123456789","Name":"bridge","Driver":"bridge","Scope":"local"}"#);
        assert_eq!((n[0].name.as_str(), n[0].id.as_str()), ("bridge", "abcdef012345"));
    }

    #[test]
    fn cleanup_only_for_known_kinds() {
        assert!(cleanup_list_cmd("containers").is_some() && cleanup_list_cmd("images").is_some() && cleanup_list_cmd("volumes").is_some());
        assert!(cleanup_list_cmd("networks").is_none() && cleanup_list_cmd("system").is_none());
        let items = parse_cleanup("volumes", "{\"Name\":\"old\",\"Driver\":\"local\"}");
        assert_eq!(items[0].name, "old");
        assert!(items[0].detail.contains("deleted"));
    }

    #[test]
    fn compose_target_and_script() {
        let (dir, files) = parse_compose_target("/srv/shop|/srv/shop/compose.yml,/srv/shop/compose.prod.yml\n").unwrap();
        assert_eq!((dir.as_str(), files.len()), ("/srv/shop", 2));
        assert!(parse_compose_target("relative|x").is_none());
        assert!(parse_compose_target("/srv/../etc|x").is_none());
        assert!(parse_compose_target("|").is_none());
        let a = Access { bin: "docker".into(), sudo: false, compose: Some("plugin".into()) };
        let s = compose_script(&a, "shop", &dir, &files, "up").unwrap();
        assert!(s.starts_with("cd '/srv/shop' || exit 1\ndocker compose -p 'shop' -f '/srv/shop/compose.yml'"));
        assert!(s.ends_with("up -d"));
        assert!(compose_script(&a, "shop", &dir, &files, "rm -rf").is_none());
        let legacy = Access { compose: Some("legacy".into()), ..a.clone() };
        assert!(compose_script(&legacy, "p", "/d", &[], "down").unwrap().contains("docker-compose -p 'p' down"));
        assert!(compose_script(&Access { compose: None, ..a }, "p", "/d", &[], "up").is_none());
    }

    #[test]
    fn shell_command_is_quoted() {
        let a = Access { bin: "docker".into(), sudo: true, compose: None };
        let s = exec_cmd(&a, "web");
        assert!(s.starts_with("sudo docker exec -it 'web' sh -c '"));
        assert!(!exec_cmd(&Access { sudo: false, ..a }, "web").starts_with("sudo"));
    }

    #[test]
    fn build_script_is_checked_and_quoted() {
        let a = Access { bin: "docker".into(), sudo: false, compose: None };
        assert_eq!(build_script(&a, "/srv/app", "myapp:1.0", "Dockerfile.prod").unwrap(), "cd '/srv/app' || exit 1\ndocker build -t 'myapp:1.0' -f 'Dockerfile.prod' .");
        assert_eq!(build_script(&a, "/srv/app", "", "").unwrap(), "cd '/srv/app' || exit 1\ndocker build .");
        for bad in ["relative", "/srv/../etc", "/srv/a b'; id", "", "/srv/\"x"] {
            assert!(build_script(&a, bad, "", "").is_err(), "{bad}");
        }
        assert!(build_script(&a, "/srv/app", "-v /:/x", "").is_err());
        assert!(build_script(&a, "/srv/app", "", "../Dockerfile").is_err());
        assert!(build_script(&a, "/srv/app", "", "-f").is_err());
    }

    #[test]
    fn registries_are_read_from_config() {
        let r = parse_registries(r#"{"auths":{"ghcr.io":{"auth":"SECRET"},"https://index.docker.io/v1/":{}, "bad host;":{}},"credsStore":"x"}"#);
        assert_eq!(r, vec!["ghcr.io", "https://index.docker.io/v1/"]);
        assert!(!format!("{r:?}").contains("SECRET"));
        assert!(parse_registries("").is_empty() && parse_registries("not json").is_empty());
        assert!(valid_registry("registry.example.com:5000") && !valid_registry("a b") && !valid_registry("a;b") && !valid_registry(""));
        assert!(valid_user("me@example.com") && !valid_user("a b") && !valid_user("x'y") && !valid_user(""));
    }

    #[test]
    fn swarm_output_is_read() {
        assert_eq!(parse_swarm_state("active|true\n"), (true, true));
        assert_eq!(parse_swarm_state("active|false"), (true, false));
        assert_eq!(parse_swarm_state("inactive|false"), (false, false));
        let s = parse_services(r#"{"ID":"abcdefghijklmnop","Name":"web","Mode":"replicated","Replicas":"2/3","Image":"nginx:1.27","Ports":"*:80->80/tcp"}"#);
        assert_eq!((s[0].name.as_str(), s[0].replicas.as_str(), s[0].id.len()), ("web", "2/3", 12));
        let n = parse_nodes("{\"ID\":\"n1\",\"Hostname\":\"m1\",\"Status\":\"Ready\",\"Availability\":\"Active\",\"ManagerStatus\":\"Leader\"}\n{\"ID\":\"n2\",\"Hostname\":\"w1\",\"Status\":\"Ready\",\"Availability\":\"Drain\",\"ManagerStatus\":\"\"}");
        assert_eq!((n[0].role.as_str(), n[1].role.as_str(), n[1].availability.as_str()), ("leader", "worker", "Drain"));
    }

    #[test]
    fn compose_can_be_validated() {
        let a = Access { bin: "docker".into(), sudo: false, compose: Some("plugin".into()) };
        assert!(compose_script(&a, "p", "/d", &["/d/c.yml".to_string()], "validate").unwrap().ends_with("config -q"));
    }
}
