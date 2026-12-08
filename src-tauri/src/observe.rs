//! Observability: background metric sampling and alerts, server overview, unified logs,
//! change detection against saved fingerprints, and login review.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::{conn, safe_name, AppState, Res};
use crate::ssh::{sq, Conn};
use crate::store::{self, now, Prefs, Store};

/// Run `script`, preferring root (when the session can use sudo) and falling back to the plain user.
async fn run_priv(c: &Conn, script: &str) -> Res<String> {
    if let Ok(o) = c.run(script, true, None).await {
        if o.code == Some(0) && !o.stdout.trim().is_empty() {
            return Ok(o.stdout);
        }
    }
    c.run_ok(script, false).await
}

fn sections(out: &str) -> HashMap<&str, Vec<&str>> {
    let mut m: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut cur = "";
    for l in out.lines() {
        if let Some(n) = l.strip_prefix("@@") {
            cur = n.trim();
            m.entry(cur).or_default();
        } else if !cur.is_empty() {
            m.get_mut(cur).unwrap().push(l);
        }
    }
    m
}

fn safe_key(s: &str) -> bool {
    !s.is_empty() && s.len() < 200 && !s.contains(['/', '\\']) && !s.contains("..")
}

// ------------------------------------------------------------------ sampler

const SAMPLE: &str = r#"
echo '@@stat'; head -1 /proc/stat
echo '@@mem'; grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo
echo '@@load'; cut -d' ' -f1 /proc/loadavg
echo '@@disk'; df -P / 2>/dev/null | awk 'NR==2{gsub("%","",$5);print $5}'
echo '@@net'; awk 'NR>2{sub(":"," ",$0); if($1!="lo"){rx+=$2;tx+=$10}} END{print rx+0,tx+0}' /proc/net/dev
echo '@@cpus'; nproc 2>/dev/null || echo 1
echo '@@failed'; systemctl list-units --state=failed --no-legend --plain 2>/dev/null | awk '{print $1}'
true
"#;

#[derive(Debug, Default, PartialEq)]
struct Raw {
    cpu_total: u64,
    cpu_idle: u64,
    mem_pct: f64,
    swap_pct: f64,
    load: f64,
    disk: f64,
    rx: u64,
    tx: u64,
    cpus: u32,
    failed: Vec<String>,
}

fn parse_sample(out: &str) -> Option<Raw> {
    let s = sections(out);
    let first = |k: &str| s.get(k).and_then(|v| v.first()).map(|l| l.trim().to_string());
    let nums: Vec<u64> = first("stat")?.split_whitespace().skip(1).take(8).filter_map(|n| n.parse().ok()).collect();
    if nums.len() < 5 {
        return None;
    }
    let mut mem: HashMap<&str, f64> = HashMap::new();
    for l in s.get("mem").into_iter().flatten() {
        if let Some((k, v)) = l.split_once(':') {
            mem.insert(k, v.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0.0));
        }
    }
    let pct = |used: f64, total: f64| if total > 0.0 { (used / total * 100.0).clamp(0.0, 100.0) } else { 0.0 };
    let m = |k: &str| mem.get(k).copied().unwrap_or(0.0);
    let net = first("net").unwrap_or_default();
    let mut nit = net.split_whitespace().map(|n| n.parse::<u64>().unwrap_or(0));
    Some(Raw {
        cpu_total: nums.iter().sum(),
        cpu_idle: nums[3] + nums[4],
        mem_pct: pct(m("MemTotal") - m("MemAvailable"), m("MemTotal")),
        swap_pct: pct(m("SwapTotal") - m("SwapFree"), m("SwapTotal")),
        load: first("load").and_then(|l| l.parse().ok()).unwrap_or(0.0),
        disk: first("disk").and_then(|l| l.parse().ok()).unwrap_or(0.0),
        rx: nit.next().unwrap_or(0),
        tx: nit.next().unwrap_or(0),
        cpus: first("cpus").and_then(|l| l.parse().ok()).unwrap_or(1).max(1),
        failed: s.get("failed").into_iter().flatten().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect(),
    })
}

struct Prev {
    t: i64,
    raw: Raw,
}

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// One history point; CPU and network are rates over the interval since the previous sample.
fn record(raw: &Raw, prev: Option<&Prev>, t: i64) -> Value {
    let (mut cpu, mut rx, mut tx) = (Value::Null, 0.0, 0.0);
    if let Some(p) = prev {
        let dt = (raw.cpu_total.saturating_sub(p.raw.cpu_total)) as f64;
        let di = (raw.cpu_idle.saturating_sub(p.raw.cpu_idle)) as f64;
        if dt > 0.0 {
            cpu = json!(r1(((dt - di) / dt * 100.0).clamp(0.0, 100.0)));
        }
        let secs = (t - p.t).max(1) as f64;
        rx = raw.rx.saturating_sub(p.raw.rx) as f64 / secs;
        tx = raw.tx.saturating_sub(p.raw.tx) as f64 / secs;
    }
    json!({ "v": 1, "t": t, "cpu": cpu, "mem": r1(raw.mem_pct), "swap": r1(raw.swap_pct), "load": raw.load, "disk": raw.disk, "rx": rx.round(), "tx": tx.round(), "failed": raw.failed.len(), "cpus": raw.cpus })
}

