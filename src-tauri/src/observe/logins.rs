use super::*;

#[derive(Serialize, Debug, PartialEq)]
pub struct FailedFrom {
    pub(super) ip: String,
    pub(super) count: u32,
    pub(super) users: Vec<String>,
    pub(super) last: String,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub(super) when: String,
    pub(super) user: String,
    pub(super) ip: String,
    pub(super) method: String,
    is_new: bool,
}

fn when_of(line: &str) -> String {
    let t = line.trim_start();
    if t.chars().next().is_some_and(|c| c.is_ascii_digit()) { t.chars().take(19).collect() } else { t.chars().take(15).collect() }
}

/// Failed and accepted SSH logins from journal or auth.log lines.
pub(super) fn parse_auth(text: &str) -> (Vec<FailedFrom>, Vec<Accepted>) {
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
