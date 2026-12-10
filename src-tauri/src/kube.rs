//! Kubernetes on a server that has `kubectl` (also k3s and MicroK8s, which ship their own). Everything runs kubectl over
//! the existing SSH connection and reads its JSON, so nothing is installed on the server and nothing is parsed out of
//! tables. Secrets are never listed or read.
//!
//! Actions are a short fixed list (restart, scale, delete a pod or job, cordon, suspend, run now); anything wider than
//! that, such as deleting a deployment or a namespace, is left to the terminal on purpose.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::commands::{conn, AppState, Res};
use crate::docker::{valid_ref, SECRET_WORDS};
use crate::ssh::{sq, Conn};
use crate::store;

// ------------------------------------------------------------- detection

#[derive(Clone, Debug, PartialEq)]
pub struct Access {
    /// `kubectl`, `k3s kubectl` or `microk8s kubectl`
    pub tool: String,
    pub sudo: bool,
}

fn cache() -> &'static Mutex<HashMap<String, Access>> {
    static C: OnceLock<Mutex<HashMap<String, Access>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub installed: bool,
    pub tool: String,
    pub version: String,
    pub sudo: bool,
    /// kubectl is there but no cluster answered; the reason
    pub error: String,
    pub contexts: Vec<String>,
    pub current: String,
}

const DETECT: &str = r#"for t in kubectl k3s microk8s; do command -v $t >/dev/null 2>&1 && echo "@@tool|$t"; done
echo "@@ver|$(kubectl version --client 2>/dev/null | head -n1)"
true"#;

fn parse_tools(out: &str) -> (Vec<String>, String) {
    let mut tools = Vec::new();
    let mut ver = String::new();
    for l in out.lines() {
        if let Some(t) = l.strip_prefix("@@tool|") {
            tools.push(match t.trim() {
                "k3s" => "k3s kubectl".to_string(),
                "microk8s" => "microk8s kubectl".to_string(),
                other => other.to_string(),
            });
        } else if let Some(v) = l.strip_prefix("@@ver|") {
            ver = v.trim().to_string();
        }
    }
    (tools, ver)
}

/// A kubeconfig context name: what kubectl allows in practice (cloud names carry `:`, `/` and `@`).
pub fn valid_ctx(s: &str) -> bool {
    s.is_empty() || (s.len() <= 253 && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:/@-".contains(c)))
}

fn lines(out: &str) -> Vec<String> {
    out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

async fn detect(id: &str, c: &Conn) -> Res<Status> {
    let (tools, version) = parse_tools(&c.run_ok(DETECT, false).await?);
    if tools.is_empty() {
        cache().lock().unwrap().remove(id);
        return Ok(Status::default());
    }
    let mut first_err = String::new();
    for tool in &tools {
        // a plain kubectl first, then with administrator rights (k3s keeps its kubeconfig readable by root only)
        for sudo in [false, true] {
            let o = c.run(&format!("{tool} get namespaces -o name"), sudo, None).await;
            match o {
                Ok(o) if o.code == Some(0) => {
                    let acc = Access { tool: tool.clone(), sudo };
                    let contexts = c.run(&format!("{tool} config get-contexts -o name"), sudo, None).await.map(|o| lines(&o.stdout)).unwrap_or_default();
                    let current = c.run(&format!("{tool} config current-context"), sudo, None).await.map(|o| o.stdout.trim().to_string()).unwrap_or_default();
                    cache().lock().unwrap().insert(id.to_string(), acc);
                    return Ok(Status { installed: true, tool: tool.clone(), version, sudo, error: String::new(), contexts, current });
                }
                Ok(o) if first_err.is_empty() => first_err = o.stderr.lines().next().unwrap_or("").trim().to_string(),
                _ => {}
            }
        }
    }
    cache().lock().unwrap().remove(id);
    if first_err.is_empty() {
        first_err = "The cluster did not answer.".into();
    }
    Ok(Status { installed: true, tool: tools[0].clone(), version, error: first_err, ..Default::default() })
}

async fn access(id: &str, c: &Conn) -> Res<Access> {
    if let Some(a) = cache().lock().unwrap().get(id).cloned() {
        return Ok(a);
    }
    let s = detect(id, c).await?;
    if !s.installed {
        return Err("Kubernetes is not set up on this server: kubectl was not found.".into());
    }
    if !s.error.is_empty() {
        return Err(format!("The cluster did not answer: {}", s.error));
    }
    cache().lock().unwrap().get(id).cloned().ok_or_else(|| "Kubernetes is not available.".into())
}

fn ctx_flag(ctx: &str) -> Res<String> {
    if !valid_ctx(ctx) {
        return Err("Invalid cluster name".into());
    }
    Ok(if ctx.is_empty() { String::new() } else { format!(" --context {}", sq(ctx)) })
}

/// The start of every kubectl command: the tool and, when one was chosen, the context.
fn base(a: &Access, ctx: &str) -> Res<String> {
    Ok(format!("{}{}", a.tool, ctx_flag(ctx)?))
}

async fn kc(c: &Conn, a: &Access, ctx: &str, args: &str) -> Res<String> {
    c.run_ok(&format!("{} {}", base(a, ctx)?, args), a.sudo).await
}

fn audit(state: &AppState, id: &str, action: &str, target: &str, ok: bool, detail: &str) {
    store::audit_for(state, id, "user", "kubernetes", action, target, ok, detail, None);
}

#[tauri::command]
pub async fn kube_status(state: State<'_, AppState>, id: String) -> Res<Status> {
    let c = conn(&state, &id)?;
    detect(&id, &c).await
}

// ----------------------------------------------------------------- kinds

/// What can be listed: the name kubectl takes, whether it lives in a namespace, the column titles.
struct Kind {
    name: &'static str,
    namespaced: bool,
    headers: &'static [&'static str],
}

const KINDS: &[Kind] = &[
    Kind { name: "pods", namespaced: true, headers: &["Ready", "Status", "Restarts", "Node", "IP"] },
    Kind { name: "deployments", namespaced: true, headers: &["Ready", "Up to date", "Available"] },
    Kind { name: "statefulsets", namespaced: true, headers: &["Ready"] },
    Kind { name: "daemonsets", namespaced: true, headers: &["Ready", "Desired"] },
    Kind { name: "services", namespaced: true, headers: &["Type", "Cluster IP", "External", "Ports"] },
    Kind { name: "ingresses", namespaced: true, headers: &["Class", "Hosts", "Address"] },
    Kind { name: "jobs", namespaced: true, headers: &["Completions", "Status"] },
    Kind { name: "cronjobs", namespaced: true, headers: &["Schedule", "Suspended", "Active", "Last run"] },
    Kind { name: "nodes", namespaced: false, headers: &["Status", "Roles", "Version", "IP"] },
    Kind { name: "namespaces", namespaced: false, headers: &["Status"] },
    Kind { name: "events", namespaced: true, headers: &["Type", "Reason", "Message", "Count"] },
];

fn kind_of(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.name == name)
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub ns: String,
    pub name: String,
    pub cells: Vec<String>,
    /// "ok", "warn", "bad" or empty
    pub state: String,
    /// ISO time, shown as an age
    pub created: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub kind: String,
    pub headers: Vec<String>,
    pub rows: Vec<Row>,
}

