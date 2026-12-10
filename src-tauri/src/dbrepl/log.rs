use super::*;

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
pub struct LogLine {
    /// as the server wrote it, normalised to `YYYY-MM-DDTHH:MM:SS` (the server's own clock and zone)
    pub time: String,
    /// "info", "warn" or "error"
    pub level: String,
    pub text: String,
}

#[derive(Serialize, Default, Debug)]
pub struct LogOut {
    pub lines: Vec<LogLine>,
    /// set when the log could not be read or had nothing about replication
    pub note: String,
}

/// Read the database's own log from the places a Linux server keeps it (systemd journal, then the usual files) and keep
/// only replication-related lines. The script takes no input, so nothing from the app is ever put into a command.
const MY_LOG: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin"
{
  journalctl --no-pager -q -o short-iso -n 3000 -u mysql -u mysqld -u mariadb 2>/dev/null
  for f in /var/log/mysql/error.log /var/log/mysqld.log /var/log/mariadb/mariadb.log /var/log/mysql/mysql.log; do [ -r "$f" ] && tail -n 3000 "$f"; done
} 2>/dev/null | grep -aiE 'replica|slave|replicat|binlog|gtid|relay[ -]?log|master|wsrep|\[Repl\]' | tail -n 300
"#;

const PG_LOG: &str = r#"PATH="$PATH:/usr/sbin:/usr/local/sbin"
{
  journalctl --no-pager -q -o short-iso -n 3000 -u 'postgresql*' 2>/dev/null
  for f in $(ls -t /var/log/postgresql/*.log /var/lib/pgsql/data/log/*.log /var/lib/pgsql/*/data/log/*.log /var/lib/postgresql/*/main/log/*.log 2>/dev/null | head -2); do [ -r "$f" ] && tail -n 3000 "$f"; done
} 2>/dev/null | grep -aiE 'walreceiver|wal receiver|wal sender|walsender|streaming|replication|standby|recovery|promot|timeline|logical replication|replication slot' | tail -n 300
"#;

/// `YYYY-MM-DD` at the start, all ASCII (so slicing the `str` there is always on a character boundary).
fn is_date(b: &[u8]) -> bool {
    b.len() >= 10 && b[..10].iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

/// `HH:MM:SS` at the start, all ASCII.
fn is_clock(b: &[u8]) -> bool {
    b.len() >= 8 && b[..8].iter().enumerate().all(|(i, c)| if i == 2 || i == 5 { *c == b':' } else { c.is_ascii_digit() })
}

/// Split one log line into (time, message). Understands the systemd journal (`short-iso`), the MySQL / MariaDB error
/// log and the PostgreSQL log; anything else gets an empty time.
pub fn parse_log_line(line: &str) -> (String, String) {
    let line = line.trim();
    let mut it = line.splitn(3, ' ');
    let (a, b, c) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
    // log lines can contain anything a user managed to get logged, so every check here is on ASCII bytes first
    if is_date(a.as_bytes()) {
        // PostgreSQL: "2026-12-09 10:00:00.123 UTC [123] LOG:  ..."
        if a.len() == 10 && is_clock(b.as_bytes()) {
            // an abbreviated zone name (UTC, CET…) follows the time
            let msg = match c.split_once(' ') {
                Some((z, rest)) if (2..=5).contains(&z.len()) && z.bytes().all(|x| x.is_ascii_uppercase()) => rest,
                _ => c,
            };
            return (format!("{a}T{}", &b[..8]), msg.to_string());
        }
        // journal / MySQL: "2026-12-09T10:00:00+0000 host proc[1]: msg" or "2026-12-09T10:00:00.12Z 5 [Warning] ..."
        if a.len() >= 19 && a.as_bytes()[10] == b'T' && is_clock(&a.as_bytes()[11..]) {
            let rest = [b, c].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" ");
            // journal lines carry "host unit[pid]: " before the message
            let rest = match rest.split_once("]: ") {
                Some((head, msg)) if head.contains('[') && !head.contains(' ') || head.split(' ').count() == 2 => msg.to_string(),
                _ => rest,
            };
            return (a[..19].to_string(), rest);
        }
    }
    (String::new(), line.to_string())
}

fn log_level(text: &str) -> &'static str {
    let l = text.to_lowercase();
    if l.contains("[error]") || l.contains("error:") || l.contains("fatal") || l.contains("panic") || l.contains(" error ") || l.contains("failed") {
        "error"
    } else if l.contains("[warning]") || l.contains("warning") || l.contains("terminating") || l.contains("could not") {
        "warn"
    } else {
        "info"
    }
}

/// Parsed, de-duplicated (the journal and the file often hold the same line), oldest first, newest 80.
pub fn parse_log(out: &str) -> Vec<LogLine> {
    let mut seen = std::collections::HashSet::new();
    let mut lines: Vec<LogLine> = out
        .lines()
        .filter_map(|l| {
            let (time, text) = parse_log_line(l);
            if time.is_empty() || text.is_empty() {
                return None;
            }
            let text: String = text.chars().take(400).collect();
            seen.insert((time.clone(), text.clone())).then(|| LogLine { level: log_level(&text).into(), time, text })
        })
        .collect();
    lines.sort_by(|a, b| a.time.cmp(&b.time));
    let skip = lines.len().saturating_sub(80);
    lines.split_off(skip)
}

#[tauri::command]
pub async fn db_replication_log(state: State<'_, AppState>, id: String, engine: String) -> Res<LogOut> {
    // Only for a database the user has signed in to here. Administrator rights (sudo) are used only when the user agreed
    // to let the app act as an administrator on this server; a session that signed in with its own credentials reads
    // the log with the SSH user's ordinary rights.
    let (s, e) = session(&state, &id, &engine)?;
    let c = conn(&state, &id)?;
    let out = c.run(if e == Engine::My { MY_LOG } else { PG_LOG }, s.managed, None).await?;
    let lines = parse_log(&out.stdout);
    let note = if !lines.is_empty() {
        String::new()
    } else if !s.managed {
        "This connection signed in with its own credentials, so the log is read without administrator rights and may not be readable by the SSH user.".into()
    } else if out.stderr.to_lowercase().contains("password") || out.stderr.to_lowercase().contains("sudo") {
        "The server log could not be read: the SSH user needs to be root or able to use sudo without a password.".into()
    } else {
        "No replication lines were found in the server log (or the log is somewhere this app does not look).".into()
    };
    Ok(LogOut { lines, note })
}
