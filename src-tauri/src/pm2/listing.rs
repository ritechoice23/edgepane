use super::*;

/// Keep the variable names that say what an app is configured with, and hide the values that look like secrets.
fn env_pairs(e: &Value) -> Vec<EnvPair> {
    let Some(m) = e.as_object() else { return vec![] };
    let mut v: Vec<EnvPair> = m
        .iter()
        .filter(|(k, _)| !k.starts_with("PM2_") && k.as_str() != "NODE_APP_INSTANCE" && k.as_str() != "unique_id")
        .map(|(k, val)| {
            let secret = crate::docker::SECRET_WORDS.iter().any(|w| k.to_lowercase().contains(w));
            let text = match val {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let shown: String = text.chars().take(500).collect();
            EnvPair { name: k.clone(), value: if secret { "••••••••".into() } else { shown } }
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v.truncate(300);
    v
}

fn words(v: &Value) -> String {
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" "),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

pub(super) fn parse_procs(json: &str, now: i64) -> Vec<Proc> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else { return vec![] };
    let mut procs: Vec<Proc> = list
        .iter()
        .filter_map(|v| {
            let e = &v["pm2_env"];
            let id = v["pm_id"].as_u64().or_else(|| e["pm_id"].as_u64())? as u32;
            let name = v["name"].as_str().unwrap_or("").to_string();
            let status = e["status"].as_str().unwrap_or("").to_string();
            let started = e["pm_uptime"].as_i64().unwrap_or(0);
            let cluster = e["exec_mode"].as_str().is_some_and(|m| m.contains("cluster"));
            let git = e["versioning"].as_object().map(|g| {
                let branch = g.get("branch").and_then(|x| x.as_str()).unwrap_or("");
                let rev: String = g.get("revision").and_then(|x| x.as_str()).unwrap_or("").chars().take(8).collect();
                match (branch.is_empty(), rev.is_empty()) {
                    (false, false) => format!("{branch} @ {rev}"),
                    (false, true) => branch.to_string(),
                    (true, false) => rev,
                    _ => String::new(),
                }
            });
            Some(Proc {
                id,
                name,
                namespace: e["namespace"].as_str().unwrap_or("").to_string(),
                pid: v["pid"].as_u64().unwrap_or(0) as u32,
                uptime: (status == "online" && started > 0).then(|| (now - started / 1000).max(0)),
                status,
                restarts: e["restart_time"].as_u64().unwrap_or(0) as u32,
                unstable: e["unstable_restarts"].as_u64().unwrap_or(0) as u32,
                cpu: v["monit"]["cpu"].as_f64().unwrap_or(0.0),
                mem: v["monit"]["memory"].as_u64().unwrap_or(0),
                script: e["pm_exec_path"].as_str().unwrap_or("").to_string(),
                cwd: e["pm_cwd"].as_str().unwrap_or("").to_string(),
                interpreter: e["exec_interpreter"].as_str().unwrap_or("").to_string(),
                mode: if cluster { "cluster" } else { "fork" }.into(),
                instances: e["instances"].as_u64().unwrap_or(1).max(1) as u32,
                out_log: e["pm_out_log_path"].as_str().unwrap_or("").to_string(),
                err_log: e["pm_err_log_path"].as_str().unwrap_or("").to_string(),
                version: e["version"].as_str().unwrap_or("").to_string(),
                node_version: e["node_version"].as_str().unwrap_or("").to_string(),
                args: words(&e["args"]),
                node_args: words(&e["node_args"]),
                git: git.filter(|g| !g.is_empty()),
                watch: !matches!(e["watch"], Value::Bool(false) | Value::Null),
                autorestart: e["autorestart"].as_bool().unwrap_or(true),
                max_memory: e["max_memory_restart"].as_u64().filter(|n| *n > 0),
                ports: vec![],
                env: env_pairs(&e["env"]),
            })
        })
        .collect();
    procs.sort_by_key(|p| p.id);
    procs
}

/// Give each process the ports it (or anything it started) listens on. `ps` is `pid ppid` pairs, `ss` is the output
/// of `ss -ltnp`.
pub(super) fn assign_ports(procs: &mut [Proc], ps: &[(u32, u32)], ss: &[String]) {
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for (pid, ppid) in ps {
        kids.entry(*ppid).or_default().push(*pid);
    }
    let mut listening: Vec<(u16, Vec<u32>)> = Vec::new();
    for l in ss {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 4 {
            continue;
        }
        if let Some(port) = port_of(f[3]) {
            listening.push((port, pids_in(l)));
        }
    }
    let parent: HashMap<u32, u32> = ps.iter().copied().collect();
    for p in procs.iter_mut().filter(|p| p.pid > 0) {
        let mut family: HashSet<u32> = HashSet::new();
        let mut todo = vec![p.pid];
        while let Some(x) = todo.pop() {
            if family.insert(x) {
                todo.extend(kids.get(&x).cloned().unwrap_or_default());
            }
        }
        let mut ports: Vec<u16> = listening.iter().filter(|(_, pids)| pids.iter().any(|q| family.contains(q))).map(|(port, _)| *port).collect();
        // A cluster app's socket is held by PM2's own daemon (the workers' parent), which serves every cluster app,
        // so a port is only credited to the app that is told to use it through PORT.
        if p.mode == "cluster" {
            let wanted = p.env.iter().find(|e| e.name == "PORT").and_then(|e| e.value.parse::<u16>().ok());
            if let (Some(w), Some(daemon)) = (wanted, parent.get(&p.pid))
                && listening.iter().any(|(port, pids)| *port == w && pids.contains(daemon))
            {
                ports.push(w);
            }
        }
        ports.sort_unstable();
        ports.dedup();
        p.ports = ports;
    }
}

pub(super) fn parse_listing(out: &str, user: &str) -> Listing {
    let mut l = Listing { user: user.to_string(), ..Default::default() };
    let (mut now, mut json, mut dump) = (0i64, "", "");
    let (mut ps, mut ss) = (Vec::new(), Vec::new());
    for line in out.lines() {
        if let Some(v) = line.strip_prefix("@@now|") {
            now = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("@@node|") {
            l.node = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("@@pm2|") {
            l.pm2 = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("@@startup|") {
            l.startup = v.trim().to_string();
        } else if line == "@@up|1" {
            l.running = true;
        } else if let Some(v) = line.strip_prefix("@@jlist|") {
            json = v;
        } else if let Some(v) = line.strip_prefix("@@dump|") {
            dump = v.trim();
        } else if let Some(v) = line.strip_prefix("@@ps|") {
            let mut f = v.split_whitespace();
            if let (Some(a), Some(b)) = (f.next().and_then(|x| x.parse().ok()), f.next().and_then(|x| x.parse().ok())) {
                ps.push((a, b));
            }
        } else if let Some(v) = line.strip_prefix("@@ss|") {
            ss.push(v.to_string());
        }
    }
    if l.running {
        l.procs = parse_procs(json, now);
        assign_ports(&mut l.procs, &ps, &ss);
    }
    l.saved = serde_json::from_str::<Vec<String>>(dump).ok();
    let live: HashSet<&str> = l.procs.iter().map(|p| p.name.as_str()).collect();
    l.unsaved = match &l.saved {
        Some(saved) => l.running && saved.iter().map(String::as_str).collect::<HashSet<_>>() != live,
        None => !l.procs.is_empty(),
    };
    l
}

pub(super) const LIST: &str = r#"PH="${PM2_HOME:-$H/.pm2}"
echo "@@now|$(date +%s)"
echo "@@node|$(node -v 2>/dev/null)"
echo "@@pm2|$(pm2 -v 2>/dev/null | tail -n 1)"
echo "@@startup|$(systemctl is-enabled "pm2-$U" 2>/dev/null)"
if [ -f "$PH/pm2.pid" ] && kill -0 "$(cat "$PH/pm2.pid" 2>/dev/null)" 2>/dev/null; then
  echo "@@up|1"
  command -v pm2 >/dev/null 2>&1 && echo "@@jlist|$(jl)"
fi
[ -f "$PH/dump.pm2" ] && echo "@@dump|$(node -e 'try{console.log(JSON.stringify(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).map(a=>a.name)))}catch(e){}' "$PH/dump.pm2" 2>/dev/null)"
ps -eo pid=,ppid= 2>/dev/null | sed 's/^ *//; s/^/@@ps|/'
ss -H -ltnp 2>/dev/null | sed 's/^/@@ss|/'
true
"#;

pub(super) async fn list_for(id: &str, c: &Conn, me: &Me, user: &str) -> Res<Listing> {
    check_user(user)?;
    // `jl` is defined with the helpers the app scripts use
    let script = format!("{}{LIST}", deploy::FUNCS);
    let out = exec(c, me, user, &script).await?;
    let l = parse_listing(&out, user);
    remember(id, user, &l.procs);
    Ok(l)
}

/// The processes of one account's PM2, with what they listen on and whether a reboot would bring them back.
/// A PM2 that is not running is reported as such and is not started just to look.
#[tauri::command]
pub async fn pm2_list(state: State<'_, AppState>, id: String, user: String) -> Res<Listing> {
    let c = conn(&state, &id)?;
    let me = me(&id, &c).await?;
    list_for(&id, &c, &me, &user).await
}