// -------------------------------------------------------------------- alerts

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    id: String,
    conn: String,
    server: String,
    label: String,
    kind: String,
    /// warn | crit
    severity: String,
    message: String,
    since: i64,
}

fn alert_map() -> &'static Mutex<HashMap<String, Alert>> {
    static A: OnceLock<Mutex<HashMap<String, Alert>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(HashMap::new()))
}

fn alert_list() -> Vec<Alert> {
    let mut v: Vec<Alert> = alert_map().lock().unwrap().values().cloned().collect();
    v.sort_by(|a, b| b.since.cmp(&a.since));
    v
}

/// What the sampler wants for one alert kind this round.
struct Want {
    kind: &'static str,
    /// message when the condition newly fires
    fire: Option<(String, &'static str)>,
    /// stays active while true (hysteresis so a value hovering at the limit does not flap)
    hold: bool,
}

fn evaluate(app: &AppHandle, id: &str, raw: &Raw, p: &Prefs) {
    let st = app.state::<AppState>();
    let m = store::meta(&st, id);
    let load_per = raw.load / raw.cpus as f64;
    let wants = [
        Want {
            kind: "disk",
            fire: (raw.disk >= p.disk_pct as f64).then(|| (format!("Disk is {}% full", raw.disk), if raw.disk >= 97.0 { "crit" } else { "warn" })),
            hold: raw.disk >= p.disk_pct as f64 - 3.0,
        },
        Want {
            kind: "memory",
            fire: (raw.mem_pct >= p.mem_pct as f64).then(|| (format!("Memory is {:.0}% used", raw.mem_pct), "warn")),
            hold: raw.mem_pct >= p.mem_pct as f64 - 4.0,
        },
        Want {
            kind: "load",
            fire: (load_per >= p.load_per_cpu).then(|| (format!("Load is {:.1} on {} CPU{}", raw.load, raw.cpus, if raw.cpus == 1 { "" } else { "s" }), "warn")),
            hold: load_per >= p.load_per_cpu * 0.8,
        },
        Want {
            kind: "services",
            fire: (!raw.failed.is_empty()).then(|| {
                let names: Vec<_> = raw.failed.iter().take(3).map(|s| s.trim_end_matches(".service")).collect();
                (format!("{} service{} failed: {}{}", raw.failed.len(), if raw.failed.len() == 1 { "" } else { "s" }, names.join(", "), if raw.failed.len() > 3 { "…" } else { "" }), "crit")
            }),
            hold: !raw.failed.is_empty(),
        },
        Want { kind: "offline", fire: None, hold: false },
    ];
    for w in wants {
        set_alert(app, &st, id, &m, &w);
    }
}

fn set_alert(app: &AppHandle, st: &AppState, id: &str, m: &store::ConnMeta, w: &Want) {
    let aid = format!("{id}:{}", w.kind);
    let mut changed = false;
    {
        let mut map = alert_map().lock().unwrap();
        match (map.contains_key(&aid), &w.fire) {
            (false, Some((msg, sev))) => {
                let a = Alert { id: aid.clone(), conn: id.into(), server: m.key.clone(), label: m.label.clone(), kind: w.kind.into(), severity: (*sev).into(), message: msg.clone(), since: now() };
                if st.store.prefs().notify {
                    let _ = app.emit("alert", &a);
                }
                map.insert(aid, a);
                changed = true;
            }
            (true, fire) => {
                if let Some((msg, sev)) = fire {
                    let a = map.get_mut(&aid).unwrap();
                    if a.message != *msg || a.severity != *sev {
                        a.message = msg.clone();
                        a.severity = (*sev).into();
                        changed = true;
                    }
                } else if !w.hold {
                    map.remove(&aid);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    if changed {
        let _ = app.emit("alerts-changed", alert_list());
    }
}

fn raise_offline(app: &AppHandle, id: &str, detail: &str) {
    let st = app.state::<AppState>();
    let m = store::meta(&st, id);
    set_alert(app, &st, id, &m, &Want { kind: "offline", fire: Some((format!("Not responding: {detail}"), "crit")), hold: true });
}

/// Forget a connection's alerts (it disconnected).
pub fn forget(app: &AppHandle, id: &str) {
    let removed = {
        let mut map = alert_map().lock().unwrap();
        let before = map.len();
        map.retain(|_, a| a.conn != id);
        before != map.len()
    };
    if removed {
        let _ = app.emit("alerts-changed", alert_list());
    }
}

#[tauri::command]
pub async fn alerts_active() -> Res<Vec<Alert>> {
    Ok(alert_list())
}

// ------------------------------------------------------------ sampler task

pub fn start(app: &AppHandle, id: &str) {
    let (a, i) = (app.clone(), id.to_string());
    let handle = tauri::async_runtime::spawn(async move { run(a, i).await });
    app.state::<AppState>().tasks.lock().unwrap().insert(id.to_string(), handle);
}

async fn run(app: AppHandle, id: String) {
    let mut prev: Option<Prev> = None;
    let (mut fails, mut last_fp, mut last_cert) = (0u32, 0i64, 0i64);
    tokio::time::sleep(Duration::from_secs(2)).await;
    loop {
        let st = app.state::<AppState>();
        let Ok(c) = conn(&st, &id) else { break };
        let p = st.store.prefs();
        if p.sampling {
            let t = now();
            match c.run_ok(SAMPLE, false).await.ok().and_then(|o| parse_sample(&o)) {
                Some(raw) => {
                    fails = 0;
                    let key = store::meta(&st, &id).key;
                    let rec = record(&raw, prev.as_ref(), t);
                    hist_push(&key, rec);
                    evaluate(&app, &id, &raw, &p);
                    // A reply means the server is reachable again.
                    set_alert(&app, &st, &id, &store::meta(&st, &id), &Want { kind: "offline", fire: None, hold: false });
                    prev = Some(Prev { t, raw });
                }
                None => {
                    fails += 1;
                    if fails == 3 {
                        raise_offline(&app, &id, "3 checks in a row failed");
                    }
                }
            }
            // Certificates change slowly; look twice an hour and alert when one a website uses is close to expiring.
            if t - last_cert > 1800 {
                last_cert = t;
                if let Ok(scan) = crate::certs::scan(&c).await {
                    if let Some((fire, hold)) = crate::certs::expiry_want(&scan) {
                        set_alert(&app, &st, &id, &store::meta(&st, &id), &Want { kind: "certs", fire, hold });
                    }
                }
            }
            if t - last_fp > 1800 {
                last_fp = t;
                if let Ok(fp) = fingerprint(&c).await {
                    save_fp(&st.store, &store::meta(&st, &id).key, &fp);
                }
            }
        }
        let wait = if p.sampling { p.sample_secs.max(10) } else { 20 } as u64;
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
    forget(&app, &id);
}

// ------------------------------------------------------------------ overview

const OVERVIEW: &str = r#"
echo '@@sys'
. /etc/os-release 2>/dev/null
echo "os=${PRETTY_NAME:-$(uname -s)}"
echo "kernel=$(uname -r)"
echo "host=$(hostname)"
echo "upsecs=$(cut -d. -f1 /proc/uptime 2>/dev/null)"
echo "cpus=$(nproc 2>/dev/null)"
echo "load=$(cut -d' ' -f1-3 /proc/loadavg 2>/dev/null)"
[ -f /var/run/reboot-required ] && echo "reboot=1"
echo '@@mem'; grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo
echo '@@disks'; df -P -x tmpfs -x devtmpfs -x squashfs -x overlay -x efivarfs 2>/dev/null | awk 'NR>1{print $6"\t"$2"\t"$3"\t"$5}'
echo '@@failed'; systemctl list-units --state=failed --no-legend --plain 2>/dev/null | awk '{print $1}'
echo '@@errors'; journalctl -p err --no-pager -n 8 -o short-iso --since "-6 hours" 2>/dev/null | grep -v '^-- ' | tail -n 8
echo '@@updates'
if command -v apt-get >/dev/null 2>&1; then apt-get -s -o Debug::NoLocking=1 upgrade 2>/dev/null | grep -c '^Inst'; else echo -; fi
echo '@@ports'; ss -H -tuln 2>/dev/null | wc -l
echo '@@sshfail'; journalctl -q --no-pager --since "-24 hours" _COMM=sshd _COMM=sshd-session 2>/dev/null | grep -cE 'Failed password|Invalid user'
true
"#;

#[tauri::command]
pub async fn overview(state: State<'_, AppState>, id: String) -> Res<Value> {
    let c = conn(&state, &id)?;
    let out = run_priv(&c, OVERVIEW).await?;
    let s = sections(&out);
    let kv = |k: &str| -> HashMap<String, String> {
        s.get(k).into_iter().flatten().filter_map(|l| l.split_once('=').map(|(a, b)| (a.to_string(), b.trim().to_string()))).collect()
    };
    let sys = kv("sys");
    let mem: HashMap<&str, f64> = s
        .get("mem")
        .into_iter()
        .flatten()
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k, v.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0.0))))
        .collect();
    let m = |k: &str| mem.get(k).copied().unwrap_or(0.0);
    let disks: Vec<Value> = s
        .get("disks")
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 4).then(|| json!({ "mount": f[0], "size": f[1].parse::<u64>().unwrap_or(0) * 1024, "used": f[2].parse::<u64>().unwrap_or(0) * 1024, "pct": f[3].trim_end_matches('%').parse::<u32>().unwrap_or(0) }))
        })
        .collect();
    let lines = |k: &str| -> Vec<String> { s.get(k).into_iter().flatten().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect() };
    let num = |k: &str| s.get(k).and_then(|v| v.first()).and_then(|l| l.trim().parse::<i64>().ok());
    Ok(json!({
        "os": sys.get("os"), "kernel": sys.get("kernel"), "host": sys.get("host"),
        "upsecs": sys.get("upsecs").and_then(|v| v.parse::<i64>().ok()),
        "cpus": sys.get("cpus").and_then(|v| v.parse::<i64>().ok()),
        "load": sys.get("load").map(|l| l.split_whitespace().map(String::from).collect::<Vec<_>>()),
        "reboot": sys.contains_key("reboot"),
        "memTotal": m("MemTotal") * 1024.0, "memUsed": (m("MemTotal") - m("MemAvailable")) * 1024.0,
        "swapTotal": m("SwapTotal") * 1024.0, "swapUsed": (m("SwapTotal") - m("SwapFree")) * 1024.0,
        "disks": disks,
        "failed": lines("failed"),
        "errors": lines("errors"),
        "updates": num("updates"),
        "ports": num("ports"),
        "sshFailures": num("sshfail"),
    }))
}

