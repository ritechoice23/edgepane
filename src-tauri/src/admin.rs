//! Server administration: power, cron, package updates and repositories.

use base64::Engine;
use serde::Serialize;
use tauri::{AppHandle, State};

use crate::commands::{conn, safe_name, AppState, Res};
use crate::manage::{apply_changes, Change, Style};
use crate::ssh::{sq, Conn};

const PM_SCRIPT: &str = "for p in apt-get dnf yum pacman apk zypper; do command -v $p >/dev/null 2>&1 && { echo $p; break; }; done";

pub(crate) async fn detect_pm(c: &Conn) -> Res<String> {
    let pm = c.run_ok(PM_SCRIPT, false).await?.trim().to_string();
    if pm.is_empty() {
        Err("No supported package manager found (apt, dnf, yum, pacman, apk, zypper)".into())
    } else {
        Ok(pm)
    }
}

pub(crate) fn fail_text(o: &crate::ssh::ExecOut) -> String {
    let t = format!("{}{}", o.stdout, o.stderr);
    let t = t.trim();
    if t.is_empty() { format!("Command failed (exit {:?})", o.code) } else { t.to_string() }
}

// -------------------------------------------------------------------- power

#[tauri::command]
pub async fn power_action(state: State<'_, AppState>, id: String, action: String) -> Res<()> {
    let verb = match action.as_str() {
        "reboot" => "reboot",
        "poweroff" => "poweroff",
        _ => return Err("Unknown power action".into()),
    };
    let c = conn(&state, &id)?;
    // Detach so the SSH command returns before the machine goes down.
    let cmd = format!("nohup sh -c 'sleep 2; systemctl {verb} || {verb}' >/dev/null 2>&1 </dev/null &");
    let o = c.run(&cmd, true, None).await?;
    if o.code == Some(0) { Ok(()) } else { Err(fail_text(&o)) }
}


// --------------------------------------------------------------------- time

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeInfo {
    /// IANA zone name, or the short zone name when the server has no timedatectl
    zone: String,
    /// the server clock, seconds since 1970 (UTC)
    epoch: i64,
    /// UTC offset such as +0100
    offset: String,
    /// automatic time sync (NTP) is switched on
    ntp: bool,
    /// the clock is currently synchronised
    synced: bool,
    /// time zone and clock can be changed (systemd timedatectl)
    can_set: bool,
}

fn parse_time_info(out: &str) -> TimeInfo {
    let get = |k: &str| out.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("").trim().to_string();
    let yes = |k: &str| get(k) == "yes";
    let zone = if !get("Timezone").is_empty() { get("Timezone") } else { get("zone") };
    TimeInfo { zone, epoch: get("epoch").parse().unwrap_or(0), offset: get("offset"), ntp: yes("NTP"), synced: yes("NTPSynchronized"), can_set: get("tdc") == "1" }
}

#[tauri::command]
pub async fn time_info(state: State<'_, AppState>, id: String) -> Res<TimeInfo> {
    let c = conn(&state, &id)?;
    let script = "echo \"epoch=$(date +%s)\"; echo \"offset=$(date +%z)\"
if command -v timedatectl >/dev/null 2>&1 && timedatectl show -p Timezone >/dev/null 2>&1; then echo tdc=1; timedatectl show -p Timezone -p NTP -p NTPSynchronized 2>/dev/null; else echo \"zone=$(date +%Z)\"; fi";
    Ok(parse_time_info(&c.run_ok(script, false).await?))
}

#[tauri::command]
pub async fn time_zones(state: State<'_, AppState>, id: String) -> Res<Vec<String>> {
    let out = conn(&state, &id)?.run_ok("timedatectl list-timezones 2>/dev/null", false).await?;
    Ok(out.lines().map(str::trim).filter(|z| valid_zone(z)).map(String::from).collect())
}

/// An IANA zone name such as Africa/Lagos or America/Argentina/Buenos_Aires: letters, digits and _+-/ only.
fn valid_zone(z: &str) -> bool {
    !z.is_empty()
        && z.len() <= 64
        && !z.starts_with(|c: char| c == '-' || c == '/')
        && !z.contains("..")
        && z.chars().all(|c| c.is_ascii_alphanumeric() || "_+-/".contains(c))
}

/// "YYYY-MM-DD HH:MM:SS" with sane ranges; anything else is refused before it reaches a shell.
fn valid_datetime(t: &str) -> bool {
    let b = t.as_bytes();
    if b.len() != 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b' ' || b[13] != b':' || b[16] != b':' {
        return false;
    }
    let num = |a: usize, z: usize| t[a..z].chars().all(|c| c.is_ascii_digit()).then(|| t[a..z].parse::<u32>().unwrap_or(99));
    match (num(0, 4), num(5, 7), num(8, 10), num(11, 13), num(14, 16), num(17, 19)) {
        (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(s)) => (2000..=2099).contains(&y) && (1..=12).contains(&mo) && (1..=31).contains(&d) && h < 24 && mi < 60 && s < 60,
        _ => false,
    }
}

async fn timedatectl(c: &Conn, args: &str) -> Res<()> {
    let o = c.run(&format!("timedatectl {args}"), true, None).await?;
    if o.code == Some(0) { Ok(()) } else { Err(fail_text(&o)) }
}

#[tauri::command]
pub async fn time_set_zone(state: State<'_, AppState>, id: String, zone: String) -> Res<()> {
    if !valid_zone(&zone) {
        return Err("That is not a valid time zone name".into());
    }
    let c = conn(&state, &id)?;
    timedatectl(&c, &format!("set-timezone {}", sq(&zone))).await
}

#[tauri::command]
pub async fn time_set_ntp(state: State<'_, AppState>, id: String, enable: bool) -> Res<()> {
    let c = conn(&state, &id)?;
    timedatectl(&c, if enable { "set-ntp true" } else { "set-ntp false" }).await
}