fn s<'a>(v: &'a Value) -> &'a str {
    v.as_str().unwrap_or("")
}

fn n(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

/// How a pod's status reads, and whether it is healthy. Mirrors what `kubectl get pods` prints.
pub fn pod_status(p: &Value) -> String {
    if !s(&p["metadata"]["deletionTimestamp"]).is_empty() {
        return "Terminating".into();
    }
    for ic in p["status"]["initContainerStatuses"].as_array().into_iter().flatten() {
        let t = &ic["state"]["terminated"];
        if t.is_object() && n(&t["exitCode"]) != 0 {
            return format!("Init:{}", if s(&t["reason"]).is_empty() { "Error" } else { s(&t["reason"]) });
        }
        let w = s(&ic["state"]["waiting"]["reason"]);
        if !w.is_empty() && w != "PodInitializing" {
            return format!("Init:{w}");
        }
    }
    let cs = p["status"]["containerStatuses"].as_array().cloned().unwrap_or_default();
    for c in &cs {
        let w = s(&c["state"]["waiting"]["reason"]);
        if !w.is_empty() {
            return w.into();
        }
    }
    for c in &cs {
        let t = &c["state"]["terminated"];
        if t.is_object() && n(&t["exitCode"]) != 0 {
            return if s(&t["reason"]).is_empty() { "Error".into() } else { s(&t["reason"]).into() };
        }
    }
    let reason = s(&p["status"]["reason"]);
    if !reason.is_empty() {
        return reason.into();
    }
    let phase = s(&p["status"]["phase"]);
    if phase.is_empty() { "Unknown".into() } else { phase.into() }
}

/// "ok", "warn" or "bad" for a pod status; empty for a finished pod.
pub fn pod_tone(status: &str, all_ready: bool) -> &'static str {
    let st = status.strip_prefix("Init:").unwrap_or(status);
    match st {
        "Running" if all_ready => "ok",
        "Running" => "warn",
        "Succeeded" | "Completed" => "",
        "Pending" | "ContainerCreating" | "PodInitializing" | "Terminating" | "NodeAffinity" => "warn",
        "CrashLoopBackOff" | "Error" | "ErrImagePull" | "ImagePullBackOff" | "OOMKilled" | "CreateContainerConfigError" | "CreateContainerError" | "InvalidImageName" | "Failed" | "Evicted" | "ContainerCannotRun" | "DeadlineExceeded" | "RunContainerError" | "ImageInspectError" | "ErrImageNeverPull" | "Unknown" => "bad",
        _ if status.starts_with("Init:") => "warn",
        _ => "warn",
    }
}

fn row_pod(p: &Value) -> (Vec<String>, String) {
    let cs = p["status"]["containerStatuses"].as_array().cloned().unwrap_or_default();
    let total = p["spec"]["containers"].as_array().map_or(cs.len(), |a| a.len());
    let ready = cs.iter().filter(|c| c["ready"].as_bool() == Some(true)).count();
    let restarts: i64 = cs.iter().map(|c| n(&c["restartCount"])).sum();
    let status = pod_status(p);
    let tone = pod_tone(&status, ready == total && total > 0);
    (vec![format!("{ready}/{total}"), status, restarts.to_string(), s(&p["spec"]["nodeName"]).into(), s(&p["status"]["podIP"]).into()], tone.into())
}

