use super::*;

// Fail2ban: see what it is doing, ban and unban addresses, keep an allow list, tune each jail, and read its log.
// Settings are saved to one small file per jail in /etc/fail2ban/jail.d (never to jail.conf, which package upgrades
// own) and applied to the running service at once.

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct F2bJail {
    name: String,
    currently_failed: u32,
    total_failed: u32,
    currently_banned: u32,
    total_banned: u32,
    banned: Vec<String>,
    /// the log files or journal the jail watches
    source: String,
    /// seconds; -1 is forever
    ban_time: i64,
    find_time: i64,
    max_retry: u32,
    /// addresses that are never banned (loopback is always included)
    ignore: Vec<String>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct F2bStatus {
    installed: bool,
    running: bool,
    /// starts when the server boots
    boot: bool,
    version: String,
    pm: String,
    /// the address this connection comes from, as the server sees it (never ban or lock out this one)
    my_ip: String,
    jails: Vec<F2bJail>,
    /// every jail defined in the configuration (active or not)
    available: Vec<String>,
}

const F2B_SCRIPT: &str = r#"
for p in apt-get dnf yum pacman apk zypper; do command -v $p >/dev/null 2>&1 && { echo "@@PM|$p"; break; }; done
if ! command -v fail2ban-client >/dev/null 2>&1; then echo "@@MISSING"; exit 0; fi
echo "@@VERSION|$(fail2ban-client --version 2>/dev/null | head -n1)"
echo "@@BOOT|$(systemctl is-enabled fail2ban 2>/dev/null)"
if fail2ban-client ping >/dev/null 2>&1; then
  echo "@@RUNNING"
  for j in $(fail2ban-client status 2>/dev/null | sed -n 's/.*Jail list:[[:space:]]*//p' | tr -d ','); do
    echo "@@JAIL|$j"
    fail2ban-client status "$j" 2>/dev/null
    for k in bantime findtime maxretry; do echo "@@SET|$k|$(fail2ban-client get "$j" $k 2>/dev/null)"; done
    echo "@@IGN"
    fail2ban-client get "$j" ignoreip 2>/dev/null
  done
fi
echo "@@AVAIL"
grep -hE '^\[[A-Za-z0-9_.-]+\]' /etc/fail2ban/jail.conf /etc/fail2ban/jail.local /etc/fail2ban/jail.d/*.conf /etc/fail2ban/jail.d/*.local 2>/dev/null | tr -d '[]' | sort -u
true
"#;

/// The text after `label` on a status line (`|  |- Currently failed:\t3`).
fn after<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    line.split_once(label).map(|(_, v)| v.trim())
}

fn num<T: std::str::FromStr + Default>(v: &str) -> T {
    v.trim().parse().unwrap_or_default()
}

fn is_loopback(ip: &str) -> bool {
    ip == "::1" || ip.starts_with("127.")
}

fn parse_f2b(out: &str) -> F2bStatus {
    #[derive(PartialEq)]
    enum Sec {
        Top,
        Jail,
        Ignore,
        Avail,
    }
    let mut st = F2bStatus { installed: true, ..Default::default() };
    let mut sec = Sec::Top;
    let mut cur: Option<F2bJail> = None;
    for line in out.lines() {
        if line == "@@MISSING" {
            st.installed = false;
        } else if let Some(v) = line.strip_prefix("@@PM|") {
            st.pm = v.trim().into();
        } else if let Some(v) = line.strip_prefix("@@VERSION|") {
            st.version = v.trim().trim_start_matches('v').into();
        } else if let Some(v) = line.strip_prefix("@@BOOT|") {
            st.boot = v.trim() == "enabled";
        } else if line == "@@RUNNING" {
            st.running = true;
        } else if let Some(name) = line.strip_prefix("@@JAIL|") {
            st.jails.extend(cur.take());
            cur = Some(F2bJail { name: name.trim().into(), ..Default::default() });
            sec = Sec::Jail;
        } else if let Some(v) = line.strip_prefix("@@SET|") {
            if let (Some(j), Some((k, val))) = (cur.as_mut(), v.split_once('|')) {
                match k {
                    "bantime" => j.ban_time = num(val),
                    "findtime" => j.find_time = num(val),
                    "maxretry" => j.max_retry = num(val),
                    _ => {}
                }
            }
        } else if line == "@@IGN" {
            sec = Sec::Ignore;
        } else if line == "@@AVAIL" {
            st.jails.extend(cur.take());
            sec = Sec::Avail;
        } else {
            match (&sec, cur.as_mut()) {
                (Sec::Jail, Some(j)) => {
                    if let Some(v) = after(line, "Currently failed:") {
                        j.currently_failed = num(v);
                    } else if let Some(v) = after(line, "Total failed:") {
                        j.total_failed = num(v);
                    } else if let Some(v) = after(line, "Currently banned:") {
                        j.currently_banned = num(v);
                    } else if let Some(v) = after(line, "Total banned:") {
                        j.total_banned = num(v);
                    } else if let Some(v) = after(line, "Banned IP list:") {
                        j.banned = v.split_whitespace().map(String::from).collect();
                    } else if let Some(v) = after(line, "File list:").or_else(|| after(line, "Journal matches:")) {
                        j.source = v.into();
                    }
                }
                (Sec::Ignore, Some(j)) => {
                    // `|- 127.0.0.0/8` and "`- ::1"; the heading line has no marker
                    let t = line.trim_start_matches(['|', '`', '-', ' ']);
                    if (line.trim_start().starts_with("|-") || line.trim_start().starts_with("`-")) && !t.is_empty() {
                        j.ignore.push(t.trim().to_string());
                    }
                }
                (Sec::Avail, _) => {
                    let n = line.trim();
                    if !n.is_empty() && n != "DEFAULT" && n != "INCLUDES" && !st.available.iter().any(|a| a == n) {
                        st.available.push(n.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    st.jails.extend(cur.take());
    // a jail that is running is also "available", even if only its own include defines it
    for j in &st.jails {
        if !st.available.contains(&j.name) {
            st.available.push(j.name.clone());
        }
    }
    st.available.sort();
    st
}

/// The address this connection comes from, as the server sees it (empty when it cannot tell).
async fn my_ip(c: &Conn) -> String {
    c.run_ok("printf %s \"${SSH_CLIENT%% *}\"", false).await.unwrap_or_default().trim().to_string()
}

#[tauri::command]
pub async fn f2b_status(state: State<'_, AppState>, id: String) -> Res<F2bStatus> {
    let c = conn(&state, &id)?;
    let out = sh(&c, F2B_SCRIPT, None).await?;
    let mut st = parse_f2b(&out);
    if st.installed {
        st.my_ip = my_ip(&c).await;
    }
    Ok(st)
}

/// A jail name that can sit in a file name and on a command line.
fn jail_name(s: &str) -> Res<&str> {
    if !s.is_empty() && s.len() <= 64 && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) {
        Ok(s)
    } else {
        Err("Invalid jail name".into())
    }
}

/// A single address (no networks): what can be banned.
fn plain_ip(s: &str) -> Res<std::net::IpAddr> {
    s.trim().parse::<std::net::IpAddr>().map_err(|_| format!("'{}' is not a valid IP address", s.trim()))
}

#[tauri::command]
pub async fn f2b_ban(state: State<'_, AppState>, id: String, jail: String, ip: String) -> Res<()> {
    let jail = jail_name(&jail)?;
    let addr = plain_ip(&ip)?;
    if addr.is_loopback() || addr.is_unspecified() {
        return Err("That address is this server itself. Banning it would break local services.".into());
    }
    let c = conn(&state, &id)?;
    if my_ip(&c).await == addr.to_string() {
        return Err("That is the address you are connected from. Banning it would lock you out of this server.".into());
    }
    sh(&c, &format!("fail2ban-client set {} banip {}", sq(jail), sq(&addr.to_string())), None).await.map(|_| ())
}

/// Unban everyone in one jail, or in every jail when `jail` is empty.
#[tauri::command]
pub async fn f2b_unban_all(state: State<'_, AppState>, id: String, jail: Option<String>) -> Res<()> {
    let script = match jail.as_deref().filter(|j| !j.is_empty()) {
        Some(j) => {
            let j = sq(jail_name(j)?);
            format!("for ip in $(fail2ban-client status {j} | sed -n 's/.*Banned IP list:[[:space:]]*//p'); do fail2ban-client set {j} unbanip \"$ip\"; done")
        }
        None => "fail2ban-client unban --all".to_string(),
    };
    sh(conn(&state, &id)?.as_ref(), &script, None).await.map(|_| ())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JailCfg {
    enabled: bool,
    /// seconds, or -1 for forever
    ban_time: i64,
    find_time: i64,
    max_retry: u32,
    ignore: Vec<String>,
}