// ------------------------------------------------------------------- history

const HIST_FIELDS: [&str; 8] = ["cpu", "mem", "swap", "load", "disk", "rx", "tx", "failed"];

fn downsample(rows: Vec<Value>, points: usize) -> Vec<Value> {
    if points == 0 || rows.len() <= points {
        return rows;
    }
    let size = rows.len().div_ceil(points);
    rows.chunks(size)
        .map(|chunk| {
            let mut o = serde_json::Map::new();
            o.insert("t".into(), chunk[chunk.len() / 2]["t"].clone());
            for f in HIST_FIELDS {
                let vals: Vec<f64> = chunk.iter().filter_map(|r| r[f].as_f64()).collect();
                if vals.is_empty() {
                    o.insert(f.into(), Value::Null);
                } else if f == "failed" {
                    o.insert(f.into(), json!(vals.iter().cloned().fold(0.0, f64::max)));
                } else {
                    o.insert(f.into(), json!(r1(vals.iter().sum::<f64>() / vals.len() as f64)));
                }
            }
            Value::Object(o)
        })
        .collect()
}

/// Recent samples are kept in memory only (the server itself is the record); they feed the Overview charts
/// for as long as the app is open.
const MAX_POINTS: usize = 2880;

fn hist() -> &'static Mutex<HashMap<String, std::collections::VecDeque<Value>>> {
    static H: OnceLock<Mutex<HashMap<String, std::collections::VecDeque<Value>>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(HashMap::new()))
}

