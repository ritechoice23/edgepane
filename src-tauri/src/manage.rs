//! Higher-level server management: websites (nginx / apache) and structured
//! configuration editing. Everything is plain SSH exec, like the rest of the app.

use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::commands::{conn, safe_name, AppState, Res};
use crate::deploy::{self, AppSpec};
use crate::ssh::sq;

// ------------------------------------------------------------------ helpers

pub(crate) fn strip_comment(line: &str, chars: &[char]) -> String {
    let mut prev_ws = true;
    for (i, c) in line.char_indices() {
        if chars.contains(&c) && prev_ws {
            return line[..i].to_string();
        }
        prev_ws = c.is_whitespace();
    }
    line.to_string()
}

pub(crate) fn valid_path(p: &str) -> bool {
    p.starts_with('/')
        && !p.contains("..")
        && p.len() < 256
        && p.chars().all(|c| c.is_ascii_alphanumeric() || "/._+-".contains(c))
}

pub(crate) fn valid_domain(d: &str) -> bool {
    !d.is_empty()
        && d.len() < 254
        && d.split_whitespace().count() == 1
        && d.chars().all(|c| c.is_ascii_alphanumeric() || ".-_*".contains(c))
        && !d.starts_with('-')
}

pub(crate) fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

/// Read a (usually root-readable) file: try as the user first, then escalate.
pub(crate) async fn read_conf_file(c: &crate::ssh::Conn, path: &str) -> Res<String> {
    let cmd = format!("cat -- {}", sq(path));
    let o = c.run(&cmd, false, None).await?;
    if o.code == Some(0) {
        return Ok(o.stdout);
    }
    let o = c.run(&cmd, true, None).await?;
    if o.code == Some(0) {
        Ok(o.stdout)
    } else {
        let m = o.stderr.trim();
        Err(if m.is_empty() { format!("Cannot read {path}") } else { m.to_string() })
    }
}

// -------------------------------------------------------------------- sites

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    id: String,
    server: String,
    name: String,
    file: String,
    enabled: bool,
    can_toggle: bool,
    domains: Vec<String>,
    root: Option<String>,
    ports: Vec<String>,
    ssl: bool,
    kind: String,
    upstream: Option<String>,
    /// First certificate file the site's config points at.
    cert: Option<String>,
}

#[derive(Serialize)]
pub struct WebServer {
    name: String,
    state: String,
}

#[derive(Serialize)]
pub struct Sites {
    servers: Vec<WebServer>,
    tools: Vec<String>,
    sites: Vec<Site>,
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches(|c| c == '"' || c == '\'').to_string()
}

