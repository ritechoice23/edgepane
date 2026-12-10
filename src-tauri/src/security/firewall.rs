use super::*;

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
}