fn hist_push(key: &str, rec: Value) {
    let mut m = hist().lock().unwrap();
    let q = m.entry(key.to_string()).or_default();
    q.push_back(rec);
    while q.len() > MAX_POINTS {
        q.pop_front();
    }
}

#[tauri::command]
pub async fn history_query(server: String, secs: i64, points: usize) -> Res<Vec<Value>> {
    if !safe_key(&server) {
        return Err("Invalid server".into());
    }
    let since = now() - secs.clamp(60, 7 * 86_400);
    let rows: Vec<Value> = hist().lock().unwrap().get(&server).map(|q| q.iter().filter(|r| r["t"].as_i64().is_some_and(|t| t >= since)).cloned().collect()).unwrap_or_default();
    Ok(downsample(rows, points.clamp(10, 600)))
}

// ---------------------------------------------------------------------- logs

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LogQ {
    unit: String,
    /// highest numeric priority to include (3 = errors and worse)
    priority: Option<u8>,
    /// 15m | 1h | 6h | 24h | 7d | boot
    since: String,
    text: String,
    lines: u32,
    /// a well-known log file instead of the journal
    file: String,
    sudo: bool,
}

const LOG_FILES: [&str; 14] = [
    "/var/log/syslog", "/var/log/messages", "/var/log/auth.log", "/var/log/secure", "/var/log/kern.log", "/var/log/dmesg", "/var/log/nginx/error.log", "/var/log/nginx/access.log",
    "/var/log/apache2/error.log", "/var/log/httpd/error_log", "/var/log/mysql/error.log", "/var/log/fail2ban.log", "/var/log/ufw.log", "/var/log/cron",
];

/// Short label shown next to each line when every log is read at once.
fn log_label(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match (path, name) {
        ("/var/log/nginx/error.log", _) => "nginx error",
        ("/var/log/nginx/access.log", _) => "nginx access",
        ("/var/log/apache2/error.log", _) => "apache error",
        ("/var/log/mysql/error.log", _) => "mysql error",
        (_, n) => n,
    }
}

/// `file == "*"`: the journal plus every well-known log file that exists, each line tagged `[source]`.
/// `lines` applies to each source, so a quiet log is never crowded out by a busy one.
fn all_logs_script(q: &LogQ, lines: u32, grep: &str, fetch: u32) -> Res<String> {
    let unit = if q.unit.is_empty() {
        String::new()
    } else if safe_name(&q.unit) {
        format!(" -u {}", sq(&q.unit))
    } else {
        return Err("Invalid unit".into());
    };
    let prio = q.priority.filter(|p| *p <= 7).map(|p| format!(" -p {p}")).unwrap_or_default();
    let since = since_arg(&q.since);
    let mut s = String::new();
    s.push_str(&format!(
        "if command -v journalctl >/dev/null 2>&1; then journalctl --no-pager -o short-iso -n {fetch}{unit}{prio}{since} 2>/dev/null{grep} | tail -n {lines} | sed 's/^/[journal] /'; fi\n"
    ));
    if q.unit.is_empty() {
        for f in LOG_FILES {
            let label = log_label(f);
            s.push_str(&format!(
                "[ -r {p} ] && {{ tail -n {fetch} -- {p} 2>/dev/null{grep} | tail -n {lines} | sed 's/^/[{label}] /'; }}\n",
                p = sq(f)
            ));
        }
    }
    s.push_str("true");
    Ok(s)
}

fn since_arg(s: &str) -> &'static str {
    match s {
        "15m" => " --since '-15 min'",
        "1h" => " --since '-1 hour'",
        "6h" => " --since '-6 hours'",
        "24h" => " --since '-24 hours'",
        "7d" => " --since '-7 days'",
        "boot" => " -b",
        _ => "",
    }
}