fn parse_site(server: &str, text: &str) -> Option<Site> {
    let mut s = Site { server: server.into(), ..Default::default() };
    let mut seen = false;
    let mut php = false;
    for raw in text.lines() {
        let l = strip_comment(raw, &['#']);
        let l = l.trim();
        if l.is_empty() {
            continue;
        }
        if server == "nginx" {
            let l = l.trim_end_matches(';').trim();
            let mut it = l.split_whitespace();
            match it.next() {
                Some("server_name") => {
                    seen = true;
                    for d in it {
                        if d != "_" && !s.domains.iter().any(|x| x == d) {
                            s.domains.push(d.into());
                        }
                    }
                }
                Some("listen") => {
                    seen = true;
                    let toks: Vec<&str> = it.collect();
                    if let Some(first) = toks.first() {
                        let port = first.rsplit(':').next().unwrap_or(first);
                        if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() && !s.ports.iter().any(|p| p == port) {
                            s.ports.push(port.into());
                        }
                    }
                    if toks.contains(&"ssl") {
                        s.ssl = true;
                    }
                }
                Some("root") if s.root.is_none() => s.root = it.next().map(unquote),
                Some("ssl_certificate") => {
                    s.ssl = true;
                    if s.cert.is_none() {
                        s.cert = it.next().map(unquote);
                    }
                }
                Some("fastcgi_pass") => php = true,
                Some("proxy_pass") => {
                    s.kind = "proxy".into();
                    s.upstream = it.next().map(unquote);
                }
                _ => {}
            }
        } else {
            let lower = l.to_ascii_lowercase();
            if lower.starts_with("<virtualhost") {
                seen = true;
                let inner = l.trim_start_matches('<').trim_end_matches('>');
                if let Some(port) = inner.split_whitespace().nth(1).and_then(|a| a.rsplit(':').next()) {
                    if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() && !s.ports.iter().any(|p| p == port) {
                        s.ports.push(port.into());
                    }
                }
                continue;
            }
            let mut it = l.split_whitespace();
            match it.next().map(|k| k.to_ascii_lowercase()).as_deref() {
                Some("servername") | Some("serveralias") => {
                    for d in it {
                        if !s.domains.iter().any(|x| x == d) {
                            s.domains.push(d.into());
                        }
                    }
                }
                Some("documentroot") if s.root.is_none() => s.root = it.next().map(unquote),
                Some("sslcertificatefile") => {
                    if s.cert.is_none() {
                        s.cert = it.next().map(unquote);
                    }
                }
                Some("sslengine") if it.next().map(|v| v.eq_ignore_ascii_case("on")).unwrap_or(false) => s.ssl = true,
                Some("proxypass") => {
                    let a: Vec<&str> = it.collect();
                    if let Some(u) = a.get(1).or(a.first()) {
                        if !u.starts_with('!') {
                            s.kind = "proxy".into();
                            s.upstream = Some(unquote(u));
                        }
                    }
                }
                Some("sethandler") => {
                    if l.contains("proxy:") || l.contains("php") {
                        php = true;
                    }
                }
                _ => {}
            }
        }
    }
    if !seen {
        return None;
    }
    if s.kind.is_empty() {
        s.kind = if php || text.contains(".php") {
            "php".into()
        } else if s.root.is_some() {
            "static".into()
        } else {
            "other".into()
        };
    }
    Some(s)
}

