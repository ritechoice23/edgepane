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

mod containers;
mod images;
mod compose;
mod registries;
mod swarm;

pub use containers::*;
pub use images::*;
pub use compose::*;
pub use registries::*;
pub use swarm::*;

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

// ----------------------------------------------------------------- names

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
