use super::*;

// ---------------------------------------------------------------- alerts

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    id: String,
    pub(super) conn: String,
    server: String,
    label: String,
    pub(super) kind: String,
    /// warn | crit
    severity: String,
    message: String,
    since: i64,
    /// 0 = not snoozed, -1 = snoozed until the problem clears, otherwise the unix second the snooze ends
    snoozed_until: i64,
}

pub(super) fn alert_map() -> &'static Mutex<HashMap<String, Alert>> {
    static A: OnceLock<Mutex<HashMap<String, Alert>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(HashMap::new()))
}

fn alert_list() -> Vec<Alert> {
    let mut v: Vec<Alert> = alert_map().lock().unwrap().values().cloned().collect();
    v.sort_by(|a, b| b.since.cmp(&a.since));
    v
}

/// What the sampler wants for one alert kind this round.
pub(super) struct Want {
    kind: String,
    /// message when the condition newly fires
    fire: Option<(String, &'static str)>,
    /// stays active while true (hysteresis so a value hovering at the limit does not flap)
    hold: bool,
}

impl Want {
    pub(super) fn new(kind: &str, fire: Option<(String, &'static str)>, hold: bool) -> Self {
        Self { kind: kind.to_string(), fire, hold }
    }
}

/// Days until the main disk is full if it keeps filling at the pace the samples show. None when it is not
/// growing noticeably or there is too little data (at least 20 samples over at least 6 hours) to say.
pub fn disk_days_left(points: &[(i64, f64)]) -> Option<f64> {
    let (first, last) = (points.first()?, points.last()?);
    if points.len() < 20 || last.0 - first.0 < 6 * 3600 {
        return None;
    }
    // least-squares slope of disk % per day
    let n = points.len() as f64;
    let xs: Vec<f64> = points.iter().map(|p| (p.0 - first.0) as f64 / 86_400.0).collect();
    let (sx, sy) = (xs.iter().sum::<f64>(), points.iter().map(|p| p.1).sum::<f64>());
    let sxy: f64 = xs.iter().zip(points).map(|(x, p)| x * p.1).sum();
    let sxx: f64 = xs.iter().map(|x| x * x).sum();
    let den = n * sxx - sx * sx;
    if den.abs() < 1e-9 {
        return None;
    }
    let slope = (n * sxy - sx * sy) / den;
    if slope < 0.1 {
        return None; // flat, shrinking, or growing too slowly to matter
    }
    Some((100.0 - last.1).max(0.0) / slope)
}

/// The thresholds that apply to one server: its own overrides where set, the global ones otherwise.
pub(super) fn effective(p: &Prefs, r: &Rules) -> Prefs {
    let mut e = p.clone();
    if let Some(v) = r.disk_pct {
        e.disk_pct = v;
    }
    if let Some(v) = r.mem_pct {
        e.mem_pct = v;
    }
    if let Some(v) = r.load_per_cpu {
        e.load_per_cpu = v;
    }
    e
}

pub(super) fn evaluate(app: &AppHandle, id: &str, raw: &Raw, p: &Prefs, rules: &Rules, days_left: Option<f64>) {
    let st = app.state::<AppState>();
    let m = store::meta(&st, id);
    let load_per = raw.load / raw.cpus as f64;
    let mut wants = vec![
        Want::new(
            "disk",
            (raw.disk >= p.disk_pct as f64).then(|| (format!("Disk is {}% full", raw.disk), if raw.disk >= 97.0 { "crit" } else { "warn" })),
            raw.disk >= p.disk_pct as f64 - 3.0,
        ),
        Want::new(
            "memory",
            (raw.mem_pct >= p.mem_pct as f64).then(|| (format!("Memory is {:.0}% used", raw.mem_pct), "warn")),
            raw.mem_pct >= p.mem_pct as f64 - 4.0,
        ),
        Want::new(
            "load",
            (load_per >= p.load_per_cpu).then(|| (format!("Load is {:.1} on {} CPU{}", raw.load, raw.cpus, if raw.cpus == 1 { "" } else { "s" }), "warn")),
            load_per >= p.load_per_cpu * 0.8,
        ),
        Want::new(
            "services",
            (!raw.failed.is_empty()).then(|| {
                let names: Vec<_> = raw.failed.iter().take(3).map(|s| s.trim_end_matches(".service")).collect();
                (format!("{} service{} failed: {}{}", raw.failed.len(), if raw.failed.len() == 1 { "" } else { "s" }, names.join(", "), if raw.failed.len() > 3 { "…" } else { "" }), "crit")
            }),
            !raw.failed.is_empty(),
        ),
        Want::new("offline", None, false),
    ];

    // A disk still below its limit but filling fast: say so while there is time to act. Once the plain disk
    // alert is firing the forecast adds nothing.
    if p.forecast_days > 0 && raw.disk >= 50.0 && raw.disk < p.disk_pct as f64 {
        let limit = p.forecast_days as f64;
        let hold = days_left.is_some_and(|d| d <= limit * 1.25);
        let fire = days_left.filter(|d| *d <= limit).map(|d| {
            let when = if d < 1.0 { "within a day".to_string() } else { format!("in about {} days", d.round() as i64) };
            (format!("Disk is {}% full and on track to fill up {when}", raw.disk), if d <= 1.0 { "crit" } else { "warn" })
        });
        wants.push(Want::new("forecast", fire, hold));
    } else {
        wants.push(Want::new("forecast", None, false));
    }

    // A restart that has been waiting for updates to finish.
    let waited = p.reboot_days as i64 * 86_400;
    wants.push(Want::new(
        "reboot",
        (p.reboot_days > 0 && raw.reboot_age.is_some_and(|a| a >= waited)).then(|| (format!("A restart has been waiting {} days to finish updates", raw.reboot_age.unwrap_or(0) / 86_400), "warn")),
        p.reboot_days > 0 && raw.reboot_age.is_some_and(|a| a >= waited),
    ));

    // Services this server's rules say must be running.
    for (unit, state) in &raw.watch {
        let down = !matches!(state.as_str(), "active" | "activating" | "reloading");
        wants.push(Want::new(&format!("unit:{unit}"), down.then(|| (format!("{unit} is {}", if state.is_empty() { "not running" } else { state.as_str() }), "crit")), down));
    }
    for w in wants {
        set_alert(app, &st, id, &m, &w);
    }
    // a service taken off the watch list stops alerting
    let stale: Vec<String> = alert_map()
        .lock()
        .unwrap()
        .values()
        .filter(|a| a.conn == id && a.kind.starts_with("unit:") && !rules.watch.iter().any(|u| a.kind == format!("unit:{u}")))
        .map(|a| a.kind.clone())
        .collect();
    for kind in stale {
        set_alert(app, &st, id, &m, &Want::new(&kind, None, false));
    }
}

pub(super) fn set_alert(app: &AppHandle, st: &AppState, id: &str, m: &store::ConnMeta, w: &Want) {
    let aid = format!("{id}:{}", w.kind);
    let mut changed = false;
    {
        let mut map = alert_map().lock().unwrap();
        match (map.contains_key(&aid), &w.fire) {
            (false, Some((msg, sev))) => {
                let a = Alert { id: aid.clone(), conn: id.into(), server: m.key.clone(), label: m.label.clone(), kind: w.kind.clone(), severity: (*sev).into(), message: msg.clone(), since: now(), snoozed_until: 0 };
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

pub(super) fn raise_offline(app: &AppHandle, id: &str, detail: &str) {
    let st = app.state::<AppState>();
    let m = store::meta(&st, id);
    set_alert(app, &st, id, &m, &Want::new("offline", Some((format!("Not responding: {detail}"), "crit")), true));
}

/// Snooze (acknowledge) an alert: `minutes` > 0 hides it for that long, -1 until the problem clears, 0 brings it back.
#[tauri::command]
pub fn alert_snooze(app: AppHandle, id: String, minutes: i64) -> Res<()> {
    let until = match minutes {
        0 => 0,
        -1 => -1,
        m if m > 0 => now() + m.min(7 * 24 * 60) * 60,
        _ => return Err("Invalid snooze time".into()),
    };
    {
        let mut map = alert_map().lock().unwrap();
        let a = map.get_mut(&id).ok_or("That alert has already cleared")?;
        a.snoozed_until = until;
    }
    let _ = app.emit("alerts-changed", alert_list());
    Ok(())
}

/// Bring back snoozed alerts whose time is up.
pub(super) fn sweep_snoozes(app: &AppHandle) {
    let t = now();
    let mut changed = false;
    for a in alert_map().lock().unwrap().values_mut() {
        if a.snoozed_until > 0 && a.snoozed_until <= t {
            a.snoozed_until = 0;
            changed = true;
        }
    }
    if changed {
        let _ = app.emit("alerts-changed", alert_list());
    }
}

// ------------------------------------------------------ per-server rules

/// Alert settings for one server that differ from the global ones.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Rules {
    pub disk_pct: Option<u32>,
    pub mem_pct: Option<u32>,
    pub load_per_cpu: Option<f64>,
    /// services that must be running; an alert is raised when one is not
    pub watch: Vec<String>,
}

fn rules_io() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

fn rules_file(store: &Store) -> PathBuf {
    store.root().join("alert_rules.json")
}

pub(super) fn read_rules(store: &Store, key: &str) -> Rules {
    let all: Value = fs::read_to_string(rules_file(store)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    serde_json::from_value(all["servers"][key].clone()).unwrap_or_default()
}

/// Check and tidy rules before they are saved.
pub(super) fn clean_rules(r: Rules) -> Res<Rules> {
    let mut watch: Vec<String> = Vec::new();
    for u in r.watch.iter().map(|u| u.trim()).filter(|u| !u.is_empty()) {
        if !safe_name(u) {
            return Err(format!("“{u}” is not a valid service name. Use names like nginx or php8.3-fpm."));
        }
        if !watch.iter().any(|w| w == u) {
            watch.push(u.to_string());
        }
    }
    if watch.len() > 20 {
        return Err("Watch at most 20 services per server.".into());
    }
    let pct = |v: Option<u32>| v.map(|v| v.clamp(50, 100));
    Ok(Rules { disk_pct: pct(r.disk_pct), mem_pct: pct(r.mem_pct), load_per_cpu: r.load_per_cpu.filter(|v| v.is_finite()).map(|v| v.clamp(0.5, 50.0)), watch })
}

#[tauri::command]
pub fn alert_rules_get(state: State<'_, AppState>, id: String) -> Res<Rules> {
    let key = state.meta_of(&id).ok_or("Not connected")?.key;
    Ok(read_rules(&state.store, &key))
}

#[tauri::command]
pub fn alert_rules_set(state: State<'_, AppState>, id: String, rules: Rules) -> Res<Rules> {
    let key = state.meta_of(&id).ok_or("Not connected")?.key;
    let rules = clean_rules(rules)?;
    let _g = rules_io().lock().unwrap();
    let mut all: Value = fs::read_to_string(rules_file(&state.store)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if !all["servers"].is_object() {
        all = json!({ "v": 1, "servers": {} });
    }
    all["servers"][&key] = serde_json::to_value(&rules).map_err(|e| e.to_string())?;
    let p = rules_file(&state.store);
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    store::audit_for(&state, &id, "user", "alerts", "Changed alert rules", &key, true, "", None);
    Ok(rules)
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