/// Set the clock by hand. Automatic sync is switched off first, because the server would undo the change otherwise.
#[tauri::command]
pub async fn time_set_clock(state: State<'_, AppState>, id: String, datetime: String) -> Res<()> {
    if !valid_datetime(&datetime) {
        return Err("Enter the time as YYYY-MM-DD HH:MM:SS".into());
    }
    let c = conn(&state, &id)?;
    timedatectl(&c, "set-ntp false").await?;
    timedatectl(&c, &format!("set-time {}", sq(&datetime))).await
}

// --------------------------------------------------------------------- cron

fn scope_sudo(scope: &str) -> Res<bool> {
    match scope {
        "user" => Ok(false),
        "root" => Ok(true),
        _ => Err("Unknown crontab".into()),
    }
}

#[tauri::command]
pub async fn cron_read(state: State<'_, AppState>, id: String, scope: String) -> Res<String> {
    let sudo = scope_sudo(&scope)?;
    let c = conn(&state, &id)?;
    let o = c.run("crontab -l 2>&1", sudo, None).await?;
    if o.code == Some(0) {
        Ok(o.stdout)
    } else if o.stdout.contains("no crontab") {
        Ok(String::new())
    } else if o.stdout.contains("not found") {
        Err("cron is not installed on this server. Install it from Packages.".into())
    } else {
        Err(fail_text(&o))
    }
}

#[tauri::command]
pub async fn cron_write(state: State<'_, AppState>, id: String, scope: String, text: String) -> Res<()> {
    let sudo = scope_sudo(&scope)?;
    if text.len() > 200_000 || text.contains('\0') {
        return Err("Crontab is too large or invalid".into());
    }
    let mut text = text;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let c = conn(&state, &id)?;
    crate::store::capture(&state, &id, "cron", &scope, "crontab -l", sudo, "before edit").await;
    let o = c
        .run("crontab -l > \"$HOME/.edgepane-crontab.bak\" 2>/dev/null; crontab - 2>&1", sudo, Some(text.into_bytes()))
        .await?;
    if o.code == Some(0) { Ok(()) } else { Err(fail_text(&o)) }
}

#[derive(Serialize)]
pub struct Timer {
    unit: String,
    state: String,
    next: String,
    last: String,
    runs: String,
    desc: String,
}

#[derive(Serialize)]
pub struct CronInfo {
    service: Option<String>,
    service_state: String,
    service_enabled: String,
    timers: Vec<Timer>,
    system: Vec<String>,
}

