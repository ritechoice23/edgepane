use super::*;

#[tauri::command]
pub async fn paths_exist(state: State<'_, AppState>, id: String, patterns: Vec<String>) -> Res<Vec<String>> {
    if patterns.is_empty() || patterns.len() > 60 {
        return Ok(vec![]);
    }
    for p in &patterns {
        if !p.starts_with('/') || p.contains("..") || !p.chars().all(|c| c.is_ascii_alphanumeric() || "/._*?+-".contains(c)) {
            return Err(format!("Invalid path pattern: {p}"));
        }
    }
    let c = conn(&state, &id)?;
    let script = format!("for f in {}; do [ -f \"$f\" ] && echo \"$f\"; done; true", patterns.join(" "));
    let out = c.run_ok(&script, false).await.unwrap_or_default();
    Ok(out.lines().map(str::to_string).collect())
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// `key = value`, `[section]` headers, comments `;` or `#` (php.ini, php-fpm pools)
    Ini,
    /// `key = value`, `[section]` headers, comments `#` (mysql, postgres)
    Eq,
    /// `key value`, comments `#` (redis, sshd)
    Space,
    /// `key value;` with `block { }` sections, comments `#` (nginx)
    Directive,
}

impl Style {
    fn comments(self) -> &'static [char] {
        if self == Style::Ini { &[';', '#'] } else { &['#'] }
    }
}

/// Parse the value of `key` out of one line, if the line is an active setting of it.
fn parse_kv(line: &str, key: &str, style: Style) -> Option<String> {
    let t = line.trim_start();
    let rest = t.strip_prefix(key)?;
    let c = rest.chars().next()?;
    if !(c == '=' || c.is_whitespace()) {
        return None;
    }
    let rest = rest.trim_start();
    let eq = rest.starts_with('=');
    if matches!(style, Style::Ini | Style::Eq) && !eq {
        return None;
    }
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
    let mut v = strip_comment(rest, style.comments()).trim().to_string();
    if style == Style::Directive {
        v = v.trim_end_matches(';').trim().to_string();
    }
    if v.len() >= 2 && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\''))) {
        v = v[1..v.len() - 1].to_string();
    }
    Some(v)
}

fn is_comment(line: &str, style: Style) -> bool {
    let t = line.trim_start();
    t.chars().next().map(|c| style.comments().contains(&c)).unwrap_or(false)
}

/// Net `{` minus `}` on a line, ignoring comments.
fn brace_delta(line: &str) -> i32 {
    let l = strip_comment(line, &['#']);
    l.matches('{').count() as i32 - l.matches('}').count() as i32
}

/// Where a setting lives: the line indexes that are directly inside `section`
/// (or the whole file when `None`), plus the index where a new line should be inserted.
struct Scope {
    lines: Vec<usize>,
    insert: usize,
}