/// The settings file for one jail, and the checked ignore list that goes with it.
fn jail_file(jail: &str, cfg: &JailCfg) -> Res<(String, Vec<String>)> {
    if cfg.ban_time != -1 && !(1..=315_360_000).contains(&cfg.ban_time) {
        return Err("Ban time must be at least 1 second, or -1 for forever".into());
    }
    if !(1..=31_536_000).contains(&cfg.find_time) {
        return Err("Find time must be between 1 second and a year".into());
    }
    if !(1..=1000).contains(&cfg.max_retry) {
        return Err("Max retries must be between 1 and 1000".into());
    }
    if cfg.ignore.len() > 200 {
        return Err("The allow list is too long".into());
    }
    let mut ignore: Vec<String> = Vec::new();
    for raw in &cfg.ignore {
        let ip = raw.trim();
        if ip.is_empty() || is_loopback(ip) {
            continue;
        }
        if !valid_addr(ip) {
            return Err(format!("'{ip}' is not a valid IP address or network (like 203.0.113.7 or 10.0.0.0/24)"));
        }
        if !ignore.iter().any(|i| i == ip) {
            ignore.push(ip.to_string());
        }
    }
    let mut all = vec!["127.0.0.1/8".to_string(), "::1".to_string()];
    all.extend(ignore.iter().cloned());
    let text = format!(
        "# Written by EdgePane. Change these settings in EdgePane, or edit this file and reload Fail2ban.\n[{jail}]\nenabled = {}\nbantime = {}\nfindtime = {}\nmaxretry = {}\nignoreip = {}\n",
        cfg.enabled, cfg.ban_time, cfg.find_time, cfg.max_retry, all.join(" ")
    );
    Ok((text, ignore))
}

