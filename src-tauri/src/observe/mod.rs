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
use crate::store::{self, now, ymd, Prefs, Store};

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

mod alerts;
mod history;
mod logs;
mod changes;
mod logins;

pub use alerts::*;
pub use history::*;
pub use logs::*;
pub use changes::*;
pub use logins::*;

// --------------------------------------------------------------- sampler

const SAMPLE: &str = r#"
echo '@@stat'; head -1 /proc/stat
echo '@@mem'; grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo
echo '@@load'; cut -d' ' -f1 /proc/loadavg
echo '@@disk'; df -P / 2>/dev/null | awk 'NR==2{gsub("%","",$5);print $5}'
echo '@@net'; awk 'NR>2{sub(":"," ",$0); if($1!="lo"){rx+=$2;tx+=$10}} END{print rx+0,tx+0}' /proc/net/dev
echo '@@cpus'; nproc 2>/dev/null || echo 1
echo '@@failed'; systemctl list-units --state=failed --no-legend --plain 2>/dev/null | awk '{print $1}'
echo '@@reboot'; [ -f /var/run/reboot-required ] && echo $(( $(date +%s) - $(stat -c %Y /var/run/reboot-required 2>/dev/null || date +%s) ))
true
"#;

/// The part of the sample that checks the services this server's rules say must be running.
fn watch_script(units: &[String]) -> String {
    let names: Vec<String> = units.iter().filter(|u| safe_name(u)).map(|u| sq(u)).collect();
    if names.is_empty() {
        return String::new();
    }
    format!("echo '@@watch'; for u in {}; do printf '%s %s\\n' \"$u\" \"$(systemctl is-active \"$u\" 2>/dev/null)\"; done\ntrue\n", names.join(" "))
}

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
    /// seconds a restart has been waiting (None = no restart pending)
    reboot_age: Option<i64>,
    /// watched services and their `systemctl is-active` answer
    watch: Vec<(String, String)>,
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
        reboot_age: first("reboot").and_then(|l| l.parse().ok()).map(|a: i64| a.max(0)),
        watch: s
            .get("watch")
            .into_iter()
            .flatten()
            .filter_map(|l| l.trim().split_once(' ').map(|(u, st)| (u.to_string(), st.trim().to_string())))
            .collect(),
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

// ---------------------------------------------------------- sampler task

/// Failed SSH sign-ins in the last hour (a single number on the last line).
const FAILED_LOGINS: &str = r#"journalctl -q --no-pager --since "-1 hour" _COMM=sshd _COMM=sshd-session 2>/dev/null | grep -cE 'Failed password|Invalid user'; true"#;