fn scope(lines: &[String], section: Option<&str>, style: Style) -> Option<Scope> {
    match (style, section) {
        (Style::Directive, sec) => {
            // directive files: only count lines at the right brace depth
            let (mut depth, mut want) = (0i32, if sec.is_some() { 1 } else { 0 });
            let mut inside = sec.is_none();
            let mut found = sec.is_none();
            let mut out = Vec::new();
            let mut insert = lines.len();
            let mut block_depth = 0;
            for (i, l) in lines.iter().enumerate() {
                let d = brace_delta(l);
                if let Some(s) = sec {
                    if !inside && depth == 0 && l.trim_start().split(|c: char| c.is_whitespace() || c == '{').next() == Some(s) && l.contains('{') {
                        inside = true;
                        found = true;
                        block_depth = depth;
                        want = depth + 1;
                        insert = i + 1;
                        depth += d;
                        continue;
                    }
                    if inside && depth + d <= block_depth {
                        // block closed on this line
                        inside = false;
                        depth += d;
                        continue;
                    }
                }
                if inside && depth == want && d == 0 {
                    out.push(i);
                } else if inside && sec.is_none() && depth == 0 && d == 0 {
                    out.push(i);
                }
                depth += d;
            }
            if !found {
                return None;
            }
            if sec.is_none() {
                insert = lines.iter().rposition(|l| !l.trim().is_empty()).map(|p| p + 1).unwrap_or(0);
            }
            Some(Scope { lines: out, insert })
        }
        (_, None) => Some(Scope { lines: (0..lines.len()).collect(), insert: lines.len() }),
        (_, Some(sec)) => {
            let header = format!("[{sec}]");
            let start = lines.iter().position(|l| l.trim() == header)?;
            let end = lines[start + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map(|p| start + 1 + p)
                .unwrap_or(lines.len());
            Some(Scope { lines: (start + 1..end).collect(), insert: start + 1 })
        }
    }
}

#[derive(Serialize)]
pub struct ConfValue {
    pub(super) key: String,
    pub(super) value: Option<String>,
}

#[derive(Deserialize)]
pub struct KeyRef {
    pub(super) key: String,
    pub(super) section: Option<String>,
}

pub(super) fn read_values(text: &str, style: Style, keys: &[KeyRef]) -> Vec<ConfValue> {
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    keys.iter()
        .map(|k| {
            let value = scope(&lines, k.section.as_deref(), style).and_then(|sc| {
                sc.lines
                    .iter()
                    .filter(|&&i| !is_comment(&lines[i], style))
                    .filter_map(|&i| parse_kv(&lines[i], &k.key, style))
                    .last() // the last assignment wins in all supported formats
            });
            ConfValue { key: k.key.clone(), value }
        })
        .collect()
}

fn valid_key(k: &str) -> bool {
    !k.is_empty() && k.len() < 80 && k.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

fn valid_section(s: &Option<String>) -> bool {
    s.as_deref().map(valid_key).unwrap_or(true)
}

fn valid_value(v: &str) -> bool {
    v.len() < 300 && !v.contains(['\n', '\r', '\0'])
}

#[derive(Deserialize)]
pub struct Change {
    pub(crate) key: String,
    pub(crate) value: String,
    pub(crate) section: Option<String>,
}

pub(crate) fn apply_changes(text: &str, style: Style, changes: &[Change]) -> Result<String, String> {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for ch in changes {
        let new_line = |indent: &str| match style {
            Style::Ini | Style::Eq => format!("{indent}{} = {}", ch.key, ch.value),
            Style::Space => format!("{indent}{} {}", ch.key, ch.value),
            Style::Directive => format!("{indent}{} {};", ch.key, ch.value),
        };
        let sec = ch.section.as_deref();
        let Some(sc) = scope(&lines, sec, style) else {
            match (sec, style) {
                (Some(s), Style::Ini | Style::Eq) => {
                    if lines.last().map(|l| !l.trim().is_empty()).unwrap_or(false) {
                        lines.push(String::new());
                    }
                    lines.push(format!("[{s}]"));
                    lines.push(new_line(""));
                    continue;
                }
                (Some(s), _) => return Err(format!("'{s}' section not found in this file")),
                _ => unreachable!(),
            }
        };
        let active = sc.lines.iter().rev().find(|&&i| !is_comment(&lines[i], style) && parse_kv(&lines[i], &ch.key, style).is_some());
        if let Some(&i) = active {
            let indent: String = lines[i].chars().take_while(|c| c.is_whitespace()).collect();
            lines[i] = new_line(&indent);
            continue;
        }
        let commented = sc.lines.iter().rev().find(|&&i| {
            let t = lines[i].trim_start();
            if !is_comment(t, style) {
                return false;
            }
            let un = t.trim_start_matches(|c| style.comments().contains(&c)).trim_start();
            parse_kv(un, &ch.key, style).is_some()
        });
        match commented {
            Some(&i) => {
                let indent: String = lines[i].chars().take_while(|c| c.is_whitespace()).collect();
                lines.insert(i + 1, new_line(&indent)); // keep the documented example, add the real line below it
            }
            None => {
                let indent = if style == Style::Directive && sec.is_some() { "    " } else { "" };
                lines.insert(sc.insert, new_line(indent));
            }
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Ok(out)
}

#[tauri::command]
pub async fn conf_read(state: State<'_, AppState>, id: String, path: String, style: Style, keys: Vec<KeyRef>) -> Res<Vec<ConfValue>> {
    if !valid_path(&path) || !keys.iter().all(|k| valid_key(&k.key) && valid_section(&k.section)) {
        return Err("Invalid path or key".into());
    }
    let c = conn(&state, &id)?;
    let text = read_conf_file(&c, &path).await?;
    Ok(read_values(&text, style, &keys))
}

/// Turn a byte count into the compact form a config file would use (`256M`, `1G`), or leave it alone.
fn humanize_bytes(v: &str, upper: bool) -> String {
    let Ok(n) = v.parse::<u64>() else { return v.to_string() };
    if n == 0 {
        return v.to_string();
    }
    let (num, unit) = if n % (1 << 30) == 0 {
        (n >> 30, "G")
    } else if n % (1 << 20) == 0 {
        (n >> 20, "M")
    } else {
        return v.to_string();
    };
    if upper { format!("{num}{unit}") } else { format!("{num}{}b", unit.to_lowercase()) }
}

/// Shell that prints what the *running* service is using for `keys`, in a format `parse_live` understands.
fn live_script(kind: &str, ver: &str, keys: &[String]) -> Res<String> {
    if !ver.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return Err("Invalid version".into());
    }
    let list = keys.join(" ");
    Ok(match kind {
        "php-fpm" | "php-cli" => {
            let bins = if kind == "php-fpm" {
                format!("php-fpm{ver} php-fpm /usr/sbin/php-fpm{ver} /usr/sbin/php-fpm")
            } else {
                format!("php{ver} php")
            };
            let alt = keys.iter().map(|k| k.replace('.', "\\.")).collect::<Vec<_>>().join("|");
            format!("for b in {bins}; do if command -v \"$b\" >/dev/null 2>&1; then \"$b\" -i 2>/dev/null | grep -E '^({alt}) =>'; exit 0; fi; done; exit 1")
        }
        "mysql" => {
            let names = keys.iter().map(|k| format!("'{}'", k.replace('-', "_"))).collect::<Vec<_>>().join(",");
            format!("c=$(command -v mariadb || command -v mysql) || exit 1; \"$c\" -NBe \"SHOW GLOBAL VARIABLES WHERE Variable_name IN ({names})\" 2>/dev/null")
        }
        "postgres" => format!(
            "for k in {list}; do v=$(runuser -u postgres -- psql -Atqc \"SHOW $k\" 2>/dev/null || su -s /bin/sh postgres -c \"psql -Atqc 'SHOW $k'\" 2>/dev/null) && echo \"$k=$v\"; done"
        ),
        "redis" => format!(
            "for k in {list}; do o=$(redis-cli --no-auth-warning CONFIG GET \"$k\" 2>/dev/null); case \"$o\" in \"$k\"*) echo \"$k=$(echo \"$o\" | sed -n 2p)\";; esac; done"
        ),
        "sshd" => "(sshd -T || /usr/sbin/sshd -T) 2>/dev/null".to_string(),
        _ => return Err("Unknown probe".into()),
    })
}

pub(super) fn parse_live(kind: &str, out: &str, keys: &[String]) -> Vec<ConfValue> {
    use std::collections::HashMap;
    let mut m: HashMap<String, String> = HashMap::new();
    for line in out.lines() {
        let (k, v) = match kind {
            "php-fpm" | "php-cli" => {
                let mut p = line.split(" => ");
                match (p.next(), p.next()) {
                    (Some(k), Some(v)) => (k.trim().to_string(), if v.trim() == "no value" { String::new() } else { v.trim().to_string() }),
                    _ => continue,
                }
            }
            "mysql" => match line.split_once('\t') {
                Some((k, v)) => {
                    let v = v.trim();
                    // 10.000000 -> 10, 134217728 -> 128M
                    let v = if v.contains('.') && v.trim_end_matches('0').ends_with('.') && v.chars().all(|c| c.is_ascii_digit() || c == '.') {
                        v.trim_end_matches('0').trim_end_matches('.').to_string()
                    } else if k.ends_with("_size") {
                        humanize_bytes(v, true)
                    } else {
                        v.to_string()
                    };
                    (k.to_string(), v)
                }
                None => continue,
            },
            "redis" => match line.split_once('=') {
                Some((k, v)) => (k.to_string(), if k == "maxmemory" { humanize_bytes(v.trim(), false) } else { v.trim().to_string() }),
                None => continue,
            },
            "sshd" => match line.split_once(' ') {
                Some((k, v)) => {
                    let v = v.trim();
                    (k.to_lowercase(), if v == "without-password" { "prohibit-password".to_string() } else { v.to_string() })
                }
                None => continue,
            },
            _ => match line.split_once('=') {
                Some((k, v)) => (k.to_string(), v.trim().to_string()),
                None => continue,
            },
        };
        m.entry(k).or_insert(v); // first answer wins
    }
    keys.iter()
        .map(|k| {
            let name = match kind {
                "mysql" => k.replace('-', "_"),
                "sshd" => k.to_lowercase(),
                _ => k.clone(),
            };
            ConfValue { key: k.clone(), value: m.get(&name).cloned() }
        })
        .collect()
}

/// What the running service is actually using, so the form can show the truth even when the value
/// comes from an include file, a drop-in, or the service's own built-in default. Never fails the
/// page: if a probe can't run (service stopped, no access) every value is simply `None`.
#[tauri::command]
pub async fn conf_live(state: State<'_, AppState>, id: String, probe: String, keys: Vec<String>) -> Res<Vec<ConfValue>> {
    if keys.is_empty() || keys.len() > 60 || !keys.iter().all(|k| valid_key(k)) {
        return Err("Invalid key".into());
    }
    let (kind, ver) = probe.split_once(':').unwrap_or((probe.as_str(), ""));
    let script = live_script(kind, ver, &keys)?;
    let c = conn(&state, &id)?;
    let mut out = c.run(&script, false, None).await.map(|o| o.stdout).unwrap_or_default();
    if out.trim().is_empty() {
        out = c.run(&script, true, None).await.map(|o| o.stdout).unwrap_or_default();
    }
    Ok(parse_live(kind, &out, &keys))
}

pub(super) fn check_cmd(check: &str) -> Res<Option<String>> {
    Ok(match check.split_once(':').unwrap_or((check, "")) {
        ("none", _) | ("", _) => None,
        ("nginx", _) => Some("nginx -t 2>&1".into()),
        ("sshd", _) => Some("(sshd -t || /usr/sbin/sshd -t) 2>&1".into()),
        ("apache", _) => Some("(apache2ctl configtest || apachectl configtest) 2>&1".into()),
        ("php-fpm", v) if v.chars().all(|c| c.is_ascii_digit() || c == '.') => {
            Some(format!("(php-fpm{v} -t || php-fpm -t || /usr/sbin/php-fpm{v} -t) 2>&1"))
        }
        _ => return Err("Unknown config check".into()),
    })
}

fn unit_script(units: &[String], mode: &str) -> Res<String> {
    if !["reload", "restart"].contains(&mode) || units.is_empty() || !units.iter().all(|u| safe_name(u)) {
        return Err("Invalid service".into());
    }
    let list = units.join(" ");
    Ok(format!(
        "for u in {list}; do if systemctl cat \"$u\" >/dev/null 2>&1; then systemctl {mode} \"$u\" 2>&1; rc=$?; echo \"$u\"; exit $rc; fi; done; echo 'service not found'; exit 1"
    ))
}

#[derive(Serialize)]
pub struct ApplyResult {
    message: String,
}

#[tauri::command]
pub async fn conf_apply(
    state: State<'_, AppState>,
    id: String,
    path: String,
    style: Style,
    changes: Vec<Change>,
    check: String,
    units: Vec<String>,
    mode: String,
) -> Res<ApplyResult> {
    if !valid_path(&path) || !path.starts_with("/etc/") {
        return Err("Only files under /etc can be edited here".into());
    }
    if changes.is_empty() {
        return Err("Nothing to save".into());
    }
    if !changes.iter().all(|c| valid_key(&c.key) && valid_section(&c.section) && valid_value(&c.value)) {
        return Err("A value contains invalid characters".into());
    }
    let check = check_cmd(&check)?;
    let c = conn(&state, &id)?;
    let text = read_conf_file(&c, &path).await?;
    let updated = apply_changes(&text, style, &changes)?;
    state.store.snap_put(&crate::store::meta(&state, &id).key, "file", &path, &text, "before settings change", true);

    save_checked(&c, &path, updated, check, &units, &mode, Some(&text)).await
}

/// Save a whole config file from the editor: back it up, write it, let the server check it, and put the
/// old file back if the check fails. Only then reload. Same safety net as `conf_apply`, for full text.
#[tauri::command]
pub async fn conf_write(
    state: State<'_, AppState>,
    id: String,
    path: String,
    content: String,
    check: String,
    units: Vec<String>,
    mode: String,
) -> Res<ApplyResult> {
    if !valid_path(&path) || !path.starts_with("/etc/") {
        return Err("Only files under /etc can be checked and reloaded here".into());
    }
    if content.len() > 2 * 1024 * 1024 {
        return Err("File is larger than 2 MB".into());
    }
    let check = check_cmd(&check)?;
    let c = conn(&state, &id)?;
    if c.acting().is_some() {
        return Err("Reset the selected account before applying a system configuration as root.".into());
    }
    let old = read_conf_file(&c, &path).await?;
    state.store.snap_put(&crate::store::meta(&state, &id).key, "file", &path, &old, "before edit", true);
    save_checked(&c, &path, content, check, &units, &mode, Some(&old)).await
}

// Keep the rollback copy outside wildcard include directories. The remote shell
// owns the rollback so a broken SSH link cannot skip a second restore command.
fn checked_script(path: &str, size: usize, check: Option<&str>, apply: Option<&str>, compare: bool) -> String {
    let file = sq(path);
    let check = check.unwrap_or("true");
    let apply = apply.unwrap_or("true");
    let guard = if compare { r#"cmp -s -- "$file" - || { echo 'Configuration changed. Refresh before saving.' >&2; exit 1; }"# } else { "" };
    format!(r#"umask 077
file={file}
[ -f "$file" ] || {{ echo 'The configuration file no longer exists' >&2; exit 1; }}
exec 9< "$file" || exit 1
flock -n 9 || {{ echo 'Could not lock the configuration for editing' >&2; exit 1; }}
work=$(mktemp -d /tmp/edgepane-config.XXXXXXXX) || exit 1
cleanup() {{ rm -f "$work/old" "$work/new"; rmdir "$work"; }}
trap cleanup EXIT
head -c {size} > "$work/new" && [ "$(wc -c < "$work/new")" -eq {size} ] || exit 1
{guard}
cp -p -- "$file" "$work/old" || exit 1
rollback() {{
    trap - EXIT HUP INT TERM
    if cat "$work/old" > "$file"; then
        echo 'The previous configuration was restored.' >&2
        cleanup
    else
        echo "Rollback failed. Recovery copy: $work/old" >&2
    fi
    exit 1
}}
trap rollback EXIT HUP INT TERM
cat "$work/new" > "$file" || exit 1
( {check} ) || {{ echo 'Configuration validation failed.' >&2; exit 1; }}
( {apply} ) || {{ echo 'Service action failed. Check the running service.' >&2; exit 1; }}
trap - EXIT HUP INT TERM
cleanup
exit 0"#)
}

pub(super) async fn save_checked(c: &crate::ssh::Conn, path: &str, content: String, check: Option<String>, units: &[String], mode: &str, expected: Option<&str>) -> Res<ApplyResult> {
    let action = if mode == "none" || units.is_empty() { None } else { Some(unit_script(units, mode)?) };
    let script = checked_script(path, content.len(), check.as_deref(), action.as_deref(), expected.is_some());
    let mut data = content.into_bytes();
    if let Some(old) = expected { data.extend_from_slice(old.as_bytes()); }
    let result = c.run(&script, true, Some(data)).await?;
    if result.code != Some(0) {
        return Err(format!("Could not apply {path}.\n{}\n{}", result.stdout, result.stderr).trim().to_string());
    }
    let message = if action.is_some() { format!("Saved and {mode}ed") } else { "Saved".into() };
    Ok(ApplyResult { message })
}

#[cfg(test)]
mod save_tests {
    use super::*;

    #[test]
    fn reload_never_escalates_to_a_restart() {
        let script = unit_script(&["nginx".into()], "reload").unwrap();
        assert!(script.contains("systemctl reload"));
        assert!(!script.contains("restart"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_validation_and_reload_restore_the_previous_configuration() {
        use std::process::{Command, Stdio};
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.conf");
        std::fs::write(&file, "old").unwrap();
        let run = |check: &str, action: &str| {
            let script = checked_script("test.conf", 3, Some(check), Some(action), false);
            let mut child = Command::new("sh").current_dir(dir.path()).args(["-c", &script])
                .stdin(Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(b"new").unwrap();
            child.wait().unwrap().success()
        };
        assert!(!run("false", "touch reloaded"));
        assert!(!dir.path().join("reloaded").exists());
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        assert!(!run("true", "false"));
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        assert!(run("grep -qx new test.conf", "touch reloaded"));
        assert!(dir.path().join("reloaded").exists());
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
    }
}

#[tauri::command]
pub async fn units_apply(state: State<'_, AppState>, id: String, units: Vec<String>, mode: String) -> Res<String> {
    let c = conn(&state, &id)?;
    let o = c.run(&unit_script(&units, &mode)?, true, None).await?;
    if o.code == Some(0) {
        Ok(o.stdout.trim().to_string())
    } else {
        Err(format!("{}{}", o.stdout, o.stderr).trim().to_string())
    }
}
