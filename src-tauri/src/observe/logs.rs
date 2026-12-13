use super::*;

// ------------------------------------------------------------------ logs

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LogQ {
    pub(super) unit: String,
    /// highest numeric priority to include (3 = errors and worse)
    pub(super) priority: Option<u8>,
    /// 15m | 1h | 6h | 24h | 7d | boot
    pub(super) since: String,
    pub(super) text: String,
    pub(super) lines: u32,
    /// a well-known log file instead of the journal
    pub(super) file: String,
    pub(super) sudo: bool,
}

const LOG_FILES: [&str; 15] = [
    "/var/log/syslog", "/var/log/messages", "/var/log/auth.log", "/var/log/secure", "/var/log/kern.log", "/var/log/dmesg", "/var/log/nginx/error.log", "/var/log/nginx/access.log",
    "/var/log/apache2/error.log", "/var/log/httpd/error_log", "/var/log/httpd/access_log", "/var/log/mysql/error.log", "/var/log/fail2ban.log", "/var/log/ufw.log", "/var/log/cron",
];

pub(crate) fn supported_log_file(path: &str) -> bool {
    LOG_FILES.contains(&path) || (path.starts_with('/')
        && path.len() <= 4096
        && !path.chars().any(char::is_control)
        && !matches!(path.split('/').nth(1), Some("proc" | "sys" | "dev"))
        && path.to_ascii_lowercase().ends_with(".log")
        && !path[1..].split('/').any(|part| matches!(part, "" | "." | "..")))
}

// Validate the open descriptor and read that same descriptor. A configured
// log path must not redirect an elevated read to another file.
fn read_log(path: &str, count: u32) -> String {
    let path = sq(path);
    format!(r#"[ -f {path} ] && [ -r {path} ] && [ ! -L {path} ] &&
        exec 3< {path} &&
        [ -f /proc/self/fd/3 ] && [ "$(readlink /proc/self/fd/3)" = {path} ]"#)
        + &format!(" && tail -n {count} <&3")
}

/// Short label shown next to each line when every log is read at once.
fn log_label(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match (path, name) {
        ("/var/log/nginx/error.log", _) => "nginx error",
        ("/var/log/nginx/access.log", _) => "nginx access",
        ("/var/log/apache2/error.log", _) => "apache error",
        ("/var/log/mysql/error.log", _) => "mysql error",
        (_, n) => n,
    }
}

/// `file == "*"`: the journal plus every well-known log file that exists, each line tagged `[source]`.
/// `lines` applies to each source, so a quiet log is never crowded out by a busy one.
fn all_logs_script(q: &LogQ, lines: u32, grep: &str, fetch: u32) -> Res<String> {
    let unit = if q.unit.is_empty() {
        String::new()
    } else if safe_name(&q.unit) {
        format!(" -u {}", sq(&q.unit))
    } else {
        return Err("Invalid unit".into());
    };
    let prio = q.priority.filter(|p| *p <= 7).map(|p| format!(" -p {p}")).unwrap_or_default();
    let since = since_arg(&q.since);
    let mut s = String::new();
    s.push_str(&format!(
        "if command -v journalctl >/dev/null 2>&1; then journalctl --no-pager -o short-iso -n {fetch}{unit}{prio}{since} 2>/dev/null{grep} | tail -n {lines} | sed 's/^/[journal] /'; fi\n"
    ));
    if q.unit.is_empty() {
        for f in LOG_FILES {
            let label = log_label(f);
            let read = read_log(f, fetch);
            s.push_str(&format!("( {read} ) 2>/dev/null{grep} | tail -n {lines} | sed 's/^/[{label}] /'\n"));
        }
    }
    s.push_str("true");
    Ok(s)
}

fn since_arg(s: &str) -> &'static str {
    match s {
        "15m" => " --since '-15 min'",
        "1h" => " --since '-1 hour'",
        "6h" => " --since '-6 hours'",
        "24h" => " --since '-24 hours'",
        "7d" => " --since '-7 days'",
        "boot" => " -b",
        _ => "",
    }
}

pub(super) fn log_script(q: &LogQ) -> Res<String> {
    let lines = q.lines.clamp(50, 10000);
    let text = q.text.trim();
    let grep = if text.is_empty() { String::new() } else { format!(" | grep -i -F -- {}", sq(text)) };
    // When searching, look further back than the visible window so matches are not missed.
    let fetch = if text.is_empty() { lines } else { (lines * 4).max(20000) };
    if q.file == "*" {
        return all_logs_script(q, lines, &grep, fetch);
    }
    if !q.file.is_empty() {
        if !supported_log_file(&q.file) {
            return Err("That log file is not available".into());
        }
        let read = read_log(&q.file, fetch);
        return Ok(format!("{read}{grep} | tail -n {lines} || {{ echo 'Choose a readable regular log file with a direct path' >&2; exit 1; }}"));
    }
    let unit = if q.unit.is_empty() {
        String::new()
    } else if safe_name(&q.unit) {
        format!(" -u {}", sq(&q.unit))
    } else {
        return Err("Invalid unit".into());
    };
    let prio = q.priority.filter(|p| *p <= 7).map(|p| format!(" -p {p}")).unwrap_or_default();
    let since = since_arg(&q.since);
    Ok(format!(
        "command -v journalctl >/dev/null 2>&1 || {{ echo 'journalctl is not available on this server' >&2; exit 3; }}\njournalctl --no-pager -o short-iso -n {fetch}{unit}{prio}{since} 2>&1{grep} | tail -n {lines}"
    ))
}

#[tauri::command]
pub async fn logs_query(state: State<'_, AppState>, id: String, query: LogQ) -> Res<String> {
    let script = log_script(&query)?;
    let c = conn(&state, &id)?;
    let o = c.run(&script, query.sudo, None).await?;
    if o.code == Some(0) || !o.stdout.is_empty() {
        Ok(o.stdout)
    } else {
        Err(crate::admin::fail_text(&o))
    }
}

// ------------------------------------------------------------ find files

/// File and folder names matching `text`, for the global search. Skips pseudo filesystems and caps the result.
#[tauri::command]
pub async fn find_paths(state: State<'_, AppState>, id: String, text: String, sudo: bool) -> Res<Vec<String>> {
    let t = text.trim();
    if t.len() < 2 || t.len() > 100 || t.chars().any(|ch| ch == '\n' || ch == '\0') {
        return Ok(vec![]);
    }
    let c = conn(&state, &id)?;
    // `-iname` takes a glob, so escape its metacharacters to search for the literal text.
    let mut pat = String::new();
    for ch in t.chars() {
        if matches!(ch, '*' | '?' | '[' | ']' | '\\') {
            pat.push('\\');
        }
        pat.push(ch);
    }
    let cmd = format!(
        "timeout 8 find / -xdev -maxdepth 7 \\( -path /proc -o -path /sys -o -path /dev -o -path /run -o -path /snap -o -path /var/lib/docker -o -path '*/node_modules' -o -path '*/.git' \\) -prune -o -iname {} -print 2>/dev/null | head -n 40; true",
        sq(&format!("*{pat}*"))
    );
    let out = c.run(&cmd, sudo, None).await?;
    Ok(out.stdout.lines().filter(|l| !l.is_empty()).map(String::from).collect())
}
