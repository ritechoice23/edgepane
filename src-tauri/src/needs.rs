//! What a site needs on its server before it can be deployed: the runtime, Git, Docker, a database. The server is
//! looked at without changing anything, each need comes back as present or missing, and what is missing can be
//! installed with one click. Everything that is installed comes from a fixed list below, never from text typed in.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::commands::{conn, AppState, Res};
use crate::deploy::{as_user, me, valid_user};
use crate::sitedeploy::{launch, valid_runtime};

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

/// mise is not in the default Debian, Ubuntu or RHEL package sources, so there is no honest one-click install:
/// the person installs it from its own project (which publishes an apt and an rpm repository), then deploys.
const MISE_HELP: &str = "To get a specific version, install mise on the server (https://mise.jdx.dev/installing-mise.html), then deploy again.";

fn need(id: &str, label: &str, state: &str, detail: impl Into<String>, fix: &str, fix_label: &str) -> Need {
    Need { id: id.into(), label: label.into(), state: state.into(), detail: detail.into(), fix: fix.into(), fix_label: fix_label.into() }
}

/// One line per fact, read as the site's account (so its own Node from nvm or Volta counts). Changes nothing.
const PROBE: &str = r##"has() { command -v "$1" >/dev/null 2>&1; }
one() { head -n 1 | cut -c1-70; }
df -Pk /var 2>/dev/null | awk 'NR==2 {print "disk|" int($4/1024)}'
awk '/^MemAvailable:/ {print "memory|" int($2/1024)}' /proc/meminfo 2>/dev/null
has flock && echo "flock|ok" || echo "flock|missing"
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
# SELinux is on by default on RHEL-family servers. Only read its state; the two booleans decide whether the web server
# may open connections to an app (a proxied site) or to a database (PHP).
has getenforce && echo "selinux|$(getenforce 2>/dev/null | one)"
has getsebool && echo "httpd_net|$(getsebool httpd_can_network_connect 2>/dev/null | awk '{print $NF}' | one)"
has getsebool && echo "httpd_db|$(getsebool httpd_can_network_connect_db 2>/dev/null | awk '{print $NF}' | one)"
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