fn replicas_state(ready: i64, want: i64) -> &'static str {
    if want == 0 {
        ""
    } else if ready >= want {
        "ok"
    } else {
        "warn"
    }
}

fn row_deployment(d: &Value) -> (Vec<String>, String) {
    let want = d["spec"]["replicas"].as_i64().unwrap_or(1);
    let ready = n(&d["status"]["readyReplicas"]);
    (vec![format!("{ready}/{want}"), n(&d["status"]["updatedReplicas"]).to_string(), n(&d["status"]["availableReplicas"]).to_string()], replicas_state(ready, want).into())
}

fn row_statefulset(d: &Value) -> (Vec<String>, String) {
    let want = d["spec"]["replicas"].as_i64().unwrap_or(1);
    let ready = n(&d["status"]["readyReplicas"]);
    (vec![format!("{ready}/{want}")], replicas_state(ready, want).into())
}

fn row_daemonset(d: &Value) -> (Vec<String>, String) {
    let want = n(&d["status"]["desiredNumberScheduled"]);
    let ready = n(&d["status"]["numberReady"]);
    (vec![format!("{ready}/{want}"), want.to_string()], replicas_state(ready, want).into())
}

fn row_service(v: &Value) -> (Vec<String>, String) {
    let kind = s(&v["spec"]["type"]);
    let kind = if kind.is_empty() { "ClusterIP" } else { kind };
    let lb = v["status"]["loadBalancer"]["ingress"].as_array().and_then(|a| a.first()).map(|i| if s(&i["ip"]).is_empty() { s(&i["hostname"]).to_string() } else { s(&i["ip"]).to_string() });
    let ext_ips: Vec<&str> = v["spec"]["externalIPs"].as_array().into_iter().flatten().map(s).collect();
    let external = match (lb, kind) {
        (Some(x), _) if !x.is_empty() => x,
        (_, _) if !ext_ips.is_empty() => ext_ips.join(","),
        (_, "LoadBalancer") => "<pending>".into(),
        _ => String::new(),
    };
    let ports: Vec<String> = v["spec"]["ports"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let proto = if s(&p["protocol"]).is_empty() { "TCP" } else { s(&p["protocol"]) };
            match p["nodePort"].as_i64() {
                Some(np) => format!("{}:{}/{}", n(&p["port"]), np, proto),
                None => format!("{}/{}", n(&p["port"]), proto),
            }
        })
        .collect();
    let state = if external == "<pending>" { "warn" } else { "" };
    (vec![kind.into(), s(&v["spec"]["clusterIP"]).into(), external, ports.join(",")], state.into())
}

fn row_ingress(v: &Value) -> (Vec<String>, String) {
    let hosts: Vec<&str> = v["spec"]["rules"].as_array().into_iter().flatten().map(|r| s(&r["host"])).filter(|h| !h.is_empty()).collect();
    let addr: Vec<&str> = v["status"]["loadBalancer"]["ingress"].as_array().into_iter().flatten().map(|i| if s(&i["ip"]).is_empty() { s(&i["hostname"]) } else { s(&i["ip"]) }).filter(|a| !a.is_empty()).collect();
    (vec![s(&v["spec"]["ingressClassName"]).into(), hosts.join(","), addr.join(",")], String::new())
}

fn row_job(v: &Value) -> (Vec<String>, String) {
    let want = v["spec"]["completions"].as_i64().unwrap_or(1);
    let done = n(&v["status"]["succeeded"]);
    let cond = |t: &str| v["status"]["conditions"].as_array().into_iter().flatten().any(|c| s(&c["type"]) == t && s(&c["status"]) == "True");
    let (status, tone) = if cond("Failed") {
        ("Failed", "bad")
    } else if cond("Complete") {
        ("Complete", "ok")
    } else {
        ("Running", "")
    };
    (vec![format!("{done}/{want}"), status.into()], tone.into())
}

fn row_cronjob(v: &Value) -> (Vec<String>, String) {
    let suspended = v["spec"]["suspend"].as_bool() == Some(true);
    let active = v["status"]["active"].as_array().map_or(0, |a| a.len());
    (vec![s(&v["spec"]["schedule"]).into(), if suspended { "yes" } else { "no" }.into(), active.to_string(), s(&v["status"]["lastScheduleTime"]).into()], if suspended { "warn" } else { "" }.into())
}

fn row_node(v: &Value) -> (Vec<String>, String) {
    let ready = v["status"]["conditions"].as_array().into_iter().flatten().find(|c| s(&c["type"]) == "Ready").map(|c| s(&c["status"]) == "True").unwrap_or(false);
    let cordoned = v["spec"]["unschedulable"].as_bool() == Some(true);
    let mut status = if ready { "Ready".to_string() } else { "NotReady".to_string() };
    if cordoned {
        status.push_str(",SchedulingDisabled");
    }
    let mut roles: Vec<String> = v["metadata"]["labels"].as_object().into_iter().flatten().filter_map(|(k, _)| k.strip_prefix("node-role.kubernetes.io/").map(String::from)).collect();
    roles.sort();
    let ip = v["status"]["addresses"].as_array().into_iter().flatten().find(|a| s(&a["type"]) == "InternalIP").map(|a| s(&a["address"]).to_string()).unwrap_or_default();
    let tone = if !ready { "bad" } else if cordoned { "warn" } else { "ok" };
    (vec![status, if roles.is_empty() { "<none>".into() } else { roles.join(",") }, s(&v["status"]["nodeInfo"]["kubeletVersion"]).into(), ip], tone.into())
}