/// Save a jail's settings to /etc/fail2ban/jail.d and apply them. `active` is whether the jail is running now.
#[tauri::command]
pub async fn f2b_jail_save(state: State<'_, AppState>, id: String, jail: String, cfg: JailCfg, active: bool) -> Res<()> {
    let jail = jail_name(&jail)?.to_string();
    let (text, ignore) = jail_file(&jail, &cfg)?;
    let (q, file) = (sq(&jail), format!("/etc/fail2ban/jail.d/edgepane-{jail}.local"));
    // sshd on a server with no text auth log (journald only) needs `backend = systemd` to see sign-in attempts
    let body = if jail == "sshd" && cfg.enabled {
        format!(
            "{{ printf '%s\\n' {}; [ -e /var/log/auth.log ] || [ -e /var/log/secure ] || echo 'backend = systemd'; }} > \"$F\"",
            sq(text.trim_end())
        )
    } else {
        format!("printf '%s\\n' {} > \"$F\"", sq(text.trim_end()))
    };
    let hot = active && cfg.enabled;
    let apply = if hot {
        let want = ignore.iter().map(|i| sq(i)).collect::<Vec<_>>().join(" ");
        format!(
            "fail2ban-client set {q} bantime {b} && fail2ban-client set {q} findtime {f} && fail2ban-client set {q} maxretry {m} && {{\n\
             cur=$(fail2ban-client get {q} ignoreip | sed -n 's/^[|`]- //p')\n\
             for ip in $cur; do case \"$ip\" in 127.*|::1) continue;; esac; case \" {want_plain} \" in *\" $ip \"*) ;; *) fail2ban-client set {q} delignoreip \"$ip\" || exit 1;; esac; done\n\
             for ip in {want}; do case \" $cur \" in *\" $ip \"*) ;; *) fail2ban-client set {q} addignoreip \"$ip\" || exit 1;; esac; done\n\
             }}",
            b = cfg.ban_time,
            f = cfg.find_time,
            m = cfg.max_retry,
            want_plain = ignore.join(" "),
        )
    } else {
        // not running yet, or being switched on or off: let Fail2ban read the file
        "{ ! fail2ban-client ping >/dev/null 2>&1 || fail2ban-client reload; }".to_string()
    };
    let script = format!(
        "set -e\n\
         F={file}\n\
         grep -qsE '^\\[{re}\\]' /etc/fail2ban/jail.conf /etc/fail2ban/jail.local /etc/fail2ban/jail.d/*.conf /etc/fail2ban/jail.d/*.local || {{ echo 'Fail2ban has no jail called {jail}.' >&2; exit 2; }}\n\
         mkdir -p /etc/fail2ban/jail.d\n\
         if [ -e \"$F\" ]; then cp -f \"$F\" \"$F.bak\"; else rm -f \"$F.bak\"; fi\n\
         {body}\n\
         if ! ( {apply} ); then\n\
           if [ -e \"$F.bak\" ]; then mv -f \"$F.bak\" \"$F\"; else rm -f \"$F\"; fi\n\
           fail2ban-client ping >/dev/null 2>&1 && fail2ban-client reload >/dev/null 2>&1 || true\n\
           echo 'Fail2ban did not accept those settings, so nothing was changed.' >&2\n\
           exit 1\n\
         fi\n\
         rm -f \"$F.bak\"",
        file = sq(&file),
        re = jail.replace('.', "\\."),
    );
    sh(conn(&state, &id)?.as_ref(), &script, None).await.map(|_| ())
}

