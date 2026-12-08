//! Security: firewall (UFW / firewalld), users, groups, SSH keys, sign-in activity and file permissions.
//!
//! Everything is plain SSH + standard Linux tools, run under sudo. Every value that reaches a shell is
//! validated here first, and anything that could lock the operator out (closing SSH, removing their own
//! admin rights, disabling their own account) is refused or guarded on the server side, not just in the UI.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::admin::fail_text;
use crate::commands::{conn, safe_name, AppState, Res};
use crate::ssh::{sq, Conn};

// ------------------------------------------------------------------ helpers

fn friendly(t: String) -> String {
    if t.contains("a password is required") || t.contains("no tty present") || t.contains("incorrect password") || t.contains("not in the sudoers") {
        "This needs administrator access. Sign in as root, or connect with a sudo password.".into()
    } else {
        t
    }
}

/// Run a script under sudo; a non-zero exit becomes the error text.
async fn sh(c: &Conn, script: &str, stdin: Option<Vec<u8>>) -> Res<String> {
    let o = c.run(script, true, stdin).await?;
    if o.code == Some(0) { Ok(o.stdout) } else { Err(friendly(fail_text(&o))) }
}

async fn whoami(c: &Conn) -> Res<String> {
    Ok(c.run_ok("id -un", false).await?.trim().to_string())
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn valid_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0] == b'_')
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn valid_addr(s: &str) -> bool {
    let (ip, prefix) = match s.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (s, None),
    };
    let Ok(addr) = ip.parse::<std::net::IpAddr>() else { return false };
    match prefix {
        None => true,
        Some(p) => p.parse::<u8>().map(|n| n <= if addr.is_ipv4() { 32 } else { 128 }).unwrap_or(false),
    }
}

/// "80", "8000-8100", "80,443" -> canonical parts (`-` ranges). Empty input is allowed (any port).
fn port_parts(s: &str) -> Res<Vec<String>> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(vec![]);
    }
    let one = |t: &str| t.parse::<u32>().ok().filter(|n| (1..=65535).contains(n));
    let mut out = Vec::new();
    for part in s.split(',') {
        let part = part.trim().replace(':', "-");
        let ok = match part.split_once('-') {
            Some((a, b)) => matches!((one(a), one(b)), (Some(a), Some(b)) if a < b),
            None => one(&part).is_some(),
        };
        if !ok {
            return Err(format!("'{part}' is not a valid port. Use 80, 8000-8100 or 80,443."));
        }
        out.push(part);
    }
    if out.len() > 15 {
        return Err("Too many ports in one rule".into());
    }
    Ok(out)
}