/// The alert (if any) for `n` failed sign-ins in the last hour against a limit; it stays on until the count falls well below.
fn login_want(n: u32, limit: u32) -> (Option<(String, &'static str)>, bool) {
    let fire = (n >= limit).then(|| (format!("{n} failed sign-in attempts on SSH in the last hour"), if n >= limit.saturating_mul(4) { "crit" } else { "warn" }));
    (fire, n as f64 >= limit as f64 * 0.7)
}

pub fn start(app: &AppHandle, id: &str) {
    let (a, i) = (app.clone(), id.to_string());
    let handle = tauri::async_runtime::spawn(async move { run(a, i).await });
    app.state::<AppState>().tasks.lock().unwrap().insert(id.to_string(), handle);
}

async fn run(app: AppHandle, id: String) {
    let mut prev: Option<Prev> = None;
    let (mut fails, mut last_fp, mut last_cert, mut last_logins, mut last_prune) = (0u32, 0i64, 0i64, 0i64, 0i64);
    let (mut last_backup, mut last_docker, mut last_kube, mut last_pm2) = (0i64, 0i64, 0i64, 0i64);
    tokio::time::sleep(Duration::from_secs(2)).await;
    loop {
        let st = app.state::<AppState>();
        let Ok(c) = conn(&st, &id) else { break };
        let p = st.store.prefs();
        sweep_snoozes(&app);
        if p.sampling {
            let t = now();
            let key = store::meta(&st, &id).key;
            let rules = read_rules(&st.store, &key);
            let script = format!("{SAMPLE}\n{}", watch_script(&rules.watch));
            match c.run_ok(&script, false).await.ok().and_then(|o| parse_sample(&o)) {
                Some(raw) => {
                    fails = 0;
                    let rec = record(&raw, prev.as_ref(), t);
                    hist_push(&st.store, &key, rec, p.history_days);
                    let days_left = disk_days_left(&hist_disk(&st.store, &key, t - 2 * 86_400));
                    evaluate(&app, &id, &raw, &effective(&p, &rules), &rules, days_left);
                    // A reply means the server is reachable again.
                    set_alert(&app, &st, &id, &store::meta(&st, &id), &Want::new("offline", None, false));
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
                        set_alert(&app, &st, &id, &store::meta(&st, &id), &Want::new("certs", fire, hold));
                    }
                }
            }
            // Failed sign-ins: counting the journal is heavier than a sample, so look every ten minutes.
            if p.fail_logins > 0 && t - last_logins > 600 {
                last_logins = t;
                if let Ok(out) = run_priv(&c, FAILED_LOGINS).await {
                    if let Some(n) = out.trim().lines().last().and_then(|l| l.trim().parse::<u32>().ok()) {
                        let (fire, hold) = login_want(n, p.fail_logins);
                        set_alert(&app, &st, &id, &store::meta(&st, &id), &Want::new("logins", fire, hold));
                    }
                }
            }
            // Docker: alert on a container that keeps restarting or fails its health check.
            if t - last_docker > 120 {
                last_docker = t;
                let meta = store::meta(&st, &id);
                let found = crate::docker::poll(&id, &c).await;
                let mut live: Vec<String> = Vec::new();
                for ct in found.iter().flatten() {
                    let (fire, hold) = crate::docker::want_for(ct);
                    let kind = format!("docker:{}", ct.name);
                    live.push(kind.clone());
                    set_alert(&app, &st, &id, &meta, &Want::new(&kind, fire, hold));
                }
                // a removed container, or Docker going away, ends its alert
                if found.is_some() {
                    let stale: Vec<String> = alert_map().lock().unwrap().values().filter(|a| a.conn == id && a.kind.starts_with("docker:") && !live.contains(&a.kind)).map(|a| a.kind.clone()).collect();
                    for kind in stale {
                        set_alert(&app, &st, &id, &meta, &Want::new(&kind, None, false));
                    }
                }
            }
            // PM2: alert on an app that crashed for good or keeps crashing and restarting.
            if t - last_pm2 > 120 {
                last_pm2 = t;
                let meta = store::meta(&st, &id);
                if let Some(found) = crate::pm2::poll(&id, &c).await {
                    let mut live: Vec<String> = Vec::new();
                    for (name, fire) in crate::pm2::alerts(&found) {
                        let kind = format!("pm2:{name}");
                        live.push(kind.clone());
                        let hold = fire.is_some();
                        set_alert(&app, &st, &id, &meta, &Want::new(&kind, fire, hold));
                    }
                    // a deleted app ends its alert
                    let stale: Vec<String> = alert_map().lock().unwrap().values().filter(|a| a.conn == id && a.kind.starts_with("pm2:") && !live.contains(&a.kind)).map(|a| a.kind.clone()).collect();
                    for kind in stale {
                        set_alert(&app, &st, &id, &meta, &Want::new(&kind, None, false));
                    }
                }
            }
            // Kubernetes: alert on a node that is not ready and on pods that crash or cannot start.
            if t - last_kube > 180 {
                last_kube = t;
                let meta = store::meta(&st, &id);
                if let Some(found) = crate::kube::poll(&id, &c).await {
                    let mut live: Vec<String> = Vec::new();
                    for f in &found {
                        live.push(f.kind.clone());
                        set_alert(&app, &st, &id, &meta, &Want::new(&f.kind, Some((f.text.clone(), f.sev)), true));
                    }
                    let stale: Vec<String> = alert_map().lock().unwrap().values().filter(|a| a.conn == id && a.kind.starts_with("kube:") && !live.contains(&a.kind)).map(|a| a.kind.clone()).collect();
                    for kind in stale {
                        set_alert(&app, &st, &id, &meta, &Want::new(&kind, None, false));
                    }
                }
            }
            // Backups: alert when the last run of a job failed, or a scheduled one has stopped running.
            if t - last_backup > 600 {
                last_backup = t;
                let jobs = crate::backups::jobs_of(&st.store, &key);
                let meta = store::meta(&st, &id);
                let statuses = crate::backups::read_statuses(&c, &jobs).await;
                for j in &jobs {
                    let status = statuses.as_ref().and_then(|m| m.get(&j.id)).and_then(|x| x.0.as_ref());
                    if statuses.is_some() {
                        let (fire, hold) = crate::backups::want_for(j, status, t);
                        set_alert(&app, &st, &id, &meta, &Want::new(&format!("backup:{}", j.id), fire, hold));
                    }
                }
                // a deleted job stops alerting
                let stale: Vec<String> = alert_map().lock().unwrap().values().filter(|a| a.conn == id && a.kind.starts_with("backup:") && !jobs.iter().any(|j| a.kind == format!("backup:{}", j.id))).map(|a| a.kind.clone()).collect();
                for kind in stale {
                    set_alert(&app, &st, &id, &meta, &Want::new(&kind, None, false));
                }
            }
            // Old history and activity files are trimmed in the background, not just at start-up.
            if t - last_prune > 6 * 3600 {
                last_prune = t;
                let store = st.store.clone();
                tauri::async_runtime::spawn_blocking(move || store.prune());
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
        for path in ["/proc/example.log", "/dev/example.log", "/var/../x.log", "/tmp/a\nb.log", "//tmp/a.log"] {
            assert!(!supported_log_file(path));
        }
        let custom = log_script(&LogQ { file: "/srv/site logs/app.log".into(), ..Default::default() }).unwrap();
        assert!(custom.contains("readlink /proc/self/fd/3") && custom.contains("<&3"));
    }

    /// `n` samples a few minutes apart, the disk climbing by `per_day` percent a day from `start`.
    fn climbing(n: usize, step_secs: i64, start: f64, per_day: f64) -> Vec<(i64, f64)> {
        (0..n).map(|i| (1_000_000 + i as i64 * step_secs, start + per_day * (i as i64 * step_secs) as f64 / 86_400.0)).collect()
    }

    #[test]
    fn a_filling_disk_gets_a_forecast() {
        // 60% now, gaining 5% a day: 40% left, so about 8 days
        let pts = climbing(288, 300, 59.0, 5.0);
        let left = disk_days_left(&pts).unwrap();
        assert!((left - 8.0).abs() < 1.0, "got {left}");
    }

    #[test]
    fn flat_shrinking_or_thin_data_gives_no_forecast() {
        assert!(disk_days_left(&climbing(288, 300, 60.0, 0.0)).is_none());
        assert!(disk_days_left(&climbing(288, 300, 80.0, -3.0)).is_none());
        assert!(disk_days_left(&climbing(288, 300, 60.0, 0.05)).is_none()); // too slow to matter
        assert!(disk_days_left(&climbing(10, 300, 60.0, 5.0)).is_none()); // too few samples
        assert!(disk_days_left(&climbing(30, 60, 60.0, 5.0)).is_none()); // under six hours of data
        assert!(disk_days_left(&[]).is_none());
    }

    #[test]
    fn failed_logins_alert_with_hysteresis() {
        let (fire, hold) = login_want(10, 50);
        assert!(fire.is_none() && !hold);
        let (fire, _) = login_want(50, 50);
        assert_eq!(fire.unwrap().1, "warn");
        let (fire, _) = login_want(200, 50);
        assert_eq!(fire.unwrap().1, "crit");
        // fell to 40: no new alert, but an existing one is kept until the count is clearly lower
        let (fire, hold) = login_want(40, 50);
        assert!(fire.is_none() && hold);
    }

    #[test]
    fn rules_override_only_what_they_set() {
        let p = Prefs::default();
        let r = Rules { disk_pct: Some(75), watch: vec!["nginx".into()], ..Default::default() };
        let e = effective(&p, &r);
        assert_eq!((e.disk_pct, e.mem_pct), (75, p.mem_pct));
        assert_eq!(effective(&p, &Rules::default()), p);
    }

    #[test]
    fn rules_are_validated_and_tidied() {
        let r = clean_rules(Rules { disk_pct: Some(10), load_per_cpu: Some(f64::NAN), watch: vec![" nginx ".into(), "nginx".into(), "".into(), "php8.3-fpm".into()], ..Default::default() }).unwrap();
        assert_eq!(r.watch, ["nginx", "php8.3-fpm"]);
        assert_eq!(r.disk_pct, Some(50));
        assert_eq!(r.load_per_cpu, None);
        assert!(clean_rules(Rules { watch: vec!["x; rm -rf /".into()], ..Default::default() }).is_err());
        assert!(clean_rules(Rules { watch: (0..21).map(|i| format!("svc{i}")).collect(), ..Default::default() }).is_err());
    }

    #[test]
    fn watch_script_quotes_and_skips_bad_names() {
        assert_eq!(watch_script(&[]), "");
        let s = watch_script(&["nginx".into(), "evil'; id".into(), "redis".into()]);
        assert!(s.contains("for u in 'nginx' 'redis';"));
        assert!(!s.contains("evil"));
    }

    #[test]
    fn sample_reads_pending_restart_and_watched_services() {
        let out = "@@stat\ncpu  100 0 50 800 50 0 0 0 0 0\n@@reboot\n259200\n@@watch\nnginx active\nredis inactive\n";
        let a = parse_sample(out).unwrap();
        assert_eq!(a.reboot_age, Some(259_200));
        assert_eq!(a.watch, [("nginx".to_string(), "active".to_string()), ("redis".to_string(), "inactive".to_string())]);
        let none = parse_sample("@@stat\ncpu  100 0 50 800 50 0 0 0 0 0\n@@reboot\n").unwrap();
        assert_eq!(none.reboot_age, None);
    }

    #[test]
    fn history_survives_a_restart_and_respects_the_setting() {
        let dir = std::env::temp_dir().join(format!("edgepane-hist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Store::new(&dir, &dir);
        let key = "tester@hist-test_22";
        let t = now();
        hist_push(&store, key, json!({ "t": t - 120, "cpu": 10.0, "disk": 41.0 }), 7);
        hist_push(&store, key, json!({ "t": t - 60, "cpu": 20.0, "disk": 42.0 }), 7);
        // with history off, a sample is remembered for this run only and never written
        hist_push(&store, key, json!({ "t": t, "cpu": 30.0, "disk": 43.0 }), 0);
        let on_disk = hist_read(&store, key, t - 3600);
        assert_eq!(on_disk.len(), 2);
        assert_eq!(on_disk[1]["disk"], 42.0);
        assert_eq!(hist_disk(&store, key, t - 3600).len(), 3);
        // a new run starts with an empty memory and picks the saved samples up again
        hist().lock().unwrap().remove(key);
        hist_ensure(&store, key);
        assert_eq!(hist().lock().unwrap().get(key).unwrap().len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_reject_traversal() {
        assert!(safe_key("root@host_22"));
        assert!(!safe_key("../x") && !safe_key("a/b") && !safe_key(""));
    }
}
