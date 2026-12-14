//! What a site needs on its server before it can be deployed: the runtime, Git, Docker, a database. The server is
//! looked at without changing anything, each need comes back as present or missing, and what is missing can be
//! installed with one click. Everything that is installed comes from a fixed list below, never from text typed in.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::commands::{conn, AppState, Res};
use crate::deploy::{as_user, me, valid_user};
use crate::sitedeploy::{audit, valid_runtime};

#[derive(Deserialize, Debug, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct NeedsReq {
    pub owner: String,
    pub runtime: String,
    pub version: String,
    pub serve: String,
    pub services: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Need {
    pub id: String,
    pub label: String,
    /// ok, missing, warn (there, but not right) or optional
    pub state: String,
    pub detail: String,
    /// the install action to offer, or empty
    pub fix: String,
    pub fix_label: String,
}

fn need(id: &str, label: &str, state: &str, detail: impl Into<String>, fix: &str, fix_label: &str) -> Need {
    Need { id: id.into(), label: label.into(), state: state.into(), detail: detail.into(), fix: fix.into(), fix_label: fix_label.into() }
}

/// One line per fact, read as the site's account (so its own Node from nvm or Volta counts). Changes nothing.
const PROBE: &str = r##"has() { command -v "$1" >/dev/null 2>&1; }
one() { head -n 1 | cut -c1-70; }
has git && echo "git|$(git --version 2>&1 | one)"
has node && echo "node|$(node --version 2>&1 | one)"
has npm && echo "npm|$(npm --version 2>&1 | one)"
has python3 && echo "python3|$(python3 --version 2>&1 | one)"
python3 -m pip --version >/dev/null 2>&1 && echo "pip|ok"
has ruby && echo "ruby|$(ruby --version 2>&1 | one)"
has bundle && echo "bundle|ok"
has go && echo "go|$(go version 2>&1 | one)"
has java && echo "java|$(java -version 2>&1 | one)"
has dotnet && echo "dotnet|$(dotnet --version 2>&1 | one)"
has elixir && echo "elixir|ok"
has mix && echo "mix|ok"
has mise && echo "mise|$(mise --version 2>&1 | one)"
has docker && echo "docker|$(docker --version 2>&1 | one)"
docker compose version >/dev/null 2>&1 && echo "compose|ok"
{ has postgres || has pg_ctl || ls /usr/lib/postgresql/*/bin/postgres >/dev/null 2>&1; } && echo "postgres|installed"
{ has mysqld || has mariadbd || has mysqld_safe; } && echo "mysql|installed"
has redis-server && echo "redis|installed"
has mongod && echo "mongodb|installed"
for u in postgresql mysql mariadb redis-server redis mongod; do systemctl is-active --quiet "$u" 2>/dev/null && echo "active|$u"; done
has apt-get && echo "pm|apt"
has dnf && echo "pm|dnf"
has yum && echo "pm|yum"
exit 0
"##;

fn parse_facts(out: &str) -> (HashMap<String, String>, HashSet<String>, String) {
    let mut facts = HashMap::new();
    let mut active = HashSet::new();
    let mut pm = String::new();
    for l in out.lines() {
        let Some((k, v)) = l.split_once('|') else { continue };
        match k {
            "active" => {
                active.insert(v.trim().to_string());
            }
            "pm" => {
                if pm.is_empty() || v == "apt" || v == "dnf" {
                    pm = v.trim().to_string();
                }
            }
            _ => {
                facts.insert(k.to_string(), v.trim().to_string());
            }
        }
    }
    (facts, active, pm)
}

/// The first number in `text`, as in `v18.19.1` or `Python 3.11.2`.
fn major(text: &str) -> Option<u32> {
    let digits: String = text.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

struct Runtime {
    label: &'static str,
    /// facts that must all be there
    need: &'static [&'static str],
    fix: &'static str,
}

fn runtime_of(r: &str) -> Option<Runtime> {
    Some(match r {
        "node" => Runtime { label: "Node.js and npm", need: &["node", "npm"], fix: "node" },
        "python" => Runtime { label: "Python and pip", need: &["python3", "pip"], fix: "python" },
        "ruby" => Runtime { label: "Ruby and Bundler", need: &["ruby", "bundle"], fix: "ruby" },
        "go" => Runtime { label: "Go", need: &["go"], fix: "go" },
        "java" => Runtime { label: "Java (JDK)", need: &["java"], fix: "java" },
        "dotnet" => Runtime { label: ".NET SDK", need: &["dotnet"], fix: "dotnet" },
        "elixir" => Runtime { label: "Elixir", need: &["elixir", "mix"], fix: "elixir" },
        _ => return None,
    })
}

fn service_label(s: &str) -> Option<&'static str> {
    Some(match s {
        "postgres" => "PostgreSQL",
        "mysql" => "MySQL or MariaDB",
        "redis" => "Redis",
        "mongodb" => "MongoDB",
        _ => return None,
    })
}

fn service_units(s: &str) -> &'static [&'static str] {
    match s {
        "postgres" => &["postgresql"],
        "mysql" => &["mysql", "mariadb"],
        "redis" => &["redis-server", "redis"],
        "mongodb" => &["mongod"],
        _ => &[],
    }
}

/// What to show, from the facts found on the server. Pure, so it is tested without a server.
pub fn needs_from(facts: &HashMap<String, String>, active: &HashSet<String>, req: &NeedsReq) -> Vec<Need> {
    let mut out = Vec::new();
    let mise = facts.get("mise");

    out.push(match facts.get("git") {
        Some(v) => need("git", "Git", "ok", v.clone(), "", ""),
        None => need("git", "Git", "missing", "Needed to fetch the code on every deploy.", "git", "Install Git"),
    });

    if let Some(rt) = runtime_of(&req.runtime) {
        let have = rt.need.iter().all(|k| facts.contains_key(*k));
        let wants = major(&req.version);
        let mut detail: Vec<String> = rt.need.iter().filter_map(|k| facts.get(*k).filter(|v| *v != "ok").cloned()).collect();
        let n = if have {
            let seen = facts.get(rt.need[0]).and_then(|v| major(v));
            match (wants, seen) {
                (Some(w), Some(s)) if w != s && mise.is_none() => need(rt.fix, rt.label, "warn", format!("{} is installed, but this project asks for version {w}. Install mise so EdgePane can use exactly that version.", detail.join(", ")), "mise", "Install mise"),
                (Some(w), Some(s)) if w != s => need(rt.fix, rt.label, "ok", format!("{} is installed; mise uses version {w} for this site.", detail.join(", ")), "", ""),
                _ => need(rt.fix, rt.label, "ok", detail.join(", "), "", ""),
            }
        } else if mise.is_some() {
            detail.clear();
            need(rt.fix, rt.label, "ok", "Not installed on the server itself. mise installs it for this site when it first deploys.", "", "")
        } else {
            let lacking: Vec<&str> = rt.need.iter().copied().filter(|k| !facts.contains_key(*k)).collect();
            need(rt.fix, rt.label, "missing", format!("Not found for this account ({} missing). The install step cannot run without it.", lacking.join(", ")), rt.fix, &format!("Install {}", rt.label.split(" and ").next().unwrap_or(rt.label)))
        };
        out.push(n);
        out.push(match mise {
            Some(v) => need("mise", "mise (version manager)", "ok", v.clone(), "", ""),
            None => need("mise", "mise (version manager)", "optional", "Lets EdgePane use the exact version the project asks for, without touching the server's own. It installs for this account only.", "mise", "Install mise"),
        });
    }

    if req.serve == "container" {
        let docker = facts.contains_key("docker");
        let compose = facts.contains_key("compose");
        out.push(match (docker, compose) {
            (true, true) => need("docker", "Docker and Compose", "ok", facts.get("docker").cloned().unwrap_or_default(), "", ""),
            (true, false) => need("docker", "Docker and Compose", "warn", "Docker is installed, but not Compose.", "docker", "Install Compose"),
            _ => need("docker", "Docker and Compose", "missing", "This site runs in a container.", "docker", "Install Docker"),
        });
    }

    for s in &req.services {
        let Some(label) = service_label(s) else { continue };
        let installed = facts.contains_key(s.as_str());
        let running = service_units(s).iter().any(|u| active.contains(*u));
        let id = format!("svc-{s}");
        out.push(match (installed, running) {
            (true, true) => need(&id, label, "ok", "Installed and running.", "", ""),
            (true, false) => need(&id, label, "warn", "Installed, but not running.", &format!("start-{s}"), "Start it"),
            (false, _) if s == "mongodb" => need(&id, label, "missing", "The project uses it. Install it from the Packages app.", "", ""),
            (false, _) => need(&id, label, "missing", "The project uses it.", s, &format!("Install {label}")),
        });
    }
    out
}

fn known_service(s: &str) -> bool {
    service_label(s).is_some()
}

fn check_req(req: &NeedsReq) -> Res<()> {
    if !valid_user(&req.owner) {
        return Err("Invalid account name".into());
    }
    if !req.runtime.is_empty() && !valid_runtime(&req.runtime) {
        return Err("Unknown runtime".into());
    }
    if req.version.len() > 20 || !req.version.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err("The runtime version looks like 20 or 3.12".into());
    }
    if !["static", "process", "php-fpm", "container", ""].contains(&req.serve.as_str()) {
        return Err("Unknown way of serving".into());
    }
    if req.services.len() > 8 || req.services.iter().any(|s| !known_service(s)) {
        return Err("Unknown service".into());
    }
    Ok(())
}

/// Look at the server and say what the site needs and what is there. Changes nothing.
#[tauri::command]
pub async fn site_needs(state: State<'_, AppState>, id: String, req: NeedsReq) -> Res<Vec<Need>> {
    check_req(&req)?;
    let c = conn(&state, &id)?;
    let m = me(&id, &c).await?;
    let (full, sudo) = as_user(&m.user, &req.owner, PROBE);
    let out = c.run_ok(&full, sudo).await?;
    let (facts, active, _) = parse_facts(&out);
    Ok(needs_from(&facts, &active, &req))
}

/// `(apt packages, dnf packages, after installing)` for each thing that can be installed; run as an administrator.
fn recipe(action: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match action {
        "git" => ("git", "git", ""),
        "node" => ("nodejs npm", "nodejs npm", ""),
        "python" => ("python3 python3-pip python3-venv", "python3 python3-pip", ""),
        "ruby" => ("ruby-full ruby-bundler", "ruby rubygem-bundler", ""),
        "go" => ("golang-go", "golang", ""),
        "java" => ("default-jdk-headless", "java-17-openjdk-devel", ""),
        "dotnet" => ("dotnet-sdk-8.0", "dotnet-sdk-8.0", ""),
        "elixir" => ("elixir", "elixir", ""),
        "docker" => ("docker.io docker-compose-v2", "", "systemctl enable --now docker"),
        "postgres" => ("postgresql", "postgresql-server", "[ -x /usr/bin/postgresql-setup ] && postgresql-setup --initdb || true\nsystemctl enable --now postgresql"),
        "mysql" => ("mariadb-server", "mariadb-server", "systemctl enable --now mariadb || systemctl enable --now mysql"),
        "redis" => ("redis-server", "redis", "systemctl enable --now redis-server || systemctl enable --now redis"),
        _ => return None,
    })
}

fn start_recipe(action: &str) -> Option<&'static str> {
    Some(match action {
        "start-postgres" => "systemctl enable --now postgresql",
        "start-mysql" => "systemctl enable --now mariadb || systemctl enable --now mysql",
        "start-redis" => "systemctl enable --now redis-server || systemctl enable --now redis",
        _ => return None,
    })
}

const MISE_SCRIPT: &str = r##"command -v curl >/dev/null 2>&1 || { echo "curl is needed to download mise. Install curl on the server first."; exit 1; }
echo "Downloading the installer from https://mise.run ..."
curl -fsSL https://mise.run | sh
"$HOME/.local/bin/mise" --version
"##;

/// The root script that installs one thing with the system's package manager. None for an action that is not on the list.
pub fn install_script(action: &str) -> Option<String> {
    if let Some(start) = start_recipe(action) {
        return Some(format!("set -e\n{start}\n"));
    }
    let (apt, dnf, post) = recipe(action)?;
    let dnf_branch = if dnf.is_empty() {
        "echo 'A one-click install is not available for this system. Install it by hand on the server.'; exit 1".to_string()
    } else {
        format!("dnf install -y {dnf}")
    };
    let yum_branch = if dnf.is_empty() { dnf_branch.clone() } else { format!("yum install -y {dnf}") };
    Some(format!(
        "set -e\nif command -v apt-get >/dev/null 2>&1; then\n  export DEBIAN_FRONTEND=noninteractive\n  apt-get update -y\n  apt-get install -y {apt}\nelif command -v dnf >/dev/null 2>&1; then\n  {dnf_branch}\nelif command -v yum >/dev/null 2>&1; then\n  {yum_branch}\nelse\n  echo 'EdgePane can install this on Debian, Ubuntu, Fedora, RHEL and similar systems. Install it by hand on this server.'\n  exit 1\nfi\n{post}\necho Done.\n"
    ))
}

/// Install one missing thing. Everything but mise needs administrator rights; mise goes into the site account's home.
#[tauri::command]
pub async fn site_need_install(app: AppHandle, state: State<'_, AppState>, id: String, job: String, owner: String, action: String) -> Res<()> {
    if !valid_user(&owner) {
        return Err("Invalid account name".into());
    }
    let c = conn(&state, &id)?;
    audit(&state, &id, "Installed something a site needs", &action, true, "");
    if action == "mise" {
        let m = me(&id, &c).await?;
        let (full, sudo) = as_user(&m.user, &owner, MISE_SCRIPT);
        tokio::spawn(async move { c.run_job(&app, &job, &full, sudo).await });
        return Ok(());
    }
    let script = install_script(&action).ok_or("That cannot be installed from here")?;
    tokio::spawn(async move { c.run_job(&app, &job, &script, true).await });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(lines: &str) -> (HashMap<String, String>, HashSet<String>) {
        let (f, a, _) = parse_facts(lines);
        (f, a)
    }
    fn req(runtime: &str, version: &str) -> NeedsReq {
        NeedsReq { owner: "deploy".into(), runtime: runtime.into(), version: version.into(), serve: "process".into(), services: vec![] }
    }
    fn find<'a>(n: &'a [Need], id: &str) -> &'a Need {
        n.iter().find(|x| x.id == id).unwrap_or_else(|| panic!("no {id} in {n:?}"))
    }

    #[test]
    fn a_missing_runtime_is_offered_for_install() {
        let (f, a) = facts("git|git version 2.39.2\n");
        let n = needs_from(&f, &a, &req("node", ""));
        assert_eq!(find(&n, "git").state, "ok");
        let node = find(&n, "node");
        assert_eq!((node.state.as_str(), node.fix.as_str(), node.fix_label.as_str()), ("missing", "node", "Install Node.js"));
        assert!(node.detail.contains("node, npm"));
        assert_eq!(find(&n, "mise").state, "optional");
    }

    #[test]
    fn npm_missing_alone_counts_as_missing() {
        let (f, a) = facts("git|git version 2.39.2\nnode|v18.19.1\n");
        let n = needs_from(&f, &a, &req("node", ""));
        assert_eq!(find(&n, "node").state, "missing");
        assert!(find(&n, "node").detail.contains("npm"));
    }

    #[test]
    fn a_present_runtime_is_ok_and_a_different_major_asks_for_mise() {
        let (f, a) = facts("git|git version 2.39.2\nnode|v18.19.1\nnpm|9.2.0\n");
        let n = needs_from(&f, &a, &req("node", ""));
        assert_eq!(find(&n, "node").state, "ok");
        assert!(find(&n, "node").detail.contains("v18.19.1"));
        let n = needs_from(&f, &a, &req("node", "20"));
        let node = find(&n, "node");
        assert_eq!((node.state.as_str(), node.fix.as_str()), ("warn", "mise"));
        // with mise the version is handled for the site
        let (f, a) = facts("git|g\nnode|v18.19.1\nnpm|9\nmise|2024.1.1\n");
        assert_eq!(find(&needs_from(&f, &a, &req("node", "20")), "node").state, "ok");
        // and a runtime that is not installed at all is fine too
        let (f, a) = facts("git|g\nmise|2024.1.1\n");
        let n = needs_from(&f, &a, &req("node", "20"));
        assert_eq!(find(&n, "node").state, "ok");
        assert_eq!(find(&n, "mise").state, "ok");
    }

    #[test]
    fn containers_and_services() {
        let (f, a) = facts("git|g\ndocker|Docker version 24\npostgres|installed\nactive|redis-server\nredis|installed\n");
        let r = NeedsReq { serve: "container".into(), services: vec!["postgres".into(), "redis".into(), "mysql".into(), "mongodb".into()], ..req("", "") };
        let n = needs_from(&f, &a, &r);
        assert_eq!(find(&n, "docker").state, "warn");
        assert_eq!(find(&n, "docker").fix_label, "Install Compose");
        let pg = find(&n, "svc-postgres");
        assert_eq!((pg.state.as_str(), pg.fix.as_str()), ("warn", "start-postgres"));
        assert_eq!(find(&n, "svc-redis").state, "ok");
        let my = find(&n, "svc-mysql");
        assert_eq!((my.state.as_str(), my.fix.as_str()), ("missing", "mysql"));
        assert_eq!(find(&n, "svc-mongodb").fix, "", "no one-click install for MongoDB");
    }

    #[test]
    fn facts_are_read_even_with_noise() {
        let (f, a, pm) = parse_facts("node|v20.1.0\nsomething without a bar\nactive|postgresql\npm|yum\npm|dnf\n");
        assert_eq!(f.get("node").map(String::as_str), Some("v20.1.0"));
        assert!(a.contains("postgresql"));
        assert_eq!(pm, "dnf", "dnf is preferred over yum");
        assert_eq!(major("Python 3.11.2"), Some(3));
        assert_eq!(major("go version go1.22.1 linux/amd64"), Some(1));
        assert_eq!(major("nothing"), None);
    }

    #[test]
    fn bad_requests_are_refused() {
        assert!(check_req(&req("node", "20")).is_ok());
        assert!(check_req(&req("perl", "")).is_err());
        assert!(check_req(&req("node", "20; rm")).is_err());
        assert!(check_req(&NeedsReq { owner: "a;b".into(), ..req("node", "") }).is_err());
        assert!(check_req(&NeedsReq { services: vec!["x; reboot".into()], ..req("node", "") }).is_err());
    }

    fn sh_ok(label: &str, script: &str) {
        let Ok(probe) = std::process::Command::new("sh").arg("-c").arg("true").output() else { return };
        if !probe.status.success() {
            return;
        }
        let mut child = std::process::Command::new("sh").arg("-n").stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{label} does not parse: {}\n{script}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn only_listed_things_can_be_installed_and_every_script_parses() {
        assert!(install_script("rm -rf /").is_none());
        assert!(install_script("nodejs; reboot").is_none());
        for a in ["git", "node", "python", "ruby", "go", "java", "dotnet", "elixir", "docker", "postgres", "mysql", "redis", "start-postgres", "start-mysql", "start-redis"] {
            let s = install_script(a).unwrap_or_else(|| panic!("no script for {a}"));
            sh_ok(a, &s);
        }
        let s = install_script("node").unwrap();
        assert!(s.contains("apt-get install -y nodejs npm") && s.contains("dnf install -y nodejs npm"));
        assert!(install_script("docker").unwrap().contains("not available for this system"), "Docker has no one-click path on dnf systems");
        sh_ok("mise", MISE_SCRIPT);
        sh_ok("probe", PROBE);
    }

    #[test]
    fn the_probe_runs_here_and_changes_nothing() {
        let Ok(o) = std::process::Command::new("sh").arg("-c").arg(PROBE).output() else { return };
        if !o.status.success() {
            return;
        }
        let (f, _, _) = parse_facts(&String::from_utf8_lossy(&o.stdout));
        // whatever this machine has, every fact is a short one-line value
        assert!(f.values().all(|v| v.len() <= 70 && !v.contains('\n')));
    }
}