// ------------------------------------------------------------------ firewall

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct RuleRef {
    n: u32,
    text: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FwRule {
    /// allow | deny | reject | limit
    action: String,
    /// in | out | fwd
    direction: String,
    port: String,
    proto: String,
    from: String,
    /// service or application-profile name when there is no plain port
    label: String,
    comment: String,
    /// both | v4 | v6
    family: String,
    refs: Vec<RuleRef>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Listening {
    proto: String,
    port: u16,
    addr: String,
    process: String,
    local: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Jail {
    name: String,
    banned: Vec<String>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FwStatus {
    /// ufw | firewalld | none
    backend: String,
    active: bool,
    default_in: String,
    default_out: String,
    zone: String,
    rules: Vec<FwRule>,
    listening: Vec<Listening>,
    ssh_ports: Vec<u16>,
    fail2ban: bool,
    jails: Vec<Jail>,
    pm: String,
}

const FW_SCRIPT: &str = r#"
for p in apt-get dnf yum pacman apk zypper; do command -v $p >/dev/null 2>&1 && { echo "@@PM|$p"; break; }; done
fwd=none
if command -v firewall-cmd >/dev/null 2>&1; then fwd=$(firewall-cmd --state 2>/dev/null || echo off); fi
if [ "$fwd" = running ] || { ! command -v ufw >/dev/null 2>&1 && command -v firewall-cmd >/dev/null 2>&1; }; then
  echo "@@BACKEND|firewalld"
  echo "@@STATE|$fwd"
  z=$(firewall-cmd --get-default-zone 2>/dev/null)
  echo "@@ZONE|$z"
  [ -n "$z" ] && firewall-cmd --zone="$z" --list-all 2>/dev/null
elif command -v ufw >/dev/null 2>&1; then
  echo "@@BACKEND|ufw"
  ufw status verbose 2>&1
  echo "@@NUMBERED"
  ufw status numbered 2>&1
else
  echo "@@BACKEND|none"
fi
echo "@@LISTEN"
ss -tulnp 2>/dev/null
echo "@@F2B"
if command -v fail2ban-client >/dev/null 2>&1; then
  echo "@@F2BON"
  for j in $(fail2ban-client status 2>/dev/null | sed -n 's/.*Jail list:[[:space:]]*//p' | tr -d ','); do
    echo "@@JAIL|$j|$(fail2ban-client status "$j" 2>/dev/null | sed -n 's/.*Banned IP list:[[:space:]]*//p')"
  done
fi
true
"#;

/// Split on runs of two or more spaces (UFW pads its columns).
fn split_cols(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut spaces = 0;
    for ch in s.trim().chars() {
        if ch == ' ' {
            spaces += 1;
            continue;
        }
        if spaces >= 2 && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        } else if spaces == 1 {
            cur.push(' ');
        }
        spaces = 0;
        cur.push(ch);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn is_port_token(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == ':' || c == ',' || c == '-') && t.chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// Parse `ufw status numbered`, merging each IPv4 rule with its IPv6 twin.
fn parse_ufw_rules(out: &str) -> Vec<FwRule> {
    let mut rules: Vec<FwRule> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for line in out.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix('[') else { continue };
        let Some((num, body)) = rest.split_once(']') else { continue };
        let Ok(n) = num.trim().parse::<u32>() else { continue };
        let text = collapse(body);
        let (main, comment) = match body.split_once(" # ") {
            Some((m, c)) => (m, c.trim().to_string()),
            None => (body, String::new()),
        };
        let cols = split_cols(main);
        if cols.len() < 3 {
            continue;
        }
        let mut act = cols[1].split_whitespace();
        let action = act.next().unwrap_or("").to_lowercase();
        let direction = act.next().unwrap_or("in").to_lowercase();
        let v6 = cols[0].contains("(v6)") || cols[2].contains("(v6)");
        let to = cols[0].replace("(v6)", "");
        let to = to.split(" on ").next().unwrap_or("").trim().to_string();
        let from = cols[2].replace("(v6)", "");
        let from = from.split(" on ").next().unwrap_or("").trim().to_string();
        let (port, proto, label) = {
            let tok = to.split_whitespace().next().unwrap_or("");
            let (p, pr) = tok.split_once('/').unwrap_or((tok, ""));
            if is_port_token(p) {
                (p.replace(':', "-"), pr.to_string(), String::new())
            } else if to.eq_ignore_ascii_case("anywhere") {
                (String::new(), String::new(), String::new())
            } else {
                (String::new(), String::new(), to.clone())
            }
        };
        let rule = FwRule {
            action,
            direction,
            port,
            proto,
            from,
            label,
            comment,
            family: if v6 { "v6" } else { "v4" }.into(),
            refs: vec![RuleRef { n, text }],
        };
        let key = format!("{}|{}|{}|{}|{}|{}|{}", rule.action, rule.direction, rule.port, rule.proto, rule.from, rule.label, rule.comment);
        if v6 {
            if let Some(i) = (0..rules.len()).find(|&i| keys[i] == key && rules[i].family == "v4") {
                rules[i].family = "both".into();
                rules[i].refs.extend(rule.refs);
                continue;
            }
        }
        keys.push(key);
        rules.push(rule);
    }
    rules
}

fn parse_ufw_defaults(out: &str) -> (String, String) {
    let mut din = "deny".to_string();
    let mut dout = "allow".to_string();
    if let Some(l) = out.lines().find(|l| l.trim_start().starts_with("Default:")) {
        for part in l.trim_start()["Default:".len()..].split(',') {
            let part = part.trim();
            let policy = part.split_whitespace().next().unwrap_or("").to_string();
            if part.contains("(incoming)") {
                din = policy;
            } else if part.contains("(outgoing)") {
                dout = policy;
            }
        }
    }
    (din, dout)
}

fn attr(text: &str, key: &str) -> String {
    let needle = format!("{key}=\"");
    match text.find(&needle) {
        Some(i) => {
            let rest = &text[i + needle.len()..];
            rest.split('"').next().unwrap_or("").to_string()
        }
        None => String::new(),
    }
}

fn parse_firewalld(out: &str) -> (Vec<FwRule>, String) {
    let mut rules = Vec::new();
    let mut target = String::new();
    let mut in_rich = false;
    let base = |action: &str| FwRule { action: action.into(), direction: "in".into(), from: "Anywhere".into(), family: "both".into(), ..Default::default() };
    for line in out.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("target:") {
            target = v.trim().to_string();
        } else if let Some(v) = t.strip_prefix("services:") {
            in_rich = false;
            for s in v.split_whitespace() {
                rules.push(FwRule { label: s.into(), refs: vec![RuleRef { n: 0, text: format!("service:{s}") }], ..base("allow") });
            }
        } else if let Some(v) = t.strip_prefix("ports:") {
            in_rich = false;
            for p in v.split_whitespace() {
                if let Some((port, proto)) = p.split_once('/') {
                    rules.push(FwRule { port: port.into(), proto: proto.into(), refs: vec![RuleRef { n: 0, text: format!("port:{p}") }], ..base("allow") });
                }
            }
        } else if t.starts_with("rich rules:") {
            in_rich = true;
        } else if in_rich && t.starts_with("rule ") {
            let action = match t.split_whitespace().last().unwrap_or("") {
                "accept" => "allow",
                "reject" => "reject",
                _ => "deny",
            };
            let fam = attr(t, "family");
            let src = attr(t, "source address");
            let svc = attr(t, "service name");
            rules.push(FwRule {
                port: attr(t, "port"),
                proto: attr(t, "protocol"),
                label: svc,
                from: if src.is_empty() { "Anywhere".into() } else { src },
                family: match fam.as_str() { "ipv4" => "v4", "ipv6" => "v6", _ => "both" }.into(),
                refs: vec![RuleRef { n: 0, text: format!("rich:{t}") }],
                ..base(action)
            });
        } else if t.contains(':') && !t.starts_with("rule ") {
            in_rich = false;
        }
    }
    (rules, target)
}

fn parse_listening(out: &str) -> Vec<Listening> {
    let mut map: BTreeMap<(String, u16), Listening> = BTreeMap::new();
    for l in out.lines() {
        let p: Vec<&str> = l.split_whitespace().collect();
        if p.len() < 5 || !(p[0].starts_with("tcp") || p[0].starts_with("udp")) {
            continue;
        }
        let Some((addr, port)) = p[4].rsplit_once(':') else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        let addr = addr.trim_matches(|c| c == '[' || c == ']').to_string();
        let local = addr.starts_with("127.") || addr == "::1" || addr.ends_with("%lo");
        let process = l.split("((\"").nth(1).and_then(|s| s.split('"').next()).unwrap_or("").to_string();
        let proto = if p[0].starts_with("tcp") { "tcp" } else { "udp" }.to_string();
        let e = map.entry((proto.clone(), port)).or_insert(Listening { proto, port, addr: addr.clone(), process: process.clone(), local });
        if e.local && !local {
            e.local = false;
            e.addr = addr;
        }
        if e.process.is_empty() {
            e.process = process;
        }
    }
    map.into_values().collect()
}

#[tauri::command]
pub async fn fw_status(state: State<'_, AppState>, id: String) -> Res<FwStatus> {
    let c = conn(&state, &id)?;
    let out = sh(&c, FW_SCRIPT, None).await?;
    let mut st = FwStatus { backend: "none".into(), default_in: "deny".into(), default_out: "allow".into(), ..Default::default() };
    #[derive(PartialEq)]
    enum Sec { Main, Numbered, Listen, F2b }
    let (mut sec, mut main, mut numbered, mut listen) = (Sec::Main, String::new(), String::new(), String::new());
    let mut fwd_state = String::new();
    for line in out.lines() {
        if let Some(v) = line.strip_prefix("@@PM|") {
            st.pm = v.trim().into();
        } else if let Some(v) = line.strip_prefix("@@BACKEND|") {
            st.backend = v.trim().into();
        } else if let Some(v) = line.strip_prefix("@@STATE|") {
            fwd_state = v.trim().into();
        } else if let Some(v) = line.strip_prefix("@@ZONE|") {
            st.zone = v.trim().into();
        } else if line == "@@NUMBERED" {
            sec = Sec::Numbered;
        } else if line == "@@LISTEN" {
            sec = Sec::Listen;
        } else if line == "@@F2B" {
            sec = Sec::F2b;
        } else if line == "@@F2BON" {
            st.fail2ban = true;
        } else if let Some(v) = line.strip_prefix("@@JAIL|") {
            let mut it = v.splitn(2, '|');
            let name = it.next().unwrap_or("").to_string();
            let banned = it.next().unwrap_or("").split_whitespace().map(String::from).collect();
            st.jails.push(Jail { name, banned });
        } else {
            match sec {
                Sec::Main => { main.push_str(line); main.push('\n'); }
                Sec::Numbered => { numbered.push_str(line); numbered.push('\n'); }
                Sec::Listen => { listen.push_str(line); listen.push('\n'); }
                Sec::F2b => {}
            }
        }
    }
    match st.backend.as_str() {
        "ufw" => {
            if !main.contains("Status:") {
                return Err(friendly(main.trim().to_string()));
            }
            st.active = main.contains("Status: active");
            (st.default_in, st.default_out) = parse_ufw_defaults(&main);
            st.rules = parse_ufw_rules(&numbered);
        }
        "firewalld" => {
            st.active = fwd_state == "running";
            let (rules, target) = parse_firewalld(&main);
            st.rules = rules;
            st.default_in = match target.as_str() { "ACCEPT" => "allow", "DROP" => "deny", _ => "reject" }.into();
        }
        _ => {}
    }
    st.listening = parse_listening(&listen);
    st.ssh_ports = st.listening.iter().filter(|l| l.process == "sshd" && l.proto == "tcp").map(|l| l.port).collect();
    Ok(st)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewRule {
    action: String,
    direction: String,
    proto: String,
    port: String,
    from: String,
    comment: String,
}

fn rule_inputs(r: &NewRule) -> Res<(&'static str, &'static str, &'static str, Vec<String>, String)> {
    let action = match r.action.as_str() {
        "allow" => "allow",
        "deny" => "deny",
        "reject" => "reject",
        "limit" => "limit",
        _ => return Err("Unknown rule action".into()),
    };
    let dir = match r.direction.as_str() {
        "in" => "in",
        "out" => "out",
        _ => return Err("Unknown direction".into()),
    };
    let proto = match r.proto.as_str() {
        "" | "any" => "",
        "tcp" => "tcp",
        "udp" => "udp",
        _ => return Err("Unknown protocol".into()),
    };
    let ports = port_parts(&r.port)?;
    let addr = r.from.trim();
    let addr = if addr.is_empty() || addr.eq_ignore_ascii_case("any") || addr.eq_ignore_ascii_case("anywhere") { String::new() } else { addr.to_string() };
    if !addr.is_empty() && !valid_addr(&addr) {
        return Err(format!("'{addr}' is not a valid IP address or network (like 203.0.113.7 or 10.0.0.0/24)"));
    }
    if ports.is_empty() && addr.is_empty() {
        return Err("Choose a port, an address, or both".into());
    }
    if proto.is_empty() && (ports.len() > 1 || ports.iter().any(|p| p.contains('-'))) {
        return Err("Port lists and ranges need TCP or UDP selected".into());
    }
    Ok((action, dir, proto, ports, addr))
}

fn ufw_add_cmd(r: &NewRule) -> Res<String> {
    let (action, dir, proto, ports, addr) = rule_inputs(r)?;
    if action == "limit" && dir == "out" {
        return Err("Rate limiting only applies to incoming traffic".into());
    }
    let any = if addr.is_empty() { "any".to_string() } else { addr };
    let mut c = format!("ufw {action} {dir}");
    if !proto.is_empty() {
        c.push_str(&format!(" proto {proto}"));
    }
    let (from, to) = if dir == "in" { (any.as_str(), "any") } else { ("any", any.as_str()) };
    c.push_str(&format!(" from {from} to {to}"));
    if !ports.is_empty() {
        c.push_str(&format!(" port {}", ports.join(",").replace('-', ":")));
    }
    let comment: String = r.comment.chars().filter(|c| !c.is_control()).take(60).collect();
    if !comment.trim().is_empty() {
        c.push_str(&format!(" comment {}", sq(comment.trim())));
    }
    Ok(c)
}

fn fwd_add_cmds(r: &NewRule, zone: &str) -> Res<Vec<String>> {
    let (action, dir, proto, ports, addr) = rule_inputs(r)?;
    if dir == "out" {
        return Err("Outgoing rules are only available with UFW".into());
    }
    if action == "limit" {
        return Err("Rate limiting is only available with UFW".into());
    }
    let protos: Vec<&str> = if proto.is_empty() { vec!["tcp", "udp"] } else { vec![proto] };
    let pre = format!("firewall-cmd --permanent --zone={zone}");
    if action == "allow" && addr.is_empty() {
        return Ok(ports.iter().flat_map(|p| protos.iter().map(move |t| (p, t))).map(|(p, t)| format!("{pre} --add-port={p}/{t}")).collect());
    }
    let verdict = match action { "allow" => "accept", "reject" => "reject", _ => "drop" };
    let families: Vec<&str> = if addr.contains(':') { vec!["ipv6"] } else if !addr.is_empty() { vec!["ipv4"] } else { vec!["ipv4", "ipv6"] };
    let mut out = Vec::new();
    for fam in families {
        let src = if addr.is_empty() { String::new() } else { format!(" source address=\"{addr}\"") };
        if ports.is_empty() {
            out.push(format!("{pre} --add-rich-rule={}", sq(&format!("rule family=\"{fam}\"{src} {verdict}"))));
        }
        for p in &ports {
            for t in &protos {
                out.push(format!("{pre} --add-rich-rule={}", sq(&format!("rule family=\"{fam}\"{src} port port=\"{p}\" protocol=\"{t}\" {verdict}"))));
            }
        }
    }
    if out.len() > 16 {
        return Err("That rule expands to too many entries; split it up".into());
    }
    Ok(out)
}

const FWD_RELOAD: &str = "if firewall-cmd --state >/dev/null 2>&1; then firewall-cmd --reload; fi";

fn check_backend(b: &str) -> Res<&'static str> {
    match b {
        "ufw" => Ok("ufw"),
        "firewalld" => Ok("firewalld"),
        _ => Err("No firewall is installed".into()),
    }
}

fn check_zone(z: &str) -> Res<()> {
    if safe_name(z) { Ok(()) } else { Err("Invalid zone".into()) }
}

#[tauri::command]
pub async fn fw_add(state: State<'_, AppState>, id: String, backend: String, zone: String, rule: NewRule) -> Res<()> {
    let c = conn(&state, &id)?;
    let script = match check_backend(&backend)? {
        "ufw" => ufw_add_cmd(&rule)?,
        _ => {
            check_zone(&zone)?;
            format!("set -e\n{}\n{FWD_RELOAD}", fwd_add_cmds(&rule, &zone)?.join("\n"))
        }
    };
    sh(&c, &script, None).await.map(|_| ())
}

#[derive(Deserialize)]
pub struct RefIn {
    n: u32,
    text: String,
}

#[tauri::command]
pub async fn fw_remove(state: State<'_, AppState>, id: String, backend: String, zone: String, refs: Vec<RefIn>) -> Res<()> {
    if refs.is_empty() || refs.len() > 4 {
        return Err("Nothing to remove".into());
    }
    let c = conn(&state, &id)?;
    let script = match check_backend(&backend)? {
        "ufw" => {
            // Re-read each numbered line first so a stale list can never delete the wrong rule.
            let mut refs = refs;
            refs.sort_by(|a, b| b.n.cmp(&a.n));
            let mut s = String::from("set -e\n");
            for r in &refs {
                if r.n == 0 || r.n > 9999 {
                    return Err("Invalid rule".into());
                }
                s.push_str(&format!(
                    "t=$(ufw status numbered | sed -n -E 's/^\\[ *{n}\\] *//p' | tr -s ' ' | sed -E 's/ +$//')\n[ \"$t\" = {exp} ] || {{ echo 'The rule list changed. Refresh and try again.' >&2; exit 3; }}\n",
                    n = r.n,
                    exp = sq(&collapse(&r.text))
                ));
            }
            for r in &refs {
                s.push_str(&format!("ufw --force delete {}\n", r.n));
            }
            s
        }
        _ => {
            check_zone(&zone)?;
            let mut s = String::from("set -e\n");
            for r in &refs {
                let t = r.text.as_str();
                let arg = if let Some(p) = t.strip_prefix("port:") {
                    let ok = p.split_once('/').is_some_and(|(a, b)| !a.is_empty() && a.chars().all(|c| c.is_ascii_digit() || c == '-') && ["tcp", "udp", "sctp", "dccp"].contains(&b));
                    if !ok { return Err("Invalid rule".into()); }
                    format!("--remove-port={p}")
                } else if let Some(sv) = t.strip_prefix("service:") {
                    if !safe_name(sv) { return Err("Invalid rule".into()); }
                    format!("--remove-service={sv}")
                } else if let Some(rr) = t.strip_prefix("rich:") {
                    if !rr.starts_with("rule ") || rr.contains('\n') { return Err("Invalid rule".into()); }
                    format!("--remove-rich-rule={}", sq(rr))
                } else {
                    return Err("Invalid rule".into());
                };
                s.push_str(&format!("firewall-cmd --permanent --zone={zone} {arg}\n"));
            }
            s.push_str(FWD_RELOAD);
            s
        }
    };
    sh(&c, &script, None).await.map(|_| ())
}

/// Shell snippet that allows every SSH port this server listens on (or `fallback`), so enabling the
/// firewall can never cut off the connection this app is using.
fn ssh_guard(backend: &str, zone: &str, fallback: u16) -> String {
    let allow = if backend == "ufw" {
        "ufw allow \"$p/tcp\" >/dev/null".to_string()
    } else {
        format!("firewall-cmd --permanent --zone={zone} --add-port=\"$p/tcp\" >/dev/null")
    };
    format!(
        "ports=$(ss -tlnp 2>/dev/null | awk '/sshd/ {{n=split($4,a,\":\"); print a[n]}}' | sort -u)\n[ -n \"$ports\" ] || ports={fallback}\nfor p in $ports; do {allow}; done\n"
    )
}

#[tauri::command]
pub async fn fw_enable(state: State<'_, AppState>, id: String, backend: String, zone: String, enable: bool, ssh_port: u16) -> Res<()> {
    let c = conn(&state, &id)?;
    let script = match (check_backend(&backend)?, enable) {
        ("ufw", true) => format!("set -e\n{}ufw --force enable", ssh_guard("ufw", "", ssh_port)),
        ("ufw", false) => "ufw disable".to_string(),
        (_, true) => {
            check_zone(&zone)?;
            format!("set -e\nsystemctl enable --now firewalld\n{}firewall-cmd --reload", ssh_guard("firewalld", &zone, ssh_port))
        }
        (_, false) => "systemctl disable --now firewalld".to_string(),
    };
    sh(&c, &script, None).await.map(|_| ())
}

#[tauri::command]
pub async fn fw_default(state: State<'_, AppState>, id: String, direction: String, policy: String, ssh_port: u16) -> Res<()> {
    let dir = match direction.as_str() { "incoming" => "incoming", "outgoing" => "outgoing", _ => return Err("Unknown direction".into()) };
    let pol = match policy.as_str() { "allow" => "allow", "deny" => "deny", "reject" => "reject", _ => return Err("Unknown policy".into()) };
    let guard = if dir == "incoming" && pol != "allow" { ssh_guard("ufw", "", ssh_port) } else { String::new() };
    sh(conn(&state, &id)?.as_ref(), &format!("set -e\n{guard}ufw default {pol} {dir}"), None).await.map(|_| ())
}

#[tauri::command]
pub async fn fail2ban_unban(state: State<'_, AppState>, id: String, jail: String, ip: String) -> Res<()> {
    if !safe_name(&jail) || !valid_addr(&ip) {
        return Err("Invalid jail or address".into());
    }
    sh(conn(&state, &id)?.as_ref(), &format!("fail2ban-client set {} unbanip {}", sq(&jail), sq(&ip)), None).await.map(|_| ())
}

// -------------------------------------------------------------------- users

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct UserRow {
    name: String,
    uid: u32,
    gid: u32,
    full_name: String,
    home: String,
    shell: String,
    primary_group: String,
    groups: Vec<String>,
    /// pass | locked | none | empty | unknown
    state: String,
    expired: bool,
    keys: u32,
    admin: bool,
    nopasswd: bool,
    last_login: String,
    can_login: bool,
    system: bool,
}

#[derive(Serialize, Default, Debug)]
pub struct GroupRow {
    name: String,
    gid: u32,
    members: Vec<String>,
    system: bool,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsersInfo {
    users: Vec<UserRow>,
    groups: Vec<GroupRow>,
    shells: Vec<String>,
    admin_group: String,
    /// true when sudo was not available: read-only, no password state
    limited: bool,
}

const USERS_SCRIPT: &str = r#"
echo "@@T|$(( $(date +%s) / 86400 ))"
getent passwd | awk -F: '{print "@@U|"$1"|"$3"|"$4"|"$5"|"$6"|"$7}'
getent group | awk -F: '{print "@@G|"$1"|"$3"|"$4}'
grep -v '^#' /etc/shells 2>/dev/null | awk 'NF{print "@@SH|"$1}'
[ -r /etc/shadow ] && awk -F: '{s="pass"; if($2=="")s="empty"; else if($2 ~ /^[!*]+$/)s="none"; else if($2 ~ /^!/)s="locked"; print "@@S|"$1"|"s"|"$8}' /etc/shadow
for f in /etc/sudoers.d/90-edgepane-*; do [ -f "$f" ] && echo "@@N|${f##*/90-edgepane-}"; done
getent passwd | while IFS=: read -r n _ u g c h s; do
  [ -f "$h/.ssh/authorized_keys" ] && echo "@@K|$n|$(grep -cvE '^[[:space:]]*(#|$)' "$h/.ssh/authorized_keys")"
  case "$s" in */nologin|*/false|"") continue;; esac
  [ "$u" -ge 1000 ] 2>/dev/null || [ "$u" -eq 0 ] || continue
  l=$(last -w -n 1 "$n" 2>/dev/null | head -n 1)
  case "$l" in ""|wtmp*|btmp*) ;; *) echo "@@L|$n|$l";; esac
done
true
"#;

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn when_of(line: &str) -> Option<String> {
    let t: Vec<&str> = line.split_whitespace().collect();
    let i = t.iter().position(|x| WEEKDAYS.contains(x))?;
    Some(t[i..(i + 4).min(t.len())].join(" "))
}

fn parse_users(out: &str) -> UsersInfo {
    let mut info = UsersInfo::default();
    let mut today = 0i64;
    let mut shadow: HashMap<String, (String, bool)> = HashMap::new();
    let mut keys: HashMap<String, u32> = HashMap::new();
    let mut last: HashMap<String, String> = HashMap::new();
    let mut nopw: HashSet<String> = HashSet::new();
    let mut have_shadow = false;
    let mut gnames: HashMap<u32, String> = HashMap::new();
    for line in out.lines() {
        let Some((tag, rest)) = line.strip_prefix("@@").and_then(|l| l.split_once('|')) else { continue };
        let p: Vec<&str> = rest.split('|').collect();
        match tag {
            "T" => today = rest.trim().parse().unwrap_or(0),
            "U" if p.len() >= 6 => {
                let n = p.len();
                let uid = p[1].parse().unwrap_or(0);
                info.users.push(UserRow {
                    name: p[0].into(),
                    uid,
                    gid: p[2].parse().unwrap_or(0),
                    full_name: p[3..n - 2].join("|").split(',').next().unwrap_or("").trim().into(),
                    home: p[n - 2].into(),
                    shell: p[n - 1].into(),
                    can_login: !(p[n - 1].is_empty() || p[n - 1].ends_with("/nologin") || p[n - 1].ends_with("/false")),
                    system: (uid < 1000 && uid != 0) || uid >= 60000,
                    state: "unknown".into(),
                    ..Default::default()
                });
            }
            "G" if p.len() >= 3 => {
                let gid = p[1].parse().unwrap_or(0);
                gnames.insert(gid, p[0].into());
                info.groups.push(GroupRow {
                    name: p[0].into(),
                    gid,
                    members: p[2].split(',').filter(|m| !m.is_empty()).map(String::from).collect(),
                    system: gid < 1000 || gid >= 60000,
                });
            }
            "SH" => info.shells.push(rest.trim().into()),
            "S" if p.len() >= 3 => {
                have_shadow = true;
                let expired = p.get(2).and_then(|e| e.trim().parse::<i64>().ok()).is_some_and(|e| e >= 0 && e <= today);
                shadow.insert(p[0].into(), (p[1].into(), expired));
            }
            "N" => { nopw.insert(rest.trim().into()); }
            "K" if p.len() >= 2 => { keys.insert(p[0].into(), p[1].trim().parse().unwrap_or(0)); }
            "L" => {
                if let Some((n, l)) = rest.split_once('|') {
                    if let Some(w) = when_of(l) { last.insert(n.into(), w); }
                }
            }
            _ => {}
        }
    }
    info.limited = !have_shadow;
    info.admin_group = ["sudo", "wheel", "admin"].iter().find(|g| info.groups.iter().any(|x| x.name == **g)).map(|g| g.to_string()).unwrap_or_default();
    for u in info.users.iter_mut() {
        u.primary_group = gnames.get(&u.gid).cloned().unwrap_or_default();
        u.groups = info.groups.iter().filter(|g| g.members.contains(&u.name)).map(|g| g.name.clone()).collect();
        u.admin = !info.admin_group.is_empty() && (u.groups.contains(&info.admin_group) || u.primary_group == info.admin_group);
        if let Some((s, e)) = shadow.get(&u.name) {
            u.state = s.clone();
            u.expired = *e;
        }
        u.keys = keys.get(&u.name).copied().unwrap_or(0);
        u.nopasswd = nopw.contains(&u.name);
        u.last_login = last.get(&u.name).cloned().unwrap_or_default();
    }
    info.users.sort_by(|a, b| (a.system, a.uid).cmp(&(b.system, b.uid)));
    info.groups.sort_by(|a, b| (a.system, &a.name).cmp(&(b.system, &b.name)));
    info
}

#[tauri::command]
pub async fn users_list(state: State<'_, AppState>, id: String) -> Res<UsersInfo> {
    let c = conn(&state, &id)?;
    let o = c.run(USERS_SCRIPT, true, None).await?;
    if o.code == Some(0) && o.stdout.contains("@@U|") {
        return Ok(parse_users(&o.stdout));
    }
    // No sudo: still show who exists, read-only.
    let o = c.run(USERS_SCRIPT, false, None).await?;
    if o.stdout.contains("@@U|") {
        let mut info = parse_users(&o.stdout);
        info.limited = true;
        return Ok(info);
    }
    Err(friendly(fail_text(&o)))
}

fn user_exists_check(name: &str) -> String {
    format!("getent passwd {} >/dev/null || {{ echo 'That user no longer exists.' >&2; exit 2; }}\n", sq(name))
}

fn clean_text(s: &str, max: usize) -> Res<String> {
    let s = s.trim();
    if s.chars().count() > max || s.chars().any(|c| c.is_control() || c == ':' || c == ',') {
        return Err("Names can't contain commas, colons or line breaks".into());
    }
    Ok(s.to_string())
}

fn check_password(p: &str) -> Res<()> {
    if p.is_empty() || p.contains(['\n', '\r', '\0']) || p.len() > 256 {
        return Err("That password can't be used".into());
    }
    Ok(())
}

const ADMIN_GROUP: &str = "ag=$(for g in sudo wheel admin; do getent group $g >/dev/null && { echo $g; break; }; done)\n";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewUser {
    name: String,
    full_name: String,
    shell: String,
    password: String,
    admin: bool,
    groups: Vec<String>,
    force_change: bool,
    key: String,
}

#[tauri::command]
pub async fn user_create(state: State<'_, AppState>, id: String, req: NewUser) -> Res<()> {
    if !valid_name(&req.name) {
        return Err("Usernames use lowercase letters, numbers, - and _, and must start with a letter".into());
    }
    if !req.shell.starts_with('/') || !req.shell.chars().all(|c| c.is_ascii_alphanumeric() || "/_.-".contains(c)) {
        return Err("Invalid shell".into());
    }
    let full = clean_text(&req.full_name, 80)?;
    if !req.groups.iter().all(|g| valid_name(g)) {
        return Err("Invalid group name".into());
    }
    if !req.password.is_empty() {
        check_password(&req.password)?;
    }
    let key = req.key.trim().to_string();
    if !key.is_empty() {
        check_keys(&key)?;
    }
    let c = conn(&state, &id)?;
    let n = sq(&req.name);
    let mut s = String::from("set -e\n");
    s.push_str(&format!("if getent passwd {n} >/dev/null; then echo 'A user with that name already exists.' >&2; exit 2; fi\n"));
    s.push_str(&format!("grep -qxF {} /etc/shells || {{ echo 'That shell is not installed on this server.' >&2; exit 2; }}\n", sq(&req.shell)));
    for g in &req.groups {
        s.push_str(&format!("getent group {} >/dev/null || {{ echo 'Group {g} does not exist.' >&2; exit 2; }}\n", sq(g)));
    }
    s.push_str(ADMIN_GROUP);
    if req.admin {
        s.push_str("[ -n \"$ag\" ] || { echo 'This server has no sudo/wheel/admin group.' >&2; exit 2; }\n");
    }
    s.push_str(&format!("useradd -m -s {} -c {} {n}\n", sq(&req.shell), sq(&full)));
    let mut stdin = None;
    if !req.password.is_empty() {
        s.push_str(&format!("IFS= read -r line; if ! printf '%s\\n' \"$line\" | chpasswd; then userdel -r {n} >/dev/null 2>&1; echo 'The password was rejected, so the user was not created.' >&2; exit 2; fi\n"));
        if req.force_change {
            s.push_str(&format!("chage -d 0 {n}\n"));
        }
        stdin = Some(format!("{}:{}\n", req.name, req.password).into_bytes());
    }
    let mut groups = req.groups.clone();
    if req.admin {
        groups.push("$ag".into());
    }
    if !groups.is_empty() {
        let list = groups.iter().map(|g| if g == "$ag" { "$ag".to_string() } else { g.clone() }).collect::<Vec<_>>().join(",");
        s.push_str(&format!("usermod -aG \"{list}\" {n}\n"));
    }
    sh(&c, &s, stdin).await?;
    if !key.is_empty() {
        write_keys(&c, &req.name, &key).await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn user_update(state: State<'_, AppState>, id: String, name: String, full_name: String, shell: String) -> Res<()> {
    if !valid_name(&name) || !shell.starts_with('/') || !shell.chars().all(|c| c.is_ascii_alphanumeric() || "/_.-".contains(c)) {
        return Err("Invalid user or shell".into());
    }
    let full = clean_text(&full_name, 80)?;
    let c = conn(&state, &id)?;
    let s = format!(
        "set -e\n{}grep -qxF {sh} /etc/shells || {{ echo 'That shell is not installed on this server.' >&2; exit 2; }}\nusermod -c {fc} -s {sh} {n}",
        user_exists_check(&name),
        sh = sq(&shell),
        fc = sq(&full),
        n = sq(&name)
    );
    sh(&c, &s, None).await.map(|_| ())
}

#[tauri::command]
pub async fn user_set_groups(state: State<'_, AppState>, id: String, name: String, groups: Vec<String>) -> Res<()> {
    if !valid_name(&name) || !groups.iter().all(|g| valid_name(g)) {
        return Err("Invalid user or group".into());
    }
    let c = conn(&state, &id)?;
    let me = whoami(&c).await?;
    let mut s = format!("set -e\n{}{ADMIN_GROUP}", user_exists_check(&name));
    for g in &groups {
        s.push_str(&format!("getent group {} >/dev/null || {{ echo 'Group {g} does not exist.' >&2; exit 2; }}\n", sq(g)));
    }
    if name == me && me != "root" {
        // Never let someone remove their own administrator access from under their feet.
        s.push_str(&format!(
            "if [ -n \"$ag\" ] && id -nG {n} | tr ' ' '\\n' | grep -qx \"$ag\" && ! echo ',{list},' | grep -q \",$ag,\"; then echo \"You can't remove your own administrator access.\" >&2; exit 2; fi\n",
            n = sq(&name),
            list = groups.join(",")
        ));
    }
    s.push_str(&format!("usermod -G {} {}", sq(&groups.join(",")), sq(&name)));
    sh(&c, &s, None).await.map(|_| ())
}

#[tauri::command]
pub async fn user_password(state: State<'_, AppState>, id: String, name: String, password: String, force_change: bool) -> Res<()> {
    if !valid_name(&name) {
        return Err("Invalid user".into());
    }
    check_password(&password)?;
    let c = conn(&state, &id)?;
    let mut s = format!("set -e\n{}IFS= read -r line\nprintf '%s\\n' \"$line\" | chpasswd\n", user_exists_check(&name));
    if force_change {
        s.push_str(&format!("chage -d 0 {}\n", sq(&name)));
    }
    sh(&c, &s, Some(format!("{name}:{password}\n").into_bytes())).await.map(|_| ())
}

#[tauri::command]
pub async fn user_set_enabled(state: State<'_, AppState>, id: String, name: String, enabled: bool) -> Res<()> {
    if !valid_name(&name) {
        return Err("Invalid user".into());
    }
    let c = conn(&state, &id)?;
    if !enabled && name == whoami(&c).await? {
        return Err("You can't disable the account this app is signed in with.".into());
    }
    let n = sq(&name);
    let s = if enabled {
        // Only drop the password lock when a real hash sits behind it; unlocking a bare "!" would leave no password at all.
        format!(
            "set -e\n{}h=$(getent shadow {n} | cut -d: -f2)\nrest=${{h#!}}\ncase \"$rest\" in ''|'!'*|'*'*) ;; *) usermod -U {n};; esac\nusermod -e '' {n}",
            user_exists_check(&name)
        )
    } else {
        format!("set -e\n{}usermod -L -e 1 {n}\nloginctl terminate-user {n} >/dev/null 2>&1 || true", user_exists_check(&name))
    };
    sh(&c, &s, None).await.map(|_| ())
}

#[tauri::command]
pub async fn user_nopasswd(state: State<'_, AppState>, id: String, name: String, enable: bool) -> Res<()> {
    if !valid_name(&name) {
        return Err("Invalid user".into());
    }
    let c = conn(&state, &id)?;
    let file = format!("/etc/sudoers.d/90-edgepane-{name}");
    if !enable && name == whoami(&c).await? && !c.is_root {
        return Err("Passwordless sudo can't be turned off for the account this app is signed in with.".into());
    }
    let s = if enable {
        format!(
            "set -e\n{}[ -d /etc/sudoers.d ] || {{ echo 'This server has no /etc/sudoers.d folder.' >&2; exit 2; }}\nf=$(mktemp)\ncat > \"$f\"\nchmod 440 \"$f\"\nif visudo -cf \"$f\" >/dev/null 2>&1; then install -m 440 -o root -g root \"$f\" {file}; rm -f \"$f\"; else rm -f \"$f\"; echo 'The sudo rule did not validate, so nothing was changed.' >&2; exit 2; fi",
            user_exists_check(&name),
            file = sq(&file)
        )
    } else {
        format!("rm -f {}", sq(&file))
    };
    let stdin = enable.then(|| format!("{name} ALL=(ALL) NOPASSWD:ALL\n").into_bytes());
    sh(&c, &s, stdin).await.map(|_| ())
}

#[tauri::command]
pub async fn user_delete(state: State<'_, AppState>, id: String, name: String, remove_home: bool) -> Res<()> {
    if !valid_name(&name) {
        return Err("Invalid user".into());
    }
    let c = conn(&state, &id)?;
    if name == "root" || name == whoami(&c).await? {
        return Err("You can't delete root or the account this app is signed in with.".into());
    }
    let n = sq(&name);
    let flag = if remove_home { "-r " } else { "" };
    let s = format!(
        "set -e\n{}u=$(id -u {n})\n[ \"$u\" -ge 1000 ] && [ \"$u\" -lt 60000 ] || {{ echo 'System accounts can only be removed from the terminal.' >&2; exit 2; }}\nuserdel {flag}{n}\nrm -f {}",
        user_exists_check(&name),
        sq(&format!("/etc/sudoers.d/90-edgepane-{name}"))
    );
    sh(&c, &s, None).await.map(|_| ())
}

#[tauri::command]
pub async fn group_create(state: State<'_, AppState>, id: String, name: String) -> Res<()> {
    if !valid_name(&name) {
        return Err("Group names use lowercase letters, numbers, - and _".into());
    }
    sh(conn(&state, &id)?.as_ref(), &format!("groupadd {}", sq(&name)), None).await.map(|_| ())
}

#[tauri::command]
pub async fn group_delete(state: State<'_, AppState>, id: String, name: String) -> Res<()> {
    if !valid_name(&name) {
        return Err("Invalid group".into());
    }
    let n = sq(&name);
    let s = format!(
        "set -e\ngid=$(getent group {n} | cut -d: -f3)\n[ -n \"$gid\" ] || {{ echo 'That group no longer exists.' >&2; exit 2; }}\n[ \"$gid\" -ge 1000 ] && [ \"$gid\" -lt 60000 ] || {{ echo 'System groups can only be removed from the terminal.' >&2; exit 2; }}\nif getent passwd | awk -F: -v g=\"$gid\" '$4==g {{f=1}} END {{exit !f}}'; then echo 'A user has this as their main group, so it can not be removed.' >&2; exit 2; fi\ngroupdel {n}"
    );
    sh(conn(&state, &id)?.as_ref(), &s, None).await.map(|_| ())
}

#[tauri::command]
pub async fn group_members(state: State<'_, AppState>, id: String, name: String, members: Vec<String>) -> Res<()> {
    if !valid_name(&name) || !members.iter().all(|m| valid_name(m)) {
        return Err("Invalid group or member".into());
    }
    let c = conn(&state, &id)?;
    let me = whoami(&c).await?;
    let mut s = String::from("set -e\n");
    s.push_str(ADMIN_GROUP);
    for m in &members {
        s.push_str(&format!("getent passwd {} >/dev/null || {{ echo 'User {m} does not exist.' >&2; exit 2; }}\n", sq(m)));
    }
    if me != "root" && !members.contains(&me) {
        s.push_str(&format!("if [ {} = \"$ag\" ]; then echo \"You can't remove yourself from the administrator group.\" >&2; exit 2; fi\n", sq(&name)));
    }
    s.push_str(&format!("gpasswd -M {} {}", sq(&members.join(",")), sq(&name)));
    sh(&c, &s, None).await.map(|_| ())
}

#[tauri::command]
pub async fn names_list(state: State<'_, AppState>, id: String) -> Res<HashMap<String, Vec<String>>> {
    let out = conn(&state, &id)?.run_ok("getent passwd | cut -d: -f1; echo @@; getent group | cut -d: -f1", false).await?;
    let (u, g) = out.split_once("@@").unwrap_or((out.as_str(), ""));
    let list = |s: &str| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect::<Vec<_>>();
    Ok(HashMap::from([("users".to_string(), list(u)), ("groups".to_string(), list(g))]))
}

// ----------------------------------------------------------------- ssh keys

fn is_key_type(t: &str) -> bool {
    t.starts_with("ssh-") || t.starts_with("ecdsa-sha2-") || t.starts_with("sk-ssh-") || t.starts_with("sk-ecdsa-")
}

fn check_keys(text: &str) -> Res<()> {
    if text.len() > 100_000 || text.contains('\0') {
        return Err("The key list is too large".into());
    }
    for l in text.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if !l.split_whitespace().any(is_key_type) {
            return Err(format!("'{}' does not look like an SSH public key", l.chars().take(40).collect::<String>()));
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn ssh_keys_read(state: State<'_, AppState>, id: String, name: String) -> Res<String> {
    if !valid_name(&name) {
        return Err("Invalid user".into());
    }
    let s = format!("h=$(getent passwd {n} | cut -d: -f6)\n[ -n \"$h\" ] && cat \"$h/.ssh/authorized_keys\" 2>/dev/null\ntrue", n = sq(&name));
    sh(conn(&state, &id)?.as_ref(), &s, None).await
}

async fn write_keys(c: &Conn, name: &str, text: &str) -> Res<()> {
    let n = sq(name);
    let s = format!(
        "set -e\nh=$(getent passwd {n} | cut -d: -f6)\n[ -n \"$h\" ] && [ -d \"$h\" ] || {{ echo 'This user has no home folder.' >&2; exit 2; }}\ng=$(id -gn {n})\ninstall -d -m 700 -o {n} -g \"$g\" \"$h/.ssh\"\ncat > \"$h/.ssh/authorized_keys.edge-new\"\nchmod 600 \"$h/.ssh/authorized_keys.edge-new\"\nchown {n}:\"$g\" \"$h/.ssh/authorized_keys.edge-new\"\nmv -f \"$h/.ssh/authorized_keys.edge-new\" \"$h/.ssh/authorized_keys\""
    );
    let mut text = text.to_string();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    sh(c, &s, Some(text.into_bytes())).await.map(|_| ())
}

#[tauri::command]
pub async fn ssh_keys_write(state: State<'_, AppState>, id: String, name: String, text: String) -> Res<()> {
    if !valid_name(&name) {
        return Err("Invalid user".into());
    }
    check_keys(&text)?;
    let read = format!("h=$(getent passwd {} | cut -d: -f6); [ -n \"$h\" ] && cat \"$h/.ssh/authorized_keys\"", sq(&name));
    crate::store::capture(&state, &id, "keys", &name, &read, true, "before edit").await;
    write_keys(conn(&state, &id)?.as_ref(), &name, &text).await
}

// ----------------------------------------------------------------- activity

#[derive(Serialize, Debug, PartialEq)]
pub struct Login {
    user: String,
    tty: String,
    host: String,
    when: String,
    active: bool,
}

#[derive(Serialize)]
pub struct Activity {
    recent: Vec<Login>,
    failed: Vec<Login>,
}

fn parse_last(l: &str) -> Option<Login> {
    let t: Vec<&str> = l.split_whitespace().collect();
    if t.len() < 5 || ["reboot", "shutdown", "runlevel"].contains(&t[0]) || l.starts_with("wtmp") || l.starts_with("btmp") {
        return None;
    }
    let i = t.iter().position(|x| WEEKDAYS.contains(x))?;
    if i < 2 {
        return None;
    }
    Some(Login {
        user: t[0].into(),
        tty: t[1].into(),
        host: if i >= 3 { t[2].into() } else { String::new() },
        when: t[i..(i + 4).min(t.len())].join(" "),
        active: l.contains("still logged in"),
    })
}

#[tauri::command]
pub async fn login_activity(state: State<'_, AppState>, id: String) -> Res<Activity> {
    let out = sh(
        conn(&state, &id)?.as_ref(),
        "echo '@@LAST'; last -w -n 80 2>/dev/null; echo '@@BAD'; lastb -w -n 300 2>/dev/null; true",
        None,
    )
    .await?;
    let (mut recent, mut failed, mut bad) = (Vec::new(), Vec::new(), false);
    for l in out.lines() {
        if l == "@@LAST" {
            continue;
        }
        if l == "@@BAD" {
            bad = true;
            continue;
        }
        if let Some(x) = parse_last(l) {
            if bad { failed.push(x) } else { recent.push(x) }
        }
    }
    Ok(Activity { recent, failed })
}

// -------------------------------------------------------------- permissions

#[derive(Serialize)]
pub struct PathInfo {
    mode: String,
    owner: String,
    group: String,
    is_dir: bool,
}

#[tauri::command]
pub async fn path_info(state: State<'_, AppState>, id: String, path: String, sudo: bool) -> Res<PathInfo> {
    let out = conn(&state, &id)?.run_ok(&format!("stat -c '%a|%U|%G|%F' -- {}", sq(&path)), sudo).await?;
    let p: Vec<&str> = out.trim().splitn(4, '|').collect();
    if p.len() < 4 {
        return Err("Could not read permissions".into());
    }
    Ok(PathInfo { mode: p[0].into(), owner: p[1].into(), group: p[2].into(), is_dir: p[3].contains("directory") })
}

fn valid_owner(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

#[tauri::command]
pub async fn path_perms(
    state: State<'_, AppState>,
    id: String,
    path: String,
    mode: Option<String>,
    owner: Option<String>,
    group: Option<String>,
    recursive: bool,
    sudo: bool,
) -> Res<()> {
    // Same rule as delete: never touch the top of the filesystem.
    let depth = path.split('/').filter(|p| !p.is_empty()).count();
    if !path.starts_with('/') || depth < 2 || path.split('/').any(|p| p == "..") {
        return Err(format!("Refusing to change '{path}': use an absolute path at least two levels deep"));
    }
    let c = conn(&state, &id)?;
    let r = if recursive { "-R " } else { "" };
    let mut s = String::from("set -e\n");
    if let Some(m) = mode.as_deref().filter(|m| !m.is_empty()) {
        if !(3..=4).contains(&m.len()) || !m.chars().all(|c| ('0'..='7').contains(&c)) {
            return Err("Permissions must be an octal number like 644".into());
        }
        s.push_str(&format!("chmod {r}{m} -- {}\n", sq(&path)));
    }
    let (o, g) = (owner.unwrap_or_default(), group.unwrap_or_default());
    if !o.is_empty() || !g.is_empty() {
        if (!o.is_empty() && !valid_owner(&o)) || (!g.is_empty() && !valid_owner(&g)) {
            return Err("Invalid owner or group name".into());
        }
        s.push_str(&format!("chown {r}{o}:{g} -- {}\n", sq(&path)));
    }
    c.run_ok(&s, sudo).await.map(|_| ())
}

// -------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const UFW: &str = "Status: active\n\n     To                         Action      From\n     --                         ------      ----\n[ 1] 22/tcp                     ALLOW IN    Anywhere                   # SSH\n[ 2] 80,443/tcp                 ALLOW IN    203.0.113.0/24\n[ 3] 22/tcp (v6)                ALLOW IN    Anywhere (v6)              # SSH\n[ 4] Nginx Full                 ALLOW IN    Anywhere\n[ 5] Anywhere                   DENY IN     198.51.100.9\n[ 6] 25/tcp                     REJECT OUT  Anywhere\n[10] 8000:8100/udp              LIMIT IN    Anywhere\n";

    #[test]
    fn ufw_rules_merge_v6_twin() {
        let r = parse_ufw_rules(UFW);
        assert_eq!(r.len(), 6);
        assert_eq!((r[0].port.as_str(), r[0].proto.as_str(), r[0].family.as_str(), r[0].comment.as_str()), ("22", "tcp", "both", "SSH"));
        assert_eq!(r[0].refs.iter().map(|x| x.n).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(r[1].port, "80,443");
        assert_eq!(r[1].from, "203.0.113.0/24");
        assert_eq!(r[2].label, "Nginx Full");
        assert_eq!((r[3].action.as_str(), r[3].from.as_str(), r[3].port.as_str()), ("deny", "198.51.100.9", ""));
        assert_eq!((r[4].action.as_str(), r[4].direction.as_str()), ("reject", "out"));
        assert_eq!((r[5].action.as_str(), r[5].port.as_str(), r[5].refs[0].n), ("limit", "8000-8100", 10));
    }

    #[test]
    fn ufw_ref_text_is_collapsed_for_verification() {
        let r = parse_ufw_rules(UFW);
        assert_eq!(r[0].refs[0].text, "22/tcp ALLOW IN Anywhere # SSH");
    }

    #[test]
    fn ufw_defaults() {
        let v = "Status: active\nLogging: on (low)\nDefault: deny (incoming), allow (outgoing), disabled (routed)\n";
        assert_eq!(parse_ufw_defaults(v), ("deny".into(), "allow".into()));
    }

    #[test]
    fn firewalld_list_all() {
        let out = "public (active)\n  target: default\n  services: cockpit ssh\n  ports: 8080/tcp 9000-9100/udp\n  protocols: \n  rich rules: \n\trule family=\"ipv4\" source address=\"1.2.3.4\" port port=\"80\" protocol=\"tcp\" drop\n";
        let (r, t) = parse_firewalld(out);
        assert_eq!(t, "default");
        assert_eq!(r.len(), 5);
        assert_eq!((r[0].label.as_str(), r[0].refs[0].text.as_str()), ("cockpit", "service:cockpit"));
        assert_eq!((r[2].port.as_str(), r[2].proto.as_str()), ("8080", "tcp"));
        assert_eq!((r[4].action.as_str(), r[4].from.as_str(), r[4].port.as_str(), r[4].family.as_str()), ("deny", "1.2.3.4", "80", "v4"));
    }

    #[test]
    fn listening_ports() {
        let out = "Netid State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\ntcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=1,fd=3))\ntcp LISTEN 0 128 [::]:22 [::]:* users:((\"sshd\",pid=1,fd=4))\ntcp LISTEN 0 4096 127.0.0.1:3306 0.0.0.0:* users:((\"mariadbd\",pid=9,fd=3))\nudp UNCONN 0 0 127.0.0.53%lo:53 0.0.0.0:*\n";
        let l = parse_listening(out);
        assert_eq!(l.len(), 3);
        assert!(l.iter().any(|x| x.port == 22 && !x.local && x.process == "sshd"));
        assert!(l.iter().any(|x| x.port == 3306 && x.local));
        assert!(l.iter().any(|x| x.port == 53 && x.proto == "udp" && x.local));
    }

    #[test]
    fn ufw_command_building() {
        let r = |a: &str, d: &str, p: &str, port: &str, from: &str| NewRule { action: a.into(), direction: d.into(), proto: p.into(), port: port.into(), from: from.into(), comment: "it's web".into() };
        assert_eq!(ufw_add_cmd(&r("allow", "in", "tcp", "80", "")).unwrap(), "ufw allow in proto tcp from any to any port 80 comment 'it'\\''s web'");
        assert_eq!(ufw_add_cmd(&r("deny", "in", "", "", "198.51.100.9")).unwrap(), "ufw deny in from 198.51.100.9 to any comment 'it'\\''s web'");
        assert_eq!(ufw_add_cmd(&r("allow", "in", "tcp", "8000-8100", "10.0.0.0/24")).unwrap(), "ufw allow in proto tcp from 10.0.0.0/24 to any port 8000:8100 comment 'it'\\''s web'");
        assert!(ufw_add_cmd(&r("allow", "in", "", "80,443", "")).is_err(), "lists need a protocol");
        assert!(ufw_add_cmd(&r("allow", "in", "tcp", "80; rm -rf /", "")).is_err());
        assert!(ufw_add_cmd(&r("allow", "in", "tcp", "80", "1.2.3.4; reboot")).is_err());
        assert!(ufw_add_cmd(&r("allow", "in", "tcp", "70000", "")).is_err());
        assert!(ufw_add_cmd(&r("allow", "in", "", "", "")).is_err());
        assert!(ufw_add_cmd(&r("limit", "out", "tcp", "22", "")).is_err());
    }

    #[test]
    fn firewalld_command_building() {
        let r = |a: &str, p: &str, port: &str, from: &str| NewRule { action: a.into(), direction: "in".into(), proto: p.into(), port: port.into(), from: from.into(), comment: String::new() };
        let c = fwd_add_cmds(&r("allow", "tcp", "80,443", ""), "public").unwrap();
        assert_eq!(c, vec!["firewall-cmd --permanent --zone=public --add-port=80/tcp", "firewall-cmd --permanent --zone=public --add-port=443/tcp"]);
        let c = fwd_add_cmds(&r("deny", "", "", "1.2.3.4"), "public").unwrap();
        assert_eq!(c, vec!["firewall-cmd --permanent --zone=public --add-rich-rule='rule family=\"ipv4\" source address=\"1.2.3.4\" drop'"]);
        assert!(fwd_add_cmds(&r("limit", "tcp", "22", ""), "public").is_err());
    }

    #[test]
    fn users_and_groups() {
        let out = "@@T|20000\n@@U|root|0|0|root|/root|/bin/bash\n@@U|ada|1000|1000|Ada Lovelace,,,|/home/ada|/bin/bash\n@@U|www-data|33|33|www-data|/var/www|/usr/sbin/nologin\n@@G|root|0|\n@@G|sudo|27|ada\n@@G|ada|1000|\n@@G|dev|1001|ada\n@@S|root|locked|\n@@S|ada|pass|19999\n@@K|ada|2\n@@L|ada|ada pts/0 1.2.3.4 Mon Dec  8 10:00 still logged in\n@@N|ada\n";
        let i = parse_users(out);
        assert!(!i.limited);
        assert_eq!(i.admin_group, "sudo");
        let ada = i.users.iter().find(|u| u.name == "ada").unwrap();
        assert!(ada.admin && ada.nopasswd && ada.expired);
        assert_eq!((ada.keys, ada.full_name.as_str(), ada.last_login.as_str()), (2, "Ada Lovelace", "Mon Dec 8 10:00"));
        assert_eq!(ada.groups, vec!["sudo", "dev"]);
        let www = i.users.iter().find(|u| u.name == "www-data").unwrap();
        assert!(www.system && !www.can_login);
        assert_eq!(i.users.last().unwrap().name, "www-data");
    }

    #[test]
    fn last_lines() {
        let l = parse_last("ada      pts/0        203.0.113.5      Mon Dec  8 10:00   still logged in").unwrap();
        assert_eq!((l.user.as_str(), l.host.as_str(), l.when.as_str(), l.active), ("ada", "203.0.113.5", "Mon Dec 8 10:00", true));
        let l = parse_last("bob      tty1                          Tue Dec  2 09:12 - 09:40  (00:28)").unwrap();
        assert_eq!((l.host.as_str(), l.active), ("", false));
        assert!(parse_last("reboot   system boot  5.15.0 Mon Dec  8 09:00   still running").is_none());
        assert!(parse_last("wtmp begins Mon Dec  1 00:00:01 2026").is_none());
    }

    #[test]
    fn validators() {
        assert!(valid_name("deploy") && valid_name("_svc-1") && !valid_name("Root") && !valid_name("a b") && !valid_name("-x") && !valid_name(""));
        assert!(valid_addr("10.0.0.0/8") && valid_addr("2001:db8::/32") && !valid_addr("10.0.0.0/33") && !valid_addr("a;b"));
        assert!(check_keys("ssh-ed25519 AAAA user@host\n# c\n").is_ok());
        assert!(check_keys("command=\"x\" ssh-rsa AAAA").is_ok());
        assert!(check_keys("rm -rf /").is_err());
    }
}