#[tauri::command]
pub async fn cron_info(state: State<'_, AppState>, id: String) -> Res<CronInfo> {
    let c = conn(&state, &id)?;
    let script = r#"
for s in cron crond; do systemctl cat $s >/dev/null 2>&1 && { echo "@@SVC|$s|$(systemctl is-active $s 2>/dev/null)|$(systemctl is-enabled $s 2>/dev/null)"; break; }; done
for u in $(systemctl list-units --type=timer --all --no-legend --plain 2>/dev/null | awk '{print $1}'); do
  echo "@@TIMER|$u|$(systemctl is-active $u 2>/dev/null)|$(systemctl show -p NextElapseUSecRealtime --value $u 2>/dev/null)|$(systemctl show -p LastTriggerUSec --value $u 2>/dev/null)|$(systemctl show -p Unit --value $u 2>/dev/null)|$(systemctl show -p Description --value $u 2>/dev/null)"
done
for d in d hourly daily weekly monthly; do
  for f in /etc/cron.$d/*; do [ -f "$f" ] && echo "@@SYS|cron.$d/$(basename "$f")"; done
done
true
"#;
    let out = c.run_ok(script, false).await.unwrap_or_default();
    let mut info = CronInfo { service: None, service_state: String::new(), service_enabled: String::new(), timers: vec![], system: vec![] };
    for line in out.lines() {
        let p: Vec<&str> = line.split('|').collect();
        match p.first().copied() {
            Some("@@SVC") if p.len() >= 4 => {
                info.service = Some(p[1].into());
                info.service_state = p[2].into();
                info.service_enabled = p[3].into();
            }
            Some("@@TIMER") if p.len() >= 7 => info.timers.push(Timer {
                unit: p[1].into(),
                state: p[2].into(),
                next: p[3].into(),
                last: p[4].into(),
                runs: p[5].into(),
                desc: p[6..].join("|"),
            }),
            Some("@@SYS") if p.len() >= 2 => info.system.push(p[1].into()),
            _ => {}
        }
    }
    Ok(info)
}

#[tauri::command]
pub async fn cron_logs(state: State<'_, AppState>, id: String) -> Res<String> {
    let c = conn(&state, &id)?;
    let cmd = "journalctl -u cron -u crond -n 120 --no-pager -o short 2>&1 || grep -i cron /var/log/syslog 2>/dev/null | tail -120";
    let plain = c.run(cmd, false, None).await?;
    if plain.stdout.trim().is_empty() || plain.stdout.contains("not seeing messages") || plain.stdout.contains("No journal files") {
        let o = c.run(cmd, true, None).await?;
        if !o.stdout.trim().is_empty() {
            return Ok(o.stdout);
        }
    }
    Ok(plain.stdout)
}

// ------------------------------------------------------------------ updates

#[derive(Serialize, Debug, PartialEq)]
pub struct Upgradable {
    name: String,
    from: String,
    to: String,
    security: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pm: String,
    pub(crate) upgradable: Vec<Upgradable>,
    pub(crate) reboot_required: bool,
    checked_at: Option<u64>,
}

fn parse_apt(out: &str) -> Vec<Upgradable> {
    out.lines()
        .filter(|l| l.contains("[upgradable"))
        .filter_map(|l| {
            let (head, tail) = l.split_once(' ')?;
            let (name, suites) = head.split_once('/')?;
            let to = tail.split_whitespace().next()?.to_string();
            let from = l.split("from:").nth(1).map(|s| s.trim().trim_end_matches(']').trim().to_string()).unwrap_or_default();
            Some(Upgradable { name: name.into(), from, to, security: suites.contains("security") })
        })
        .collect()
}

fn parse_dnf(out: &str) -> Vec<Upgradable> {
    out.lines()
        .take_while(|l| !l.trim().is_empty() && !l.starts_with("Obsoleting"))
        .filter_map(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            if p.len() < 3 {
                return None;
            }
            Some(Upgradable { name: p[0].rsplit_once('.').map(|x| x.0).unwrap_or(p[0]).into(), from: String::new(), to: p[1].into(), security: false })
        })
        .collect()
}

fn parse_pacman(out: &str) -> Vec<Upgradable> {
    out.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            (p.len() >= 4).then(|| Upgradable { name: p[0].into(), from: p[1].into(), to: p[3].into(), security: false })
        })
        .collect()
}

fn parse_zypper(out: &str) -> Vec<Upgradable> {
    out.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split('|').map(str::trim).collect();
            (p.len() >= 6 && p[0] == "v").then(|| Upgradable { name: p[2].into(), from: p[3].into(), to: p[4].into(), security: false })
        })
        .collect()
}

fn parse_apk(out: &str) -> Vec<Upgradable> {
    out.lines()
        .filter_map(|l| {
            let (left, to) = l.split_once(" < ")?;
            let left = left.trim();
            let mut parts: Vec<&str> = left.rsplitn(3, '-').collect();
            parts.reverse();
            let name = if parts.len() == 3 { parts[0] } else { left };
            Some(Upgradable { name: name.into(), from: left.trim_start_matches(name).trim_start_matches('-').into(), to: to.trim().into(), security: false })
        })
        .collect()
}

#[tauri::command]
pub async fn updates_check(state: State<'_, AppState>, id: String) -> Res<UpdateInfo> {
    let c = conn(&state, &id)?;
    check_updates(&c).await
}

/// Which packages can be upgraded on this server (the fleet view and the Package Updates app both use this).
pub(crate) async fn check_updates(c: &Conn) -> Res<UpdateInfo> {
    let pm = detect_pm(c).await?;
    let list_cmd = match pm.as_str() {
        "apt-get" => "apt list --upgradable 2>/dev/null",
        "dnf" | "yum" => "{pm} check-update -q 2>/dev/null",
        "pacman" => "pacman -Qu 2>/dev/null",
        "apk" => "apk version -l '<' 2>/dev/null",
        _ => "zypper --quiet --non-interactive list-updates 2>/dev/null",
    }
    .replace("{pm}", &pm);
    // dnf exits 100 when updates exist, so the exit code is ignored on purpose.
    let o = c.run(&list_cmd, false, None).await?;
    let upgradable = match pm.as_str() {
        "apt-get" => parse_apt(&o.stdout),
        "dnf" | "yum" => parse_dnf(&o.stdout),
        "pacman" => parse_pacman(&o.stdout),
        "apk" => parse_apk(&o.stdout),
        _ => parse_zypper(&o.stdout),
    };
    let meta = c
        .run_ok(
            "[ -f /var/run/reboot-required ] && echo reboot=1 || echo reboot=0; stat -c 'checked=%Y' /var/lib/apt/lists /var/cache/dnf /var/lib/pacman/sync 2>/dev/null | sort | tail -1",
            false,
        )
        .await
        .unwrap_or_default();
    let reboot_required = meta.contains("reboot=1");
    let checked_at = meta.lines().find_map(|l| l.strip_prefix("checked=")).and_then(|v| v.trim().parse().ok());
    Ok(UpdateInfo { pm, upgradable, reboot_required, checked_at })
}

#[tauri::command]
pub async fn updates_run(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    job: String,
    action: String,
    packages: Option<Vec<String>>,
) -> Res<()> {
    let c = conn(&state, &id)?;
    let pm = detect_pm(&c).await?;
    let pk = packages.unwrap_or_default();
    if !pk.iter().all(|p| safe_name(p)) {
        return Err("Invalid package name".into());
    }
    let list = pk.iter().map(|p| sq(p)).collect::<Vec<_>>().join(" ");
    let apt = "export DEBIAN_FRONTEND=noninteractive; apt-get";
    let cmd = match (pm.as_str(), action.as_str()) {
        ("apt-get", "refresh") => format!("{apt} update"),
        ("apt-get", "upgrade") if !pk.is_empty() => format!("{apt} install -y --only-upgrade -o Dpkg::Options::=--force-confold {list}"),
        ("apt-get", "upgrade") => format!("{apt} -y -o Dpkg::Options::=--force-confold upgrade"),
        ("apt-get", "full") => format!("{apt} -y -o Dpkg::Options::=--force-confold dist-upgrade"),
        ("apt-get", "autoremove") => format!("{apt} -y autoremove"),
        ("apt-get", "clean") => format!("{apt} clean && echo 'Package cache cleared.'"),
        ("dnf" | "yum", "refresh") => format!("{pm} makecache"),
        ("dnf" | "yum", "upgrade" | "full") => format!("{pm} -y upgrade {list}"),
        ("dnf" | "yum", "autoremove") => format!("{pm} -y autoremove"),
        ("dnf" | "yum", "clean") => format!("{pm} clean all"),
        ("pacman", "refresh") => "pacman -Sy".into(),
        ("pacman", "upgrade" | "full") => "pacman -Syu --noconfirm".into(),
        ("pacman", "autoremove") => "orphans=$(pacman -Qdtq); [ -n \"$orphans\" ] && pacman -Rns --noconfirm $orphans || echo 'Nothing to remove.'".into(),
        ("pacman", "clean") => "pacman -Sc --noconfirm".into(),
        ("apk", "refresh") => "apk update".into(),
        ("apk", "upgrade" | "full") => "apk upgrade".into(),
        ("apk", "clean") => "apk cache clean".into(),
        ("zypper", "refresh") => "zypper --non-interactive refresh".into(),
        ("zypper", "upgrade") => "zypper --non-interactive update".into(),
        ("zypper", "full") => "zypper --non-interactive dist-upgrade".into(),
        ("zypper", "clean") => "zypper clean".into(),
        _ => return Err(format!("'{action}' is not available with {pm}")),
    };
    tokio::spawn(async move { c.run_job(&app, &job, &cmd, true).await });
    Ok(())
}

// ------------------------------------------------------------- repositories

#[derive(Serialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    id: String,
    file: String,
    kind: String,
    /// line number (list) or stanza / section index
    index: usize,
    name: String,
    uri: String,
    suite: String,
    components: String,
    enabled: bool,
    removable: bool,
    section: Option<String>,
}

#[derive(Serialize)]
pub struct Repos {
    pm: String,
    repos: Vec<Repo>,
}

fn host_of(uri: &str) -> String {
    uri.split("://").nth(1).unwrap_or(uri).split('/').next().unwrap_or(uri).to_string()
}

/// One `deb ...` line, possibly commented out with `# `. Returns (enabled, uri, suite, components).
fn parse_deb_line(line: &str) -> Option<(bool, String, String, String)> {
    let t = line.trim();
    let (enabled, body) = match t.strip_prefix('#') {
        Some(r) => (false, r.trim_start()),
        None => (true, t),
    };
    let body = body.strip_prefix("deb ")?.trim_start();
    let mut toks: Vec<&str> = body.split_whitespace().collect();
    if toks.first().map(|t| t.starts_with('[')).unwrap_or(false) {
        // drop [options ...] which may contain spaces
        let end = toks.iter().position(|t| t.ends_with(']'))?;
        toks.drain(..=end);
    }
    if toks.len() < 2 || !toks[0].contains("://") && !toks[0].starts_with("file:") {
        return None;
    }
    Some((enabled, toks[0].into(), toks[1].into(), toks[2..].join(" ")))
}

fn parse_repos(path: &str, text: &str) -> Vec<Repo> {
    let removable = path.contains("sources.list.d") || path.contains("yum.repos.d");
    let mut out = Vec::new();
    if path.ends_with(".list") {
        for (i, l) in text.lines().enumerate() {
            if let Some((enabled, uri, suite, components)) = parse_deb_line(l) {
                out.push(Repo {
                    id: format!("{path}:{i}"),
                    file: path.into(),
                    kind: "list".into(),
                    index: i,
                    name: host_of(&uri),
                    uri,
                    suite,
                    components,
                    enabled,
                    removable,
                    section: None,
                });
            }
        }
    } else if path.ends_with(".sources") {
        for (n, stanza) in text.split("\n\n").enumerate() {
            let get = |k: &str| {
                stanza
                    .lines()
                    .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix(':')))
                    .map(|v| v.trim().to_string())
                    .unwrap_or_default()
            };
            let uri = get("URIs");
            if uri.is_empty() {
                continue;
            }
            out.push(Repo {
                id: format!("{path}:{n}"),
                file: path.into(),
                kind: "sources".into(),
                index: n,
                name: host_of(uri.split_whitespace().next().unwrap_or(&uri)),
                uri,
                suite: get("Suites"),
                components: get("Components"),
                enabled: !get("Enabled").eq_ignore_ascii_case("no"),
                removable,
                section: None,
            });
        }
    } else if path.ends_with(".repo") {
        let mut cur: Option<Repo> = None;
        for l in text.lines() {
            let t = l.trim();
            if t.starts_with('[') && t.ends_with(']') {
                if let Some(r) = cur.take() {
                    out.push(r);
                }
                let sec = t[1..t.len() - 1].to_string();
                cur = Some(Repo {
                    id: format!("{path}:{sec}"),
                    file: path.into(),
                    kind: "repo".into(),
                    index: out.len(),
                    name: sec.clone(),
                    enabled: true,
                    removable,
                    section: Some(sec),
                    ..Default::default()
                });
            } else if let (Some(r), Some((k, v))) = (cur.as_mut(), t.split_once('=')) {
                let (k, v) = (k.trim(), v.trim());
                match k {
                    "name" => r.suite = v.to_string(),
                    "baseurl" | "metalink" | "mirrorlist" if r.uri.is_empty() => r.uri = v.split_whitespace().next().unwrap_or(v).to_string(),
                    "enabled" => r.enabled = v != "0",
                    _ => {}
                }
            }
        }
        if let Some(r) = cur.take() {
            out.push(r);
        }
        for r in &mut out {
            r.components = String::new();
            if r.uri.is_empty() {
                r.uri = "(from mirror list)".into();
            }
        }
    }
    out
}

fn repo_file_ok(path: &str) -> bool {
    let ok_name = |n: &str, ext: &str| n.ends_with(ext) && n.len() > ext.len() && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c));
    if path == "/etc/apt/sources.list" {
        return true;
    }
    for (dir, exts) in [("/etc/apt/sources.list.d/", &[".list", ".sources"][..]), ("/etc/yum.repos.d/", &[".repo"][..])] {
        if let Some(n) = path.strip_prefix(dir) {
            return !n.contains('/') && exts.iter().any(|e| ok_name(n, e));
        }
    }
    false
}

#[tauri::command]
pub async fn repos_list(state: State<'_, AppState>, id: String) -> Res<Repos> {
    let c = conn(&state, &id)?;
    list_repos(&c).await
}

async fn list_repos(c: &Conn) -> Res<Repos> {
    let pm = detect_pm(c).await?;
    let globs = match pm.as_str() {
        "apt-get" => "/etc/apt/sources.list /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources",
        "dnf" | "yum" => "/etc/yum.repos.d/*.repo",
        _ => return Ok(Repos { pm, repos: vec![] }),
    };
    let script = format!("for f in {globs}; do [ -f \"$f\" ] && {{ echo \"@@FILE $f\"; cat \"$f\"; }}; done; true");
    let out = c.run_ok(&script, false).await.unwrap_or_default();
    let mut repos = Vec::new();
    let mut cur: Option<(String, String)> = None;
    let flush = |cur: &mut Option<(String, String)>, repos: &mut Vec<Repo>| {
        if let Some((p, t)) = cur.take() {
            repos.extend(parse_repos(&p, &t));
        }
    };
    for line in out.split('\n') {
        if let Some(p) = line.strip_prefix("@@FILE ") {
            flush(&mut cur, &mut repos);
            cur = Some((p.trim().to_string(), String::new()));
        } else if let Some((_, t)) = cur.as_mut() {
            t.push_str(line);
            t.push('\n');
        }
    }
    flush(&mut cur, &mut repos);
    Ok(Repos { pm, repos })
}

async fn read_file(c: &Conn, path: &str) -> Res<String> {
    let o = c.run(&format!("cat -- {}", sq(path)), false, None).await?;
    if o.code == Some(0) {
        return Ok(o.stdout);
    }
    let o = c.run(&format!("cat -- {}", sq(path)), true, None).await?;
    if o.code == Some(0) { Ok(o.stdout) } else { Err(fail_text(&o)) }
}

fn toggle_deb_line(text: &str, line: usize, enable: bool) -> Res<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let l = lines.get(line).ok_or("That repository entry has changed. Reload the list.")?;
    parse_deb_line(l).ok_or("That repository entry has changed. Reload the list.")?;
    let t = l.trim_start();
    lines[line] = if enable { t.trim_start_matches('#').trim_start().to_string() } else if t.starts_with('#') { l.clone() } else { format!("# {t}") };
    Ok(lines.join("\n") + "\n")
}

fn toggle_sources(text: &str, stanza: usize, enable: bool) -> Res<String> {
    let mut stanzas: Vec<String> = text.split("\n\n").map(str::to_string).collect();
    let s = stanzas.get_mut(stanza).ok_or("That repository entry has changed. Reload the list.")?;
    let val = if enable { "yes" } else { "no" };
    let mut lines: Vec<String> = s.lines().map(str::to_string).collect();
    match lines.iter().position(|l| l.starts_with("Enabled:")) {
        Some(i) => lines[i] = format!("Enabled: {val}"),
        None => lines.push(format!("Enabled: {val}")),
    }
    *s = lines.join("\n");
    Ok(stanzas.join("\n\n").trim_end().to_string() + "\n")
}

#[tauri::command]
pub async fn repo_toggle(
    state: State<'_, AppState>,
    id: String,
    file: String,
    kind: String,
    index: usize,
    section: Option<String>,
    enable: bool,
) -> Res<()> {
    let c = conn(&state, &id)?;
    toggle_repo(&c, &file, &kind, index, section, enable).await
}

async fn toggle_repo(c: &Conn, file: &str, kind: &str, index: usize, section: Option<String>, enable: bool) -> Res<()> {
    if !repo_file_ok(file) {
        return Err("Not a repository file".into());
    }
    let text = read_file(c, file).await?;
    let updated = match kind {
        "list" => toggle_deb_line(&text, index, enable)?,
        "sources" => toggle_sources(&text, index, enable)?,
        "repo" => {
            let sec = section.ok_or("Missing repository id")?;
            let ch = Change { key: "enabled".into(), value: if enable { "1".into() } else { "0".into() }, section: Some(sec) };
            apply_changes(&text, Style::Eq, &[ch])?
        }
        _ => return Err("Unknown repository type".into()),
    };
    write_repo_file(c, file, updated).await
}

/// Replace a repository file, keeping the previous version next to it as `.edgepane-bak`.
async fn write_repo_file(c: &Conn, file: &str, text: String) -> Res<()> {
    let o = c.run(&format!("cp -p -- {f} {f}.edgepane-bak && cat > {f}", f = sq(file)), true, Some(text.into_bytes())).await?;
    if o.code == Some(0) { Ok(()) } else { Err(fail_text(&o)) }
}

const STALE: &str = "That repository entry has changed. Reload the list.";
const MAX_ENTRY: usize = 8 * 1024;

/// The `[name]` of an rpm repo section header line.
fn section_header(line: &str) -> Option<&str> {
    let t = line.trim();
    t.strip_prefix('[')?.strip_suffix(']')
}

/// Line range of one `[section]` in a .repo file: its header up to (not including) the next header.
fn section_range(lines: &[&str], name: &str) -> Option<std::ops::Range<usize>> {
    let start = lines.iter().position(|l| section_header(l) == Some(name))?;
    let end = lines[start + 1..].iter().position(|l| section_header(l).is_some()).map(|n| start + 1 + n).unwrap_or(lines.len());
    Some(start..end)
}

/// The exact text of one repository entry: a line (apt .list), a stanza (.sources) or a section (.repo).
fn entry_text(kind: &str, text: &str, index: usize, section: Option<&str>) -> Res<String> {
    match kind {
        "list" => {
            let l = text.lines().nth(index).filter(|l| parse_deb_line(l).is_some()).ok_or(STALE)?;
            Ok(l.trim().to_string())
        }
        "sources" => text.split("\n\n").nth(index).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).ok_or_else(|| STALE.into()),
        "repo" => {
            let lines: Vec<&str> = text.lines().collect();
            let r = section_range(&lines, section.ok_or("Missing repository id")?).ok_or(STALE)?;
            Ok(lines[r].join("\n").trim_end().to_string())
        }
        _ => Err("Unknown repository type".into()),
    }
}

/// `text` with one repository entry replaced by `new`, after checking `new` is still exactly one entry of the same kind.
fn replace_entry(kind: &str, text: &str, index: usize, section: Option<&str>, new: &str) -> Res<String> {
    let new = new.trim();
    if new.is_empty() || new.len() > MAX_ENTRY || new.contains('\0') {
        return Err("The entry is empty or too long".into());
    }
    let new = new.replace("\r\n", "\n");
    match kind {
        "list" => {
            if new.contains('\n') || parse_deb_line(&new).is_none() {
                return Err("A repository line is a single line such as: deb https://example.com/apt stable main".into());
            }
            let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
            lines.get(index).filter(|l| parse_deb_line(l).is_some()).ok_or(STALE)?;
            lines[index] = new;
            Ok(lines.join("\n") + "\n")
        }
        "sources" => {
            if new.lines().any(|l| l.trim().is_empty()) || parse_repos("/etc/apt/sources.list.d/x.sources", &new).len() != 1 {
                return Err("A .sources entry needs a URIs: line, and it cannot contain blank lines".into());
            }
            let mut stanzas: Vec<String> = text.split("\n\n").map(str::to_string).collect();
            let s = stanzas.get_mut(index).filter(|s| !s.trim().is_empty()).ok_or(STALE)?;
            *s = new;
            Ok(stanzas.join("\n\n").trim_end().to_string() + "\n")
        }
        "repo" => {
            let name = section.ok_or("Missing repository id")?;
            let parsed = parse_repos("/etc/yum.repos.d/x.repo", &new);
            let one = match parsed.as_slice() {
                [r] if section_header(new.lines().next().unwrap_or("")).is_some() => r,
                _ => return Err("A .repo entry is one [section] followed by its settings".into()),
            };
            let lines: Vec<&str> = text.lines().collect();
            let r = section_range(&lines, name).ok_or(STALE)?;
            let others: Vec<&str> = lines[..r.start].iter().chain(&lines[r.end..]).copied().collect();
            if one.name != name && others.iter().any(|l| section_header(l) == Some(one.name.as_str())) {
                return Err(format!("This file already has a repository called [{}]", one.name));
            }
            let mut out: Vec<String> = lines[..r.start].iter().map(|l| l.to_string()).collect();
            out.extend(new.lines().map(str::to_string));
            // keep a blank line before whatever follows
            if r.end < lines.len() {
                out.push(String::new());
            }
            out.extend(lines[r.end..].iter().skip_while(|l| l.trim().is_empty()).map(|l| l.to_string()));
            Ok(out.join("\n") + "\n")
        }
        _ => Err("Unknown repository type".into()),
    }
}

#[tauri::command]
pub async fn repo_entry_get(state: State<'_, AppState>, id: String, file: String, kind: String, index: usize, section: Option<String>) -> Res<String> {
    if !repo_file_ok(&file) {
        return Err("Not a repository file".into());
    }
    let c = conn(&state, &id)?;
    entry_text(&kind, &read_file(&c, &file).await?, index, section.as_deref())
}

#[tauri::command]
pub async fn repo_entry_save(state: State<'_, AppState>, id: String, file: String, kind: String, index: usize, section: Option<String>, text: String) -> Res<()> {
    if !repo_file_ok(&file) {
        return Err("Not a repository file".into());
    }
    let c = conn(&state, &id)?;
    let current = read_file(&c, &file).await?;
    let updated = replace_entry(&kind, &current, index, section.as_deref(), &text)?;
    write_repo_file(&c, &file, updated).await
}

pub(crate) fn same_repo_uri(entry: &str, wanted: &str) -> bool {
    let norm = |u: &str| u.trim().trim_end_matches('/').to_ascii_lowercase();
    let wanted = norm(wanted);
    !wanted.is_empty() && entry.split_whitespace().any(|u| norm(u) == wanted)
}

/// Switch off every enabled entry whose address is `uri` (the one apt complained about). Returns the files changed.
/// Entries are only commented out / flagged, never deleted, and `repo_toggle` keeps a `.edgepane-bak` copy.
pub(crate) async fn disable_repos_for(c: &Conn, uri: &str) -> Res<Vec<String>> {
    let found = list_repos(c).await?;
    let mut changed: Vec<String> = Vec::new();
    for r in found.repos.iter().filter(|r| r.enabled && same_repo_uri(&r.uri, uri)) {
        toggle_repo(c, &r.file, &r.kind, r.index, r.section.clone(), false).await?;
        if !changed.contains(&r.file) {
            changed.push(r.file.clone());
        }
    }
    if changed.is_empty() {
        return Err(format!("{uri} is not an enabled entry in this server's repository files, so there is nothing to turn off here."));
    }
    Ok(changed)
}

#[tauri::command]
pub async fn repo_add(app: AppHandle, state: State<'_, AppState>, id: String, job: String, spec: String) -> Res<()> {
    let spec = spec.trim().to_string();
    let c = conn(&state, &id)?;
    if detect_pm(&c).await? != "apt-get" {
        return Err("Adding repositories from here is supported on Debian and Ubuntu servers".into());
    }
    let cmd = if let Some(ppa) = spec.strip_prefix("ppa:") {
        let ok = ppa.split('/').count() == 2 && ppa.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c));
        if !ok {
            return Err("A PPA looks like ppa:owner/name".into());
        }
        format!(
            "export DEBIAN_FRONTEND=noninteractive; command -v add-apt-repository >/dev/null || apt-get install -y software-properties-common; add-apt-repository -y {} && apt-get update",
            sq(&spec)
        )
    } else if spec.starts_with("deb ") && !spec.contains(['\n', '\r', '\0']) && parse_deb_line(&spec).is_some() {
        let slug: String = spec.chars().filter(|c| c.is_ascii_alphanumeric()).take(24).collect();
        let b64 = base64::engine::general_purpose::STANDARD.encode(format!("{spec}\n"));
        format!(
            "export DEBIAN_FRONTEND=noninteractive; echo {} | base64 -d > /etc/apt/sources.list.d/edgepane-{slug}.list && echo 'Added.' && apt-get update",
            sq(&b64)
        )
    } else {
        return Err("Enter a PPA (ppa:owner/name) or a full line starting with 'deb http…'".into());
    };
    tokio::spawn(async move { c.run_job(&app, &job, &cmd, true).await });
    Ok(())
}

#[tauri::command]
pub async fn repo_remove(state: State<'_, AppState>, id: String, file: String) -> Res<()> {
    if !repo_file_ok(&file) || file == "/etc/apt/sources.list" {
        return Err("This file cannot be removed from here".into());
    }
    let c = conn(&state, &id)?;
    let o = c.run(&format!("mkdir -p /root/.edgepane-removed 2>/dev/null; cp -p -- {f} /root/.edgepane-removed/ 2>/dev/null; rm -f -- {f}", f = sq(&file)), true, None).await?;
    if o.code == Some(0) { Ok(()) } else { Err(fail_text(&o)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apt_upgradable() {
        let o = "Listing...\nopenssl/jammy-updates,jammy-security 3.0.2-0ubuntu1.18 amd64 [upgradable from: 3.0.2-0ubuntu1.15]\nhtop/jammy 3.2.1-1 amd64 [upgradable from: 3.0.5-7build2]\n";
        let u = parse_apt(o);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].name, "openssl");
        assert!(u[0].security);
        assert_eq!(u[0].from, "3.0.2-0ubuntu1.15");
        assert_eq!(u[1].to, "3.2.1-1");
        assert!(!u[1].security);
    }

    #[test]
    fn dnf_and_pacman() {
        let d = parse_dnf("\nkernel.x86_64   5.14.0-1   baseos\nbash.x86_64  5.1.8-9  baseos\n\nObsoleting Packages\nfoo.x86_64 1 2\n");
        assert_eq!(d.len(), 0, "leading blank line ends the list");
        let d = parse_dnf("kernel.x86_64   5.14.0-1   baseos\nbash.x86_64  5.1.8-9  baseos\n\nObsoleting Packages\nfoo.x86_64 1 2\n");
        assert_eq!(d.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(), vec!["kernel", "bash"]);
        let p = parse_pacman("linux 6.1.1-1 -> 6.1.2-1\n");
        assert_eq!(p[0].to, "6.1.2-1");
    }

    #[test]
    fn deb_lines() {
        assert_eq!(parse_deb_line("deb http://archive.ubuntu.com/ubuntu jammy main universe"), Some((true, "http://archive.ubuntu.com/ubuntu".into(), "jammy".into(), "main universe".into())));
        let r = parse_deb_line("# deb [arch=amd64 signed-by=/x.gpg] https://dl.example.com/apt stable main").unwrap();
        assert!(!r.0);
        assert_eq!(r.1, "https://dl.example.com/apt");
        assert!(parse_deb_line("# this is just a comment").is_none());
        assert!(parse_deb_line("deb-src http://x y z").is_none());
    }

    #[test]
    fn toggling() {
        let t = "deb http://a.com/x y main\n# deb http://b.com/x y main\n";
        let off = toggle_deb_line(t, 0, false).unwrap();
        assert!(off.starts_with("# deb http://a.com/x y main\n"));
        let on = toggle_deb_line(t, 1, true).unwrap();
        assert!(on.ends_with("deb http://b.com/x y main\n"));
        assert!(toggle_deb_line("# plain\n", 0, true).is_err());
        let s = "Types: deb\nURIs: https://a.com\nSuites: x\n\nTypes: deb\nURIs: https://b.com\nSuites: y\nEnabled: no\n";
        let r = parse_repos("/etc/apt/sources.list.d/z.sources", s);
        assert_eq!(r.len(), 2);
        assert!(r[0].enabled && !r[1].enabled);
        let t2 = toggle_sources(s, 1, true).unwrap();
        assert!(t2.contains("Enabled: yes"));
    }

    #[test]
    fn rpm_repo_files() {
        let t = "[epel]\nname=Extra Packages\nmetalink=https://mirrors.fedoraproject.org/metalink?repo=epel\nenabled=0\n\n[baseos]\nname=BaseOS\nbaseurl=https://x.com/os\nenabled=1\n";
        let r = parse_repos("/etc/yum.repos.d/epel.repo", t);
        assert_eq!(r.len(), 2);
        assert!(!r[0].enabled);
        assert_eq!(r[1].uri, "https://x.com/os");
        let ch = Change { key: "enabled".into(), value: "1".into(), section: Some("epel".into()) };
        assert!(apply_changes(t, Style::Eq, &[ch]).unwrap().contains("[epel]\nname=Extra Packages\nmetalink=https://mirrors.fedoraproject.org/metalink?repo=epel\nenabled = 1\n"));
    }

    #[test]
    fn editing_a_list_line() {
        let t = "# comment\ndeb http://a.com/x y main\n# deb http://b.com/x y main\n";
        assert_eq!(entry_text("list", t, 1, None).unwrap(), "deb http://a.com/x y main");
        assert_eq!(entry_text("list", t, 2, None).unwrap(), "# deb http://b.com/x y main");
        assert!(entry_text("list", t, 0, None).is_err(), "a plain comment is not an entry");
        let n = replace_entry("list", t, 1, None, "deb [signed-by=/k.gpg] https://a.com/x y main universe").unwrap();
        assert_eq!(n, "# comment\ndeb [signed-by=/k.gpg] https://a.com/x y main universe\n# deb http://b.com/x y main\n");
        assert!(replace_entry("list", t, 1, None, "deb http://a.com/x y main\nrm -rf /").is_err());
        assert!(replace_entry("list", t, 1, None, "not a repository").is_err());
        assert!(replace_entry("list", t, 0, None, "deb http://a.com/x y main").is_err());
        assert!(replace_entry("list", t, 9, None, "deb http://a.com/x y main").is_err());
    }

    #[test]
    fn editing_a_sources_stanza() {
        let s = "Types: deb\nURIs: https://a.com\nSuites: x\n\nTypes: deb\nURIs: https://b.com\nSuites: y\nEnabled: no\n";
        assert_eq!(entry_text("sources", s, 1, None).unwrap(), "Types: deb\nURIs: https://b.com\nSuites: y\nEnabled: no");
        let n = replace_entry("sources", s, 0, None, "Types: deb\nURIs: https://c.com\nSuites: z\nComponents: main").unwrap();
        assert!(n.starts_with("Types: deb\nURIs: https://c.com\nSuites: z\nComponents: main\n\nTypes: deb\nURIs: https://b.com"), "{n}");
        assert!(n.ends_with("Enabled: no\n"));
        assert!(replace_entry("sources", s, 0, None, "Types: deb\nSuites: z").is_err(), "needs URIs");
        assert!(replace_entry("sources", s, 0, None, "Types: deb\nURIs: https://c.com\n\nTypes: deb\nURIs: https://d.com").is_err(), "one stanza only");
    }

    #[test]
    fn editing_an_rpm_section() {
        let t = "[epel]\nname=Extra\nbaseurl=https://x.com/epel\nenabled=1\n\n[baseos]\nname=BaseOS\nbaseurl=https://x.com/os\n";
        assert_eq!(entry_text("repo", t, 0, Some("epel")).unwrap(), "[epel]\nname=Extra\nbaseurl=https://x.com/epel\nenabled=1");
        assert_eq!(entry_text("repo", t, 0, Some("baseos")).unwrap(), "[baseos]\nname=BaseOS\nbaseurl=https://x.com/os");
        let n = replace_entry("repo", t, 0, Some("epel"), "[epel]\nname=Extra\nbaseurl=https://mirror.example.com/epel\nenabled=0\ngpgcheck=1").unwrap();
        assert_eq!(n, "[epel]\nname=Extra\nbaseurl=https://mirror.example.com/epel\nenabled=0\ngpgcheck=1\n\n[baseos]\nname=BaseOS\nbaseurl=https://x.com/os\n");
        // the last section, and a rename
        let n = replace_entry("repo", t, 0, Some("baseos"), "[base]\nbaseurl=https://y.com").unwrap();
        assert!(n.ends_with("\n\n[base]\nbaseurl=https://y.com\n"), "{n}");
        assert!(replace_entry("repo", t, 0, Some("epel"), "[baseos]\nbaseurl=https://y.com").is_err(), "name already used");
        assert!(replace_entry("repo", t, 0, Some("epel"), "[a]\nbaseurl=x\n[b]\nbaseurl=y").is_err(), "one section only");
        assert!(replace_entry("repo", t, 0, Some("epel"), "baseurl=https://y.com").is_err(), "needs a header");
        assert!(replace_entry("repo", t, 0, Some("gone"), "[gone]\nbaseurl=x").is_err());
        assert!(replace_entry("list", t, 0, None, &"x".repeat(MAX_ENTRY + 1)).is_err());
    }

    #[test]
    fn repo_paths_are_restricted() {
        assert!(repo_file_ok("/etc/apt/sources.list.d/docker.list"));
        assert!(repo_file_ok("/etc/yum.repos.d/epel.repo"));
        assert!(!repo_file_ok("/etc/passwd"));
        assert!(!repo_file_ok("/etc/apt/sources.list.d/../../passwd"));
        assert!(!repo_file_ok("/etc/apt/sources.list.d/a/b.list"));
    }
}

#[cfg(test)]
mod time_tests {
    use super::*;

    #[test]
    fn zone_and_datetime_validation() {
        assert!(valid_zone("Africa/Lagos") && valid_zone("America/Argentina/Buenos_Aires") && valid_zone("Etc/GMT+1"));
        assert!(!valid_zone("") && !valid_zone("../etc/passwd") && !valid_zone("-rf") && !valid_zone("UTC; reboot") && !valid_zone("/etc"));
        assert!(valid_datetime("2026-12-09 14:30:05"));
        for bad in ["2026-12-09T14:30:05", "2026-13-09 14:30:05", "2026-12-09 24:00:00", "1999-01-01 00:00:00", "2026-12-09 14:30:05; reboot", "2026-12-09 14:30", ""] {
            assert!(!valid_datetime(bad), "{bad}");
        }
    }

    #[test]
    fn parses_timedatectl_output() {
        let t = parse_time_info("epoch=1780000000\noffset=+0100\ntdc=1\nTimezone=Africa/Lagos\nNTP=yes\nNTPSynchronized=no\n");
        assert_eq!((t.zone.as_str(), t.epoch, t.offset.as_str(), t.ntp, t.synced, t.can_set), ("Africa/Lagos", 1780000000, "+0100", true, false, true));
        let t = parse_time_info("epoch=5\noffset=+0000\nzone=UTC\n");
        assert!(!t.can_set && t.zone == "UTC");
    }
}