fn log_script(q: &LogQ) -> Res<String> {
    let lines = q.lines.clamp(50, 10000);
    let text = q.text.trim();
    let grep = if text.is_empty() { String::new() } else { format!(" | grep -i -F -- {}", sq(text)) };
    // When searching, look further back than the visible window so matches are not missed.
    let fetch = if text.is_empty() { lines } else { (lines * 4).max(20000) };
    if q.file == "*" {
        return all_logs_script(q, lines, &grep, fetch);
    }
    if !q.file.is_empty() {
        if !LOG_FILES.contains(&q.file.as_str()) {
            return Err("That log file is not available".into());
        }
        return Ok(format!("tail -n {} -- {}{grep} | tail -n {lines}", fetch.max(20000), sq(&q.file)));
    }
    let unit = if q.unit.is_empty() {
        String::new()
    } else if safe_name(&q.unit) {
        format!(" -u {}", sq(&q.unit))
    } else {
        return Err("Invalid unit".into());
    };
    let prio = q.priority.filter(|p| *p <= 7).map(|p| format!(" -p {p}")).unwrap_or_default();
    let since = since_arg(&q.since);
    Ok(format!(
        "command -v journalctl >/dev/null 2>&1 || {{ echo 'journalctl is not available on this server' >&2; exit 3; }}\njournalctl --no-pager -o short-iso -n {fetch}{unit}{prio}{since} 2>&1{grep} | tail -n {lines}"
    ))
}

#[tauri::command]
pub async fn logs_query(state: State<'_, AppState>, id: String, query: LogQ) -> Res<String> {
    let script = log_script(&query)?;
    let c = conn(&state, &id)?;
    let o = c.run(&script, query.sudo, None).await?;
    if o.code == Some(0) || !o.stdout.is_empty() {
        Ok(o.stdout)
    } else {
        Err(crate::admin::fail_text(&o))
    }
}

// -------------------------------------------------------------- find files

/// File and folder names matching `text`, for the global search. Skips pseudo filesystems and caps the result.
#[tauri::command]
pub async fn find_paths(state: State<'_, AppState>, id: String, text: String, sudo: bool) -> Res<Vec<String>> {
    let t = text.trim();
    if t.len() < 2 || t.len() > 100 || t.chars().any(|ch| ch == '\n' || ch == '\0') {
        return Ok(vec![]);
    }
    let c = conn(&state, &id)?;
    // `-iname` takes a glob, so escape its metacharacters to search for the literal text.
    let mut pat = String::new();
    for ch in t.chars() {
        if matches!(ch, '*' | '?' | '[' | ']' | '\\') {
            pat.push('\\');
        }
        pat.push(ch);
    }
    let cmd = format!(
        "timeout 8 find / -xdev -maxdepth 7 \\( -path /proc -o -path /sys -o -path /dev -o -path /run -o -path /snap -o -path /var/lib/docker -o -path '*/node_modules' -o -path '*/.git' \\) -prune -o -iname {} -print 2>/dev/null | head -n 40; true",
        sq(&format!("*{pat}*"))
    );
    let out = c.run(&cmd, sudo, None).await?;
    Ok(out.stdout.lines().filter(|l| !l.is_empty()).map(String::from).collect())
}

// ------------------------------------------------------------------- changes

type Fp = BTreeMap<String, BTreeMap<String, String>>;

const FINGERPRINT: &str = r#"
echo '@@sys'
printf 'kernel\t%s\n' "$(uname -r)"
printf 'boot\t%s\n' "$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)"
printf 'hostname\t%s\n' "$(hostname)"
echo '@@pkg'
if command -v dpkg-query >/dev/null 2>&1; then dpkg-query -W -f='${Package}\t${Version}\n' 2>/dev/null
elif command -v rpm >/dev/null 2>&1; then rpm -qa --qf '%{NAME}\t%{VERSION}-%{RELEASE}\n' 2>/dev/null
elif command -v pacman >/dev/null 2>&1; then pacman -Q 2>/dev/null | tr ' ' '\t'
elif command -v apk >/dev/null 2>&1; then apk info -v 2>/dev/null | sed 's/-\([0-9][^-]*-r[0-9]*\)$/\t\1/'
fi
echo '@@user'; getent passwd | awk -F: '{print $1"\t"$3" "$6" "$7}'
echo '@@group'; getent group | awk -F: '{print $1"\t"$4}'
echo '@@port'; ss -H -tulnp 2>/dev/null | awk '{print $1"/"$5"\t"$7}'
echo '@@svc'; systemctl list-unit-files --type=service --state=enabled --no-legend 2>/dev/null | awk '{print $1"\tenabled"}'
echo '@@run'; systemctl list-units --type=service --state=running --no-legend --plain 2>/dev/null | awk '{print $1"\trunning"}'
echo '@@file'
for f in /etc/ssh/sshd_config /etc/ssh/sshd_config.d/* /etc/sudoers /etc/sudoers.d/* /etc/hosts /etc/fstab /etc/crontab /etc/cron.d/* /etc/nginx/nginx.conf /etc/nginx/conf.d/* /etc/nginx/sites-enabled/* /etc/apache2/sites-enabled/* /etc/php/*/fpm/php.ini /etc/mysql/my.cnf /root/.ssh/authorized_keys /home/*/.ssh/authorized_keys; do
  [ -f "$f" ] && sha256sum "$f" 2>/dev/null | awk '{print $2"\t"$1}'
done
echo '@@cron'; for u in $(getent passwd | awk -F: '$3==0||$3>=1000{print $1}'); do crontab -l -u "$u" 2>/dev/null | md5sum | awk -v u="$u" '{print u"\t"$1}'; done
echo '@@fw'
if command -v ufw >/dev/null 2>&1; then ufw status 2>/dev/null | tail -n +4 | sed 's/  */ /g;s/ *$//' | awk 'NF{print $0"\tpresent"}'
elif command -v iptables >/dev/null 2>&1; then iptables -S 2>/dev/null | awk '{print $0"\tpresent"}'
fi
true
"#;

