use super::*;

// ----------------------------------------------------------------- swarm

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

pub(super) fn parse_swarm_state(out: &str) -> (bool, bool) {
    let mut p = out.trim().split('|');
    (p.next() == Some("active"), p.next() == Some("true"))
}

pub(super) fn parse_services(out: &str) -> Vec<Service> {
    json_lines(out).iter().map(|j| Service { id: text(j, "ID").chars().take(12).collect(), name: text(j, "Name").into(), mode: text(j, "Mode").into(), replicas: text(j, "Replicas").into(), image: text(j, "Image").into(), ports: text(j, "Ports").into() }).filter(|s| !s.name.is_empty()).collect()
}

pub(super) fn parse_nodes(out: &str) -> Vec<Node> {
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
