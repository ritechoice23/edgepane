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

/// One file in a checked save.
pub(super) struct FileEdit {
    pub path: String,
    pub content: String,
    /// What the file must still contain. The save is refused when it has changed since it was read.
    pub expected: Option<String>,
    /// A disabled site is not loaded by the web server's own test, so (target, link) is linked in while the check runs.
    pub temp_link: Option<(String, String)>,
}

/// Most files one checked save can lock at once (a file descriptor each).
pub(super) const MAX_SAVE_FILES: usize = 6;

/// Shell defining `stage_test file...`: the web server's own syntax test run on a copy of its main configuration with the
/// given files included, so a file can be proved good BEFORE it is put anywhere the server reads (a kill between "put in
/// place" and "tested" can then never leave an untested file live). Returns 0 when the test passes, 1 when the server
/// rejects it (its output is printed), and 2 when this server's layout cannot be staged.
pub(super) fn stage_fn(server: &str) -> &'static str {
    if server == "nginx" {
        r##"stage_test() {
  ep_m=$(nginx -V 2>&1 | tr ' ' '\n' | sed -n 's/^--conf-path=//p' | head -n 1)
  [ -n "$ep_m" ] || ep_m=/etc/nginx/nginx.conf
  [ -f "$ep_m" ] || return 2
  ep_t=$(mktemp "$(dirname "$ep_m")/.edgepane-stage.XXXXXX") || return 2
  ep_i=; for ep_f in "$@"; do ep_i="$ep_i include \"$ep_f\";"; done
  awk -v inc="$ep_i" 'BEGIN { d = 0 } !d && /^[ \t]*http[ \t]*\{/ { sub(/http[ \t]*\{/, "&" inc); d = 1 } { print } END { exit d ? 0 : 3 }' "$ep_m" > "$ep_t" || { rm -f "$ep_t"; return 2; }
  nginx -t -c "$ep_t" 2>&1; ep_r=$?
  rm -f "$ep_t"
  [ "$ep_r" = 0 ]
}
"##
    } else {
        r##"stage_test() {
  ep_ctl=; for ep_b in apache2ctl apachectl; do if command -v "$ep_b" >/dev/null 2>&1; then ep_ctl=$ep_b; break; elif [ -x "/usr/sbin/$ep_b" ]; then ep_ctl=/usr/sbin/$ep_b; break; fi; done
  [ -n "$ep_ctl" ] || return 2
  ep_v=$("$ep_ctl" -V 2>/dev/null || true)
  ep_root=$(printf '%s\n' "$ep_v" | sed -n 's/.*-D HTTPD_ROOT="\(.*\)".*/\1/p' | head -n 1)
  ep_conf=$(printf '%s\n' "$ep_v" | sed -n 's/.*-D SERVER_CONFIG_FILE="\(.*\)".*/\1/p' | head -n 1)
  case "$ep_conf" in /*) ;; *) ep_conf="$ep_root/$ep_conf" ;; esac
  [ -f "$ep_conf" ] || return 2
  ep_t=$(mktemp "$(dirname "$ep_conf")/.edgepane-stage.XXXXXX") || return 2
  { cat "$ep_conf"; printf '\n'; for ep_f in "$@"; do printf 'Include "%s"\n' "$ep_f"; done; } > "$ep_t" || { rm -f "$ep_t"; return 2; }
  "$ep_ctl" -t -f "$ep_t" 2>&1; ep_r=$?
  rm -f "$ep_t"
  [ "$ep_r" = 0 ]
}
"##
    }
}

/// Shell defining `stage_over resolved-path new-file ...`: like `stage_test`, but for files the server ALREADY reads. The
/// main configuration is copied with every `include` that matches one of the old files rewritten to list its matches
/// explicitly, the old file replaced by the new one, so the replacement is proved good BEFORE it is swapped in (a kill
/// between the swap and the test can then not leave an untested file in place). Returns 0 when the test passes, 1 when the
/// server rejects it (its output is printed), and 2 when some old file is not reached by a plain include of the main
/// configuration (the caller then falls back to testing after the swap).
pub(super) fn over_fn(server: &str) -> &'static str {
    if server == "nginx" {
        r##"stage_over() {
  ep_m=$(nginx -V 2>&1 | tr ' ' '\n' | sed -n 's/^--conf-path=//p' | head -n 1)
  [ -n "$ep_m" ] || ep_m=/etc/nginx/nginx.conf
  [ -f "$ep_m" ] || return 2
  ep_d=$(dirname "$ep_m")
  ep_t=$(mktemp "$ep_d/.edgepane-stage.XXXXXX") || return 2
  ep_map=$(mktemp "$ep_d/.edgepane-stage.XXXXXX") || { rm -f "$ep_t"; return 2; }
  ep_hit=$(mktemp "$ep_d/.edgepane-stage.XXXXXX") || { rm -f "$ep_t" "$ep_map"; return 2; }
  ep_n=0
  while [ $# -ge 2 ]; do
    case "$1$2" in *[\"\;\\\$\`]*|*[[:space:]]*) rm -f "$ep_t" "$ep_map" "$ep_hit"; return 2 ;; esac
    printf '%s\t%s\n' "$1" "$2" >> "$ep_map"; ep_n=$((ep_n + 1)); shift 2
  done
  while IFS= read -r ep_l || [ -n "$ep_l" ]; do
    case "$ep_l" in *include*) ;; *) printf '%s\n' "$ep_l" >> "$ep_t"; continue ;; esac
    ep_p=$(printf '%s\n' "$ep_l" | sed -n 's/^[[:space:]]*include[[:space:]][[:space:]]*"\{0,1\}\([^";[:space:]]*\)"\{0,1\}[[:space:]]*;.*$/\1/p')
    if [ -z "$ep_p" ]; then printf '%s\n' "$ep_l" >> "$ep_t"; continue; fi
    case "$ep_p" in /*) ;; *) ep_p="$ep_d/$ep_p" ;; esac
    ep_out=; ep_any=0
    for ep_x in $ep_p; do
      [ -f "$ep_x" ] || continue
      ep_any=1
      ep_rep=$(awk -F '\t' -v k="$(readlink -f -- "$ep_x")" '$1 == k { print $2; exit }' "$ep_map")
      if [ -n "$ep_rep" ]; then printf '%s\n' "$ep_rep" >> "$ep_hit"; ep_x=$ep_rep; fi
      ep_out="$ep_out include \"$ep_x\";"
    done
    if [ "$ep_any" = 1 ]; then printf '%s\n' "$ep_out" >> "$ep_t"; else printf '%s\n' "$ep_l" >> "$ep_t"; fi
  done < "$ep_m"
  if [ "$(sort -u "$ep_hit" | wc -l)" -ne "$ep_n" ]; then rm -f "$ep_t" "$ep_map" "$ep_hit"; return 2; fi
  nginx -t -c "$ep_t" 2>&1; ep_r=$?
  rm -f "$ep_t" "$ep_map" "$ep_hit"
  [ "$ep_r" = 0 ]
}
"##
    } else {
        r##"stage_over() {
  ep_ctl=; for ep_b in apache2ctl apachectl; do if command -v "$ep_b" >/dev/null 2>&1; then ep_ctl=$ep_b; break; elif [ -x "/usr/sbin/$ep_b" ]; then ep_ctl=/usr/sbin/$ep_b; break; fi; done
  [ -n "$ep_ctl" ] || return 2
  ep_v=$("$ep_ctl" -V 2>/dev/null || true)
  ep_root=$(printf '%s\n' "$ep_v" | sed -n 's/.*-D HTTPD_ROOT="\(.*\)".*/\1/p' | head -n 1)
  ep_conf=$(printf '%s\n' "$ep_v" | sed -n 's/.*-D SERVER_CONFIG_FILE="\(.*\)".*/\1/p' | head -n 1)
  case "$ep_conf" in /*) ;; *) ep_conf="$ep_root/$ep_conf" ;; esac
  [ -f "$ep_conf" ] || return 2
  ep_d=$(dirname "$ep_conf")
  ep_t=$(mktemp "$ep_d/.edgepane-stage.XXXXXX") || return 2
  ep_map=$(mktemp "$ep_d/.edgepane-stage.XXXXXX") || { rm -f "$ep_t"; return 2; }
  ep_hit=$(mktemp "$ep_d/.edgepane-stage.XXXXXX") || { rm -f "$ep_t" "$ep_map"; return 2; }
  ep_n=0
  while [ $# -ge 2 ]; do
    case "$1$2" in *[\"\;\\\$\`]*|*[[:space:]]*) rm -f "$ep_t" "$ep_map" "$ep_hit"; return 2 ;; esac
    printf '%s\t%s\n' "$1" "$2" >> "$ep_map"; ep_n=$((ep_n + 1)); shift 2
  done
  while IFS= read -r ep_l || [ -n "$ep_l" ]; do
    case "$ep_l" in *[Ii][Nn][Cc][Ll][Uu][Dd][Ee]*) ;; *) printf '%s\n' "$ep_l" >> "$ep_t"; continue ;; esac
    ep_p=$(printf '%s\n' "$ep_l" | sed -n 's/^[[:space:]]*[Ii][Nn][Cc][Ll][Uu][Dd][Ee]\([Oo][Pp][Tt][Ii][Oo][Nn][Aa][Ll]\)\{0,1\}[[:space:]][[:space:]]*"\{0,1\}\([^"[:space:]]*\)"\{0,1\}[[:space:]]*$/\2/p')
    if [ -z "$ep_p" ]; then printf '%s\n' "$ep_l" >> "$ep_t"; continue; fi
    case "$ep_p" in /*) ;; *) ep_p="$ep_root/$ep_p" ;; esac
    ep_out=; ep_any=0
    for ep_x in $ep_p; do
      [ -f "$ep_x" ] || continue
      ep_any=1
      ep_rep=$(awk -F '\t' -v k="$(readlink -f -- "$ep_x")" '$1 == k { print $2; exit }' "$ep_map")
      if [ -n "$ep_rep" ]; then printf '%s\n' "$ep_rep" >> "$ep_hit"; ep_x=$ep_rep; fi
      ep_out="${ep_out}Include \"$ep_x\"
"
    done
    if [ "$ep_any" = 1 ]; then printf '%s' "$ep_out" >> "$ep_t"; else printf '%s\n' "$ep_l" >> "$ep_t"; fi
  done < "$ep_conf"
  if [ "$(sort -u "$ep_hit" | wc -l)" -ne "$ep_n" ]; then rm -f "$ep_t" "$ep_map" "$ep_hit"; return 2; fi
  "$ep_ctl" -t -f "$ep_t" 2>&1; ep_r=$?
  rm -f "$ep_t" "$ep_map" "$ep_hit"
  [ "$ep_r" = 0 ]
}
"##
    }
}

/// Which web server a check command belongs to, when it is one of the web server checks.
fn server_for(check: &str) -> Option<&'static str> {
    if check.contains("nginx -t") {
        Some("nginx")
    } else if check.contains("apache2ctl configtest") || check.contains("apachectl configtest") || check.contains("httpd -t") {
        Some("apache")
    } else {
        None
    }
}

/// The staging shell for a check command, when it is one of the web server checks.
fn stage_for(check: &str) -> Option<&'static str> {
    server_for(check).map(stage_fn)
}

// Every file is replaced by renaming a finished copy over it, never written in place, so a reload (or a dropped
// connection) can never see half a file. The rollback copy lives next to the file, in a dotfile no include pattern
// matches, so it can be renamed back just as atomically. The remote shell owns the rollback so a broken SSH link
// cannot skip a second restore command; HUP, INT, TERM and PIPE all end in it (SIGKILL cannot be caught).
pub(super) fn checked_script(files: &[FileEdit], check: Option<&str>, apply: Option<&str>) -> String {
    let check = check.unwrap_or("true");
    let apply = apply.unwrap_or("true");
    // a site that is switched off is only read by the server's test if it is linked in; when the server's own test can be
    // pointed at the staged copy instead, the file is proved good before it is swapped in and no link is ever made
    let stage = if files.iter().any(|f| f.temp_link.is_some()) { stage_for(check) } else { None };
    // files the server already reads are proved good the same way, so a kill after the swap cannot leave an untested file
    let over = if files.iter().any(|f| f.temp_link.is_some()) { None } else { server_for(check).map(over_fn) };
    let all = |tpl: &str| (1..=files.len()).map(|n| tpl.replace("@N@", &n.to_string())).collect::<Vec<_>>().join(" ");
    let each = |tpl: &str| (1..=files.len()).map(|n| tpl.replace("@N@", &n.to_string())).collect::<Vec<_>>().join("\n");
    let mut s = String::from("umask 077\nfail() { echo \"$1\" >&2; exit 1; }\nwork=$(mktemp -d /tmp/edgepane-config.XXXXXXXX) || exit 1\napplied=0\nswapped=0\n");
    s += &each("tmp@N@=; bak@N@=; sw@N@=0; tl@N@=0");
    s += "\nuntemp() {\n";
    for (i, f) in files.iter().enumerate() {
        if let Some((_, link)) = &f.temp_link {
            s += &format!("    if [ \"$tl{n}\" = 1 ]; then unlink {link} 2>/dev/null; tl{n}=0; fi\n", n = i + 1, link = sq(link));
        }
    }
    s += "    :\n}\n";
    s += &format!("cleanup() {{ untemp; rm -rf -- \"$work\"; rm -f -- {}; }}\n", all("\"$tmp@N@\" \"$bak@N@\""));
    s += "trap cleanup EXIT\ntrap 'exit 1' HUP INT TERM PIPE\n";
    if let Some(def) = stage {
        s += def;
    }
    if let Some(def) = over {
        s += def;
    }
    for (i, f) in files.iter().enumerate() {
        let (n, fd) = (i + 1, 10 - (i + 1));
        s += &format!(
            "f{n}={path}\n[ -f \"$f{n}\" ] || fail 'The configuration file no longer exists'\nexec {fd}< \"$f{n}\" || exit 1\nflock -n {fd} || fail 'Could not lock the configuration for editing'\nr{n}=$(readlink -f -- \"$f{n}\") || exit 1\n[ -f \"$r{n}\" ] || fail 'The configuration file no longer exists'\n",
            path = sq(&f.path)
        );
    }
    for (i, f) in files.iter().enumerate() {
        let n = i + 1;
        let len = f.content.len();
        s += &format!("head -c {len} > \"$work/new{n}\" && [ \"$(wc -c < \"$work/new{n}\")\" -eq {len} ] || exit 1\n");
        if let Some(old) = &f.expected {
            let olen = old.len();
            s += &format!(
                "head -c {olen} > \"$work/old{n}\" && [ \"$(wc -c < \"$work/old{n}\")\" -eq {olen} ] || exit 1\ncmp -s -- \"$r{n}\" \"$work/old{n}\" || fail 'Configuration changed. Refresh before saving.'\n"
            );
        }
    }
    s += &each(
        "d@N@=$(dirname -- \"$r@N@\"); b@N@=$(basename -- \"$r@N@\")\ntmp@N@=$(mktemp \"$d@N@/.$b@N@.edgepane-new.XXXXXX\") || exit 1\nbak@N@=$(mktemp \"$d@N@/.$b@N@.edgepane-bak.XXXXXX\") || exit 1\ncp -p -- \"$r@N@\" \"$bak@N@\" || exit 1\ncp -p -- \"$r@N@\" \"$tmp@N@\" || exit 1\ncat \"$work/new@N@\" > \"$tmp@N@\" || exit 1",
    );
    s += "\nstage_rc=2\n";
    if stage.is_some() {
        let staged = files.iter().enumerate()
            .filter(|(_, file)| file.temp_link.is_some())
            .map(|(index, _)| format!("\"$tmp{}\"", index + 1))
            .collect::<Vec<_>>().join(" ");
        s += &format!("stage_rc=0; stage_test {staged} || stage_rc=$?\n[ \"$stage_rc\" != 2 ] || fail 'Could not stage the web server configuration for validation.'\n[ \"$stage_rc\" = 0 ] || fail 'Configuration validation failed.'\n");
    }
    if over.is_some() {
        let pairs = (1..=files.len()).map(|n| format!("\"$r{n}\" \"$tmp{n}\"")).collect::<Vec<_>>().join(" ");
        s += &format!("stage_rc=0; stage_over {pairs} || stage_rc=$?\n[ \"$stage_rc\" != 1 ] || fail 'Configuration validation failed.'\n");
    }
    s += "rollback() {\n    trap - EXIT HUP INT TERM PIPE\n    untemp\n    ok=1\n";
    for n in 1..=files.len() {
        s += &format!("    if [ \"$sw{n}\" = 1 ]; then mv -f -- \"$bak{n}\" \"$r{n}\" && bak{n}= || {{ ok=0; echo \"Rollback failed. Recovery copy: $bak{n}\" >&2; }}; fi\n");
    }
    s += "    if [ \"$ok\" = 1 ]; then\n        if [ \"$swapped\" = 1 ]; then echo 'The previous configuration was restored.' >&2; fi\n";
    s += &format!("        if [ \"$applied\" = 1 ]; then ( {apply} ) >/dev/null 2>&1 || echo 'The service could not reload the previous configuration. Check it.' >&2; fi\n");
    s += "        cleanup\n    else\n        rm -rf -- \"$work\"\n    fi\n    exit 1\n}\ntrap rollback EXIT\n";
    for (i, f) in files.iter().enumerate() {
        let n = i + 1;
        s += &format!("swapped=1; sw{n}=1\nmv -f -- \"$tmp{n}\" \"$r{n}\" || exit 1\ntmp{n}=\n");
        let _ = f;
    }
    for (i, f) in files.iter().enumerate() {
        if let Some((target, link)) = &f.temp_link {
            s += &format!(
                "if [ \"$stage_rc\" != 0 ]; then\nif [ -e {link} ] || [ -L {link} ]; then fail 'This website changed while it was being edited. Refresh and try again.'; fi\ntl{n}=1; ln -s -- {target} {link} || exit 1\nfi\n",
                n = i + 1,
                target = sq(target),
                link = sq(link)
            );
        }
    }
    s += &format!("( {check} ) || fail 'Configuration validation failed.'\nuntemp\napplied=1\n( {apply} ) || fail 'Service action failed. Check the running service.'\ntrap - EXIT HUP INT TERM PIPE\ncleanup\nexit 0");
    s
}

/// What a checked save script reads from its standard input: every new content, then (when given) the old one, in turn.
pub(super) fn save_payload(files: &[FileEdit]) -> Vec<u8> {
    let mut data = Vec::new();
    for f in files {
        data.extend_from_slice(f.content.as_bytes());
        if let Some(old) = &f.expected {
            data.extend_from_slice(old.as_bytes());
        }
    }
    data
}

/// Save one or more files together: write each, let the server check the result, apply it, and put every old file back
/// (and apply again) if any step fails.
pub(super) async fn save_files(c: &crate::ssh::Conn, files: Vec<FileEdit>, check: Option<String>, apply: Option<String>, mode: &str) -> Res<ApplyResult> {
    if files.is_empty() || files.len() > MAX_SAVE_FILES {
        return Err("Too many configuration files to save together.".into());
    }
    let label = if files.len() == 1 { files[0].path.clone() } else { format!("{} and {} related file(s)", files[0].path, files.len() - 1) };
    let script = checked_script(&files, check.as_deref(), apply.as_deref());
    let data = save_payload(&files);
    let result = c.run(&script, true, Some(data)).await?;
    if result.code != Some(0) {
        return Err(format!("Could not apply {label}.\n{}\n{}", result.stdout, result.stderr).trim().to_string());
    }
    let message = if apply.is_none() {
        "Saved".to_string()
    } else if result.stdout.contains(NOT_RUNNING) {
        "Saved. The web server is not running, so the change takes effect when it starts.".to_string()
    } else {
        format!("Saved and {mode}ed")
    };
    Ok(ApplyResult { message })
}

/// Printed by an apply script that found its service stopped and left it that way.
pub(super) const NOT_RUNNING: &str = "@@NOT_RUNNING";

pub(super) async fn save_checked(c: &crate::ssh::Conn, path: &str, content: String, check: Option<String>, units: &[String], mode: &str, expected: Option<&str>) -> Res<ApplyResult> {
    let action = if mode == "none" || units.is_empty() { None } else { Some(unit_script(units, mode)?) };
    let file = FileEdit { path: path.to_string(), content, expected: expected.map(str::to_string), temp_link: None };
    save_files(c, vec![file], check, action, mode).await
}

#[cfg(test)]
pub(super) mod shell_test {
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    /// On Windows, `EDGEPANE_TEST_WSL=1` runs the scripts under the real Linux shell of the default WSL distribution
    /// instead of whatever `sh` is on the PATH (Git Bash cannot make symbolic links, for one).
    fn wsl() -> bool {
        cfg!(windows) && std::env::var_os("EDGEPANE_TEST_WSL").is_some()
    }

    fn sh(dir: &Path, args: &[&str]) -> Command {
        let mut c = if wsl() {
            let mut c = Command::new("wsl.exe");
            c.arg("--cd").arg(dir).args(["--", "sh"]);
            c
        } else {
            let mut c = Command::new("sh");
            c.current_dir(dir);
            c
        };
        c.args(args);
        c
    }

    /// Whether scripts can be run here. A machine without `sh` skips the test, except Linux and macOS, where that is a failure.
    pub fn have_sh() -> bool {
        let ok = sh(&std::env::temp_dir(), &["-c", "true"]).output().map(|o| o.status.success()).unwrap_or(false);
        assert!(ok || !cfg!(unix), "sh is required to run the script tests on this platform");
        ok
    }

    /// Run `script` under `sh` in `dir`, feeding `stdin`. A machine without `flock` gets a stand-in that always succeeds.
    pub fn run(dir: &Path, script: &str, stdin: &[u8]) -> (bool, String) {
        let have_flock = sh(dir, &["-c", "command -v flock"]).output().map(|o| o.status.success()).unwrap_or(false);
        let script = if have_flock { script.to_string() } else { format!("flock() {{ return 0; }}\n{script}") };
        let mut cmd = if wsl() {
            // wsl.exe re-quotes its arguments, so the script goes in as a file
            let file = dir.join("_script.sh");
            std::fs::write(&file, script.replace("\r\n", "\n")).unwrap();
            sh(dir, &["./_script.sh"])
        } else {
            sh(dir, &["-c", &script])
        };
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(stdin);
        let out = child.wait_with_output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    /// `sh -n`: the script must at least parse.
    pub fn parses(script: &str) {
        let mut child = sh(&std::env::temp_dir(), &["-n"]).stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
}

#[cfg(test)]
mod save_tests {
    use super::shell_test::{have_sh, parses, run};
    use super::*;

    fn edit(path: &str, content: &str, expected: Option<&str>) -> FileEdit {
        FileEdit { path: path.into(), content: content.into(), expected: expected.map(str::to_string), temp_link: None }
    }
    fn stdin(files: &[FileEdit]) -> Vec<u8> {
        let mut d = Vec::new();
        for f in files {
            d.extend_from_slice(f.content.as_bytes());
            if let Some(o) = &f.expected {
                d.extend_from_slice(o.as_bytes());
            }
        }
        d
    }
    fn leftovers(dir: &std::path::Path) -> Vec<String> {
        std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with('.')).collect()
    }

    #[test]
    fn reload_never_escalates_to_a_restart() {
        let script = unit_script(&["nginx".into()], "reload").unwrap();
        assert!(script.contains("systemctl reload"));
        assert!(!script.contains("restart"));
    }

    #[test]
    fn the_save_script_parses_for_one_and_for_several_files() {
        if !have_sh() {
            return;
        }
        let one = [edit("/etc/nginx/sites-available/a", "x", Some("y"))];
        parses(&checked_script(&one, Some("nginx -t"), Some("systemctl reload nginx")));
        let mut three = vec![edit("/a", "1", None), edit("/b", "2", Some("3")), edit("/c", "4", None)];
        three[2].temp_link = Some(("/etc/nginx/sites-available/c".into(), "/etc/nginx/sites-enabled/c".into()));
        parses(&checked_script(&three, None, None));
    }

    #[test]
    fn a_file_the_server_already_reads_is_tested_before_it_is_swapped_in() {
        for (check, name) in [("nginx -t", "nginx"), ("apache2ctl configtest", "apache")] {
            let one = [edit("/etc/x/sites-available/a", "x", Some("y"))];
            let script = checked_script(&one, Some(check), Some("true"));
            let (call, swap) = (script.find("stage_over \"$r1\" \"$tmp1\"").unwrap_or_else(|| panic!("{name}: no staged test")), script.find("mv -f -- \"$tmp1\" \"$r1\"").unwrap());
            assert!(call < swap, "{name}: the staged test runs before the swap");
            assert!(script.contains("[ \"$stage_rc\" != 1 ] || fail 'Configuration validation failed.'"), "{name}: a rejection ends the save");
            if have_sh() {
                parses(&script);
            }
        }
        // a switched-off site is tested through its temporary link as before, other checks are not staged at all
        let mut off = edit("/a", "1", None);
        off.temp_link = Some(("/etc/nginx/sites-available/a".into(), "/etc/nginx/sites-enabled/a".into()));
        assert!(!checked_script(&[off], Some("nginx -t"), None).contains("stage_over \""));
        assert!(!checked_script(&[edit("/a", "1", None)], Some("true"), None).contains("stage_over"));
    }

    #[test]
    fn failed_validation_and_reload_restore_the_previous_configuration() {
        if !have_sh() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.conf");
        std::fs::write(&file, "old").unwrap();
        let attempt = |check: &str, action: &str| {
            let files = [edit("test.conf", "new", None)];
            run(dir.path(), &checked_script(&files, Some(check), Some(action)), &stdin(&files)).0
        };
        assert!(!attempt("false", "touch reloaded"));
        assert!(!dir.path().join("reloaded").exists());
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        assert!(!attempt("true", "false"));
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        assert!(attempt("grep -qx new test.conf", "touch reloaded"));
        assert!(dir.path().join("reloaded").exists());
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert!(leftovers(dir.path()).is_empty(), "{:?}", leftovers(dir.path()));
    }

    #[test]
    fn a_rolled_back_save_applies_the_old_configuration_again() {
        if !have_sh() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("test.conf"), "old").unwrap();
        let files = [edit("test.conf", "new", None)];
        // the reload fails, so the service may have half-applied the new file: it must be told to reload the old one
        let (ok, _) = run(dir.path(), &checked_script(&files, Some("true"), Some("cat test.conf >> seen; false")), &stdin(&files));
        assert!(!ok);
        assert_eq!(std::fs::read_to_string(dir.path().join("seen")).unwrap(), "newold");
        assert_eq!(std::fs::read(dir.path().join("test.conf")).unwrap(), b"old");
        // a failed validation never reached the service, so there is nothing to undo there
        let (ok, _) = run(dir.path(), &checked_script(&files, Some("false"), Some("echo again >> seen2")), &stdin(&files));
        assert!(!ok && !dir.path().join("seen2").exists());
    }

    #[cfg_attr(target_os = "macos", ignore = "runs a script generated for Linux servers (GNU mv, chmod, stat); the Linux jobs run it")]
    #[test]
    fn the_file_is_swapped_in_whole_and_a_link_to_it_survives() {
        if !have_sh() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("avail")).unwrap();
        std::fs::create_dir(dir.path().join("enabled")).unwrap();
        std::fs::write(dir.path().join("avail/site"), "old").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("../avail/site", dir.path().join("enabled/site")).unwrap();
        #[cfg(not(unix))]
        if !run(dir.path(), "ln -s ../avail/site enabled/site && [ -L enabled/site ] && [ \"$(readlink -f enabled/site)\" != \"$PWD/enabled/site\" ]", b"").0 {
            return; // this shell cannot make real links
        }
        let files = [edit("enabled/site", "brand new", Some("old"))];
        // while the check runs the file is already whole and the rollback copy is a dotfile no include pattern matches
        let check = "grep -qx 'brand new' enabled/site && [ \"$(ls avail | wc -l)\" -eq 1 ] && [ \"$(ls -A avail | wc -l)\" -eq 2 ]";
        let (ok, out) = run(dir.path(), &checked_script(&files, Some(check), None), &stdin(&files));
        assert!(ok, "{out}");
        assert_eq!(std::fs::read(dir.path().join("avail/site")).unwrap(), b"brand new");
        assert!(run(dir.path(), "[ -L enabled/site ]", b"").0, "the link must stay a link");
        assert!(leftovers(&dir.path().join("avail")).is_empty());
    }

    #[cfg_attr(target_os = "macos", ignore = "runs a script generated for Linux servers (GNU mv, chmod, stat); the Linux jobs run it")]
    #[test]
    fn a_file_changed_since_it_was_read_is_refused() {
        if !have_sh() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("test.conf"), "someone else edited this").unwrap();
        let files = [edit("test.conf", "new", Some("old"))];
        let (ok, out) = run(dir.path(), &checked_script(&files, None, None), &stdin(&files));
        assert!(!ok && out.contains("changed"), "{out}");
        assert_eq!(std::fs::read(dir.path().join("test.conf")).unwrap(), b"someone else edited this");
    }

    #[cfg_attr(target_os = "macos", ignore = "runs a script generated for Linux servers (GNU mv, chmod, stat); the Linux jobs run it")]
    #[test]
    fn related_files_are_saved_together_or_not_at_all() {
        if !have_sh() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.conf"), "a-old").unwrap();
        std::fs::write(dir.path().join("b.conf"), "b-old").unwrap();
        let files = [edit("a.conf", "a-new", Some("a-old")), edit("b.conf", "b-new", Some("b-old"))];
        let (ok, _) = run(dir.path(), &checked_script(&files, Some("grep -qx b-old b.conf"), None), &stdin(&files));
        assert!(!ok, "the check only accepts the old second file");
        assert_eq!(std::fs::read(dir.path().join("a.conf")).unwrap(), b"a-old");
        assert_eq!(std::fs::read(dir.path().join("b.conf")).unwrap(), b"b-old");
        assert!(leftovers(dir.path()).is_empty());
        let (ok, out) = run(dir.path(), &checked_script(&files, Some("grep -qx a-new a.conf && grep -qx b-new b.conf"), None), &stdin(&files));
        assert!(ok, "{out}");
        assert_eq!(std::fs::read(dir.path().join("a.conf")).unwrap(), b"a-new");
        assert_eq!(std::fs::read(dir.path().join("b.conf")).unwrap(), b"b-new");
        assert!(leftovers(dir.path()).is_empty());
    }

    #[cfg_attr(target_os = "macos", ignore = "runs a script generated for Linux servers (GNU mv, chmod, stat); the Linux jobs run it")]
    #[test]
    fn a_disabled_site_is_linked_in_for_the_check_and_unlinked_after() {
        if !have_sh() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("enabled")).unwrap();
        std::fs::write(dir.path().join("off.conf"), "old").unwrap();
        let mut files = vec![edit("off.conf", "new", Some("old"))];
        files[0].temp_link = Some(("../off.conf".into(), "enabled/off.conf".into()));
        let (ok, out) = run(dir.path(), &checked_script(&files, Some("grep -qx new enabled/off.conf"), None), &stdin(&files));
        if !ok && out.contains("ln:") {
            return; // this shell cannot make links
        }
        assert!(ok, "{out}");
        assert!(!dir.path().join("enabled/off.conf").exists(), "the temporary link must be gone");
        assert_eq!(std::fs::read(dir.path().join("off.conf")).unwrap(), b"new");
        // a failed check also takes the link away and restores the file
        let files2 = {
            let mut f = vec![edit("off.conf", "newer", Some("new"))];
            f[0].temp_link = Some(("../off.conf".into(), "enabled/off.conf".into()));
            f
        };
        let (ok, _) = run(dir.path(), &checked_script(&files2, Some("false"), None), &stdin(&files2));
        assert!(!ok && !dir.path().join("enabled/off.conf").exists());
        assert_eq!(std::fs::read(dir.path().join("off.conf")).unwrap(), b"new");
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