fn parse_fp(out: &str) -> Fp {
    let mut fp = Fp::new();
    for (sec, lines) in sections(out) {
        let m = fp.entry(sec.to_string()).or_default();
        for l in lines {
            if l.is_empty() {
                continue;
            }
            let (k, v) = l.split_once('\t').unwrap_or((l, ""));
            m.insert(k.to_string(), v.trim().to_string());
        }
    }
    fp
}

async fn fingerprint(c: &Conn) -> Res<Fp> {
    let fp = parse_fp(&run_priv(c, FINGERPRINT).await?);
    if fp.get("sys").map_or(true, |s| s.is_empty()) {
        return Err("Could not read the server state".into());
    }
    Ok(fp)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Change {
    section: String,
    /// added | removed | changed
    change: String,
    key: String,
    before: Option<String>,
    after: Option<String>,
}

fn diff(a: &Fp, b: &Fp) -> Vec<Change> {
    let empty = BTreeMap::new();
    let mut out = Vec::new();
    for sec in a.keys().chain(b.keys()).collect::<std::collections::BTreeSet<_>>() {
        let (x, y) = (a.get(sec).unwrap_or(&empty), b.get(sec).unwrap_or(&empty));
        // A section the old snapshot did not collect (older version, missing tool) is not a mass change.
        if x.is_empty() != y.is_empty() && (sec == "cron" || sec == "fw" || sec == "port" || sec == "svc" || sec == "run" || sec == "file" || sec == "pkg") && (x.is_empty() || y.is_empty()) && x.len().max(y.len()) > 20 {
            continue;
        }
        for (k, v) in y {
            match x.get(k) {
                None => out.push(Change { section: sec.clone(), change: "added".into(), key: k.clone(), before: None, after: Some(v.clone()) }),
                Some(o) if o != v => out.push(Change { section: sec.clone(), change: "changed".into(), key: k.clone(), before: Some(o.clone()), after: Some(v.clone()) }),
                _ => {}
            }
        }
        for (k, v) in x {
            if !y.contains_key(k) {
                out.push(Change { section: sec.clone(), change: "removed".into(), key: k.clone(), before: Some(v.clone()), after: None });
            }
        }
    }
    out
}

#[derive(Serialize, Deserialize)]
struct FpFile {
    ts: i64,
    data: Fp,
}

fn fp_dir(store: &Store, key: &str) -> PathBuf {
    store.dir("state", key)
}

/// (ts, hash) of every stored fingerprint, oldest first. Files are named `<ts>-<hash>.json`.
fn fp_index(store: &Store, key: &str) -> Vec<(i64, String)> {
    let mut v: Vec<(i64, String)> = fs::read_dir(fp_dir(store, key))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let (ts, h) = n.strip_suffix(".json")?.split_once('-')?;
            Some((ts.parse().ok()?, h.to_string()))
        })
        .collect();
    v.sort();
    v
}

fn fp_hash(fp: &Fp) -> String {
    format!("{:016x}", store::fnv(serde_json::to_string(fp).unwrap_or_default().as_bytes()))
}

/// Store the fingerprint unless it equals the newest one on disk.
fn save_fp(store: &Store, key: &str, fp: &Fp) {
    let hash = fp_hash(fp);
    if fp_index(store, key).last().is_some_and(|(_, h)| *h == hash) {
        return;
    }
    let ts = now();
    let _ = fs::write(fp_dir(store, key).join(format!("{ts}-{hash}.json")), serde_json::to_string(&FpFile { ts, data: fp.clone() }).unwrap_or_default());
}

