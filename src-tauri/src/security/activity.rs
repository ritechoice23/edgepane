use super::*;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_lines() {
        let l = parse_last("ada      pts/0        203.0.113.5      Mon Dec  8 10:00   still logged in").unwrap();
        assert_eq!((l.user.as_str(), l.host.as_str(), l.when.as_str(), l.active), ("ada", "203.0.113.5", "Mon Dec 8 10:00", true));
        let l = parse_last("bob      tty1                          Tue Dec  2 09:12 - 09:40  (00:28)").unwrap();
        assert_eq!((l.host.as_str(), l.active), ("", false));
        assert!(parse_last("reboot   system boot  5.15.0 Mon Dec  8 09:00   still running").is_none());
        assert!(parse_last("wtmp begins Mon Dec  1 00:00:01 2026").is_none());
    }
}
