//! Node apps run by PM2: find what is already on the server, show and control it, and start new apps.
//!
//! Everything runs over the existing SSH connection and reads PM2's own JSON (`pm2 jlist`), so nothing is installed
//! on the server for this to work and nothing is parsed out of tables.
//!
//! PM2 keeps a separate daemon and process list for every account, so each call names the account it is about.
//! Another account's PM2 is reached through root (`su`), never by touching its files directly.
//!
//! Domains and proxies are not handled here: the Websites app owns those. Starting an app and putting a site in
//! front of it share their scripts through `deploy`.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, State};

use crate::commands::{conn, AppState, Res};
use crate::deploy::{self, as_user, me, prelude, valid_proc_name, valid_user, AppSpec, Me};
use crate::manage::valid_path;
use crate::ssh::{sq, Conn, ExecOut};
use crate::store;

mod listing;
mod control;
mod jobs;

pub use listing::*;
pub use control::*;
pub use jobs::*;

// ---------------------------------------------------------------- shapes

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Daemon {
    pub user: String,
    pub home: String,
    /// the PM2 daemon of this account is running
    pub running: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// the account this connection signs in as
    pub user: String,
    pub home: String,
    pub node: String,
    pub npm: String,
    /// PM2's version for this account; empty when it is not installed
    pub pm2: String,
    /// every account that has a PM2 folder
    pub daemons: Vec<Daemon>,
    /// the list covers other accounts too; without administrator rights only this account is visible
    pub all_users: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct EnvPair {
    pub name: String,
    pub value: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Proc {
    /// PM2's id for this process
    pub id: u32,
    pub name: String,
    pub namespace: String,
    pub pid: u32,
    /// online, stopped, errored, launching, stopping or waiting restart
    pub status: String,
    pub restarts: u32,
    /// restarts PM2 counted as crashes (the app died soon after starting)
    pub unstable: u32,
    /// seconds since it started; only for a running process
    pub uptime: Option<i64>,
    pub cpu: f64,
    pub mem: u64,
    pub script: String,
    pub cwd: String,
    pub interpreter: String,
    /// fork or cluster
    pub mode: String,
    pub instances: u32,
    pub out_log: String,
    pub err_log: String,
    pub version: String,
    pub node_version: String,
    pub args: String,
    pub node_args: String,
    pub git: Option<String>,
    pub watch: bool,
    pub autorestart: bool,
    /// restart when memory passes this many bytes
    pub max_memory: Option<u64>,
    /// the TCP ports this process (or something it started) listens on
    pub ports: Vec<u16>,
    pub env: Vec<EnvPair>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub user: String,
    pub node: String,
    pub pm2: String,
    pub running: bool,
    /// enabled or disabled: does a systemd unit start PM2 at boot; empty without systemd
    pub startup: String,
    /// the names in the saved process list (`pm2 save`); none when nothing was ever saved
    pub saved: Option<Vec<String>>,
    /// what runs differs from what is saved, so a reboot would not bring it back as it is
    pub unsaved: bool,
    pub procs: Vec<Proc>,
}

// ------------------------------------------------------------ remembered

/// What is known about one process from the last listing. Logs and redeploys only ever act on what PM2 itself
/// reported, so a request cannot name a file or folder PM2 did not mention.
#[derive(Clone, Debug)]
struct Seen {
    name: String,
    cwd: String,
    logs: Vec<String>,
}

fn seen() -> &'static Mutex<HashMap<String, HashMap<u32, Seen>>> {
    static C: OnceLock<Mutex<HashMap<String, HashMap<u32, Seen>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn seen_key(id: &str, user: &str) -> String {
    format!("{id}\n{user}")
}

fn remember(id: &str, user: &str, procs: &[Proc]) {
    let m = procs.iter().map(|p| (p.id, Seen { name: p.name.clone(), cwd: p.cwd.clone(), logs: [p.out_log.clone(), p.err_log.clone()].into_iter().filter(|x| !x.is_empty()).collect() })).collect();
    seen().lock().unwrap().insert(seen_key(id, user), m);
}

fn recall(id: &str, user: &str, pm_id: u32) -> Option<Seen> {
    seen().lock().unwrap().get(&seen_key(id, user)).and_then(|m| m.get(&pm_id)).cloned()
}

fn audit(state: &AppState, id: &str, action: &str, target: &str, ok: bool, detail: &str) {
    store::audit_for(state, id, "user", "pm2", action, target, ok, detail, None);
}

// --------------------------------------------------------------- helpers

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if it.peek() == Some(&'[') {
            it.next();
            for n in it.by_ref() {
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    out
}

fn fail_text(o: &ExecOut) -> String {
    let t = strip_ansi(&format!("{}\n{}", o.stderr, o.stdout));
    let t = t.trim();
    if t.is_empty() {
        return format!("Command failed (exit {:?})", o.code);
    }
    let start = t.len().saturating_sub(800);
    let mut i = start;
    while !t.is_char_boundary(i) {
        i += 1;
    }
    t[i..].trim().to_string()
}

/// Run a script as `user` and return what it printed.
async fn exec(c: &Conn, me: &Me, user: &str, script: &str) -> Res<String> {
    let (full, sudo) = as_user(&me.user, user, script);
    let o = c.run(&full, sudo, None).await?;
    if o.code == Some(0) {
        Ok(strip_ansi(&o.stdout))
    } else {
        Err(fail_text(&o))
    }
}

fn check_user(user: &str) -> Res<()> {
    if valid_user(user) {
        Ok(())
    } else {
        Err("Invalid user name".into())
    }
}

/// A TCP port number as it appears at the end of `0.0.0.0:3000`, `[::]:3000` or `*:3000`.
fn port_of(addr: &str) -> Option<u16> {
    addr.rsplit(':').next()?.parse().ok()
}

/// The process ids in `s` written as `pid=1234`.
fn pids_in(s: &str) -> Vec<u32> {
    s.match_indices("pid=").filter_map(|(i, _)| s[i + 4..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()).collect()
}

// ---------------------------------------------------------------- status

fn parse_status(out: &str, user: &str, home: &str) -> Status {
    let mut s = Status { user: user.to_string(), home: home.to_string(), ..Default::default() };
    for l in out.lines() {
        if let Some(v) = l.strip_prefix("@@node|") {
            s.node = v.trim().to_string();
        } else if let Some(v) = l.strip_prefix("@@npm|") {
            s.npm = v.trim().to_string();
        } else if let Some(v) = l.strip_prefix("@@pm2|") {
            s.pm2 = v.trim().to_string();
        }
    }
    s
}

/// `@@d|owner|home|running` lines, one for each account folder found.
fn parse_daemons(out: &str) -> Vec<Daemon> {
    let mut v: Vec<Daemon> = Vec::new();
    for l in out.lines() {
        let Some(r) = l.strip_prefix("@@d|") else { continue };
        let p: Vec<&str> = r.splitn(3, '|').collect();
        if p.len() != 3 || !valid_user(p[0]) || !p[1].starts_with('/') {
            continue;
        }
        if !v.iter().any(|d| d.user == p[0]) {
            v.push(Daemon { user: p[0].to_string(), home: p[1].to_string(), running: p[2].trim() == "1" });
        }
    }
    v
}

fn daemon_scan(home: &str) -> String {
    format!(
        r#"{{ getent passwd 2>/dev/null | cut -d: -f6; echo {}; }} | sort -u | while IFS= read -r h; do
  [ -n "$h" ] || continue
  d="$h/.pm2"; [ -d "$d" ] || continue
  o=$(stat -c %U "$d" 2>/dev/null); [ -n "$o" ] || continue
  up=0; [ -f "$d/pm2.pid" ] && kill -0 "$(cat "$d/pm2.pid" 2>/dev/null)" 2>/dev/null && up=1
  echo "@@d|$o|$h|$up"
done
true"#,
        sq(home)
    )
}

/// What this server has: Node, npm, PM2 for the signed-in account, and every account that runs PM2.
#[tauri::command]
pub async fn pm2_status(state: State<'_, AppState>, id: String) -> Res<Status> {
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    let script = format!(
        "{}echo \"@@node|$(node -v 2>/dev/null)\"\necho \"@@npm|$(npm -v 2>/dev/null)\"\necho \"@@pm2|$(pm2 -v 2>/dev/null | tail -n 1)\"\n",
        prelude(&me.user)
    );
    let mut st = parse_status(&c.run_ok(&script, false).await?, &me.user, &me.home);

    // Other accounts' folders are usually not readable by this one, so ask as administrator first.
    let scan = daemon_scan(&me.home);
    let mut found = None;
    if let Ok(o) = c.run(&scan, true, None).await
        && o.code == Some(0)
    {
        found = Some(parse_daemons(&o.stdout));
    }
    st.all_users = found.is_some();
    let mut daemons = match found {
        Some(d) => d,
        None => parse_daemons(&c.run_ok(&scan, false).await.unwrap_or_default()),
    };
    if !daemons.iter().any(|d| d.user == me.user) {
        daemons.insert(0, Daemon { user: me.user.clone(), home: me.home.clone(), running: false });
    }
    daemons.sort_by(|a, b| (b.user == me.user).cmp(&(a.user == me.user)).then(a.user.cmp(&b.user)));
    st.daemons = daemons;
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped like real `pm2 jlist` output (PM2 7.1): one fork-mode app, one cluster worker, one that died.
    const JLIST: &str = r#"[{"pid":4242,"name":"api","pm2_env":{"name":"api","namespace":"default","env":{"NODE_ENV":"production","DB_PASSWORD":"hunter2","API_TOKEN":"abc","PORT":"3000","PM2_HOME":"/home/web/.pm2","PM2_USAGE":"CLI","NODE_APP_INSTANCE":"0","unique_id":"x"},"max_memory_restart":314572800,"autorestart":true,"watch":false,"node_args":[],"args":["--flag","a"],"pm_exec_path":"/var/www/api/server.js","pm_cwd":"/var/www/api","exec_interpreter":"node","exec_mode":"fork_mode","instances":1,"pm_out_log_path":"/home/web/.pm2/logs/api-out.log","pm_err_log_path":"/home/web/.pm2/logs/api-error.log","status":"online","pm_uptime":1796874532652,"restart_time":2,"unstable_restarts":0,"version":"1.4.0","node_version":"20.11.0","pm_id":0,"versioning":{"url":"https://x/y.git","branch":"main","revision":"0123456789abcdef"}},"pm_id":0,"monit":{"memory":68050944,"cpu":1.5}},
{"pid":0,"name":"worker","pm2_env":{"name":"worker","namespace":"jobs","env":{},"autorestart":false,"watch":true,"pm_exec_path":"/srv/w/index.js","pm_cwd":"/srv/w","exec_interpreter":"node","exec_mode":"cluster_mode","instances":4,"status":"errored","pm_uptime":0,"restart_time":15,"unstable_restarts":15,"pm_id":3},"pm_id":3,"monit":{"memory":0,"cpu":0}},
{"name":"no-id","pm2_env":{}}]"#;

    #[test]
    fn processes_are_read_from_jlist() {
        let now = 1796874532652 / 1000 + 90;
        let p = parse_procs(JLIST, now);
        assert_eq!(p.len(), 2, "an entry without an id is skipped");
        let a = &p[0];
        assert_eq!((a.id, a.name.as_str(), a.status.as_str(), a.pid, a.restarts), (0, "api", "online", 4242, 2));
        assert_eq!((a.uptime, a.mem, a.max_memory), (Some(90), 68050944, Some(314572800)));
        assert_eq!((a.mode.as_str(), a.instances, a.interpreter.as_str(), a.args.as_str()), ("fork", 1, "node", "--flag a"));
        assert_eq!((a.script.as_str(), a.cwd.as_str(), a.version.as_str()), ("/var/www/api/server.js", "/var/www/api", "1.4.0"));
        assert_eq!(a.git.as_deref(), Some("main @ 01234567"));
        assert!(a.autorestart && !a.watch);
        let w = &p[1];
        assert_eq!((w.id, w.status.as_str(), w.mode.as_str(), w.instances, w.uptime), (3, "errored", "cluster", 4, None));
        assert!(!w.autorestart && w.watch && w.max_memory.is_none() && w.git.is_none());
    }

    #[test]
    fn environment_hides_secrets_and_pm2_internals() {
        let a = &parse_procs(JLIST, 0)[0];
        let get = |n: &str| a.env.iter().find(|e| e.name == n).map(|e| e.value.as_str());
        assert_eq!(get("NODE_ENV"), Some("production"));
        assert_eq!(get("PORT"), Some("3000"));
        assert_eq!(get("DB_PASSWORD"), Some("••••••••"));
        assert_eq!(get("API_TOKEN"), Some("••••••••"));
        for hidden in ["PM2_HOME", "PM2_USAGE", "NODE_APP_INSTANCE", "unique_id"] {
            assert_eq!(get(hidden), None, "{hidden}");
        }
        assert!(!format!("{a:?}").contains("hunter2"));
        let names: Vec<&str> = a.env.iter().map(|e| e.name.as_str()).collect();
        assert!(names.windows(2).all(|w| w[0] <= w[1]), "sorted");
    }

    #[test]
    fn broken_json_gives_an_empty_list() {
        for bad in ["", "not json", "{}", "[1,2]", "[{\"pm_id\":"] {
            assert!(parse_procs(bad, 0).is_empty(), "{bad}");
        }
    }

    #[test]
    fn ports_follow_the_process_tree() {
        let mut procs = parse_procs(JLIST, 0);
        procs[0].pid = 100;
        procs[1].pid = 300;
        // npm (100) started node (101) which started a helper (102); the listener is the child
        let ps = [(100, 1), (101, 100), (102, 101), (300, 1), (999, 1)];
        let ss = vec![
            "LISTEN 0 511 0.0.0.0:3000 0.0.0.0:* users:((\"node\",pid=101,fd=19))".to_string(),
            "LISTEN 0 511 [::]:3000 [::]:* users:((\"node\",pid=101,fd=20))".to_string(),
            "LISTEN 0 128 127.0.0.1:9229 0.0.0.0:* users:((\"node\",pid=102,fd=21))".to_string(),
            "LISTEN 0 128 *:22 *:* users:((\"sshd\",pid=999,fd=3))".to_string(),
            "garbage".to_string(),
        ];
        assign_ports(&mut procs, &ps, &ss);
        assert_eq!(procs[0].ports, vec![3000, 9229]);
        assert!(procs[1].ports.is_empty());
    }

    #[test]
    fn a_cluster_apps_port_is_held_by_the_pm2_daemon() {
        let cluster = |id: u32, pid: u32, port: Option<&str>| Proc {
            id,
            pid,
            mode: "cluster".into(),
            status: "online".into(),
            env: port.map(|p| EnvPair { name: "PORT".into(), value: p.into() }).into_iter().collect(),
            ..Default::default()
        };
        let mut procs = vec![cluster(0, 11, Some("4710")), cluster(1, 12, Some("4710")), cluster(2, 21, Some("4720")), cluster(3, 31, None)];
        // the daemon (pid 5) holds both sockets; its children are the workers
        let ps = [(5, 1), (11, 5), (12, 5), (21, 5), (31, 5)];
        let ss = vec!["LISTEN 0 511 *:4710 *:* users:((\"PM2 v7: God\",pid=5,fd=3))".to_string(), "LISTEN 0 511 *:4720 *:* users:((\"PM2 v7: God\",pid=5,fd=4))".to_string()];
        assign_ports(&mut procs, &ps, &ss);
        assert_eq!(procs[0].ports, vec![4710]);
        assert_eq!(procs[1].ports, vec![4710]);
        assert_eq!(procs[2].ports, vec![4720]);
        assert!(procs[3].ports.is_empty(), "without PORT there is no telling which cluster app owns a port");
        // a port nobody listens on is not claimed
        let mut lone = vec![cluster(0, 11, Some("9999"))];
        assign_ports(&mut lone, &ps, &ss);
        assert!(lone[0].ports.is_empty());
    }

    #[test]
    fn port_and_pid_helpers() {
        assert_eq!((port_of("0.0.0.0:80"), port_of("[::]:443"), port_of("*:3000"), port_of("nonsense")), (Some(80), Some(443), Some(3000), None));
        assert_eq!(pids_in("users:((\"a\",pid=12,fd=3),(\"a\",pid=34,fd=4))"), vec![12, 34]);
        assert!(pids_in("no pids").is_empty());
    }

    const OUT: &str = "@@now|1796874622\n@@node|v20.11.0\n@@pm2|7.1.4\n@@startup|enabled\n@@up|1\n";

    fn listing(extra: &str, jlist: bool) -> Listing {
        let j = if jlist { format!("@@jlist|{}\n", JLIST.replace('\n', "")) } else { String::new() };
        parse_listing(&format!("{OUT}{j}{extra}"), "web")
    }

    #[test]
    fn listing_compares_with_the_saved_list() {
        let same = listing("@@dump|[\"api\",\"worker\"]\n", true);
        assert!(same.running && !same.unsaved);
        assert_eq!((same.node.as_str(), same.pm2.as_str(), same.startup.as_str()), ("v20.11.0", "7.1.4", "enabled"));
        assert_eq!(same.procs[0].uptime, Some(90));
        assert!(listing("@@dump|[\"api\"]\n", true).unsaved, "a running app that is not saved");
        assert!(listing("@@dump|[\"api\",\"worker\",\"gone\"]\n", true).unsaved, "a saved app that is not running");
        assert!(listing("", true).unsaved, "never saved");
        let none = listing("@@dump|\n", false);
        assert!(none.saved.is_none() && !none.unsaved && none.procs.is_empty());
    }

    #[test]
    fn a_stopped_daemon_is_not_a_difference() {
        let l = parse_listing("@@now|1\n@@node|v20\n@@pm2|7.1.4\n@@dump|[\"api\"]\n", "web");
        assert!(!l.running && l.procs.is_empty() && !l.unsaved);
        assert_eq!(l.saved, Some(vec!["api".to_string()]));
    }

    #[test]
    fn status_and_daemons_are_read() {
        let s = parse_status("@@node|v20.11.0\n@@npm|10.2.4\n@@pm2|\n", "deploy", "/home/deploy");
        assert_eq!((s.node.as_str(), s.npm.as_str(), s.pm2.as_str(), s.user.as_str()), ("v20.11.0", "10.2.4", "", "deploy"));
        let d = parse_daemons("@@d|root|/root|1\n@@d|web|/home/web|0\n@@d|web|/home/web|1\n@@d|bad user|/x|1\n@@d|x|relative|1\n@@d|short\nnoise\n");
        assert_eq!(d, vec![Daemon { user: "root".into(), home: "/root".into(), running: true }, Daemon { user: "web".into(), home: "/home/web".into(), running: false }]);
    }

    #[test]
    fn project_is_read() {
        let p = parse_project("@@exists|1\n@@name|api\n@@git|1\n@@eco|\n@@entry|server.js\n@@pkg|1\n@@scripts|start,build,test\n@@main|index.js\n");
        assert!(p.exists && p.git && p.has_package && !p.installed);
        assert_eq!((p.name.as_str(), p.entry.as_deref(), p.main.as_deref(), p.ecosystem), ("api", Some("server.js"), Some("index.js"), None));
        assert_eq!(p.scripts, vec!["start", "build", "test"]);
        assert!(!parse_project("@@exists|0\n").exists);
    }

    #[test]
    fn logs_are_stripped_of_colour() {
        assert_eq!(strip_ansi("\u{1b}[32m[PM2]\u{1b}[39m done\n\u{1b}[1m\u{1b}[36mid\u{1b}[22m"), "[PM2] done\nid");
        assert_eq!(strip_ansi("plain ünïcode"), "plain ünïcode");
    }

    #[test]
    fn failures_show_the_end_of_the_message() {
        let o = ExecOut { stdout: String::new(), stderr: format!("{}\u{1b}[31mboom\u{1b}[39m", "x".repeat(2000)), code: Some(1) };
        let t = fail_text(&o);
        assert!(t.ends_with("boom") && t.len() <= 805);
        assert!(fail_text(&ExecOut { stdout: String::new(), stderr: String::new(), code: Some(3) }).contains("exit"));
    }

    #[test]
    fn alerts_are_one_per_app_and_worst_first() {
        let mk = |name: &str, status: &str| Proc { name: name.into(), status: status.into(), ..Default::default() };
        let a = alerts(&[mk("api", "online"), mk("api", "errored"), mk("w", "stopped"), mk("q", "waiting restart"), mk("ok", "online")]);
        let get = |n: &str| a.iter().find(|(x, _)| x == n).unwrap().1.clone();
        assert_eq!(a.len(), 4);
        assert_eq!(get("api").unwrap().1, "crit");
        assert!(get("w").is_none(), "a stopped app was stopped on purpose");
        assert!(get("q").unwrap().0.contains("keeps crashing"));
        assert!(get("ok").is_none());
        // the order of the instances does not matter
        let b = alerts(&[mk("api", "errored"), mk("api", "online")]);
        assert!(b[0].1.is_some());
    }

    #[test]
    fn scan_script_is_valid_shell_and_quotes_the_home() {
        let s = daemon_scan("/home/we'ird");
        assert!(s.contains("'/home/we'\\''ird'"));
        let Ok(p) = std::process::Command::new("sh").arg("-c").arg("true").output() else { return };
        if !p.status.success() {
            return;
        }
        for script in [s, format!("{}{LIST}", deploy::FUNCS), project_script("/srv/it's"), startup_toggle("deploy", true), startup_toggle("root", false)] {
            let mut child = std::process::Command::new("sh").arg("-n").stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
            std::io::Write::write_all(child.stdin.as_mut().unwrap(), script.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
    }
}
