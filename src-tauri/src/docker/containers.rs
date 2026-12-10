use super::*;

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

pub(super) fn parse_containers(out: &str) -> Vec<Container> {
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

pub(super) async fn list_containers(c: &Conn, a: &Access) -> Res<Vec<Container>> {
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

pub(super) fn parse_stats(out: &str) -> Vec<Stat> {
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

pub(super) fn exec_cmd(a: &Access, name: &str) -> String {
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

pub(super) fn summarize(v: &Value) -> Option<Inspect> {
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