/// Compare only the components the project specified. Named versions require a resolver.
fn matches_version(output: &str, requested: &str) -> bool {
    if requested.is_empty() {
        return true;
    }
    let seen = output.trim_start_matches(|c: char| !c.is_ascii_digit());
    let seen = seen.split(|c: char| !c.is_ascii_digit() && c != '.').next().unwrap_or("");
    let wanted = requested.trim_start_matches('v');
    !wanted.is_empty() && (seen == wanted || seen.strip_prefix(wanted).is_some_and(|tail| tail.starts_with('.')))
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
    for (id, label, threshold) in [("disk", "Free space on /var", 1024), ("memory", "Available memory", 512)] {
        if let Some(mb) = facts.get(id).and_then(|v| v.parse::<u64>().ok()) {
            let low = mb < threshold;
            let hint = if low { " Check what your build needs before deploying." } else { "" };
            out.push(need(id, label, if low { "warn" } else { "ok" }, format!("{mb} MB available.{hint}"), "", ""));
        }
    }
    if facts.get("flock").is_some_and(|v| v == "missing") {
        out.push(need("flock", "Deployment locking", "missing", "Install util-linux to prevent overlapping runs.", "locking", "Install"));
    }
    let mise = facts.get("mise");

    out.push(match facts.get("git") {
        Some(v) => need("git", "Git", "ok", v.clone(), "", ""),
        None => need("git", "Git", "missing", "Needed to fetch the code on every deploy.", "git", "Install Git"),
    });

    if let Some(rt) = runtime_of(&req.runtime) {
        let have = rt.need.iter().all(|k| facts.contains_key(*k));
        let detail: Vec<String> = rt.need.iter().filter_map(|k| facts.get(*k).filter(|v| *v != "ok").cloned()).collect();
        let n = if have {
            let version = &req.version;
            let installed = detail.join(", ");
            if matches_version(&facts[rt.need[0]], version) {
                need(rt.fix, rt.label, "ok", installed, "", "")
            } else if mise.is_some() {
                need(rt.fix, rt.label, "ok", format!("{installed} is installed. This project will use version {version} on deployment."), "", "")
            } else {
                need(rt.fix, rt.label, "warn", format!("{installed} is installed, but this project asks for version {version}. {MISE_HELP}"), "", "")
            }
        } else if mise.is_some() {
            need(rt.fix, rt.label, "ok", "The runtime will be installed for this account on deployment.", "", "")
        } else if !req.version.is_empty() {
            need(rt.fix, rt.label, "missing", format!("This project asks for version {}. {MISE_HELP}", req.version), "", "")
        } else {
            let lacking: Vec<&str> = rt.need.iter().copied().filter(|k| !facts.contains_key(*k)).collect();
            need(rt.fix, rt.label, "missing", format!("Not found for this account ({} missing). The install step cannot run without it.", lacking.join(", ")), rt.fix, &format!("Install {}", rt.label.split(" and ").next().unwrap_or(rt.label)))
        };
        out.push(n);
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
    selinux_needs(facts, req, &mut out);
    out
}

/// With SELinux enforcing, nginx and Apache may not open a connection to an app's port unless the
/// `httpd_can_network_connect` boolean is on: the site would answer 502 while the app itself is healthy (the deploy's
/// own health check talks to the port directly, so it cannot notice). PHP talking to a database needs the `_db`
/// boolean. Nothing is shown on servers without SELinux or with it off.
fn selinux_needs(facts: &HashMap<String, String>, req: &NeedsReq, out: &mut Vec<Need>) {
    if facts.get("selinux").map(String::as_str) != Some("Enforcing") {
        return;
    }
    let proxied = matches!(req.serve.as_str(), "process" | "container");
    let php_db = req.serve == "php-fpm" && req.services.iter().any(|s| matches!(s.as_str(), "postgres" | "mysql"));
    let rows = [
        (proxied, "httpd_net", "selinux-proxy", "SELinux: web server to app", "SELinux is enforcing, and the web server is not allowed to connect to the app. The site would answer 502 Bad Gateway although the app is running."),
        (php_db, "httpd_db", "selinux-db", "SELinux: web server to database", "SELinux is enforcing, and PHP is not allowed to connect to the database. The site would fail with a connection error."),
    ];
    for (wanted, key, fix, label, why) in rows {
        if !wanted {
            continue;
        }
        out.push(match facts.get(key).map(String::as_str) {
            Some("on") => need(fix, label, "ok", "SELinux is enforcing, and this is allowed.", "", ""),
            Some("off") => need(fix, label, "missing", why, fix, "Allow it"),
            _ => need(fix, label, "warn", "SELinux is enforcing, and this server did not say whether the web server may make this connection.", "", ""),
        });
    }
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
        "locking" => ("util-linux", "util-linux", ""),
        "git" => ("git", "git", ""),
        "node" => ("nodejs npm", "nodejs npm", ""),
        "python" => ("python3 python3-pip python3-venv", "python3 python3-pip", ""),
        "ruby" => ("ruby-full ruby-bundler", "ruby rubygem-bundler", ""),
        "go" => ("golang-go", "golang", ""),
        "java" => ("default-jdk-headless", "java-17-openjdk-devel", ""),
        "dotnet" => ("dotnet-sdk-8.0", "dotnet-sdk-8.0", ""),
        "elixir" => ("elixir", "elixir", ""),
        "nginx" => ("nginx", "nginx", "systemctl enable --now nginx"),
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

/// The SELinux settings that can be turned on from here: one fixed boolean each, made permanent (`-P`).
fn selinux_boolean(action: &str) -> Option<&'static str> {
    Some(match action {
        "selinux-proxy" => "httpd_can_network_connect",
        "selinux-db" => "httpd_can_network_connect_db",
        _ => return None,
    })
}

pub fn install_script(action: &str) -> Option<String> {
    if let Some(b) = selinux_boolean(action) {
        return Some(format!(
            "set -e\ncommand -v setsebool >/dev/null 2>&1 || {{ echo 'setsebool is not installed (package libselinux-utils or policycoreutils).'; exit 1; }}\necho 'Turning on {b} for the web server (permanent)...'\nsetsebool -P {b} on\ngetsebool {b}\n"
        ));
    }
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

/// Use the configured system package repositories for installation.
#[tauri::command]
pub async fn site_need_install(app: AppHandle, state: State<'_, AppState>, id: String, job: String, owner: String, action: String) -> Res<()> {
    if !valid_user(&owner) {
        return Err("Invalid account name".into());
    }
    let c = conn(&state, &id)?;
    let script = install_script(&action).ok_or("That cannot be installed from here")?;
    launch(app, id, job, c, "Install website requirement", &action, script, true);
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
    fn capacity_checks_are_advisory_and_installs_use_package_sources() {
        let (f, a) = facts("memory|240\ndisk|2048\nflock|missing\n");
        let needs = needs_from(&f, &a, &req("", ""));
        assert_eq!(find(&needs, "memory").state, "warn");
        assert_eq!(find(&needs, "disk").state, "ok");
        assert_eq!(find(&needs, "flock").fix, "locking");
        assert!(install_script("mise").is_none(), "mise is not in the default package sources, so it is not offered");
    }

    #[test]
    fn a_missing_runtime_is_offered_for_install() {
        let (f, a) = facts("git|git version 2.39.2\n");
        let n = needs_from(&f, &a, &req("node", ""));
        assert_eq!(find(&n, "git").state, "ok");
        let node = find(&n, "node");
        assert_eq!((node.state.as_str(), node.fix.as_str(), node.fix_label.as_str()), ("missing", "node", "Install Node.js"));
        assert!(node.detail.contains("node, npm"));
        assert!(!n.iter().any(|item| item.id == "mise"));
        let pinned = needs_from(&f, &a, &req("node", "22"));
        let pinned = find(&pinned, "node");
        assert_eq!(pinned.fix, "", "no install button that would fail");
        assert!(pinned.detail.contains("mise.jdx.dev"));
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
        assert_eq!((node.state.as_str(), node.fix.as_str()), ("warn", ""));
        assert!(node.detail.contains("mise.jdx.dev"));
        // with mise the version is handled for the site
        let (f, a) = facts("git|g\nnode|v18.19.1\nnpm|9\nmise|2024.1.1\n");
        assert_eq!(find(&needs_from(&f, &a, &req("node", "20")), "node").state, "ok");
        // and a runtime that is not installed at all is fine too
        let (f, a) = facts("git|g\nmise|2024.1.1\n");
        let n = needs_from(&f, &a, &req("node", "20"));
        assert_eq!(find(&n, "node").state, "ok");
        assert!(!n.iter().any(|item| item.label.contains("mise") || item.detail.contains("mise")));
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
        assert!(matches_version("Python 3.11.2", "3.11"));
        assert!(matches_version("go version go1.22.1 linux/amd64", "1"));
        assert!(!matches_version("nothing", "1"));
        assert!(!matches_version("v22.10.0", "22.12"));
        assert!(!matches_version("v22.10.0", "22.1"));
        assert!(!matches_version("v22.10.0", "lts"));
    }

    #[test]
    fn selinux_blocks_a_proxied_site_until_the_one_setting_is_on() {
        let off = "selinux|Enforcing\nhttpd_net|off\nhttpd_db|off\n";
        let (f, a) = facts(off);
        let n = needs_from(&f, &a, &req("", ""));
        let s = find(&n, "selinux-proxy");
        assert_eq!((s.state.as_str(), s.fix.as_str(), s.fix_label.as_str()), ("missing", "selinux-proxy", "Allow it"));
        assert!(s.detail.contains("502"));
        assert!(!n.iter().any(|x| x.id == "selinux-db"), "PHP's database setting is not asked about for a proxied site");
        let (f, a) = facts("selinux|Enforcing\nhttpd_net|on\n");
        assert_eq!(find(&needs_from(&f, &a, &req("", "")), "selinux-proxy").state, "ok");
        // PHP with a database needs the other one; a plain PHP or static site needs neither
        let php = NeedsReq { serve: "php-fpm".into(), services: vec!["mysql".into()], ..req("", "") };
        let (f, a) = facts(off);
        let n = needs_from(&f, &a, &php);
        assert_eq!(find(&n, "selinux-db").fix, "selinux-db");
        assert!(!n.iter().any(|x| x.id == "selinux-proxy"));
        let n = needs_from(&f, &a, &NeedsReq { serve: "php-fpm".into(), ..req("", "") });
        assert!(!n.iter().any(|x| x.id.starts_with("selinux")));
        // not enforcing, or no SELinux at all: nothing to say
        for s in ["selinux|Permissive\nhttpd_net|off\n", "selinux|Disabled\nhttpd_net|off\n", "flock|ok\n"] {
            let (f, a) = facts(s);
            assert!(!needs_from(&f, &a, &req("", "")).iter().any(|x| x.id.starts_with("selinux")), "{s}");
        }
        // enforcing, but the server would not say: a warning with no button that might fail
        let (f, a) = facts("selinux|Enforcing\n");
        let n = needs_from(&f, &a, &req("", ""));
        assert_eq!((find(&n, "selinux-proxy").state.as_str(), find(&n, "selinux-proxy").fix.as_str()), ("warn", ""));
    }

    #[test]
    fn the_selinux_fix_changes_one_fixed_setting() {
        for (action, boolean) in [("selinux-proxy", "httpd_can_network_connect"), ("selinux-db", "httpd_can_network_connect_db")] {
            let s = install_script(action).unwrap();
            assert!(s.contains(&format!("setsebool -P {boolean} on")), "{s}");
            assert_eq!(s.lines().filter(|l| l.starts_with("setsebool ")).count(), 1, "exactly one line changes a setting: {s}");
            sh_ok(action, &s);
        }
        assert!(install_script("selinux-proxy; reboot").is_none() && install_script("selinux").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn the_probe_reads_selinux_from_its_tools_and_changes_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("edgepane-selinux-shim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("calls");
        for (name, body) in [
            ("getenforce", "echo Enforcing".to_string()),
            ("getsebool", format!("echo \"$*\" >> {}; echo \"$1 --> off\"", log.display())),
        ] {
            let f = dir.join(name);
            std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap_or_default());
        let o = std::process::Command::new("sh").arg("-c").arg(PROBE).env("PATH", path).output().unwrap();
        let (f, _, _) = parse_facts(&String::from_utf8_lossy(&o.stdout));
        assert_eq!(f.get("selinux").map(String::as_str), Some("Enforcing"));
        assert_eq!((f.get("httpd_net").map(String::as_str), f.get("httpd_db").map(String::as_str)), (Some("off"), Some("off")));
        // it asked only about the two booleans, and never set one
        let calls = std::fs::read_to_string(&log).unwrap();
        assert_eq!(calls.lines().collect::<Vec<_>>(), ["httpd_can_network_connect", "httpd_can_network_connect_db"]);
        std::fs::remove_dir_all(&dir).unwrap();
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
        for a in ["git", "node", "python", "ruby", "go", "java", "dotnet", "elixir", "nginx", "docker", "postgres", "mysql", "redis", "start-postgres", "start-mysql", "start-redis"] {
            let s = install_script(a).unwrap_or_else(|| panic!("no script for {a}"));
            sh_ok(a, &s);
        }
        let s = install_script("node").unwrap();
        assert!(s.contains("apt-get install -y nodejs npm") && s.contains("dnf install -y nodejs npm"));
        assert!(install_script("docker").unwrap().contains("not available for this system"), "Docker has no one-click path on dnf systems");
        sh_ok("probe", PROBE);
    }

    #[test]
    fn the_probe_runs_here_and_changes_nothing() {
        let o = match std::process::Command::new("sh").arg("-c").arg(PROBE).output() {
            Ok(o) => o,
            Err(e) if cfg!(unix) => panic!("sh must exist on a unix machine: {e}"),
            Err(_) => return,
        };
        assert!(o.status.success() || !cfg!(unix), "the probe failed: {}", String::from_utf8_lossy(&o.stderr));
        let (f, _, _) = parse_facts(&String::from_utf8_lossy(&o.stdout));
        // every machine has at least these, so an empty answer is a broken probe, not a pass
        assert!(!f.is_empty() && f.contains_key("flock"), "no facts came back: {f:?}");
        // whatever this machine has, every fact is a short one-line value
        assert!(f.values().all(|v| v.len() <= 70 && !v.contains('\n')));
    }
}