#[tauri::command]
pub async fn sites_list(state: State<'_, AppState>, id: String) -> Res<Sites> {
    let c = conn(&state, &id)?;
    let script = r#"
for s in nginx apache2 httpd caddy; do
  command -v $s >/dev/null 2>&1 || [ -x /usr/sbin/$s ] || continue
  echo "@@SRV $s $(systemctl is-active $s 2>/dev/null)"
done
for t in git certbot php composer node; do command -v $t >/dev/null 2>&1 && echo "@@TOOL $t"; done
for f in /etc/nginx/sites-enabled/* /etc/nginx/conf.d/*.conf /etc/apache2/sites-enabled/* /etc/httpd/conf.d/*.conf; do
  [ -f "$f" ] || continue
  echo "@@SITE on $f"; cat "$f" 2>/dev/null
done
for f in /etc/nginx/sites-available/* /etc/apache2/sites-available/*; do
  [ -f "$f" ] || continue
  e=$(echo "$f" | sed 's#sites-available#sites-enabled#')
  [ -e "$e" ] && continue
  echo "@@SITE off $f"; cat "$f" 2>/dev/null
done
"#;
    let out = c.run_ok(script, false).await.unwrap_or_default();

    let mut servers = Vec::new();
    let mut tools = Vec::new();
    let mut blocks: Vec<(bool, String, String)> = Vec::new();
    for line in out.split('\n') {
        if let Some(r) = line.strip_prefix("@@SRV ") {
            let mut p = r.split_whitespace();
            let name = match p.next() {
                Some("apache2") | Some("httpd") => "apache",
                Some(n) => n,
                None => continue,
            };
            if !servers.iter().any(|s: &WebServer| s.name == name) {
                servers.push(WebServer { name: name.into(), state: p.next().unwrap_or("unknown").into() });
            }
        } else if let Some(r) = line.strip_prefix("@@TOOL ") {
            tools.push(r.trim().to_string());
        } else if let Some(r) = line.strip_prefix("@@SITE ") {
            let (st, path) = r.split_once(' ').unwrap_or(("on", r));
            blocks.push((st == "on", path.trim().to_string(), String::new()));
        } else if let Some(b) = blocks.last_mut() {
            b.2.push_str(line);
            b.2.push('\n');
        }
    }

    let mut sites = Vec::new();
    for (enabled, path, text) in blocks {
        let server = if path.contains("nginx") { "nginx" } else { "apache" };
        if let Some(mut s) = parse_site(server, &text) {
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            s.id = format!("{server}:{name}");
            s.name = name;
            s.file = path.clone();
            s.enabled = enabled;
            s.can_toggle = path.contains("sites-");
            sites.push(s);
        }
    }
    Ok(Sites { servers, tools, sites })
}

#[tauri::command]
pub async fn site_toggle(state: State<'_, AppState>, id: String, server: String, name: String, enable: bool) -> Res<String> {
    if !safe_name(&name) || name.contains('/') {
        return Err("Invalid site name".into());
    }
    let n = sq(&name);
    let script = match (server.as_str(), enable) {
        ("nginx", true) => format!(
            "set -e; ln -sf /etc/nginx/sites-available/{n} /etc/nginx/sites-enabled/{n}; if ! nginx -t 2>&1; then rm -f /etc/nginx/sites-enabled/{n}; exit 1; fi; systemctl reload nginx"
        ),
        ("nginx", false) => format!("set -e; rm -f /etc/nginx/sites-enabled/{n}; nginx -t 2>&1; systemctl reload nginx"),
        ("apache", true) => format!("set -e; a2ensite {n} 2>&1; systemctl reload apache2"),
        ("apache", false) => format!("set -e; a2dissite {n} 2>&1; systemctl reload apache2"),
        _ => return Err("Unsupported web server".into()),
    };
    let c = conn(&state, &id)?;
    let o = c.run(&script, true, None).await?;
    if o.code == Some(0) {
        Ok(format!("{} {}", name, if enable { "enabled" } else { "disabled" }))
    } else {
        Err(format!("{}{}", o.stdout, o.stderr).trim().to_string())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSite {
    server: String,
    name: String,
    domain: String,
    kind: String,
    repo: Option<String>,
    branch: Option<String>,
    subdir: Option<String>,
    port: Option<u16>,
    /// run the app from the repository under PM2 and put the domain in front of it (an app proxy site only)
    app: Option<AppSpec>,
    /// install Node.js and PM2 when the server has none
    install_runtime: Option<bool>,
}

fn nginx_conf(s: &NewSite, root: &str) -> String {
    let head = "server {\n    listen 80;\n    listen [::]:80;\n    server_name __DOMAIN__;\n";
    let body = match s.kind.as_str() {
        "php" => "    root __ROOT__;\n    index index.php index.html;\n    location / { try_files $uri $uri/ /index.php?$query_string; }\n    location ~ \\.php$ {\n        include fastcgi_params;\n        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;\n        fastcgi_pass unix:__SOCK__;\n    }\n    location ~ /\\.(?!well-known) { deny all; }\n",
        "proxy" => "    location / {\n        proxy_pass http://127.0.0.1:__PORT__;\n        proxy_http_version 1.1;\n        proxy_set_header Host $host;\n        proxy_set_header X-Real-IP $remote_addr;\n        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n        proxy_set_header X-Forwarded-Proto $scheme;\n        proxy_set_header Upgrade $http_upgrade;\n        proxy_set_header Connection \"upgrade\";\n    }\n",
        _ => "    root __ROOT__;\n    index index.html index.htm;\n    location / { try_files $uri $uri/ =404; }\n",
    };
    format!("{head}{body}}}\n")
        .replace("__DOMAIN__", &s.domain)
        .replace("__ROOT__", root)
        .replace("__PORT__", &s.port.unwrap_or(3000).to_string())
}

fn apache_conf(s: &NewSite, root: &str) -> String {
    let mut t = format!("<VirtualHost *:80>\n    ServerName {}\n", s.domain);
    match s.kind.as_str() {
        "proxy" => {
            let p = s.port.unwrap_or(3000);
            t += &format!("    ProxyPreserveHost On\n    ProxyPass / http://127.0.0.1:{p}/\n    ProxyPassReverse / http://127.0.0.1:{p}/\n");
        }
        k => {
            t += &format!(
                "    DocumentRoot {root}\n    <Directory {root}>\n        AllowOverride All\n        Require all granted\n    </Directory>\n"
            );
            if k == "php" {
                t += "    <FilesMatch \\.php$>\n        SetHandler \"proxy:unix:__SOCK__|fcgi://localhost\"\n    </FilesMatch>\n";
            }
        }
    }
    t + "</VirtualHost>\n"
}

#[tauri::command]
pub async fn site_create(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: NewSite) -> Res<()> {
    let name = site.name.trim().to_string();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
        return Err("Name may only contain letters, numbers, - and _".into());
    }
    if !valid_domain(site.domain.trim()) {
        return Err("Enter a valid domain, e.g. example.com".into());
    }
    if !["nginx", "apache"].contains(&site.server.as_str()) || !["static", "php", "proxy"].contains(&site.kind.as_str()) {
        return Err("Unsupported server or site type".into());
    }
    let sub = deploy::check_subdir(site.subdir.as_deref().unwrap_or(""))?;
    let repo = site.repo.clone().unwrap_or_default().trim().to_string();
    if !repo.is_empty() {
        deploy::check_repo(&repo)?;
    }
    let branch = site.branch.clone().unwrap_or_default().trim().to_string();
    deploy::check_branch(&branch)?;
    let node_app = match (&site.app, site.kind.as_str()) {
        (None, _) => None,
        (Some(a), "proxy") => {
            if repo.is_empty() {
                return Err("A Node app is deployed from a Git repository: enter its address".into());
            }
            let port = site.port.ok_or("Enter the port the app listens on")?;
            Some(deploy::check_app(AppSpec { name: name.clone(), port: Some(port), ..a.clone() })?)
        }
        _ => return Err("Only an app proxy site can run an app".into()),
    };
    let c = conn(&state, &id)?;

    let dir = format!("/var/www/{name}");
    let root = if sub.is_empty() { dir.clone() } else { format!("{dir}/{sub}") };
    let site = NewSite { domain: site.domain.trim().to_string(), ..site };
    let conf = if site.server == "nginx" { nginx_conf(&site, &root) } else { apache_conf(&site, &root) };

    let mut s = String::from("set -e\n");
    s += &format!("D={}\n", sq(&dir));
    // A plain proxy site has no folder of its own (the app already lives somewhere), so only the others need it empty.
    if site.kind != "proxy" || node_app.is_some() {
        s += "if [ -e \"$D\" ] && [ -n \"$(ls -A \"$D\" 2>/dev/null)\" ]; then echo \"$D already exists and is not empty\"; exit 1; fi\n";
        s += "mkdir -p /var/www\n";
    }
    let nginx = site.server == "nginx";
    let locate = if nginx {
        "if [ -d /etc/nginx/sites-available ]; then C=/etc/nginx/sites-available/NAME; L=/etc/nginx/sites-enabled/NAME; else C=/etc/nginx/conf.d/NAME.conf; L=; fi
"
    } else {
        "if [ -d /etc/apache2/sites-available ]; then C=/etc/apache2/sites-available/NAME.conf; L=1; else C=/etc/httpd/conf.d/NAME.conf; L=; fi
"
    };
    if node_app.is_some() {
        // a Node app takes a while to deploy: find out now whether the web server config can be written
        s += &locate.replace("NAME", &name);
        s += "[ -e \"$C\" ] && { echo \"$C already exists\"; exit 1; }\n";
    }
    if let Some(a) = &node_app {
        let me = deploy::me(&id, &c).await?;
        s += &deploy::node_app_job(&me.user, &dir, &repo, &branch, a, site.install_runtime.unwrap_or(false))?;
    } else if site.kind != "proxy" {
        if repo.is_empty() {
            s += &format!(
                "echo 'Creating site folder...'; mkdir -p \"$D\"; printf '<!doctype html><title>{name}</title><h1>{name}</h1><p>Your site is live.</p>' > \"$D/index.html\"\n"
            );
        } else {
            s += &format!("echo 'Cloning repository...'; {}\n", deploy::clone_cmd(&repo, &branch, "\"$D\""));
        }
        s += "U=$(ps -eo user:20,args | awk '/(nginx: worker|apache2|httpd)/ && $1!=\"root\" {print $1; exit}'); [ -n \"$U\" ] && chown -R \"$U\" \"$D\" || true\n";
    }
    if site.kind == "php" {
        s += "SOCK=$(ls /run/php/php*-fpm.sock 2>/dev/null | sort -V | tail -1); [ -z \"$SOCK\" ] && SOCK=/run/php-fpm/www.sock\n";
        s += "[ -S \"$SOCK\" ] || { echo 'PHP-FPM socket not found. Install PHP (Packages) first.'; exit 1; }\n";
    }
    s += &locate.replace("NAME", &name);
    s += "[ -e \"$C\" ] && { echo \"$C already exists\"; exit 1; }\n";
    s += &format!("echo {} | base64 -d > \"$C\"\n", sq(&b64(&conf)));
    if site.kind == "php" {
        s += "sed -i \"s#__SOCK__#$SOCK#\" \"$C\"\n";
    }
    if nginx {
        s += &format!("[ -n \"$L\" ] && ln -sf \"$C\" \"$L\"\n");
        s += "echo 'Testing nginx configuration...'\nif ! nginx -t 2>&1; then rm -f \"$C\" \"$L\"; exit 1; fi\n";
        s += "systemctl reload nginx 2>/dev/null || systemctl start nginx\n";
    } else {
        if site.kind == "proxy" {
            s += "a2enmod proxy proxy_http >/dev/null 2>&1 || true\n";
        }
        if site.kind == "php" {
            s += "a2enmod proxy proxy_fcgi >/dev/null 2>&1 || true\n";
        }
        s += &format!("[ \"$L\" = 1 ] && a2ensite {name}.conf >/dev/null\n");
        s += "(apache2ctl configtest || apachectl configtest) 2>&1\n";
        s += "systemctl reload apache2 2>/dev/null || systemctl reload httpd 2>/dev/null || systemctl start apache2 2>/dev/null || systemctl start httpd\n";
    }
    s += &format!("echo; echo 'Done. {} is configured at {}'\n", name, site.domain);

    tokio::spawn(async move { c.run_job(&app, &job, &s, true).await });
    Ok(())
}

// ------------------------------------------------------------------ configs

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
    key: String,
    value: Option<String>,
}

#[derive(Deserialize)]
pub struct KeyRef {
    key: String,
    section: Option<String>,
}

fn read_values(text: &str, style: Style, keys: &[KeyRef]) -> Vec<ConfValue> {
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

fn parse_live(kind: &str, out: &str, keys: &[String]) -> Vec<ConfValue> {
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

fn check_cmd(check: &str) -> Res<Option<String>> {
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
        "for u in {list}; do if systemctl cat \"$u\" >/dev/null 2>&1; then if [ {mode} = reload ]; then systemctl reload \"$u\" 2>&1 || systemctl restart \"$u\" 2>&1; else systemctl restart \"$u\" 2>&1; fi; rc=$?; echo \"$u\"; exit $rc; fi; done; echo 'service not found'; exit 1"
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

    let bak = format!("{path}.edgepane-bak");
    let o = c.run(&format!("cp -p -- {} {}", sq(&path), sq(&bak)), true, None).await?;
    if o.code != Some(0) {
        return Err(format!("Cannot back up {path}: {}", o.stderr.trim()));
    }
    let o = c.run(&format!("cat > {}", sq(&path)), true, Some(updated.into_bytes())).await?;
    if o.code != Some(0) {
        return Err(format!("Cannot write {path}: {}", o.stderr.trim()));
    }
    if let Some(cmd) = check {
        let o = c.run(&cmd, true, None).await?;
        if o.code != Some(0) {
            let _ = c.run(&format!("cp -p -- {} {}", sq(&bak), sq(&path)), true, None).await;
            return Err(format!("The server rejected this configuration, so nothing was changed.\n{}{}", o.stdout, o.stderr).trim().to_string());
        }
    }
    if mode == "none" || units.is_empty() {
        return Ok(ApplyResult { message: format!("Saved. A backup is at {bak}") });
    }
    let o = c.run(&unit_script(&units, &mode)?, true, None).await?;
    if o.code == Some(0) {
        Ok(ApplyResult { message: format!("Saved and {}ed", mode) })
    } else {
        Err(format!("Saved, but the service could not be {}ed: {}{}", mode, o.stdout, o.stderr).trim().to_string())
    }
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
    let old = read_conf_file(&c, &path).await.ok();
    if let Some(text) = &old {
        state.store.snap_put(&crate::store::meta(&state, &id).key, "file", &path, text, "before edit", true);
    }
    let bak = format!("{path}.edgepane-bak");
    if old.is_some() {
        let o = c.run(&format!("cp -p -- {} {}", sq(&path), sq(&bak)), true, None).await?;
        if o.code != Some(0) {
            return Err(format!("Cannot back up {path}: {}", o.stderr.trim()));
        }
    }
    let o = c.run(&format!("cat > {}", sq(&path)), true, Some(content.into_bytes())).await?;
    if o.code != Some(0) {
        return Err(format!("Cannot write {path}: {}", o.stderr.trim()));
    }
    if let Some(cmd) = check {
        let o = c.run(&cmd, true, None).await?;
        if o.code != Some(0) {
            if old.is_some() {
                let _ = c.run(&format!("cp -p -- {} {}", sq(&bak), sq(&path)), true, None).await;
            }
            return Err(format!("The server rejected this configuration, so nothing was changed.\n{}{}", o.stdout, o.stderr).trim().to_string());
        }
    }
    if mode != "reload" || units.is_empty() {
        return Ok(ApplyResult { message: "Saved".into() });
    }
    let o = c.run(&unit_script(&units, "reload")?, true, None).await?;
    if o.code == Some(0) {
        Ok(ApplyResult { message: "Saved and reloaded".into() })
    } else {
        Err(format!("Saved, but the service could not be reloaded: {}{}", o.stdout, o.stderr).trim().to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }
    fn vals(v: Vec<ConfValue>) -> Vec<Option<String>> {
        v.into_iter().map(|c| c.value).collect()
    }

    #[test]
    fn live_php_reads_local_value_and_no_value() {
        let out = "memory_limit => 256M => 128M\ndate.timezone => no value => no value\n";
        let r = parse_live("php-fpm", out, &keys(&["memory_limit", "date.timezone", "max_input_vars"]));
        assert_eq!(vals(r), vec![Some("256M".into()), Some("".into()), None]);
    }

    #[test]
    fn live_mysql_normalises_numbers_and_dashes() {
        let out = "bind_address\t127.0.0.1\nlong_query_time\t10.000000\ninnodb_buffer_pool_size\t134217728\nmax_connections\t151\n";
        let r = parse_live("mysql", out, &keys(&["bind-address", "long_query_time", "innodb_buffer_pool_size", "max_connections", "slow_query_log"]));
        assert_eq!(vals(r), vec![Some("127.0.0.1".into()), Some("10".into()), Some("128M".into()), Some("151".into()), None]);
    }

    #[test]
    fn live_sshd_is_case_insensitive_first_wins() {
        let out = "port 2222\nport 22\npermitrootlogin without-password\n";
        let r = parse_live("sshd", out, &keys(&["Port", "PermitRootLogin", "PubkeyAuthentication"]));
        assert_eq!(vals(r), vec![Some("2222".into()), Some("prohibit-password".into()), None]);
    }

    #[test]
    fn live_redis_maxmemory_is_humanized() {
        let r = parse_live("redis", "maxmemory=268435456\nappendonly=no\n", &keys(&["maxmemory", "appendonly"]));
        assert_eq!(vals(r), vec![Some("256mb".into()), Some("no".into())]);
    }

    fn ch(k: &str, v: &str, s: Option<&str>) -> Change {
        Change { key: k.into(), value: v.into(), section: s.map(str::to_string) }
    }
    fn kr(k: &str, s: Option<&str>) -> KeyRef {
        KeyRef { key: k.into(), section: s.map(str::to_string) }
    }

    #[test]
    fn ini_replaces_active_and_inserts_after_commented() {
        let t = "[PHP]\nmemory_limit = 128M\n;max_input_vars = 1000\nexpose_php = On\n";
        let o = apply_changes(t, Style::Ini, &[ch("memory_limit", "512M", None), ch("max_input_vars", "5000", None)]).unwrap();
        assert!(o.contains("memory_limit = 512M\n"));
        assert!(o.contains(";max_input_vars = 1000\nmax_input_vars = 5000\n"));
        assert_eq!(read_values(&o, Style::Ini, &[kr("expose_php", None)])[0].value.as_deref(), Some("On"));
    }

    #[test]
    fn section_scoped() {
        let t = "[client]\nport = 3306\n[mysqld]\n#max_connections = 100\n";
        let o = apply_changes(t, Style::Eq, &[ch("port", "3307", Some("mysqld")), ch("max_connections", "300", Some("mysqld"))]).unwrap();
        assert!(o.contains("[client]\nport = 3306\n"));
        assert!(o.contains("[mysqld]\nport = 3307\n#max_connections = 100\nmax_connections = 300\n"));
        let v = read_values(&o, Style::Eq, &[kr("port", Some("client")), kr("port", Some("mysqld"))]);
        assert_eq!(v[0].value.as_deref(), Some("3306"));
        assert_eq!(v[1].value.as_deref(), Some("3307"));
    }

    #[test]
    fn missing_ini_section_is_created() {
        let o = apply_changes("a = 1\n", Style::Ini, &[ch("pm", "static", Some("www"))]).unwrap();
        assert!(o.ends_with("[www]\npm = static\n"));
    }

    #[test]
    fn nginx_blocks_and_depth() {
        let t = "worker_processes auto;\nevents {\n    worker_connections 768;\n}\nhttp {\n    keepalive_timeout 65;\n    # server_tokens off;\n    server {\n        keepalive_timeout 5;\n        listen 80;\n    }\n}\n";
        let v = read_values(
            t,
            Style::Directive,
            &[kr("worker_processes", None), kr("worker_connections", Some("events")), kr("keepalive_timeout", Some("http")), kr("listen", Some("http"))],
        );
        assert_eq!(v[0].value.as_deref(), Some("auto"));
        assert_eq!(v[1].value.as_deref(), Some("768"));
        assert_eq!(v[2].value.as_deref(), Some("65")); // not the nested server's 5
        assert_eq!(v[3].value, None);
        let o = apply_changes(
            t,
            Style::Directive,
            &[ch("worker_connections", "2048", Some("events")), ch("client_max_body_size", "64m", Some("http")), ch("server_tokens", "off", Some("http")), ch("worker_processes", "4", None)],
        )
        .unwrap();
        assert!(o.starts_with("worker_processes 4;\n"));
        assert!(o.contains("    worker_connections 2048;\n"));
        assert!(o.contains("http {\n    client_max_body_size 64m;\n    keepalive_timeout 65;"));
        assert!(o.contains("    # server_tokens off;\n    server_tokens off;\n"));
        assert!(o.contains("        keepalive_timeout 5;\n"));
    }

    #[test]
    fn space_style_adds_after_commented_example() {
        let r = apply_changes("# maxmemory <bytes>\nport 6379\n", Style::Space, &[ch("maxmemory", "256mb", None)]).unwrap();
        assert!(r.contains("# maxmemory <bytes>\nmaxmemory 256mb\n"));
    }

    #[test]
    fn ini_prefix_keys_do_not_collide() {
        let t = "pm = dynamic\npm.max_children = 5\n";
        let v = read_values(t, Style::Ini, &[kr("pm", None), kr("pm.max_children", None)]);
        assert_eq!(v[0].value.as_deref(), Some("dynamic"));
        assert_eq!(v[1].value.as_deref(), Some("5"));
    }

    #[test]
    fn parses_nginx_site() {
        let t = "server {\n listen 443 ssl http2;\n listen [::]:80;\n server_name example.com www.example.com;\n root /var/www/x/public;\n location ~ \\.php$ { fastcgi_pass unix:/run/php/php8.3-fpm.sock; }\n}\n";
        let s = parse_site("nginx", t).unwrap();
        assert_eq!(s.domains, vec!["example.com", "www.example.com"]);
        assert_eq!(s.ports, vec!["443", "80"]);
        assert!(s.ssl);
        assert_eq!(s.kind, "php");
        assert_eq!(s.root.as_deref(), Some("/var/www/x/public"));
    }

    #[test]
    fn parses_apache_proxy_site() {
        let t = "<VirtualHost *:80>\n ServerName app.test\n ProxyPass / http://127.0.0.1:3000/\n</VirtualHost>\n";
        let s = parse_site("apache", t).unwrap();
        assert_eq!(s.kind, "proxy");
        assert_eq!(s.upstream.as_deref(), Some("http://127.0.0.1:3000/"));
        assert_eq!(s.ports, vec!["80"]);
    }
}