fn row_namespace(v: &Value) -> (Vec<String>, String) {
    let phase = s(&v["status"]["phase"]);
    (vec![phase.into()], if phase == "Active" { "" } else { "warn" }.into())
}

fn row_event(v: &Value) -> (Vec<String>, String) {
    let warn = s(&v["type"]) == "Warning";
    let msg: String = s(&v["message"]).chars().take(300).collect();
    (vec![s(&v["type"]).into(), s(&v["reason"]).into(), msg, n(&v["count"]).max(1).to_string()], if warn { "warn" } else { "" }.into())
}

fn created_of(v: &Value, kind: &str) -> String {
    if kind == "events" {
        for k in ["lastTimestamp", "eventTime"] {
            if !s(&v[k]).is_empty() {
                return s(&v[k]).into();
            }
        }
    }
    s(&v["metadata"]["creationTimestamp"]).into()
}

fn name_of(v: &Value, kind: &str) -> String {
    if kind == "events" {
        let o = &v["involvedObject"];
        return format!("{}/{}", s(&o["kind"]), s(&o["name"]));
    }
    s(&v["metadata"]["name"]).into()
}

fn ns_of(v: &Value, kind: &str) -> String {
    if kind == "events" && s(&v["metadata"]["namespace"]).is_empty() {
        return s(&v["involvedObject"]["namespace"]).into();
    }
    s(&v["metadata"]["namespace"]).into()
}

fn parse_table(kind: &str, json: &str) -> Res<Table> {
    let k = kind_of(kind).ok_or("Unknown kind")?;
    let v: Value = serde_json::from_str(json).map_err(|_| "kubectl did not return a list.".to_string())?;
    let items = v["items"].as_array().cloned().unwrap_or_default();
    let mut rows: Vec<Row> = items
        .iter()
        .map(|it| {
            let (cells, state) = match kind {
                "pods" => row_pod(it),
                "deployments" => row_deployment(it),
                "statefulsets" => row_statefulset(it),
                "daemonsets" => row_daemonset(it),
                "services" => row_service(it),
                "ingresses" => row_ingress(it),
                "jobs" => row_job(it),
                "cronjobs" => row_cronjob(it),
                "nodes" => row_node(it),
                "namespaces" => row_namespace(it),
                _ => row_event(it),
            };
            Row { ns: ns_of(it, kind), name: name_of(it, kind), cells, state, created: created_of(it, kind) }
        })
        .collect();
    if kind == "events" {
        rows.sort_by(|a, b| b.created.cmp(&a.created));
        rows.truncate(300);
    } else {
        rows.sort_by(|a, b| (a.ns.as_str(), a.name.as_str()).cmp(&(b.ns.as_str(), b.name.as_str())));
    }
    Ok(Table { kind: kind.into(), headers: k.headers.iter().map(|h| h.to_string()).collect(), rows })
}

/// `-A`, or `-n <namespace>`; empty for the whole cluster kinds that have no namespace.
fn ns_flag(ns: &str, namespaced: bool) -> Res<String> {
    if !namespaced {
        return Ok(String::new());
    }
    if ns.is_empty() || ns == "all" {
        return Ok("-A".into());
    }
    if !valid_ref(ns) {
        return Err("Invalid namespace".into());
    }
    Ok(format!("-n {}", sq(ns)))
}

#[tauri::command]
pub async fn kube_namespaces(state: State<'_, AppState>, id: String, ctx: String) -> Res<Vec<String>> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let mut v: Vec<String> = lines(&kc(&c, &a, &ctx, "get namespaces -o name").await?).iter().map(|l| l.trim_start_matches("namespace/").to_string()).filter(|n| valid_ref(n)).collect();
    v.sort();
    Ok(v)
}

#[tauri::command]
pub async fn kube_list(state: State<'_, AppState>, id: String, ctx: String, ns: String, kind: String) -> Res<Table> {
    let k = kind_of(&kind).ok_or("Unknown kind")?;
    let flag = ns_flag(&ns, k.namespaced)?;
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    parse_table(&kind, &kc(&c, &a, &ctx, &format!("get {} {flag} -o json", k.name)).await?)
}

// ------------------------------------------------------------------- top

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub ns: String,
    pub name: String,
    pub cpu: String,
    pub mem: String,
}

/// `all`: pods of every namespace (a namespace column), `pods`: pods of one namespace, `nodes`.
fn parse_top(out: &str, shape: &str) -> Vec<Usage> {
    out.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            if shape == "all" {
                (p.len() >= 4).then(|| Usage { ns: p[0].into(), name: p[1].into(), cpu: p[2].into(), mem: p[3].into() })
            } else if shape == "pods" {
                (p.len() >= 3).then(|| Usage { ns: String::new(), name: p[0].into(), cpu: p[1].into(), mem: p[2].into() })
            } else {
                // nodes: NAME CPU(cores) CPU% MEMORY(bytes) MEMORY%
                (p.len() >= 5).then(|| Usage { ns: String::new(), name: p[0].into(), cpu: format!("{} ({})", p[1], p[2]), mem: format!("{} ({})", p[3], p[4]) })
            }
        })
        .collect()
}

