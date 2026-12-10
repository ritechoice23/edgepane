use super::*;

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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn validators() {
        assert!(valid_name("deploy") && valid_name("_svc-1") && !valid_name("Root") && !valid_name("a b") && !valid_name("-x") && !valid_name(""));
        assert!(valid_addr("10.0.0.0/8") && valid_addr("2001:db8::/32") && !valid_addr("10.0.0.0/33") && !valid_addr("a;b"));
        assert!(check_keys("ssh-ed25519 AAAA user@host\n# c\n").is_ok());
        assert!(check_keys("command=\"x\" ssh-rsa AAAA").is_ok());
        assert!(check_keys("rm -rf /").is_err());
    }
}
