use super::*;

// -------------------------------------------------------------- overview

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

// --------------------------------------------------------------- history

const HIST_FIELDS: [&str; 8] = ["cpu", "mem", "swap", "load", "disk", "rx", "tx", "failed"];

pub(super) fn downsample(rows: Vec<Value>, points: usize) -> Vec<Value> {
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

/// The newest samples are kept in memory (the last day at the default pace) so charts redraw quickly. Every
/// sample is also appended to `history/<server>/<day>.edgelog` in the data folder while "keep history" is on,
/// so the charts and the disk forecast survive a restart and can reach back further than the memory does.
const MAX_POINTS: usize = 2880;

pub(super) fn hist() -> &'static Mutex<HashMap<String, std::collections::VecDeque<Value>>> {
    static H: OnceLock<Mutex<HashMap<String, std::collections::VecDeque<Value>>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(HashMap::new()))
}

fn day_file(store: &Store, key: &str, day: &str) -> PathBuf {
    store.root().join("history").join(key).join(format!("{day}.edgelog"))
}

/// Every saved sample at or after `since` (oldest first), read from the day files.
pub(super) fn hist_read(store: &Store, key: &str, since: i64) -> Vec<Value> {
    if !safe_key(key) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for day in since.div_euclid(86_400)..=now().div_euclid(86_400) {
        let Ok(body) = fs::read_to_string(day_file(store, key, &ymd(day * 86_400))) else { continue };
        out.extend(body.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|r| r["t"].as_i64().is_some_and(|t| t >= since)));
    }
    out
}

/// Make sure this server's memory holds what the data folder already knows (after a restart).
pub(super) fn hist_ensure(store: &Store, key: &str) {
    if hist().lock().unwrap().contains_key(key) {
        return;
    }
    let mut rows = hist_read(store, key, now() - 86_400);
    let extra = rows.len().saturating_sub(MAX_POINTS);
    rows.drain(..extra);
    hist().lock().unwrap().entry(key.to_string()).or_insert_with(|| rows.into());
}

pub(super) fn hist_push(store: &Store, key: &str, rec: Value, keep_days: u32) {
    hist_ensure(store, key);
    if keep_days > 0 && safe_key(key) {
        if let (Some(t), Ok(line)) = (rec["t"].as_i64(), serde_json::to_string(&rec)) {
            let _ = store.append(&day_file(store, key, &ymd(t)), &line);
        }
    }
    let mut m = hist().lock().unwrap();
    let q = m.entry(key.to_string()).or_default();
    q.push_back(rec);
    while q.len() > MAX_POINTS {
        q.pop_front();
    }
}

/// `(time, disk %)` for every remembered sample since `since`, for the disk-full forecast.
pub(super) fn hist_disk(store: &Store, key: &str, since: i64) -> Vec<(i64, f64)> {
    hist_ensure(store, key);
    hist().lock().unwrap().get(key).map(|q| q.iter().filter_map(|r| Some((r["t"].as_i64()?, r["disk"].as_f64()?))).filter(|(t, _)| *t >= since).collect()).unwrap_or_default()
}

#[tauri::command]
pub async fn history_query(state: State<'_, AppState>, server: String, secs: i64, points: usize) -> Res<Vec<Value>> {
    if !safe_key(&server) {
        return Err("Invalid server".into());
    }
    let since = now() - secs.clamp(60, 30 * 86_400);
    hist_ensure(&state.store, &server);
    let mem: Vec<Value> = hist().lock().unwrap().get(&server).map(|q| q.iter().filter(|r| r["t"].as_i64().is_some_and(|t| t >= since)).cloned().collect()).unwrap_or_default();
    // Memory holds about a day; a longer range comes from the data folder when history is being kept.
    let oldest = mem.first().and_then(|r| r["t"].as_i64()).unwrap_or(i64::MAX);
    let rows = if oldest > since + 300 && state.store.prefs().history_days > 0 {
        let disk = hist_read(&state.store, &server, since);
        if disk.len() > mem.len() { disk } else { mem }
    } else {
        mem
    };
    Ok(downsample(rows, points.clamp(10, 600)))
}