/// CPU and memory now, when the cluster runs the metrics server. An error just means there is none.
#[tauri::command]
pub async fn kube_top(state: State<'_, AppState>, id: String, ctx: String, ns: String, kind: String) -> Res<Vec<Usage>> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    match kind.as_str() {
        "pods" => {
            let flag = ns_flag(&ns, true)?;
            let all = flag == "-A";
            let mut v = parse_top(&kc(&c, &a, &ctx, &format!("top pods {flag} --no-headers")).await?, if all { "all" } else { "pods" });
            if !all {
                v.iter_mut().for_each(|u| u.ns = ns.clone());
            }
            Ok(v)
        }
        "nodes" => Ok(parse_top(&kc(&c, &a, &ctx, "top nodes --no-headers").await?, "nodes")),
        _ => Err("Unknown kind".into()),
    }
}

// --------------------------------------------------------------- actions

fn is_workload(kind: &str) -> bool {
    matches!(kind, "deployment" | "statefulset" | "daemonset")
}

/// The kubectl arguments for one action, or why it is refused. Only these combinations are allowed.
fn action_args(kind: &str, name: &str, ns: &str, action: &str, replicas: Option<u32>, stamp: i64) -> Res<String> {
    if !valid_ref(name) {
        return Err("Invalid name".into());
    }
    let namespaced = kind != "node";
    if namespaced && !valid_ref(ns) {
        return Err("Choose a namespace first.".into());
    }
    let nsf = if namespaced { format!(" -n {}", sq(ns)) } else { String::new() };
    let target = format!("{kind}/{name}");
    Ok(match (kind, action) {
        ("pod" | "job", "delete") => format!("delete {kind} {}{nsf}", sq(name)),
        (k, "restart") if is_workload(k) => format!("rollout restart {}{nsf}", sq(&target)),
        ("deployment", "undo") => format!("rollout undo {}{nsf}", sq(&target)),
        ("deployment" | "statefulset", "scale") => match replicas {
            Some(r) if r <= 1000 => format!("scale {} --replicas={r}{nsf}", sq(&target)),
            _ => return Err("Enter a number of replicas from 0 to 1000.".into()),
        },
        ("node", "cordon") => format!("cordon {}", sq(name)),
        ("node", "uncordon") => format!("uncordon {}", sq(name)),
        ("cronjob", "suspend") => format!("patch cronjob {}{nsf} -p {}", sq(name), sq(r#"{"spec":{"suspend":true}}"#)),
        ("cronjob", "resume") => format!("patch cronjob {}{nsf} -p {}", sq(name), sq(r#"{"spec":{"suspend":false}}"#)),
        ("cronjob", "trigger") => {
            let short: String = name.chars().take(40).collect();
            // a Job name is lower case letters, digits and dashes; the cron job name already is
            let job = format!("{}-manual-{:x}", short.trim_end_matches(['-', '.']), stamp);
            format!("create job --from=cronjob/{} {}{nsf}", sq(name), sq(&job.to_lowercase()))
        }
        _ => return Err("That action is not available here.".into()),
    })
}

/// Restart or scale a workload, delete a pod or job, cordon a node, suspend or run a cron job.
/// The window asks for confirmation before it calls this.
#[tauri::command]
pub async fn kube_action(state: State<'_, AppState>, id: String, ctx: String, ns: String, kind: String, name: String, action: String, replicas: Option<u32>) -> Res<String> {
    let args = action_args(&kind, &name, &ns, &action, replicas, store::now())?;
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let r = kc(&c, &a, &ctx, &args).await;
    let target = if ns.is_empty() { format!("{kind}/{name}") } else { format!("{ns}/{kind}/{name}") };
    audit(&state, &id, &format!("Kubernetes {action}"), &target, r.is_ok(), &replicas.map(|n| n.to_string()).unwrap_or_default());
    r.map(|o| o.trim().to_string())
}

// ------------------------------------------------------- logs, describe

#[tauri::command]
pub async fn kube_containers(state: State<'_, AppState>, id: String, ctx: String, ns: String, pod: String) -> Res<Vec<String>> {
    if !valid_ref(&pod) || !valid_ref(&ns) {
        return Err("Invalid name".into());
    }
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let out = kc(&c, &a, &ctx, &format!("get pod {} -n {} -o jsonpath={}", sq(&pod), sq(&ns), sq("{.spec.containers[*].name}"))).await?;
    Ok(out.split_whitespace().filter(|n| valid_ref(n)).map(String::from).collect())
}

fn trim_tail(out: String, max: usize) -> String {
    if out.len() <= max {
        return out;
    }
    let mut start = out.len() - max;
    while !out.is_char_boundary(start) {
        start += 1;
    }
    out[start..].to_string()
}

fn logs_args(ns: &str, pod: &str, container: &str, tail: u32, previous: bool) -> Res<String> {
    if !valid_ref(pod) || !valid_ref(ns) || !(container.is_empty() || valid_ref(container)) {
        return Err("Invalid name".into());
    }
    let cont = if container.is_empty() { String::new() } else { format!(" -c {}", sq(container)) };
    Ok(format!("logs --tail {} --timestamps{}{cont} {} -n {} 2>&1", tail.clamp(10, 2000), if previous { " --previous" } else { "" }, sq(pod), sq(ns)))
}

#[tauri::command]
pub async fn kube_logs(state: State<'_, AppState>, id: String, ctx: String, ns: String, pod: String, container: String, tail: u32, previous: bool) -> Res<String> {
    let args = logs_args(&ns, &pod, &container, tail, previous)?;
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    Ok(trim_tail(kc(&c, &a, &ctx, &args).await?, 400_000))
}

/// Hide the value of anything in `kubectl describe` whose name looks like a password, key or token.
fn mask_describe(out: &str) -> String {
    out.lines()
        .map(|l| {
            let t = l.trim_start();
            match t.split_once(':') {
                Some((k, rest)) if !rest.trim().is_empty() && !k.contains(' ') && SECRET_WORDS.iter().any(|w| k.to_lowercase().contains(w)) => {
                    let indent = &l[..l.len() - t.len()];
                    format!("{indent}{k}: ••••••••")
                }
                _ => l.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tauri::command]
pub async fn kube_describe(state: State<'_, AppState>, id: String, ctx: String, ns: String, kind: String, name: String) -> Res<String> {
    let k = kind_of(&kind).filter(|k| k.name != "events").ok_or("Unknown kind")?;
    if !valid_ref(&name) {
        return Err("Invalid name".into());
    }
    let flag = if k.namespaced { format!("-n {}", sq(if valid_ref(&ns) { &ns } else { return Err("Invalid namespace".into()) })) } else { String::new() };
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    Ok(trim_tail(mask_describe(&kc(&c, &a, &ctx, &format!("describe {} {} {flag}", k.name, sq(&name))).await?), 400_000))
}

/// The command that opens a shell inside a pod; the Terminal app types it in.
fn exec_cmd(a: &Access, ctx: &str, ns: &str, pod: &str, container: &str) -> Res<String> {
    if !valid_ref(pod) || !valid_ref(ns) || !(container.is_empty() || valid_ref(container)) {
        return Err("Invalid name".into());
    }
    let cont = if container.is_empty() { String::new() } else { format!(" -c {}", sq(container)) };
    Ok(format!("{}{} exec -it -n {} {}{cont} -- sh -c {}", if a.sudo { "sudo " } else { "" }, base(a, ctx)?, sq(ns), sq(pod), sq("command -v bash >/dev/null 2>&1 && exec bash || exec sh")))
}

#[tauri::command]
pub async fn kube_exec_cmd(state: State<'_, AppState>, id: String, ctx: String, ns: String, pod: String, container: String) -> Res<String> {
    let c = conn(&state, &id)?;
    let a = access(&id, &c).await?;
    let cmd = exec_cmd(&a, &ctx, &ns, &pod, &container)?;
    audit(&state, &id, "Opened a shell in a pod", &format!("{ns}/{pod}"), true, "");
    Ok(cmd)
}

// ---------------------------------------------------------------- alerts

/// One thing wrong in the cluster, for the alert list.
pub struct Finding {
    pub kind: String,
    pub text: String,
    pub sev: &'static str,
}

fn findings(pods: &str, nodes: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    if let Ok(t) = parse_table("nodes", nodes) {
        for r in t.rows.iter().filter(|r| r.state == "bad") {
            out.push(Finding { kind: format!("kube:node/{}", r.name), text: format!("Node {} is not ready", r.name), sev: "crit" });
        }
    }
    if let Ok(t) = parse_table("pods", pods) {
        for r in t.rows.iter().filter(|r| r.state == "bad") {
            let status = r.cells.get(1).cloned().unwrap_or_default();
            out.push(Finding { kind: format!("kube:pod/{}/{}", r.ns, r.name), text: format!("Pod {}/{} is {}", r.ns, r.name, status), sev: "warn" });
        }
    }
    out.truncate(50);
    out
}

fn last_try() -> &'static Mutex<HashMap<String, i64>> {
    static C: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What is wrong in the cluster right now; `None` when this server has no cluster. A server without one is only
/// looked at again every half hour.
pub async fn poll(id: &str, c: &Conn) -> Option<Vec<Finding>> {
    let known = cache().lock().unwrap().contains_key(id);
    if !known {
        let t = store::now();
        {
            let mut m = last_try().lock().unwrap();
            if m.get(id).is_some_and(|x| t - x < 1800) {
                return None;
            }
            m.insert(id.to_string(), t);
        }
    }
    let a = access(id, c).await.ok()?;
    let pods = kc(c, &a, "", "get pods -A -o json").await.ok()?;
    let nodes = kc(c, &a, "", "get nodes -o json").await.unwrap_or_default();
    Some(findings(&pods, &nodes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pod(extra: &str) -> Value {
        serde_json::from_str(&format!(r#"{{"metadata":{{"name":"web-1","namespace":"shop"{}}},"spec":{{"nodeName":"n1","containers":[{{"name":"a"}},{{"name":"b"}}]}},{}}}"#, "", extra)).unwrap()
    }

    #[test]
    fn detects_tools_and_contexts() {
        let (t, v) = parse_tools("@@tool|kubectl\n@@tool|k3s\n@@ver|Client Version: v1.31.0");
        assert_eq!(t, vec!["kubectl", "k3s kubectl"]);
        assert_eq!(v, "Client Version: v1.31.0");
        assert!(valid_ctx("") && valid_ctx("arn:aws:eks:eu-west-1:123:cluster/prod") && valid_ctx("admin@k3s"));
        assert!(!valid_ctx("a b") && !valid_ctx("x;rm") && !valid_ctx("-flag") && !valid_ctx("a'b"));
        assert_eq!(ctx_flag("prod").unwrap(), " --context 'prod'");
        assert!(ctx_flag("a;b").is_err());
    }

    #[test]
    fn pod_status_reads_like_kubectl() {
        let running = pod(r#""status":{"phase":"Running","podIP":"10.0.0.5","containerStatuses":[{"ready":true,"restartCount":1,"state":{"running":{}}},{"ready":true,"restartCount":2,"state":{"running":{}}}]}"#);
        let (cells, tone) = row_pod(&running);
        assert_eq!((cells[0].as_str(), cells[1].as_str(), cells[2].as_str(), tone.as_str()), ("2/2", "Running", "3", "ok"));

        let crash = pod(r#""status":{"phase":"Running","containerStatuses":[{"ready":false,"restartCount":9,"state":{"waiting":{"reason":"CrashLoopBackOff"}}},{"ready":true,"restartCount":0,"state":{"running":{}}}]}"#);
        let (cells, tone) = row_pod(&crash);
        assert_eq!((cells[0].as_str(), cells[1].as_str(), tone.as_str()), ("1/2", "CrashLoopBackOff", "bad"));

        let oom = pod(r#""status":{"phase":"Running","containerStatuses":[{"ready":false,"restartCount":1,"state":{"terminated":{"exitCode":137,"reason":"OOMKilled"}}}]}"#);
        assert_eq!(pod_status(&oom), "OOMKilled");

        let init = pod(r#""status":{"phase":"Pending","initContainerStatuses":[{"state":{"waiting":{"reason":"ImagePullBackOff"}}}]}"#);
        assert_eq!((pod_status(&init).as_str(), pod_tone(&pod_status(&init), false)), ("Init:ImagePullBackOff", "bad"));

        let gone: Value = serde_json::from_str(r#"{"metadata":{"deletionTimestamp":"2026-12-01T00:00:00Z"},"status":{"phase":"Running"}}"#).unwrap();
        assert_eq!(pod_status(&gone), "Terminating");
        assert_eq!((pod_tone("Succeeded", false), pod_tone("Pending", false), pod_tone("Running", false)), ("", "warn", "warn"));
    }

    #[test]
    fn tables_parse_sort_and_skip_junk() {
        let json = r#"{"items":[
          {"metadata":{"name":"b","namespace":"z","creationTimestamp":"2026-12-01T00:00:00Z"},"spec":{"replicas":3},"status":{"readyReplicas":1,"updatedReplicas":3,"availableReplicas":1}},
          {"metadata":{"name":"a","namespace":"z"},"spec":{"replicas":0},"status":{}}]}"#;
        let t = parse_table("deployments", json).unwrap();
        assert_eq!(t.headers.len(), t.rows[0].cells.len());
        assert_eq!((t.rows[0].name.as_str(), t.rows[0].state.as_str()), ("a", ""));
        assert_eq!((t.rows[1].cells[0].as_str(), t.rows[1].state.as_str()), ("1/3", "warn"));
        assert!(parse_table("deployments", "not json").is_err());
        assert!(parse_table("secrets", "{}").is_err());
        for k in KINDS {
            let t = parse_table(k.name, r#"{"items":[{"metadata":{"name":"x"}}]}"#).unwrap();
            assert_eq!(t.rows[0].cells.len(), k.headers.len(), "{}", k.name);
        }
    }

    #[test]
    fn services_nodes_jobs() {
        let svc: Value = serde_json::from_str(r#"{"spec":{"type":"LoadBalancer","clusterIP":"10.1.1.1","ports":[{"port":80,"protocol":"TCP","nodePort":30080}]},"status":{"loadBalancer":{}}}"#).unwrap();
        let (cells, state) = row_service(&svc);
        assert_eq!((cells[2].as_str(), cells[3].as_str(), state.as_str()), ("<pending>", "80:30080/TCP", "warn"));
        let node: Value = serde_json::from_str(r#"{"metadata":{"labels":{"node-role.kubernetes.io/control-plane":""}},"spec":{"unschedulable":true},"status":{"conditions":[{"type":"Ready","status":"True"}],"nodeInfo":{"kubeletVersion":"v1.31.0"},"addresses":[{"type":"InternalIP","address":"10.0.0.2"}]}}"#).unwrap();
        let (cells, state) = row_node(&node);
        assert_eq!((cells[0].as_str(), cells[1].as_str(), cells[3].as_str(), state.as_str()), ("Ready,SchedulingDisabled", "control-plane", "10.0.0.2", "warn"));
        let job: Value = serde_json::from_str(r#"{"spec":{"completions":2},"status":{"succeeded":1,"conditions":[{"type":"Failed","status":"True"}]}}"#).unwrap();
        assert_eq!(row_job(&job), (vec!["1/2".to_string(), "Failed".to_string()], "bad".to_string()));
    }

    #[test]
    fn events_newest_first() {
        let json = r#"{"items":[
          {"type":"Normal","reason":"Pulled","message":"ok","count":1,"lastTimestamp":"2026-12-01T10:00:00Z","involvedObject":{"kind":"Pod","name":"a","namespace":"x"},"metadata":{"namespace":"x"}},
          {"type":"Warning","reason":"BackOff","message":"Back-off restarting","count":5,"lastTimestamp":"2026-12-01T11:00:00Z","involvedObject":{"kind":"Pod","name":"a","namespace":"x"},"metadata":{"namespace":"x"}}]}"#;
        let t = parse_table("events", json).unwrap();
        assert_eq!((t.rows[0].cells[1].as_str(), t.rows[0].state.as_str(), t.rows[0].name.as_str()), ("BackOff", "warn", "Pod/a"));
    }

    #[test]
    fn actions_are_a_short_checked_list() {
        let a = |k, n, ns, act, r| action_args(k, n, ns, act, r, 0x10);
        assert_eq!(a("pod", "web-1", "shop", "delete", None).unwrap(), "delete pod 'web-1' -n 'shop'");
        assert_eq!(a("deployment", "web", "shop", "restart", None).unwrap(), "rollout restart 'deployment/web' -n 'shop'");
        assert_eq!(a("deployment", "web", "shop", "scale", Some(3)).unwrap(), "scale 'deployment/web' --replicas=3 -n 'shop'");
        assert_eq!(a("node", "n1", "", "cordon", None).unwrap(), "cordon 'n1'");
        assert!(a("cronjob", "backup", "ops", "trigger", None).unwrap().starts_with("create job --from=cronjob/'backup' 'backup-manual-10' -n 'ops'"));
        assert!(a("deployment", "web", "shop", "scale", Some(1001)).is_err() && a("deployment", "web", "shop", "scale", None).is_err());
        // nothing wider than the list: no deleting deployments, nodes, namespaces or secrets
        for (k, act) in [("deployment", "delete"), ("node", "delete"), ("namespace", "delete"), ("secret", "delete"), ("pod", "scale")] {
            assert!(a(k, "x", "shop", act, Some(1)).is_err(), "{k} {act}");
        }
        assert!(a("pod", "a;b", "shop", "delete", None).is_err() && a("pod", "web", "", "delete", None).is_err() && a("pod", "web", "a b", "delete", None).is_err());
    }

    #[test]
    fn logs_exec_and_namespace_flags() {
        assert_eq!(logs_args("shop", "web-1", "app", 5, true).unwrap(), "logs --tail 10 --timestamps --previous -c 'app' 'web-1' -n 'shop' 2>&1");
        assert!(logs_args("shop", "web;1", "", 100, false).is_err() && logs_args("shop", "web", "a b", 100, false).is_err());
        assert_eq!(ns_flag("all", true).unwrap(), "-A");
        assert_eq!(ns_flag("shop", true).unwrap(), "-n 'shop'");
        assert_eq!(ns_flag("shop", false).unwrap(), "");
        assert!(ns_flag("a;b", true).is_err());
        let a = Access { tool: "k3s kubectl".into(), sudo: true };
        let c = exec_cmd(&a, "prod", "shop", "web-1", "app").unwrap();
        assert!(c.starts_with("sudo k3s kubectl --context 'prod' exec -it -n 'shop' 'web-1' -c 'app' -- sh -c "));
        assert!(exec_cmd(&a, "", "shop", "web 1", "").is_err());
    }

    #[test]
    fn top_describe_and_findings() {
        let u = parse_top("shop web-1 12m 80Mi\nshort", "all");
        assert_eq!((u.len(), u[0].ns.as_str(), u[0].cpu.as_str()), (1, "shop", "12m"));
        let u = parse_top("n1 250m 12% 1500Mi 40%", "nodes");
        assert_eq!((u[0].cpu.as_str(), u[0].mem.as_str()), ("250m (12%)", "1500Mi (40%)"));

        let d = mask_describe("Name:  web\n    DB_PASSWORD:  hunter2\n    MODE:  prod\n    API_KEY: <set to the key 'k' in secret 's'>");
        assert!(!d.contains("hunter2") && d.contains("MODE:  prod") && d.contains("DB_PASSWORD: ••••••••") && d.contains("Name:  web"));

        let pods = r#"{"items":[{"metadata":{"name":"web-1","namespace":"shop"},"spec":{"containers":[{}]},"status":{"phase":"Running","containerStatuses":[{"ready":false,"state":{"waiting":{"reason":"CrashLoopBackOff"}}}]}},
          {"metadata":{"name":"ok","namespace":"shop"},"spec":{"containers":[{}]},"status":{"phase":"Running","containerStatuses":[{"ready":true,"state":{"running":{}}}]}}]}"#;
        let nodes = r#"{"items":[{"metadata":{"name":"n2"},"status":{"conditions":[{"type":"Ready","status":"False"}]}}]}"#;
        let f = findings(pods, nodes);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].kind.as_str(), f[0].sev), ("kube:node/n2", "crit"));
        assert_eq!(f[1].kind, "kube:pod/shop/web-1");
        assert!(findings("bad", "bad").is_empty());
    }
}