/// start | stop | restart | reload | enable (at boot) | disable (at boot)
#[tauri::command]
pub async fn f2b_service(state: State<'_, AppState>, id: String, action: String) -> Res<()> {
    let script = match action.as_str() {
        "start" | "stop" | "restart" => format!("systemctl {action} fail2ban"),
        "enable" => "systemctl enable fail2ban".to_string(),
        "disable" => "systemctl disable fail2ban".to_string(),
        "reload" => "fail2ban-client reload".to_string(),
        _ => return Err("Unknown action".into()),
    };
    sh(conn(&state, &id)?.as_ref(), &script, None).await.map(|_| ())
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct F2bEvent {
    time: String,
    jail: String,
    /// ban | unban | restore | found
    kind: String,
    ip: String,
}

/// Newest first: the bans, unbans and failed attempts in Fail2ban's own log.
fn parse_events(text: &str) -> Vec<F2bEvent> {
    const MARKERS: [(&str, &str); 4] = [("] Restore Ban ", "restore"), ("] Ban ", "ban"), ("] Unban ", "unban"), ("] Found ", "found")];
    let mut out = Vec::new();
    for line in text.lines().rev() {
        let Some((idx, marker, kind)) = MARKERS.iter().find_map(|(m, k)| line.find(m).map(|i| (i, *m, *k))) else { continue };
        let Some(jail) = line[..idx].rsplit_once('[').map(|(_, j)| j.trim()) else { continue };
        let Some(ip) = line[idx + marker.len()..].split_whitespace().next() else { continue };
        if jail.is_empty() || jail.contains(' ') {
            continue;
        }
        let time: String = line.chars().take(19).collect();
        out.push(F2bEvent { time: time.replace('T', " "), jail: jail.into(), kind: kind.into(), ip: ip.into() });
        if out.len() >= 600 {
            break;
        }
    }
    out
}

#[tauri::command]
pub async fn f2b_log(state: State<'_, AppState>, id: String) -> Res<Vec<F2bEvent>> {
    let script = "if [ -r /var/log/fail2ban.log ]; then tail -n 4000 /var/log/fail2ban.log; else journalctl -u fail2ban -n 4000 --no-pager -o short-iso 2>/dev/null; fi; true";
    Ok(parse_events(&sh(conn(&state, &id)?.as_ref(), script, None).await?))
}

#[cfg(test)]
mod f2b_tests {
    use super::*;

    const OUT: &str = "@@PM|apt-get\n@@VERSION|v1.0.2\n@@BOOT|enabled\n@@RUNNING\n@@JAIL|sshd\nStatus for the jail: sshd\n|- Filter\n|  |- Currently failed:\t2\n|  |- Total failed:\t41\n|  `- File list:\t/var/log/auth.log\n`- Actions\n   |- Currently banned:\t2\n   |- Total banned:\t9\n   `- Banned IP list:\t203.0.113.5 198.51.100.7\n@@SET|bantime|600\n@@SET|findtime|600\n@@SET|maxretry|5\n@@IGN\nThese IP addresses/networks are ignored:\n|- 127.0.0.0/8\n|- ::1\n`- 10.0.0.0/24\n@@JAIL|nginx-http-auth\nStatus for the jail: nginx-http-auth\n|- Filter\n|  |- Currently failed:\t0\n|  |- Total failed:\t0\n|  `- File list:\t/var/log/nginx/error.log\n`- Actions\n   |- Currently banned:\t0\n   |- Total banned:\t0\n   `- Banned IP list:\t\n@@SET|bantime|-1\n@@SET|findtime|300\n@@SET|maxretry|3\n@@IGN\nNo IP address/network is ignored\n@@AVAIL\nDEFAULT\nINCLUDES\nnginx-http-auth\nsshd\nrecidive\n";

    #[test]
    fn status_is_read_from_the_script_output() {
        let s = parse_f2b(OUT);
        assert!(s.installed && s.running && s.boot);
        assert_eq!((s.version.as_str(), s.pm.as_str()), ("1.0.2", "apt-get"));
        assert_eq!(s.jails.len(), 2);
        let j = &s.jails[0];
        assert_eq!((j.name.as_str(), j.currently_failed, j.total_failed, j.currently_banned, j.total_banned), ("sshd", 2, 41, 2, 9));
        assert_eq!(j.banned, vec!["203.0.113.5", "198.51.100.7"]);
        assert_eq!((j.ban_time, j.find_time, j.max_retry), (600, 600, 5));
        assert_eq!(j.ignore, vec!["127.0.0.0/8", "::1", "10.0.0.0/24"]);
        assert_eq!(j.source, "/var/log/auth.log");
        let n = &s.jails[1];
        assert_eq!((n.ban_time, n.banned.len(), n.ignore.len()), (-1, 0, 0));
        assert_eq!(s.available, vec!["nginx-http-auth", "recidive", "sshd"]);
    }

    #[test]
    fn a_missing_install_is_reported() {
        let s = parse_f2b("@@PM|dnf\n@@MISSING\n");
        assert!(!s.installed && !s.running);
        assert_eq!(s.pm, "dnf");
    }

    #[test]
    fn a_stopped_service_still_lists_its_jails() {
        let s = parse_f2b("@@PM|apt-get\n@@VERSION|0.11.2\n@@BOOT|disabled\n@@AVAIL\nsshd\n");
        assert!(s.installed && !s.running && !s.boot);
        assert!(s.jails.is_empty());
        assert_eq!(s.available, vec!["sshd"]);
    }

    #[test]
    fn log_events_are_read_newest_first() {
        let log = "2024-05-01 10:00:01,123 fail2ban.filter [99]: INFO    [sshd] Found 203.0.113.5 - 2024-05-01 10:00:01\n2024-05-01 10:00:09,500 fail2ban.actions [99]: NOTICE  [sshd] Ban 203.0.113.5\n2024-05-01 10:10:09,500 fail2ban.actions [99]: NOTICE  [sshd] Unban 203.0.113.5\n2024-05-01 10:11:00,000 fail2ban.actions [99]: NOTICE  [recidive] Restore Ban 198.51.100.7\nnoise line\n";
        let e = parse_events(log);
        assert_eq!(e.len(), 4);
        assert_eq!((e[0].kind.as_str(), e[0].jail.as_str(), e[0].ip.as_str()), ("restore", "recidive", "198.51.100.7"));
        assert_eq!((e[1].kind.as_str(), e[2].kind.as_str(), e[3].kind.as_str()), ("unban", "ban", "found"));
        assert_eq!(e[2].time, "2024-05-01 10:00:09");
    }

    fn cfg(ignore: &[&str]) -> JailCfg {
        JailCfg { enabled: true, ban_time: 3600, find_time: 600, max_retry: 5, ignore: ignore.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn jail_settings_are_checked_and_written() {
        let (text, ignore) = jail_file("sshd", &cfg(&["203.0.113.7", "10.0.0.0/24", "127.0.0.1", "203.0.113.7"])).unwrap();
        assert_eq!(ignore, vec!["203.0.113.7", "10.0.0.0/24"]);
        assert!(text.contains("[sshd]\nenabled = true\nbantime = 3600\nfindtime = 600\nmaxretry = 5\nignoreip = 127.0.0.1/8 ::1 203.0.113.7 10.0.0.0/24\n"));
        assert!(jail_file("sshd", &cfg(&["1.2.3.4; reboot"])).is_err());
        assert!(jail_file("sshd", &JailCfg { ban_time: 0, ..cfg(&[]) }).is_err());
        assert!(jail_file("sshd", &JailCfg { ban_time: -1, ..cfg(&[]) }).is_ok());
        assert!(jail_file("sshd", &JailCfg { max_retry: 0, ..cfg(&[]) }).is_err());
        assert!(jail_file("sshd", &JailCfg { find_time: 0, ..cfg(&[]) }).is_err());
    }

    #[test]
    fn jail_names_cannot_escape() {
        assert!(jail_name("sshd").is_ok());
        assert!(jail_name("nginx-http-auth").is_ok());
        assert!(jail_name("../etc/passwd").is_err());
        assert!(jail_name("a b").is_err());
        assert!(jail_name("a;rm").is_err());
        assert!(jail_name("-x").is_err());
        assert!(jail_name("").is_err());
    }

    #[test]
    fn only_a_plain_address_can_be_banned() {
        assert!(plain_ip("203.0.113.7").is_ok());
        assert!(plain_ip("2001:db8::1").is_ok());
        assert!(plain_ip("10.0.0.0/24").is_err());
        assert!(plain_ip("1.2.3.4; reboot").is_err());
        assert!(plain_ip("").is_err());
    }
}