fn load_fp(store: &Store, key: &str, ts: i64, hash: &str) -> Option<FpFile> {
    serde_json::from_str(&fs::read_to_string(fp_dir(store, key).join(format!("{ts}-{hash}.json"))).ok()?).ok()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesOut {
    from: i64,
    to: i64,
    /// no stored state is old enough: the comparison starts at the oldest one we have
    approx: bool,
    has_history: bool,
    truncated: bool,
    changes: Vec<Change>,
}

/// Compare the server now with how it looked at `since` (or with the saved baseline).
#[tauri::command]
pub async fn changes(state: State<'_, AppState>, id: String, since: Option<i64>, baseline: bool) -> Res<ChangesOut> {
    let c = conn(&state, &id)?;
    let key = store::meta(&state, &id).key;
    let cur = fingerprint(&c).await?;
    save_fp(&state.store, &key, &cur);
    let to = now();
    let (reference, approx) = if baseline {
        let f: Option<FpFile> = fs::read_to_string(fp_dir(&state.store, &key).join("baseline.json")).ok().and_then(|s| serde_json::from_str(&s).ok());
        (f, false)
    } else {
        let since = since.unwrap_or(to - 3600);
        let idx = fp_index(&state.store, &key);
        let pick = idx.iter().rev().find(|(t, _)| *t <= since).map(|x| (x, false)).or_else(|| idx.first().map(|x| (x, true)));
        match pick {
            Some(((t, h), approx)) => (load_fp(&state.store, &key, *t, h), approx),
            None => (None, false),
        }
    };
    let Some(r) = reference else {
        return Ok(ChangesOut { from: to, to, approx: false, has_history: false, truncated: false, changes: vec![] });
    };
    let mut changes = diff(&r.data, &cur);
    let truncated = changes.len() > 3000;
    changes.truncate(3000);
    Ok(ChangesOut { from: r.ts, to, approx, has_history: true, truncated, changes })
}

#[tauri::command]
pub async fn baseline_set(state: State<'_, AppState>, id: String) -> Res<i64> {
    let c = conn(&state, &id)?;
    let key = store::meta(&state, &id).key;
    let fp = fingerprint(&c).await?;
    save_fp(&state.store, &key, &fp);
    let ts = now();
    let body = serde_json::to_string(&FpFile { ts, data: fp }).map_err(|e| e.to_string())?;
    fs::write(fp_dir(&state.store, &key).join("baseline.json"), body).map_err(|e| e.to_string())?;
    store::audit_for(&state, &id, "ui", "baseline", "Saved a new baseline", "", true, "", None);
    Ok(ts)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FpInfo {
    count: usize,
    first: Option<i64>,
    last: Option<i64>,
    baseline: Option<i64>,
}

#[tauri::command]
pub async fn fp_info(state: State<'_, AppState>, server: String) -> Res<FpInfo> {
    if !safe_key(&server) {
        return Err("Invalid server".into());
    }
    let idx = fp_index(&state.store, &server);
    let baseline = fs::read_to_string(fp_dir(&state.store, &server).join("baseline.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v["ts"].as_i64());
    Ok(FpInfo { count: idx.len(), first: idx.first().map(|x| x.0), last: idx.last().map(|x| x.0), baseline })
}

// -------------------------------------------------------------------- logins

#[derive(Serialize, Debug, PartialEq)]
pub struct FailedFrom {
    ip: String,
    count: u32,
    users: Vec<String>,
    last: String,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    when: String,
    user: String,
    ip: String,
    method: String,
    is_new: bool,
}

fn when_of(line: &str) -> String {
    let t = line.trim_start();
    if t.chars().next().is_some_and(|c| c.is_ascii_digit()) { t.chars().take(19).collect() } else { t.chars().take(15).collect() }
}

/// Failed and accepted SSH logins from journal or auth.log lines.
fn parse_auth(text: &str) -> (Vec<FailedFrom>, Vec<Accepted>) {
    let mut failed: BTreeMap<String, FailedFrom> = BTreeMap::new();
    let mut accepted = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let after = |needle: &str| words.iter().position(|w| *w == needle).and_then(|i| words.get(i + 1)).copied();
        if let Some(i) = line.find("Accepted ") {
            let w: Vec<&str> = line[i..].split_whitespace().collect();
            // Accepted <method> for <user> from <ip> port <n>
            if let (Some(method), Some(user), Some(ip)) = (w.get(1), w.get(3), w.iter().position(|x| *x == "from").and_then(|p| w.get(p + 1))) {
                accepted.push(Accepted { when: when_of(line), user: user.to_string(), ip: ip.to_string(), method: method.to_string(), is_new: false });
            }
        } else if line.contains("Failed password for") || line.contains("Invalid user") {
            let user = if line.contains("invalid user ") { after("user") } else if line.contains("Invalid user ") { after("user") } else { after("for") };
            let Some(ip) = after("from") else { continue };
            let e = failed.entry(ip.to_string()).or_insert_with(|| FailedFrom { ip: ip.to_string(), count: 0, users: vec![], last: String::new() });
            e.count += 1;
            e.last = when_of(line);
            if let Some(u) = user {
                if !e.users.iter().any(|x| x == u) && e.users.len() < 8 {
                    e.users.push(u.to_string());
                }
            }
        }
    }
    let mut failed: Vec<FailedFrom> = failed.into_values().collect();
    failed.sort_by(|a, b| b.count.cmp(&a.count));
    failed.truncate(50);
    accepted.reverse();
    accepted.truncate(60);
    (failed, accepted)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginReview {
    failed: Vec<FailedFrom>,
    failed_total: u32,
    accepted: Vec<Accepted>,
    first_run: bool,
    new_sources: usize,
}

#[tauri::command]
pub async fn login_review(state: State<'_, AppState>, id: String) -> Res<LoginReview> {
    let c = conn(&state, &id)?;
    let script = "{ journalctl -q --no-pager -o short-iso --since '-7 days' _COMM=sshd _COMM=sshd-session 2>/dev/null; cat /var/log/auth.log /var/log/secure 2>/dev/null; } | grep -E 'Failed password|Invalid user|Accepted ' | tail -n 6000; true";
    let out = run_priv(&c, script).await?;
    let (failed, mut accepted) = parse_auth(&out);
    let key = store::meta(&state, &id).key;
    let path = fp_dir(&state.store, &key).join("seen.json");
    let stored: Option<HashMap<String, i64>> = fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok());
    let first_run = stored.is_none();
    let mut seen = stored.unwrap_or_default();
    let week_ago = now() - 7 * 86_400;
    let mut new_sources = 0;
    for a in accepted.iter_mut() {
        // First review: everything already there counts as known. After that, a source first seen this week is new.
        let first = *seen.entry(a.ip.clone()).or_insert(if first_run { 0 } else { now() });
        a.is_new = first > week_ago;
        new_sources += a.is_new as usize;
    }
    let _ = fs::write(&path, serde_json::to_string(&seen).unwrap_or_default());
    let failed_total = failed.iter().map(|f| f.count).sum();
    Ok(LoginReview { failed, failed_total, accepted, first_run, new_sources })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_parses_and_rates() {
        let out = "@@stat\ncpu  100 0 50 800 50 0 0 0 0 0\n@@mem\nMemTotal: 1000 kB\nMemAvailable: 250 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n@@load\n0.50\n@@disk\n42\n@@net\n1000 2000\n@@cpus\n2\n@@failed\nfoo.service\n";
        let a = parse_sample(out).unwrap();
        assert_eq!((a.cpu_total, a.cpu_idle, a.mem_pct, a.disk, a.cpus), (1000, 850, 75.0, 42.0, 2));
        assert_eq!(a.failed, ["foo.service"]);
        let b = Raw { cpu_total: 1100, cpu_idle: 900, rx: 1600, tx: 2200, ..parse_sample(out).unwrap() };
        let r = record(&b, Some(&Prev { t: 100, raw: a }), 110);
        assert_eq!(r["cpu"], 50.0);
        assert_eq!(r["rx"], 60.0);
        assert_eq!(r["tx"], 20.0);
        assert!(parse_sample("garbage").is_none());
    }

    #[test]
    fn downsampling_averages_and_keeps_failed_peak() {
        let rows: Vec<Value> = (0..100).map(|i| json!({ "t": i, "cpu": i as f64, "mem": 50.0, "failed": if i == 7 { 2 } else { 0 } })).collect();
        let d = downsample(rows, 10);
        assert_eq!(d.len(), 10);
        assert_eq!(d[0]["failed"], 2.0);
        assert_eq!(d[0]["cpu"], 4.5);
        assert!(d[0]["disk"].is_null());
    }

    #[test]
    fn fingerprint_diff() {
        let a = parse_fp("@@pkg\nnginx\t1.0\ncurl\t7\n@@user\nroot\t0 /root /bin/bash\n");
        let b = parse_fp("@@pkg\nnginx\t1.1\nhtop\t3\n@@user\nroot\t0 /root /bin/bash\nmallory\t1001 /home/m /bin/sh\n");
        let d = diff(&a, &b);
        let find = |s: &str, k: &str| d.iter().find(|c| c.section == s && c.key == k).map(|c| c.change.as_str());
        assert_eq!(find("pkg", "nginx"), Some("changed"));
        assert_eq!(find("pkg", "htop"), Some("added"));
        assert_eq!(find("pkg", "curl"), Some("removed"));
        assert_eq!(find("user", "mallory"), Some("added"));
        assert_eq!(find("user", "root"), None);
        assert!(diff(&a, &a).is_empty());
    }

    #[test]
    fn auth_lines() {
        let log = "2025-12-08T10:00:01+0000 h sshd[1]: Failed password for root from 1.2.3.4 port 22 ssh2\n\
2025-12-08T10:00:05+0000 h sshd[1]: Failed password for invalid user admin from 1.2.3.4 port 22 ssh2\n\
2025-12-08T10:00:09+0000 h sshd[1]: Invalid user test from 5.6.7.8 port 40\n\
Dec  8 10:01:00 h sshd[2]: Accepted publickey for deploy from 9.9.9.9 port 5 ssh2: RSA SHA256:x\n";
        let (f, a) = parse_auth(log);
        assert_eq!(f[0], FailedFrom { ip: "1.2.3.4".into(), count: 2, users: vec!["root".into(), "admin".into()], last: "2025-12-08T10:00:05".into() });
        assert_eq!(f[1].ip, "5.6.7.8");
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].user.as_str(), a[0].ip.as_str(), a[0].method.as_str(), a[0].when.as_str()), ("deploy", "9.9.9.9", "publickey", "Dec  8 10:01:00"));
    }

    #[test]
    fn log_script_validates_input() {
        let q = LogQ { unit: "nginx.service".into(), priority: Some(3), since: "1h".into(), text: "a'b".into(), lines: 100, ..Default::default() };
        let s = log_script(&q).unwrap();
        assert!(s.contains("-u 'nginx.service'") && s.contains("-p 3") && s.contains("--since '-1 hour'") && s.contains("'a'\\''b'"));
        assert!(log_script(&LogQ { unit: "x; rm -rf /".into(), ..Default::default() }).is_err());
        assert!(log_script(&LogQ { file: "/etc/shadow".into(), ..Default::default() }).is_err());
        assert!(log_script(&LogQ { file: "/var/log/syslog".into(), ..Default::default() }).is_ok());
    }

    #[test]
    fn keys_reject_traversal() {
        assert!(safe_key("root@host_22"));
        assert!(!safe_key("../x") && !safe_key("a/b") && !safe_key(""));
    }
}
