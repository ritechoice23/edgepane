use super::configs::{save_files, FileEdit, NOT_RUNNING};
use super::*;

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    deployment_id: Option<String>,
    /// another website's configuration (not this one's http/https pair) names the same deployment, so the link is not certain
    deployment_ambiguous: bool,
    id: String,
    server: String,
    name: String,
    file: String,
    enabled: bool,
    can_toggle: bool,
    pub(super) domains: Vec<String>,
    pub(super) root: Option<String>,
    pub(super) ports: Vec<String>,
    pub(super) ssl: bool,
    pub(super) kind: String,
    /// where the site's own `/` is forwarded to; none for a site that is not an app proxy
    pub(super) upstream: Option<String>,
    /// how many different addresses the configuration forwards to. More than one means no single app is "the" upstream.
    upstream_count: usize,
    /// listens as the server that answers requests no other site claims
    default_server: bool,
    /// the file carries Certbot's HTTPS lines, so names added by hand would not get a certificate or its redirect
    certbot: bool,
    /// the other configuration files that answer to exactly the same addresses (an http/https pair): they are one website
    siblings: Vec<String>,
    /// First certificate file the site's config points at.
    cert: Option<String>,
    /// the one address allowed to open the site (a free preview address), when it is limited
    access: Option<String>,
    logs: Vec<SiteLog>,
}

#[derive(Serialize, Debug)]
struct SiteLog {
    file: String,
    label: &'static str,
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
    /// configuration files that exist but could not be read, so any website in them is missing from `sites`
    unreadable: Vec<String>,
}

fn unquote(s: &str) -> String {
    s.trim().trim_matches(|c| c == '"' || c == '\'').to_string()
}

fn add_site_log(site: &mut Site, line: &str, label: &'static str) {
    let Some((_, args)) = line.split_once(char::is_whitespace) else { return };
    let args = args.trim_start();
    let file = match args.chars().next() {
        Some(quote @ ('\'' | '"')) => args[1..].split_once(quote).map(|(path, _)| path),
        _ => args.split_whitespace().next(),
    };
    if let Some(file) = file.filter(|file| !file.contains('$') && crate::observe::supported_log_file(file)) {
        if !site.logs.iter().any(|log| log.file == file) {
            site.logs.push(SiteLog { file: file.into(), label });
        }
    }
}

#[cfg(test)]
mod log_tests {
    use super::parse_site;

    #[test]
    fn discovers_configured_log_files_and_skips_non_file_destinations() {
        let nginx = parse_site("nginx", r#"
            server_name example.test;
            access_log "/var/log/nginx/site access.log" main;
            access_log off;
            error_log /var/log/nginx/site-error.log warn;
            error_log /var/log/nginx/site-error.log warn;
            error_log syslog:server=localhost;
        "#).unwrap();
        assert_eq!(nginx.logs.iter().map(|log| (log.label, log.file.as_str())).collect::<Vec<_>>(), vec![
            ("Access log", "/var/log/nginx/site access.log"), ("Error log", "/var/log/nginx/site-error.log"),
        ]);
        let apache = parse_site("apache", "<VirtualHost *:80>\nCustomLog /var/log/httpd/access_log combined\nErrorLog ${APACHE_LOG_DIR}/unknown.log\n").unwrap();
        assert_eq!(apache.logs.len(), 1);
        assert_eq!(apache.logs[0].file, "/var/log/httpd/access_log");
    }
}

/// The deployment a configuration was written for: a comment among the lines before the first directive.
fn deployment_marker(text: &str) -> Option<String> {
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let Some(comment) = t.strip_prefix('#') else { break };
        if let Some(id) = comment.trim().strip_prefix("edgepane-deployment:") {
            let id = id.trim();
            if crate::sitedeploy::valid_site_id(id) {
                return Some(id.to_string());
            }
        }
    }
    None
}

/// What reading a configuration found out that does not belong to one field of the site.
#[derive(Default)]
struct Scan {
    seen: bool,
    php: bool,
    /// every different address the file forwards to
    targets: Vec<String>,
    /// the address the whole site (its `/`) is forwarded to
    primary: Option<String>,
}

impl Scan {
    fn proxy(&mut self, upstream: String, whole_site: bool) {
        if !self.targets.contains(&upstream) {
            self.targets.push(upstream.clone());
        }
        if whole_site && self.primary.is_none() {
            self.primary = Some(upstream);
        }
    }
}

enum Nx {
    Open(String),
    Close,
    Stmt(String),
}

/// Split nginx configuration (comments already removed) into statements and block boundaries, keeping quoted text whole.
fn nginx_events(code: &str) -> Vec<Nx> {
    let mut events = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in code.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => {
                quote = None;
                cur.push(c);
            }
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                cur.push(c);
            }
            (None, ';') => {
                if !cur.trim().is_empty() {
                    events.push(Nx::Stmt(std::mem::take(&mut cur)));
                }
                cur.clear();
            }
            (None, '{') => events.push(Nx::Open(std::mem::take(&mut cur))),
            (None, '}') => {
                if !cur.trim().is_empty() {
                    events.push(Nx::Stmt(std::mem::take(&mut cur)));
                }
                cur.clear();
                events.push(Nx::Close);
            }
            (None, c) => cur.push(c),
        }
    }
    events
}

/// Whether `location <args>` covers the whole site: the plain `/` prefix, not an exact, regex or named location.
fn is_root_location(args: &[&str]) -> bool {
    match args {
        [path] => *path == "/",
        [modifier, path] => *modifier == "^~" && *path == "/",
        _ => false,
    }
}

fn parse_nginx(text: &str, s: &mut Site, sc: &mut Scan) {
    let code = text.lines().map(|l| strip_comment(l, &['#'])).collect::<Vec<_>>().join("\n");
    // one entry per open block: Some(covers the whole site) for a `location`, None for everything else
    let mut stack: Vec<Option<bool>> = Vec::new();
    for ev in nginx_events(&code) {
        match ev {
            Nx::Open(head) => {
                let t: Vec<&str> = head.split_whitespace().collect();
                stack.push(if t.first() == Some(&"location") { Some(is_root_location(&t[1..])) } else { None });
            }
            Nx::Close => {
                stack.pop();
            }
            Nx::Stmt(stmt) => {
                let l = stmt.trim();
                let mut it = l.split_whitespace();
                match it.next() {
                    Some("server_name") => {
                        sc.seen = true;
                        for d in it {
                            if d != "_" && !s.domains.iter().any(|x| x == d) {
                                s.domains.push(d.into());
                            }
                        }
                    }
                    Some("listen") => {
                        sc.seen = true;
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
                        if toks.contains(&"default_server") {
                            s.default_server = true;
                        }
                    }
                    Some("root") if s.root.is_none() => s.root = it.next().map(unquote),
                    Some("ssl_certificate") => {
                        s.ssl = true;
                        if s.cert.is_none() {
                            s.cert = it.next().map(unquote);
                        }
                    }
                    Some("fastcgi_pass") => sc.php = true,
                    Some("proxy_pass") => {
                        if let Some(target) = it.next().map(unquote) {
                            // outside any location the directive covers the whole server
                            let whole = stack.iter().rev().find_map(|b| *b).unwrap_or(true);
                            sc.proxy(target, whole);
                        }
                    }
                    Some("access_log") => add_site_log(s, l, "Access log"),
                    Some("error_log") => add_site_log(s, l, "Error log"),
                    _ => {}
                }
            }
        }
    }
}

fn parse_apache(text: &str, s: &mut Site, sc: &mut Scan) {
    // the path of the `<Location>` block being read, if any
    let mut location: Option<String> = None;
    for raw in text.lines() {
        let l = strip_comment(raw, &['#']);
        let l = l.trim();
        if l.is_empty() {
            continue;
        }
        let lower = l.to_ascii_lowercase();
        if lower.starts_with("<virtualhost") {
            sc.seen = true;
            let inner = l.trim_start_matches('<').trim_end_matches('>');
            if let Some(port) = inner.split_whitespace().nth(1).and_then(|a| a.rsplit(':').next()) {
                if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() && !s.ports.iter().any(|p| p == port) {
                    s.ports.push(port.into());
                }
            }
            continue;
        }
        if lower.starts_with("<location ") || lower.starts_with("<locationmatch") {
            location = Some(if lower.starts_with("<location ") { unquote(l.trim_start_matches('<').trim_end_matches('>').split_whitespace().nth(1).unwrap_or("")) } else { "~".into() });
            continue;
        }
        if lower.starts_with("</location") {
            location = None;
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
            Some("customlog") => add_site_log(s, l, "Access log"),
            Some("errorlog") => add_site_log(s, l, "Error log"),
            Some("proxypass") => {
                let a: Vec<&str> = it.collect();
                if let Some(u) = a.get(1).or(a.first()) {
                    if !u.starts_with('!') {
                        // `ProxyPass / url` or, inside `<Location />`, `ProxyPass url`
                        let whole = if a.len() >= 2 { a[0] == "/" } else { location.as_deref() == Some("/") };
                        sc.proxy(unquote(u), whole);
                    }
                }
            }
            Some("sethandler") => {
                if l.contains("proxy:") || l.contains("php") {
                    sc.php = true;
                }
            }
            _ => {}
        }
    }
}

pub(super) fn parse_site(server: &str, text: &str) -> Option<Site> {
    let mut s = Site { server: server.into(), ..Default::default() };
    s.deployment_id = deployment_marker(text);
    let lower = text.to_ascii_lowercase();
    s.certbot = lower.contains("managed by certbot") || lower.contains("/etc/letsencrypt/");
    let mut sc = Scan::default();
    if server == "nginx" {
        parse_nginx(text, &mut s, &mut sc);
    } else {
        parse_apache(text, &mut s, &mut sc);
    }
    if !sc.seen {
        return None;
    }
    s.upstream_count = sc.targets.len();
    if let Some(up) = sc.primary.take() {
        s.kind = "proxy".into();
        s.upstream = Some(up);
    }
    if s.kind.is_empty() {
        s.kind = if sc.php || text.contains(".php") {
            "php".into()
        } else if s.root.is_some() {
            "static".into()
        } else {
            "other".into()
        };
    }
    Some(s)
}

// ------------------------------------------------------------ names, groups and conflicts

/// A host name as it is compared for conflicts: lower case, without the dot that can end a full name.
fn norm_host(d: &str) -> String {
    d.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// The names a site answers to, normalised and sorted, so two files can be compared.
fn host_set(domains: &[String]) -> Vec<String> {
    let mut v: Vec<String> = domains.iter().map(|d| norm_host(d)).collect();
    v.sort();
    v.dedup();
    v
}

/// A name EdgePane will write into a configuration: dot-separated labels of letters, digits and `-`, with an optional leading `*.`.
fn valid_host(domain: &str) -> bool {
    valid_domain(domain)
        && !domain.split('.').enumerate().any(|(i, label)| {
            !(i == 0 && label == "*" && domain.contains('.'))
                && (label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        })
}

/// Fill in `siblings`: the other files of the same web server that answer to exactly the same addresses.
/// An http/https pair (Certbot's `name.conf` and `name-le-ssl.conf`) is one website kept in two files.
fn link_siblings(sites: &mut [Site]) {
    let keys: Vec<(String, Vec<String>)> = sites.iter().map(|s| (s.server.clone(), host_set(&s.domains))).collect();
    let found: Vec<Vec<String>> = (0..sites.len())
        .map(|i| {
            if keys[i].1.is_empty() {
                return Vec::new();
            }
            (0..sites.len()).filter(|&j| j != i && keys[j] == keys[i]).map(|j| sites[j].file.clone()).collect()
        })
        .collect();
    for (s, f) in sites.iter_mut().zip(found) {
        s.siblings = f;
    }
}

/// Flag a deployment named by a configuration that is not this site's own pair of files.
fn mark_ambiguous(sites: &mut [Site]) {
    let flags: Vec<bool> = sites
        .iter()
        .map(|s| match &s.deployment_id {
            Some(id) => sites.iter().any(|o| o.file != s.file && o.deployment_id.as_ref() == Some(id) && !s.siblings.contains(&o.file)),
            None => false,
        })
        .collect();
    for (s, f) in sites.iter_mut().zip(flags) {
        s.deployment_ambiguous = f;
    }
}

/// The port of an address that points at this machine, such as `http://127.0.0.1:3000/`.
fn local_port(upstream: &str) -> Option<u16> {
    let rest = upstream.split_once("://").map(|(_, r)| r).unwrap_or(upstream);
    let authority = rest.split(['/', '?', '#']).next()?;
    let (host, port) = authority.rsplit_once(':')?;
    if !["localhost", "127.0.0.1", "[::1]", "0.0.0.0"].contains(&host.to_ascii_lowercase().as_str()) {
        return None;
    }
    port.parse().ok()
}

fn same_folder(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// A site among `others` that already serves this folder or forwards to this local port.
fn route_conflict<'a>(others: impl Iterator<Item = &'a Site>, root: Option<&str>, upstream: Option<&str>) -> Option<String> {
    for o in others {
        if let (Some(r), Some(or)) = (root, o.root.as_deref()) {
            if o.kind != "proxy" && same_folder(r, or) {
                return Some(format!("The folder {r} is already served by {}. Add the address to that website instead.", o.file));
            }
        }
        if let (Some(p), Some(op)) = (upstream.and_then(local_port), o.upstream.as_deref().and_then(local_port)) {
            if p == op {
                return Some(format!("Port {p} is already used by {}. Add the address to that website instead.", o.file));
            }
        }
    }
    None
}

/// The name from `wanted` that a site outside `skip` already answers to, with that site's file.
fn name_conflict<'a>(sites: impl Iterator<Item = &'a Site>, wanted: &[String], skip: &[String]) -> Option<(String, String)> {
    let wanted = host_set(wanted);
    for s in sites {
        if skip.contains(&s.file) {
            continue;
        }
        if let Some(d) = s.domains.iter().map(|d| norm_host(d)).find(|d| wanted.contains(d)) {
            return Some((d, s.file.clone()));
        }
    }
    None
}

fn certbot_refusal() -> String {
    "This website's HTTPS is managed by Certbot, which only knows the names it was given. A name added here would be refused with a certificate error or answer 404. Add the name with Certbot first (certbot --expand), then edit the configuration.".into()
}

const SITES_SCRIPT: &str = r#"
for s in nginx apache2 httpd caddy; do
  command -v $s >/dev/null 2>&1 || [ -x /usr/sbin/$s ] || continue
  echo "@@SRV $s $(systemctl is-active $s 2>/dev/null)"
done
for t in git certbot php composer node; do command -v $t >/dev/null 2>&1 && echo "@@TOOL $t"; done
for f in /etc/nginx/sites-enabled/* /etc/nginx/conf.d/*.conf /etc/apache2/sites-enabled/* /etc/httpd/conf.d/*.conf; do
  [ -f "$f" ] || continue
  echo "@@SITE on $f"; cat "$f" 2>/dev/null || echo "@@UNREADABLE $f"
done
for f in /etc/nginx/sites-available/* /etc/apache2/sites-available/*; do
  [ -f "$f" ] || continue
  e=$(echo "$f" | sed 's#sites-available#sites-enabled#')
  [ -e "$e" ] && continue
  echo "@@SITE off $f"; cat "$f" 2>/dev/null || echo "@@UNREADABLE $f"
done
exit 0
"#;

/// Turn the output of `SITES_SCRIPT` into the list of websites.
fn parse_sites_output(out: &str) -> Sites {
    let mut servers = Vec::new();
    let mut tools = Vec::new();
    let mut unreadable = Vec::new();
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
        } else if let Some(r) = line.strip_prefix("@@UNREADABLE ") {
            unreadable.push(r.trim().to_string());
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
        let server = if path.starts_with("/etc/nginx/") { "nginx" } else { "apache" };
        if let Some(mut s) = parse_site(server, &text) {
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            // Apache only loads files ending in .conf, however they got into the folder
            let loaded = server != "apache" || name.ends_with(".conf");
            s.id = format!("{server}:{name}");
            s.name = name;
            s.file = path.clone();
            s.enabled = enabled && loaded;
            s.can_toggle = path.contains("sites-") && loaded;
            s.access = access_of(&text);
            sites.push(s);
        }
    }
    // the same file name can exist in sites-enabled and in conf.d; every id must still name one site
    let ids: Vec<String> = sites.iter().map(|s| s.id.clone()).collect();
    for s in sites.iter_mut() {
        if ids.iter().filter(|i| **i == s.id).count() > 1 {
            s.id = format!("{}:{}", s.server, s.file);
        }
    }
    link_siblings(&mut sites);
    mark_ambiguous(&mut sites);
    Sites { servers, tools, sites, unreadable }
}

#[tauri::command]
pub async fn sites_list(state: State<'_, AppState>, id: String) -> Res<Sites> {
    let c = conn(&state, &id)?;
    // Configuration files are often readable only by root; a site the app cannot read would be missing from the list
    // and its addresses would look free. Ask as root, and as the login user when that is not possible.
    let out = match c.run(SITES_SCRIPT, true, None).await {
        Ok(o) if o.code == Some(0) => o.stdout,
        _ => c.run_ok(SITES_SCRIPT, false).await?,
    };
    Ok(parse_sites_output(&out))
}

/// Refuse to go on when some configuration could not be read: an address in it would look free.
fn require_readable(scan: &Sites) -> Res<()> {
    if scan.unreadable.is_empty() {
        return Ok(());
    }
    Err(format!(
        "EdgePane cannot read {}, so it cannot tell whether this address is already in use. Connect as root or an account with sudo access and try again.",
        scan.unreadable.join(", ")
    ))
}

// Only files in the same layouts that sites_list discovers can be retired.
fn deletion_target(file: &str) -> Res<(&'static str, &'static str, &'static str)> {
    let (dir, name) = file.rsplit_once('/').ok_or("Invalid site path")?;
    if !safe_name(name) || name.starts_with('.') {
        return Err("Invalid website configuration name".into());
    }
    match dir {
        "/etc/nginx/sites-enabled" | "/etc/nginx/sites-available" => Ok(("nginx", "nginx", "nginx -t")),
        "/etc/apache2/sites-enabled" | "/etc/apache2/sites-available" => Ok(("apache", "apache2", "apache2ctl configtest")),
        "/etc/nginx/conf.d" if name.ends_with(".conf") => Ok(("nginx", "nginx", "nginx -t")),
        "/etc/httpd/conf.d" if name.ends_with(".conf") => Ok(("apache", "httpd", "httpd -t")),
        _ => Err("Unsupported website configuration path".into()),
    }
}

fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    pairs.iter().fold(template.to_string(), |s, (k, v)| s.replace(k, v))
}

/// Shell that makes the web server read its configuration again and proves it is still running afterwards. A stopped
/// server is started only when `start` is set; otherwise it is left alone and the change takes effect when it next starts.
/// `units` are the service names to try, in order.
fn web_apply(units: &str, start: bool) -> String {
    fill(
        r#"svc=
for u in @UNITS@; do if systemctl cat "$u" >/dev/null 2>&1; then svc=$u; break; fi; done
[ -n "$svc" ] || { echo 'The web server service was not found.' >&2; exit 1; }
if systemctl is-active -q "$svc"; then
  systemctl reload "$svc" 2>&1 || { echo "$svc could not load the new configuration." >&2; exit 1; }
elif @START@; then
  systemctl start "$svc" 2>&1 || { echo "$svc could not be started." >&2; exit 1; }
else
  echo '@NR@'
  exit 0
fi
up=; for i in 1 2 3 4 5; do if systemctl is-active -q "$svc"; then up=1; break; fi; sleep 1; done
[ -n "$up" ] || { echo "$svc is not running after the change." >&2; exit 1; }"#,
        &[("@UNITS@", units), ("@START@", if start { "true" } else { "false" }), ("@NR@", NOT_RUNNING)],
    )
}

/// The service names a web server goes by (Debian and Red Hat families differ for Apache).
fn service_units(server: &str) -> &'static str {
    if server == "nginx" { "nginx" } else { "apache2 httpd" }
}

fn web_check(server: &str) -> Res<Option<String>> {
    super::configs::check_cmd(server)
}

/// A website kept in several files is retired as one: all of them are moved aside together, each into its own archive
/// folder sharing one group id, the web server is told once, and anything that fails puts every file back.
/// Each entry is (file, the content the app showed the user); the first is the one the user chose.
fn deletion_script_with(entries: &[(&str, &str)], backup_root: &str, check: &str, apply: &str) -> String {
    let mut s = fill(
        "set -eu\nbackup_root=@ROOT@\ncheck() { @CHECK@; }\napply_web() {\n@APPLY@\n}\nfail() { echo \"$1\" >&2; exit 1; }\numask 077\ngroup=$(head -c 8 /dev/urandom | od -An -tx1 | tr -d ' \\n')\napplied=0\n",
        &[("@ROOT@", &sq(backup_root)), ("@CHECK@", check), ("@APPLY@", apply)],
    );
    let all_files = entries.iter().map(|(f, _)| sq(f)).collect::<Vec<_>>().join(" ");
    let mut any_active = String::from("no");
    for (i, (file, content)) in entries.iter().enumerate() {
        let n = (i + 1).to_string();
        s += &fill(
            r#"f@N@=@FILE@
expected@N@=@B64@
config@N@=$f@N@
link@N@=
active@N@=yes
backup@N@=
case "$f@N@" in
  */sites-enabled/*)
    available@N@="${f@N@%/*/*}/sites-available/${f@N@##*/}"
    if [ -L "$f@N@" ]; then
      [ "$(readlink -f -- "$f@N@")" = "$available@N@" ] || fail "This site uses a shared or custom link. Review its configuration first."
      link@N@=$f@N@
      config@N@=$available@N@
    elif [ -e "$available@N@" ]; then
      fail "Two separate configurations have this name. Review them first."
    fi ;;
  */sites-available/*)
    active@N@=no
    enabled@N@="${f@N@%/*/*}/sites-enabled/${f@N@##*/}"
    if [ -e "$enabled@N@" ] || [ -L "$enabled@N@" ]; then fail "Website status changed. Refresh and retry."; fi ;;
esac
[ -f "$config@N@" ] && [ ! -L "$config@N@" ] || fail "Expected a regular website configuration."
[ "$(base64 < "$config@N@" | tr -d '\n')" = "$expected@N@" ] || fail "Configuration changed. Refresh and retry."
for other in "${config@N@%/*/*}"/sites-enabled/* "${config@N@%/*/*}"/conf.d/*.conf; do
  [ "$other" = "$f@N@" ] && continue
  if [ "$other" -ef "$config@N@" ]; then fail "Another website uses this configuration."; fi
done
"#,
            &[("@N@", &n), ("@FILE@", &sq(file)), ("@B64@", &sq(&b64(content)))],
        );
        if !file.contains("/sites-available/") {
            any_active = "yes".into();
        }
    }
    s += "restore() {\n  trap - EXIT HUP INT TERM PIPE\n";
    for n in 1..=entries.len() {
        s += &fill(
            "  if [ -n \"$backup@N@\" ]; then\n    if [ -f \"$backup@N@/config\" ]; then mv -- \"$backup@N@/config\" \"$config@N@\"; fi\n    if [ -L \"$backup@N@/link\" ]; then mv -- \"$backup@N@/link\" \"$link@N@\"; fi\n    rm -f -- \"$backup@N@/original\" \"$backup@N@/group\" \"$backup@N@/members\"\n    rmdir \"$backup@N@\" 2>/dev/null || true\n  fi\n",
            &[("@N@", &n.to_string())],
        );
    }
    s += "  if [ \"$applied\" = 1 ]; then ( apply_web ) >/dev/null 2>&1 || echo 'The web server could not reload the restored configuration. Check it.' >&2; fi\n  echo \"Deletion failed. Configuration restored.\" >&2\n}\ntrap restore EXIT\ntrap 'exit 1' HUP INT TERM PIPE\n";
    for (i, _) in entries.iter().enumerate() {
        s += &fill(
            "backup@N@=$(mktemp -d \"$backup_root/.edgepane-site-XXXXXXXX\")\nprintf '%s\\n' \"$f@N@\" > \"$backup@N@/original\"\nprintf '%s\\n' \"$group\" > \"$backup@N@/group\"\nprintf '%s\\n' @ALL@ > \"$backup@N@/members\"\n",
            &[("@N@", &(i + 1).to_string()), ("@ALL@", &all_files)],
        );
    }
    for (i, _) in entries.iter().enumerate() {
        s += &fill(
            "if [ -n \"$link@N@\" ]; then mv -- \"$link@N@\" \"$backup@N@/link\"; fi\nmv -- \"$config@N@\" \"$backup@N@/config\"\n",
            &[("@N@", &(i + 1).to_string())],
        );
    }
    if any_active == "yes" {
        s += "check >&2\napplied=1\n( apply_web ) >&2 || fail 'The web server could not reload without this website.'\n";
    }
    s += "trap - EXIT HUP INT TERM PIPE\necho \"$backup1/config\"\n";
    s
}

fn deletion_script(entries: &[(&str, &str)]) -> Res<String> {
    let (server, service, test) = deletion_target(entries.first().ok_or("Nothing to delete")?.0)?;
    for (file, _) in entries {
        if deletion_target(file)?.1 != service {
            return Err("These configuration files belong to different web servers.".into());
        }
    }
    Ok(deletion_script_with(entries, &format!("/etc/{service}"), test, &web_apply(service_units(server), false)))
}

fn add_alias(server: &str, content: &str, primary: &str, domain: &str) -> Res<String> {
    if !valid_host(domain) {
        return Err("Enter a valid domain name.".into());
    }
    if certbot_managed(content) {
        return Err(certbot_refusal());
    }
    let nginx = server == "nginx";
    let mut result = String::new();
    let mut count = 0;
    let mut blocks = 0;
    let mut in_host = false;
    for line in content.split_inclusive('\n') {
        let code = strip_comment(line, &['#']);
        let code = code.trim();
        let mut words = code.split_whitespace();
        let key = words.next().unwrap_or("");
        if nginx {
            if key == "server" && words.clone().next() == Some("{") { blocks += 1; }
            if key == "server_name" {
                if !code.ends_with(';') || code.matches(';').count() != 1 || !code.trim_end_matches(';').split_whitespace().skip(1).any(|d| d.eq_ignore_ascii_case(primary)) {
                    return Err("This file has multiple sites or a custom server_name. Edit the configuration to choose the right block.".into());
                }
                result.push_str(&line.replacen(';', &format!(" {domain};"), 1));
                count += 1;
                continue;
            }
        } else {
            if key.eq_ignore_ascii_case("<VirtualHost") { blocks += 1; in_host = true; }
            if key.eq_ignore_ascii_case("</VirtualHost>") { in_host = false; }
            if key.eq_ignore_ascii_case("ServerName") {
                if !in_host || !words.next().unwrap_or("").eq_ignore_ascii_case(primary) {
                    return Err("This file contains multiple sites. Edit the configuration to choose the right host.".into());
                }
                let indent = &line[..line.len() - line.trim_start().len()];
                result.push_str(line);
                if !line.ends_with('\n') { result.push('\n'); }
                result.push_str(&format!("{indent}ServerAlias {domain}\n"));
                count += 1;
                continue;
            }
        }
        result.push_str(line);
    }
    if count == 0 || count != blocks {
        return Err("Could not identify a single site's routing rules. Use Edit configuration for this layout.".into());
    }
    Ok(result)
}

/// Certbot wrote HTTPS into this file (or points it at one of its certificates).
fn certbot_managed(content: &str) -> bool {
    let lower = content.to_ascii_lowercase();
    lower.contains("managed by certbot") || lower.contains("/etc/letsencrypt/")
}

/// Rewrite only simple host lists shared by every listener. Preserve other directives and comments.
fn edit_aliases(server: &str, content: &str, names: &[String], target: &str, action: &str) -> Res<String> {
    let mut next = names.to_vec();
    if !next.iter().all(|d| valid_domain(d)) { return Err("Use the editor for custom host patterns.".into()); }
    let want = norm_host(target);
    let pos = next.iter().position(|d| norm_host(d) == want).ok_or("Domain no longer present")?;
    if pos == 0 { return Err("Choose another primary domain first.".into()); }
    let chosen = next.remove(pos);
    match action {
        "primary" => next.insert(0, chosen),
        "remove" => (),
        _ => return Err("Unknown domain action".into()),
    }
    // Ensure every block contains exactly the same set of addresses before changing it.
    let nginx = server == "nginx";
    let mut output = String::new();
    let mut listeners = 0;
    let mut seen = Vec::<String>::new();
    let mismatch = "This configuration has different host lists. Use Edit configuration.";
    for line in content.split_inclusive('\n') {
        let code = strip_comment(line, &['#']);
        let body = code.trim();
        let mut fields = body.trim_end_matches(';').split_whitespace();
        let key = fields.next().unwrap_or("");
        let start = if nginx { key == "server" && body.ends_with('{') } else { key.eq_ignore_ascii_case("<VirtualHost") };
        if start {
            if listeners > 0 && seen != names { return Err(mismatch.into()); }
            listeners += 1;
            seen.clear();
        }
        let main = if nginx { key == "server_name" } else { key.eq_ignore_ascii_case("ServerName") };
        let alias = !nginx && key.eq_ignore_ascii_case("ServerAlias");
        if main || alias {
            if listeners == 0 || main != seen.is_empty() || (nginx && !body.ends_with(';')) { return Err(mismatch.into()); }
            seen.extend(fields.map(str::to_string));
            let indent = &line[..line.len() - line.trim_start().len()];
            output.push_str(indent);
            if nginx {
                output.push_str(&format!("server_name {};", next.join(" ")));
            } else if main {
                output.push_str(&format!("ServerName {}", next[0]));
                if next.len() > 1 { output.push_str(&format!("\n{indent}ServerAlias {}", next[1..].join(" "))); }
            }
            output.push_str(&line[code.trim_end().len()..]);
        } else { output.push_str(line); }
    }
    if listeners == 0 || seen != names { return Err(mismatch.into()); }
    Ok(output)
}

/// The sites that make up one website: the one asked for and every file that answers to the same addresses.
fn website<'a>(scan: &'a Sites, file: &str) -> Res<Vec<&'a Site>> {
    let site = scan.sites.iter().find(|s| s.file == file).ok_or("Site changed. Refresh and try again.")?;
    let mut group = vec![site];
    for f in &site.siblings {
        if let Some(o) = scan.sites.iter().find(|s| &s.file == f) {
            group.push(o);
        }
    }
    Ok(group)
}

/// How a file is edited: for a site that is switched off, the web server's own test does not read it, so link it in
/// for the length of the check.
fn file_edit(site: &Site, content: String, expected: String) -> FileEdit {
    let temp_link = if !site.enabled && site.file.contains("/sites-available/") {
        Some((site.file.clone(), site.file.replacen("/sites-available/", "/sites-enabled/", 1)))
    } else {
        None
    };
    FileEdit { path: site.file.clone(), content, expected: Some(expected), temp_link }
}

/// Save new text for every file of a website together, with the web server's check, and reload only when the site is on.
async fn save_website(
    state: &State<'_, AppState>,
    id: &str,
    c: &crate::ssh::Conn,
    group: &[&Site],
    texts: Vec<(String, String)>,
    why: &str,
) -> Res<ApplyResult> {
    let server = group[0].server.as_str();
    let mut files = Vec::new();
    for (site, (old, new)) in group.iter().zip(texts) {
        state.store.snap_put(&crate::store::meta(state, id).key, "file", &site.file, &old, why, true);
        files.push(file_edit(site, new, old));
    }
    let apply = if group.iter().any(|s| s.enabled) { Some(web_apply(service_units(server), false)) } else { None };
    save_files(c, files, web_check(server)?, apply, "reload").await
}

#[tauri::command]
pub async fn site_add_domain(state: State<'_, AppState>, id: String, file: String, primary: String, domain: String, action: Option<String>) -> Res<ApplyResult> {
    let (server, _, _) = deletion_target(&file)?;
    let domain = norm_host(&domain);
    let scan = sites_list(state.clone(), id.clone()).await?;
    let group = website(&scan, &file)?;
    let site = group[0];
    if site.domains.first() != Some(&primary) {
        return Err("Primary address changed. Refresh and try again.".into());
    }
    let action = action.as_deref().unwrap_or("add");
    if action == "add" {
        require_readable(&scan)?;
        if scan.sites.iter().any(|s| s.domains.iter().any(|d| norm_host(d) == domain)) {
            return Err("This domain is already configured on this server.".into());
        }
    }
    let c = conn(&state, &id)?;
    if c.acting().is_some() { return Err("Reset the selected account before changing website routing.".into()); }
    let mut texts = Vec::new();
    for member in &group {
        let own_primary = member.domains.first().ok_or("This website has no address to edit.")?;
        if norm_host(own_primary) != norm_host(&primary) {
            return Err("The files of this website disagree about its primary address. Edit the configuration.".into());
        }
        let old = read_conf_file(&c, &member.file).await?;
        let updated = if action == "add" {
            add_alias(server, &old, own_primary, &domain)?
        } else {
            edit_aliases(server, &old, &member.domains, &domain, action)?
        };
        texts.push((old, updated));
    }
    let result = save_website(&state, &id, &c, &group, texts, "before domain change").await;
    crate::store::audit_for(&state, &id, "user", "websites", &format!("Domain {action}"), &file, result.is_ok(), &domain, None);
    result
}

#[cfg(test)]
mod alias_tests {
    use super::*;

    #[test]
    fn keeps_existing_names_and_updates_both_listeners() {
        let block = "server {\n  server_name shop.test www.shop.test; # keep\n}\n";
        let updated = add_alias("nginx", &block.repeat(2), "shop.test", "extra.test").unwrap();
        assert_eq!(updated.matches("shop.test www.shop.test extra.test; # keep").count(), 2);
        assert_eq!(parse_site("nginx", &updated).unwrap().domains, ["shop.test", "www.shop.test", "extra.test"]);
    }

    #[test]
    fn apache_keeps_primary_and_existing_aliases() {
        let block = "<VirtualHost *:80>\n  ServerName shop.test\n  ServerAlias old.test\n</VirtualHost>\n";
        let updated = add_alias("apache", block, "shop.test", "extra.test").unwrap();
        assert_eq!(parse_site("apache", &updated).unwrap().domains, ["shop.test", "extra.test", "old.test"]);
    }

    #[test]
    fn promoting_and_removing_an_alias_preserves_the_site() {
        for (server, block) in [
            ("nginx", "server {\n server_name shop.test other.test; # keep\n}\n"),
            ("apache", "<VirtualHost *:80>\n ServerName shop.test\n ServerAlias other.test # keep\n</VirtualHost>\n"),
        ] {
            let config = block.repeat(2);
            let old = parse_site(server, &config).unwrap().domains;
            let promoted = edit_aliases(server, &config, &old, "other.test", "primary").unwrap();
            let names = parse_site(server, &promoted).unwrap().domains;
            assert_eq!(names, ["other.test", "shop.test"]);
            assert!(promoted.contains("# keep"));
            let removed = edit_aliases(server, &promoted, &names, "shop.test", "remove").unwrap();
            assert_eq!(parse_site(server, &removed).unwrap().domains, ["other.test"]);
            assert!(edit_aliases(server, &config, &old, "shop.test", "remove").is_err());
        }
    }

    #[test]
    fn rejects_unrelated_hosts_and_invalid_names() {
        let block = "server {\n server_name shop.test;\n}\n";
        assert!(add_alias("nginx", block, "other.test", "extra.test").is_err());
        for bad in ["bad;name", "a..b", "foo.*", "-bad.test"] {
            assert!(add_alias("nginx", block, "shop.test", bad).is_err());
        }
    }
}

#[tauri::command]
pub async fn site_delete(state: State<'_, AppState>, id: String, file: String, domains: Vec<String>, siblings: Option<Vec<String>>) -> Res<String> {
    let (server, _, _) = deletion_target(&file)?;
    let c = conn(&state, &id)?;
    let content = read_conf_file(&c, &file).await?;
    let site = parse_site(server, &content).ok_or("This file is no longer a website configuration.")?;
    if site.domains != domains {
        return Err("The website addresses changed. Refresh and review the site.".into());
    }
    // A website kept in several files (an http/https pair) is deleted whole: leaving one behind would keep serving it.
    let scan = sites_list(state.clone(), id.clone()).await?;
    let mut related: Vec<String> = scan.sites.iter().find(|s| s.file == file).map(|s| s.siblings.clone()).unwrap_or_default();
    if let Some(shown) = siblings {
        let (mut a, mut b) = (shown, related.clone());
        a.sort();
        b.sort();
        if a != b {
            return Err("The files that make up this website changed. Refresh and review the site.".into());
        }
    }
    related.sort();
    let mut entries = vec![(file.clone(), content)];
    for f in &related {
        let text = read_conf_file(&c, f).await?;
        let other = parse_site(server, &text).ok_or("A related file is no longer a website configuration.")?;
        if host_set(&other.domains) != host_set(&domains) {
            return Err("The files that make up this website changed. Refresh and review the site.".into());
        }
        entries.push((f.clone(), text));
    }
    let pairs: Vec<(&str, &str)> = entries.iter().map(|(f, t)| (f.as_str(), t.as_str())).collect();
    let result = c.run_ok(&deletion_script(&pairs)?, true).await;
    let detail = match &result {
        Ok(_) => entries.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>().join(", "),
        Err(e) => e.trim().to_string(),
    };
    crate::store::audit_for(&state, &id, "user", "websites", "Delete website", &file, result.is_ok(), &detail, None);
    result.map(|out| out.lines().last().unwrap_or("").trim().to_string())
}

#[tauri::command]
pub async fn site_open(app: AppHandle, domain: String, ssl: bool) -> Res<()> {
    use tauri_plugin_opener::OpenerExt;
    if !valid_domain(&domain) || domain.contains('*') || domain.split('.').any(str::is_empty) {
        return Err("Open a specific hostname.".into());
    }
    let scheme = if ssl { "https" } else { "http" };
    app.opener().open_url(format!("{scheme}://{domain}/"), None::<&str>).map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedSite {
    archive: String,
    original: String,
    domains: Vec<String>,
    /// archives made by one deletion share a group: the files of one website
    group: Option<String>,
    /// every file the deleted website was kept in, this one included
    members: Vec<String>,
}

fn archive_service(path: &str) -> Res<&'static str> {
    for service in ["nginx", "apache2", "httpd"] {
        if let Some(key) = path.strip_prefix(&format!("/etc/{service}/.edgepane-site-"))
            && key.len() == 8 && key.bytes().all(|b| b.is_ascii_alphanumeric())
        { return Ok(service); }
    }
    Err("Invalid website archive.".into())
}

const ARCHIVES_SCRIPT: &str = r#"for d in /etc/nginx/.edgepane-site-* /etc/apache2/.edgepane-site-* /etc/httpd/.edgepane-site-*; do
  [ -d "$d" ] && [ ! -L "$d" ] && [ -f "$d/config" ] && [ -f "$d/original" ] || continue
  printf '%s|%s|%s|%s|' "$d" "$(cat "$d/original")" "$(cat "$d/group" 2>/dev/null)" "$(tr '\n' ',' < "$d/members" 2>/dev/null)"
  base64 < "$d/config" | tr -d '\n'
  echo
done"#;

/// Every archive with the website parsed out of it.
fn parse_archives(output: &str) -> Vec<(ArchivedSite, Site)> {
    output.lines().filter_map(|line| {
        let mut fields = line.splitn(5, '|');
        let archive = fields.next()?;
        let original = fields.next()?;
        let group = fields.next()?;
        let members = fields.next()?;
        let (server, service, _) = deletion_target(original).ok()?;
        if archive_service(archive).ok()? != service { return None; }
        let raw = base64::engine::general_purpose::STANDARD.decode(fields.next()?).ok()?;
        let site = parse_site(server, std::str::from_utf8(&raw).ok()?)?;
        let group = Some(group.to_string()).filter(|g| g.len() == 16 && g.bytes().all(|b| b.is_ascii_hexdigit()));
        let mut members: Vec<String> = members.split(',').filter(|m| !m.is_empty() && deletion_target(m).is_ok()).map(str::to_string).collect();
        if group.is_none() || !members.iter().any(|m| m == original) {
            members = vec![original.to_string()];
        }
        let entry = ArchivedSite { archive: archive.into(), original: original.into(), domains: site.domains.clone(), group, members };
        Some((entry, site))
    }).collect()
}

#[tauri::command]
pub async fn site_archives(state: State<'_, AppState>, id: String) -> Res<Vec<ArchivedSite>> {
    let c = conn(&state, &id)?;
    let output = c.run_ok(ARCHIVES_SCRIPT, true).await?;
    Ok(parse_archives(&output).into_iter().map(|(a, _)| a).collect())
}

/// Why an archived website cannot come back right now: something else already answers to its addresses, port or folder.
/// The other files of the same website (restored one at a time) are not in the way.
fn restore_conflict(current: &[Site], archived: &Site, entry: &ArchivedSite) -> Option<String> {
    let mine = host_set(&archived.domains);
    let ours = |s: &Site| entry.members.contains(&s.file) && s.file != entry.original && host_set(&s.domains) == mine;
    let others: Vec<&Site> = current.iter().filter(|s| !ours(s)).collect();
    if archived.domains.is_empty() {
        // a site with no address answers whatever no other site claims, so only one can listen on a port
        if let Some(o) = others.iter().find(|o| o.domains.is_empty() && (o.ports.is_empty() || archived.ports.is_empty() || o.ports.iter().any(|p| archived.ports.contains(p)))) {
            return Some(format!("{} already answers requests that no address matches. Two such websites cannot share a port.", o.file));
        }
    } else if let Some((d, file)) = name_conflict(others.iter().copied(), &archived.domains, &[]) {
        return Some(format!("The address {d} is now used by {file}."));
    }
    if archived.default_server {
        if let Some(o) = others.iter().find(|o| o.default_server && o.ports.iter().any(|p| archived.ports.contains(p))) {
            return Some(format!("{} is already the default website on the same port.", o.file));
        }
    }
    route_conflict(others.iter().copied(), if archived.kind == "proxy" { None } else { archived.root.as_deref() }, if archived.kind == "proxy" { archived.upstream.as_deref() } else { None })
}

/// The files that decide which web server configurations may hold an address: everything the site list reads.
const SITE_GLOBS: &str = "/etc/nginx/sites-enabled/* /etc/nginx/conf.d/*.conf /etc/nginx/sites-available/* /etc/apache2/sites-enabled/* /etc/apache2/sites-available/* /etc/httpd/conf.d/*.conf";

/// Shell for bringing one archived website back. It repeats the address check against what is on disk right now (the
/// list the app looked at can be stale), carries on from a restore that stopped halfway, and puts everything back if
/// the web server refuses the result. `exempt` are the other files of the same website, which may already be live.
fn restore_script(archive: &str, original: &str, domains: &[String], exempt: &[String], globs: &str, check: &str, apply: &str, stage: &str) -> String {
    fill(
        r##"set -eu
d=@ARCHIVE@
f=@ORIGINAL@
domains=@DOMAINS@
exempt=@EXEMPT@
check() { @CHECK@; }
apply_web() {
@APPLY@
}
@STAGE@
fail() { echo "$1" >&2; exit 1; }
[ ! -L "$d" ] && [ ! -L "$d/config" ] && [ "$(cat "$d/original")" = "$f" ] || exit 1
target=$f
link=
if [ -L "$d/link" ]; then
  case "$f" in */sites-enabled/*) target="${f%/*/*}/sites-available/${f##*/}"; link=$f ;; *) exit 1 ;; esac
fi
ex=$(for p in $exempt; do readlink -f -- "$p" 2>/dev/null || true; done)
for cfg in @GLOBS@; do
  [ -f "$cfg" ] || continue
  [ "$cfg" -ef "$d/config" ] && continue
  rp=$(readlink -f -- "$cfg")
  case "
$ex
" in *"
$rp
"*) continue ;; esac
  names=$(sed 's/#.*$//' "$cfg" 2>/dev/null | awk '{ k=tolower($1); if (k=="server_name"||k=="servername"||k=="serveralias") for (i=2;i<=NF;i++) { n=$i; sub(/;$/,"",n); sub(/[.]$/,"",n); print tolower(n) } }') || names=
  set -f
  for dom in $domains; do
    case "
$names
" in *"
$dom
"*) fail "The address $dom is now used by $cfg." ;; esac
  done
  set +f
done
if [ -e "$target" ] || [ -L "$target" ]; then
  # a file that is the archived one (an earlier restore stopped after linking it) is finished, anything else is in the way
  if [ -f "$target" ] && [ ! -L "$target" ] && [ "$target" -ef "$d/config" ]; then :; else fail 'A configuration already exists at this location.'; fi
fi
if [ -n "$link" ] && { [ -e "$link" ] || [ -L "$link" ]; }; then
  if [ -L "$link" ] && [ "$(readlink "$link")" = "$target" ]; then :; else fail 'A configuration already exists at this location.'; fi
fi
case "$f" in
  */sites-available/*) ;;
  *)
    # the archived file is proved good while it is still outside every include path
    if { [ -n "$link" ] && [ ! -L "$link" ]; } || [ ! -e "$target" ]; then
      stage_rc=0; stage_test "$d/config" || stage_rc=$?
      [ "$stage_rc" != 2 ] || fail 'Could not stage the archived configuration for validation.'
      [ "$stage_rc" = 0 ] || fail 'The web server rejects this configuration, so it was not restored.'
    fi ;;
esac
applied=0
undo() {
  trap - EXIT HUP INT TERM PIPE
  if [ -n "$link" ] && [ -L "$link" ] && [ "$(readlink "$link")" = "$target" ]; then unlink "$link"; fi
  if [ -f "$target" ] && [ "$target" -ef "$d/config" ]; then unlink "$target"; fi
  if [ "$applied" = 1 ]; then ( apply_web ) >/dev/null 2>&1 || echo 'The web server could not reload without this website. Check it.' >&2; fi
  exit 1
}
trap undo EXIT
trap 'exit 1' HUP INT TERM PIPE
if [ ! -e "$target" ]; then ln -- "$d/config" "$target"; fi
if [ -n "$link" ] && [ ! -L "$link" ]; then ln -s -- "$target" "$link"; fi
case "$f" in
  */sites-available/*) ;;
  *) check >&2; applied=1; ( apply_web ) >&2 ;;
esac
trap - EXIT HUP INT TERM PIPE
rm -f -- "$d/config" "$d/original" "$d/link" "$d/group" "$d/members"
rmdir "$d" || true
"##,
        &[
            ("@ARCHIVE@", &sq(archive)),
            ("@ORIGINAL@", &sq(original)),
            ("@DOMAINS@", &sq(&host_set(domains).join(" "))),
            ("@EXEMPT@", &sq(&exempt.join(" "))),
            ("@GLOBS@", globs),
            ("@CHECK@", check),
            ("@APPLY@", apply),
            ("@STAGE@", stage),
        ],
    )
}

#[tauri::command]
pub async fn site_restore(state: State<'_, AppState>, id: String, archive: String) -> Res<()> {
    archive_service(&archive)?;
    let c = conn(&state, &id)?;
    let archives = parse_archives(&c.run_ok(ARCHIVES_SCRIPT, true).await?);
    let (entry, archived) = archives.into_iter().find(|(a, _)| a.archive == archive).ok_or("Archive unavailable. Refresh and try again.")?;
    let (server, _, test) = deletion_target(&entry.original)?;
    let sites = sites_list(state.clone(), id.clone()).await?;
    require_readable(&sites)?;
    if let Some(why) = restore_conflict(&sites.sites, &archived, &entry) {
        return Err(why);
    }
    let exempt: Vec<String> = entry.members.iter().filter(|m| **m != entry.original).cloned().collect();
    let script = restore_script(&archive, &entry.original, &entry.domains, &exempt, SITE_GLOBS, test, &web_apply(service_units(server), false), super::configs::stage_fn(server));
    let result = c.run_ok(&script, true).await;
    crate::store::audit_for(&state, &id, "user", "websites", "Restore website", &entry.original, result.is_ok(), &archive, None);
    result.map(|_| ())
}

#[cfg(test)]
mod deletion_tests {
    use super::*;
    #[test]
    fn limits_deletion_to_supported_site_paths() {
        assert_eq!(archive_service("/etc/nginx/.edgepane-site-z9GT124F").unwrap(), "nginx");
        assert!(archive_service("/etc/nginx/.edgepane-site-../../etc").is_err());
        for path in ["/etc/nginx/nginx.conf", "/etc/nginx/sites-enabled/..", "/etc/apache2/sites-enabled/../apache2.conf", "/etc/httpd/conf.d/file", "/tmp/demo.conf"] {
            assert!(deletion_target(path).is_err());
        }
        for path in ["/etc/nginx/sites-enabled/shop", "/etc/nginx/conf.d/shop.conf", "/etc/apache2/sites-available/shop.conf", "/etc/httpd/conf.d/shop.conf"] {
            assert!(deletion_target(path).is_ok());
        }
    }
}

/// The shell for switching one or more websites (files in sites-available, linked from sites-enabled) on or off together.
fn toggle_script(service: &str, server: &str, check: &str, names: &[String], enable: bool) -> String {
    let mut s = fill(
        "set -eu\nfail() { echo \"$1\" >&2; exit 1; }\ncheck() { @CHECK@; }\napply_web() {\n@APPLY@\n}\napplied=0\n@STAGE@",
        &[("@CHECK@", check), ("@APPLY@", &web_apply(service_units(server), false)), ("@STAGE@", super::configs::stage_fn(server))],
    );
    for (i, name) in names.iter().enumerate() {
        s += &fill("done@N@=0\norig@N@=\na@N@=/etc/@S@/sites-available/@NAME@\ne@N@=/etc/@S@/sites-enabled/@NAME@\n", &[("@N@", &(i + 1).to_string()), ("@S@", service), ("@NAME@", &sq(name))]);
    }
    if enable {
        // files that are about to go live are proved good first, from where they are, before any link is made
        s += "set --\n";
        for n in 1..=names.len() {
            s += &fill(
                "[ -f \"$a@N@\" ] || fail 'No available configuration.'\nif [ -L \"$e@N@\" ] && [ \"$(readlink -f -- \"$e@N@\")\" = \"$(readlink -f -- \"$a@N@\")\" ]; then :; elif [ -e \"$e@N@\" ] || [ -L \"$e@N@\" ]; then fail 'A different configuration is already enabled under this name.'; else set -- \"$@\" \"$a@N@\"; fi\n",
                &[("@N@", &n.to_string())],
            );
        }
        s += "if [ \"$#\" -gt 0 ]; then stage_rc=0; stage_test \"$@\" || stage_rc=$?; [ \"$stage_rc\" != 2 ] || fail 'Could not stage the available configuration for validation.'; [ \"$stage_rc\" = 0 ] || fail 'Configuration validation failed.'; fi\n";
    }
    s += "undo() {\n  trap - EXIT HUP INT TERM PIPE\n";
    for n in 1..=names.len() {
        let back = if enable { "unlink \"$e@N@\"" } else { "ln -s -- \"$orig@N@\" \"$e@N@\"" };
        s += &fill(&format!("  if [ \"$done@N@\" = 1 ]; then {back}; fi\n"), &[("@N@", &n.to_string())]);
    }
    s += "  if [ \"$applied\" = 1 ]; then ( apply_web ) >/dev/null 2>&1 || echo 'The web server could not reload the previous configuration. Check it.' >&2; fi\n  exit 1\n}\ntrap undo EXIT\ntrap 'exit 1' HUP INT TERM PIPE\n";
    for n in 1..=names.len() {
        let step = if enable {
            r#"[ -f "$a@N@" ] || fail 'No available configuration.'
if [ -L "$e@N@" ] && [ "$(readlink -f -- "$e@N@")" = "$(readlink -f -- "$a@N@")" ]; then :
elif [ -e "$e@N@" ] || [ -L "$e@N@" ]; then fail 'A different configuration is already enabled under this name.'
else ln -s -- "$a@N@" "$e@N@"; done@N@=1; fi
"#
        } else {
            r#"if [ ! -e "$e@N@" ] && [ ! -L "$e@N@" ]; then :
elif [ -L "$e@N@" ] && [ "$(readlink -f -- "$e@N@")" = "$(readlink -f -- "$a@N@")" ]; then orig@N@=$(readlink "$e@N@"); unlink "$e@N@"; done@N@=1
else fail 'Review the custom configuration link first.'; fi
"#
        };
        s += &fill(step, &[("@N@", &n.to_string())]);
    }
    s += "check 2>&1 || fail 'Configuration validation failed.'\napplied=1\n( apply_web ) || fail 'The web server could not load the new configuration.'\ntrap - EXIT HUP INT TERM PIPE\n";
    s
}

#[tauri::command]
pub async fn site_toggle(state: State<'_, AppState>, id: String, server: String, name: String, enable: bool) -> Res<String> {
    if !safe_name(&name) || name.contains('/') || name.starts_with('.') {
        return Err("Invalid site name".into());
    }
    let (service, check) = match server.as_str() {
        "nginx" => ("nginx", "nginx -t"),
        "apache" => ("apache2", "apache2ctl configtest"),
        _ => return Err("Unsupported web server".into()),
    };
    if server == "apache" && !name.ends_with(".conf") {
        return Err("Apache only loads configuration files whose names end in .conf. Rename the file first.".into());
    }
    let scan = sites_list(state.clone(), id.clone()).await?;
    let available = format!("/etc/{service}/sites-available/{name}");
    let linked = format!("/etc/{service}/sites-enabled/{name}");
    let mut names = vec![name.clone()];
    if let Some(site) = scan.sites.iter().find(|s| s.file == available || s.file == linked) {
        // the files of one website are switched together; leaving one on would keep half of it live
        let mut together = vec![site.file.clone()];
        for f in &site.siblings {
            if let Some(o) = scan.sites.iter().find(|s| &s.file == f && s.can_toggle && s.server == server) {
                together.push(o.file.clone());
                names.push(o.name.clone());
            }
        }
        if enable {
            if let Some((d, file)) = name_conflict(scan.sites.iter().filter(|s| s.enabled), &site.domains, &together) {
                return Err(format!("The address {d} is already served by {file}. Turn that website off or remove the address first."));
            }
        }
    }
    let script = format!("{}exit 0\n", toggle_script(service, &server, check, &names, enable));
    let c = conn(&state, &id)?;
    let o = c.run(&script, true, None).await?;
    if o.code == Some(0) {
        let note = if o.stdout.contains(NOT_RUNNING) { ". The web server is not running, so the change takes effect when it starts." } else { "" };
        Ok(format!("{} {}{note}", name, if enable { "enabled" } else { "disabled" }))
    } else {
        Err(format!("{}{}", o.stdout, o.stderr).trim().to_string())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSite {
    deployment_id: Option<String>,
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
    /// serve a folder that is already on the server (code fetched by a deploy) instead of creating or cloning one
    root: Option<String>,
    /// open the site only from this address (a free preview address starts out limited to its owner)
    allow_ip: Option<String>,
}

/// Where EdgePane keeps the folders it creates, so they are easy to find among everything else on the server.
const PROJECTS_ROOT: &str = "/var/www/edgepane";

/// A folder that is already on the server and safe to serve: absolute, plain characters, not a system directory.
fn existing_root(raw: &str) -> Res<String> {
    let r = raw.trim().trim_end_matches('/');
    if !valid_path(r) {
        return Err("Enter the folder as an absolute path such as /var/www/site".into());
    }
    let parts: Vec<&str> = r.split('/').filter(|p| !p.is_empty()).collect();
    let system = ["etc", "usr", "bin", "sbin", "lib", "lib32", "lib64", "boot", "proc", "sys", "dev", "run", "tmp"];
    if parts.len() < 2 || system.contains(&parts[0]) {
        return Err("That folder is part of the system. Choose the folder with the website's files.".into());
    }
    Ok(format!("/{}", parts.join("/")))
}

fn nginx_conf(s: &NewSite, root: &str) -> String {
    let head = "server {\n    listen 80;\n    listen [::]:80;\n    server_name __DOMAIN__;\n";
    let body = match s.kind.as_str() {
        "php" => "    root __ROOT__;\n    index index.php index.html;\n    location / { try_files $uri $uri/ /index.php?$query_string; }\n    location ~ \\.php$ {\n        include fastcgi_params;\n        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;\n        fastcgi_pass unix:__SOCK__;\n    }\n    location ~ /\\.(?!well-known) { deny all; }\n",
        "proxy" => "    location / {\n        proxy_pass http://127.0.0.1:__PORT__;\n        proxy_http_version 1.1;\n        proxy_set_header Host $host;\n        proxy_set_header X-Real-IP $remote_addr;\n        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n        proxy_set_header X-Forwarded-Proto $scheme;\n        proxy_set_header Upgrade $http_upgrade;\n        proxy_set_header Connection \"upgrade\";\n    }\n",
        _ => "    root __ROOT__;\n    index index.html index.htm;\n    location ~ /\\.(?!well-known) { deny all; }\n    location / { try_files $uri $uri/ =404; }\n",
    };
    let extras = free_extras("nginx", s);
    format!("{head}{extras}{body}}}\n")
        .replace("__DOMAIN__", &s.domain)
        .replace("__ROOT__", root)
        .replace("__PORT__", &s.port.unwrap_or(3000).to_string())
}

fn apache_conf(s: &NewSite, root: &str) -> String {
    let mut t = format!("<VirtualHost *:80>\n    ServerName {}\n", s.domain);
    t += &free_extras("apache", s);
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
    t + "    <LocationMatch \"/[.](?!well-known/)\">\n        Require all denied\n    </LocationMatch>\n</VirtualHost>\n"
}

// ------------------------------------------------------------ the free address

const FREE_SUFFIX: &str = ".sslip.io";
const ACCESS_BEGIN: &str = "# edgepane:access begin";
const ACCESS_END: &str = "# edgepane:access end";

/// A name on the free wildcard-DNS service: it points at the IP written inside it, over plain HTTP.
fn is_free_name(domain: &str) -> bool {
    domain.trim_end_matches('.').to_ascii_lowercase().ends_with(FREE_SUFFIX)
}

/// One address a site may be opened from, IPv4 or IPv6 and nothing else.
fn client_ip(raw: &str) -> Res<String> {
    let ip: std::net::IpAddr = raw.trim().parse().map_err(|_| "Enter one IP address, like 203.0.113.7".to_string())?;
    if ip.is_unspecified() || ip.is_multicast() {
        return Err("That is not an address anyone can connect from".into());
    }
    Ok(ip.to_string())
}

/// The lines that let one address in and keep everyone else out; nothing at all for "anyone".
fn access_block(server: &str, ip: Option<&str>) -> String {
    let Some(ip) = ip else { return String::new() };
    if server == "nginx" {
        format!("    {ACCESS_BEGIN}\n    allow {ip};\n    deny all;\n    {ACCESS_END}\n")
    } else {
        format!("    {ACCESS_BEGIN}\n    <Location \"/\">\n        Require ip {ip}\n    </Location>\n    {ACCESS_END}\n")
    }
}

/// What a free-address site gets beyond a normal one: who may open it, and a request to search engines to skip it.
fn free_extras(server: &str, s: &NewSite) -> String {
    let mut t = access_block(server, s.allow_ip.as_deref());
    if is_free_name(&s.domain) {
        t += if server == "nginx" { "    add_header X-Robots-Tag \"noindex, nofollow\" always;\n" } else { "    Header set X-Robots-Tag \"noindex, nofollow\"\n" };
    }
    t
}

/// Put the access block into a site's config in place of the one that is there, or take it out for `None`.
/// Only a file with exactly one site in it is changed: with more, there is no telling which one is meant.
fn apply_access(server: &str, content: &str, ip: Option<&str>) -> Res<String> {
    let broken = "The access lines in this file are not in the form EdgePane writes. Edit the configuration by hand.";
    let mut kept = String::new();
    let mut skipping = false;
    let mut begins = 0;
    for line in content.split_inclusive('\n') {
        match line.trim() {
            ACCESS_BEGIN if !skipping => {
                skipping = true;
                begins += 1;
            }
            ACCESS_END if skipping => skipping = false,
            ACCESS_BEGIN | ACCESS_END => return Err(broken.into()),
            _ if skipping => {}
            _ => kept.push_str(line),
        }
    }
    if skipping {
        return Err(broken.into());
    }
    if begins > 1 {
        return Err("This file limits several sites separately, so removing or replacing the access lines could change the wrong one. Edit the configuration by hand.".into());
    }
    let block = access_block(server, ip);
    if block.is_empty() {
        return Ok(kept);
    }
    let nginx = server == "nginx";
    let code = |l: &str| strip_comment(l, &['#']).trim().to_string();
    let starts = kept
        .lines()
        .filter(|l| {
            let c = code(l);
            if nginx { c.strip_prefix("server").is_some_and(|r| r.trim() == "{") } else { c.to_ascii_lowercase().starts_with("<virtualhost") }
        })
        .count();
    if starts != 1 {
        return Err("This file has several sites, so EdgePane cannot tell which one to limit. Edit the configuration by hand.".into());
    }
    let mut out = String::new();
    let mut done = false;
    for line in kept.split_inclusive('\n') {
        out.push_str(line);
        let c = code(line);
        let first = c.split_whitespace().next().unwrap_or("");
        let anchor = if nginx { first == "server_name" && c.ends_with(';') } else { first.eq_ignore_ascii_case("ServerName") };
        if anchor && !done {
            if !line.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&block);
            done = true;
        }
    }
    if !done {
        return Err("Could not find where to put the access lines. Edit the configuration by hand.".into());
    }
    Ok(out)
}

/// The address a site is limited to, read back from the lines EdgePane wrote.
fn access_of(text: &str) -> Option<String> {
    let mut inside = false;
    for l in text.lines() {
        let t = l.trim();
        if t == ACCESS_BEGIN {
            inside = true;
        } else if t == ACCESS_END {
            break;
        } else if inside {
            let mut w = t.trim_end_matches(';').split_whitespace();
            match (w.next(), w.next(), w.next()) {
                (Some("allow"), Some(ip), None) => return Some(ip.to_string()),
                (Some(r), Some(i), Some(ip)) if r.eq_ignore_ascii_case("Require") && i.eq_ignore_ascii_case("ip") => return Some(ip.to_string()),
                _ => {}
            }
        }
    }
    None
}

/// Addresses nobody on the internet can reach: this machine, private networks, link-local and shared (carrier) space.
fn private_v4(a: std::net::Ipv4Addr) -> bool {
    let o = a.octets();
    a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || (o[0] == 100 && (64..128).contains(&o[1]))
}

/// The address to put in the free name, from where the connection points and what the server itself has. A public
/// one is always preferred; a private one is used (and flagged) only when it is all there is.
fn pick_address(resolved: Option<std::net::Ipv4Addr>, server: &[std::net::Ipv4Addr]) -> (Option<std::net::Ipv4Addr>, bool) {
    if let Some(r) = resolved.filter(|r| !private_v4(*r)) {
        return (Some(r), false);
    }
    if let Some(p) = server.iter().copied().find(|a| !private_v4(*a)) {
        return (Some(p), false);
    }
    let usable = |a: &std::net::Ipv4Addr| !a.is_loopback() && !a.is_unspecified();
    let any = resolved.filter(usable).or_else(|| server.iter().copied().find(usable));
    (any, any.is_some())
}

/// What the server says about itself: who it sees connecting, and its own IPv4 addresses.
const ADDRESS_PROBE: &str = "echo \"@@CLIENT ${SSH_CLIENT%% *}\"\nip -4 -o addr show scope global 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | sed 's/^/@@ADDR /'\nexit 0\n";

fn parse_probe(out: &str) -> (Option<std::net::IpAddr>, Vec<std::net::Ipv4Addr>) {
    let mut me = None;
    let mut addrs = Vec::new();
    for l in out.lines() {
        if let Some(r) = l.strip_prefix("@@CLIENT ") {
            me = r.trim().parse::<std::net::IpAddr>().ok().filter(|ip| !ip.is_unspecified() && !ip.is_loopback());
        } else if let Some(a) = l.strip_prefix("@@ADDR ").and_then(|r| r.trim().parse().ok()) {
            addrs.push(a);
        }
    }
    (me, addrs)
}

async fn first_v4(host: &str) -> Option<std::net::Ipv4Addr> {
    use std::net::IpAddr;
    if let Ok(a) = host.parse::<IpAddr>() {
        return match a {
            IpAddr::V4(v) => Some(v),
            IpAddr::V6(_) => None,
        };
    }
    tokio::net::lookup_host((host, 0)).await.ok()?.find_map(|s| match s.ip() {
        IpAddr::V4(v) => Some(v),
        IpAddr::V6(_) => None,
    })
}

#[derive(Serialize, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    /// the server's IPv4 address for the free name, when one could be found
    ip: Option<String>,
    /// only a private network can reach that address
    private: bool,
    /// the address this app connects from, as the server sees it; unknown through a jump host
    me: Option<String>,
}

/// Where the server can be reached from the internet, and which address the user is connecting from. Asks no outside service.
#[tauri::command]
pub async fn site_address(state: State<'_, AppState>, id: String, host: String) -> Res<Address> {
    let host = host.trim();
    if host.is_empty() || host.len() > 253 || !host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c)) {
        return Err("Invalid server address".into());
    }
    let c = conn(&state, &id)?;
    let jump = c.via_jump();
    // through a bastion the saved address is only meaningful from the bastion, so ask the server instead
    let resolved = if jump { None } else { first_v4(host).await };
    let out = c.run_ok(ADDRESS_PROBE, false).await.unwrap_or_default();
    let (me, addrs) = parse_probe(&out);
    let (ip, private) = pick_address(resolved, &addrs);
    Ok(Address { ip: ip.map(|a| a.to_string()), private, me: if jump { None } else { me.map(|a| a.to_string()) } })
}

/// Limit a site to one address, or open it to anyone (`ip` empty). The config is checked, and put back if the web
/// server refuses it, before anything is reloaded.
#[tauri::command]
pub async fn site_access(state: State<'_, AppState>, id: String, file: String, primary: String, ip: Option<String>) -> Res<ApplyResult> {
    let (server, _, _) = deletion_target(&file)?;
    let ip = match ip.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => Some(client_ip(v)?),
        None => None,
    };
    let scan = sites_list(state.clone(), id.clone()).await?;
    let group = website(&scan, &file)?;
    if group[0].domains.first() != Some(&primary) {
        return Err("Primary address changed. Refresh and try again.".into());
    }
    let c = conn(&state, &id)?;
    if c.acting().is_some() {
        return Err("Reset the selected account before changing website access.".into());
    }
    // every file of the website gets the same rule, or the address would still open through the other one
    let mut texts = Vec::new();
    for member in &group {
        let old = read_conf_file(&c, &member.file).await?;
        let updated = apply_access(server, &old, ip.as_deref())?;
        texts.push((old, updated));
    }
    let result = save_website(&state, &id, &c, &group, texts, "before access change").await;
    crate::store::audit_for(&state, &id, "user", "websites", "Website access changed", &file, result.is_ok(), ip.as_deref().unwrap_or("anyone"), None);
    result
}

/// Whether a deployment serves what this website's configuration forwards to or serves. A site that builds releases is
/// served from its `current` link, and one that has just been switched over still names the code folder until its
/// configuration is pointed at the link, so either is the same website.
fn deployment_route_matches(spec: &crate::sitedeploy::DeploySpec, kind: &str, port: Option<u16>, root: &str) -> bool {
    let folders = [crate::sitedeploy::work_dir(spec), crate::sitedeploy::live_dir(spec)].map(|f| std::path::PathBuf::from(f).join(&spec.publish_dir));
    let on = |root: &str| folders.iter().any(|f| *f == std::path::PathBuf::from(root));
    match spec.serve.as_str() {
        "process" | "container" => kind == "proxy" && port.is_some() && spec.port == port,
        "static" => kind == "static" && on(root),
        "php-fpm" => kind == "php" && on(root),
        _ => false,
    }
}

/// `text` with every use of the folder `from` (and of what is inside it) changed to `to`; nothing when `from` is not in it.
/// Only whole path names count: `/var/www/shop` is not found inside `/var/www/shop-old` or `/var/www/shop2`.
pub(crate) fn retarget_paths(text: &str, from: &str, to: &str) -> Option<String> {
    let (from, to) = (from.trim_end_matches('/'), to.trim_end_matches('/'));
    if from.is_empty() || to.is_empty() {
        return None;
    }
    let (mut out, mut i, mut hit) = (String::with_capacity(text.len() + 64), 0, false);
    while let Some(pos) = text[i..].find(from) {
        let (s, e) = (i + pos, i + pos + from.len());
        let before = s == 0 || matches!(text.as_bytes()[s - 1], b' ' | b'\t' | b'"' | b'\'' | b'=' | b'\n');
        let after = e >= text.len() || matches!(text.as_bytes()[e], b'/' | b';' | b'"' | b'\'' | b' ' | b'\t' | b'>' | b'\n' | b'\r' | b')');
        out.push_str(&text[i..s]);
        if before && after {
            out.push_str(to);
            hit = true;
        } else {
            out.push_str(&text[s..e]);
        }
        i = e;
    }
    out.push_str(&text[i..]);
    hit.then_some(out)
}

/// Point a website at another folder for the same files, such as the `current` link of its releases. Every file of the
/// website changes together; the configuration is tested before it is swapped in and put back if the server refuses it.
#[tauri::command]
pub async fn site_retarget(state: State<'_, AppState>, id: String, file: String, primary: String, from: String, to: String) -> Res<ApplyResult> {
    let (server, _, _) = deletion_target(&file)?;
    for p in [&from, &to] {
        if !p.starts_with('/') || p.len() < 2 || !valid_path(p) {
            return Err("The folder has invalid characters".into());
        }
    }
    let scan = sites_list(state.clone(), id.clone()).await?;
    let group = website(&scan, &file)?;
    if group[0].domains.first() != Some(&primary) {
        return Err("Primary address changed. Refresh and try again.".into());
    }
    let c = conn(&state, &id)?;
    if c.acting().is_some() {
        return Err("Reset the selected account before changing the website.".into());
    }
    let mut texts = Vec::new();
    let mut any = false;
    for member in &group {
        let old = read_conf_file(&c, &member.file).await?;
        match retarget_paths(&old, &from, &to) {
            Some(updated) => {
                any = true;
                texts.push((old, updated));
            }
            None => texts.push((old.clone(), old)),
        }
    }
    if !any {
        return Err(format!("The website's configuration does not use {from}, so there is nothing to change."));
    }
    let _ = server;
    let result = save_website(&state, &id, &c, &group, texts, "before pointing the website at another folder").await;
    crate::store::audit_for(&state, &id, "user", "websites", "Website folder changed", &file, result.is_ok(), &format!("{from} -> {to}"), None);
    result
}

/// Tie a website that was set up by hand to a deployment: the configuration gets the marker EdgePane writes for sites
/// it creates, so the link survives a change of port or publish folder. Nothing but a comment changes, so nothing is reloaded.
#[tauri::command]
pub async fn site_link_deployment(state: State<'_, AppState>, id: String, file: String, primary: String, deployment_id: String) -> Res<ApplyResult> {
    let (server, _, _) = deletion_target(&file)?;
    if !crate::sitedeploy::valid_site_id(&deployment_id) {
        return Err("Invalid deployment reference".into());
    }
    let scan = sites_list(state.clone(), id.clone()).await?;
    require_readable(&scan)?;
    let group = website(&scan, &file)?;
    let site = group[0];
    if site.domains.first() != Some(&primary) {
        return Err("Primary address changed. Refresh and try again.".into());
    }
    if let Some(existing) = &site.deployment_id {
        return Err(format!("This website is already tied to the deployment {existing}."));
    }
    let own: Vec<String> = group.iter().map(|s| s.file.clone()).collect();
    if let Some(o) = scan.sites.iter().find(|s| s.deployment_id.as_deref() == Some(deployment_id.as_str()) && !own.contains(&s.file)) {
        return Err(format!("The deployment {deployment_id} is already tied to {}.", o.file));
    }
    if site.upstream_count > 1 {
        return Err("This website forwards to several addresses, so it is not clear which one the deployment serves. Edit the configuration.".into());
    }
    let deployments = crate::sitedeploy::deploy_status(state.clone(), id.clone()).await?;
    let spec = deployments.iter().find(|d| d.id == deployment_id).and_then(|d| d.spec.as_ref()).ok_or("Deployment unavailable. Refresh before connecting.")?;
    let port = site.upstream.as_deref().and_then(local_port);
    if !deployment_route_matches(spec, &site.kind, port, site.root.as_deref().unwrap_or("")) {
        return Err("This website does not serve what the deployment builds. Check its folder or port.".into());
    }
    let c = conn(&state, &id)?;
    if c.acting().is_some() {
        return Err("Reset the selected account before changing website routing.".into());
    }
    let mut files = Vec::new();
    for member in &group {
        let old = read_conf_file(&c, &member.file).await?;
        state.store.snap_put(&crate::store::meta(&state, &id).key, "file", &member.file, &old, "before linking a deployment", true);
        let new = format!("# edgepane-deployment: {deployment_id}\n{old}");
        files.push(file_edit(member, new, old));
    }
    let result = save_files(&c, files, web_check(server)?, None, "reload").await;
    crate::store::audit_for(&state, &id, "user", "websites", "Link deployment", &file, result.is_ok(), &deployment_id, None);
    result
}

const LOCATE_NGINX: &str = "if [ -d /etc/nginx/sites-available ]; then C=/etc/nginx/sites-available/NAME; L=/etc/nginx/sites-enabled/NAME; else C=/etc/nginx/conf.d/NAME.conf; L=; fi\n";
const LOCATE_APACHE: &str = "if [ -d /etc/apache2/sites-available ]; then C=/etc/apache2/sites-available/NAME.conf; L=1; else C=/etc/httpd/conf.d/NAME.conf; L=; fi\n";

/// Shell that finds the user the web server runs as, so the site's files can be handed to it.
fn web_user_snippet(nginx: bool) -> &'static str {
    if nginx {
        "U=$(ps -C nginx -o user= 2>/dev/null | grep -v '^root$' | head -n 1 | tr -d ' ') || true\n\
         [ -n \"$U\" ] || U=$(sed -n 's/^[[:space:]]*user[[:space:]][[:space:]]*\\([A-Za-z0-9_.-]*\\).*/\\1/p' /etc/nginx/nginx.conf 2>/dev/null | head -n 1) || true\n"
    } else {
        "U=$(ps -C apache2,httpd -o user= 2>/dev/null | grep -v '^root$' | head -n 1 | tr -d ' ') || true\n\
         [ -n \"$U\" ] || U=$( (set +e; . /etc/apache2/envvars >/dev/null 2>&1; echo \"${APACHE_RUN_USER:-}\") ) || true\n\
         [ -n \"$U\" ] || U=$(sed -n 's/^[[:space:]]*User[[:space:]][[:space:]]*\\([A-Za-z0-9_.-]*\\).*/\\1/p' /etc/httpd/conf/httpd.conf 2>/dev/null | head -n 1) || true\n"
    }
}

/// The shell that creates a website. Everything that can be refused is checked before anything is written; whatever is
/// written is removed again if a later step fails or the connection drops; the new file only appears under its final name
/// once it is complete.
fn create_script(site: &NewSite, name: &str, dir: &str, root: &str, existing: bool) -> String {
    let nginx = site.server == "nginx";
    let apply = web_apply(service_units(&site.server), true);
    let mut s = String::from("set -e\numask 022\nfail() { echo \"$1\"; exit 1; }\n");
    s += super::configs::stage_fn(&site.server);
    s += &format!("D={}\n", sq(dir));
    s += if nginx {
        "command -v nginx >/dev/null 2>&1 || [ -x /usr/sbin/nginx ] || fail 'nginx is not installed on this server. Install it first.'\n"
    } else {
        "command -v apache2ctl >/dev/null 2>&1 || command -v apachectl >/dev/null 2>&1 || command -v httpd >/dev/null 2>&1 || [ -x /usr/sbin/apache2 ] || fail 'Apache is not installed on this server. Install it first.'\n"
    };
    s += &(if nginx { LOCATE_NGINX } else { LOCATE_APACHE }).replace("NAME", name);
    s += "if [ -e \"$C\" ] || [ -L \"$C\" ]; then fail \"$C already exists\"; fi\n";
    s += "case \"$C\" in\n  */sites-available/*)\n    enabled=\"${C%/*/*}/sites-enabled/${C##*/}\"\n    if [ -e \"$enabled\" ] || [ -L \"$enabled\" ]; then fail 'An enabled configuration already exists.'; fi ;;\n  *) enabled= ;;\nesac\n";
    if site.kind == "php" {
        s += "SOCK=$(ls /run/php/php*-fpm.sock 2>/dev/null | sort -V | tail -1); [ -z \"$SOCK\" ] && SOCK=/run/php-fpm/www.sock\n";
        s += "[ -S \"$SOCK\" ] || fail 'PHP-FPM socket not found. Install PHP (Packages) first.'\n";
    }
    // a web server that is not running has to be able to take port 80 when this site starts it
    s += &fill(
        "svc=\nfor u in @UNITS@; do if systemctl cat \"$u\" >/dev/null 2>&1; then svc=$u; break; fi; done\nif [ -n \"$svc\" ] && ! systemctl is-active -q \"$svc\"; then\n  B=$(ss -ltnp 2>/dev/null | awk '$4 ~ /:80$/ {print $NF; exit}')\n  [ -z \"$B\" ] || fail \"Port 80 is already used by $B, so $svc cannot start. Stop that program, or create the site on the web server that is running.\"\nfi\n",
        &[("@UNITS@", service_units(&site.server))],
    );
    if existing {
        s += "[ -d \"$D\" ] || fail \"$D does not exist\"\n";
    } else if site.kind != "proxy" {
        s += "if [ -e \"$D\" ] && [ -n \"$(ls -A \"$D\" 2>/dev/null)\" ]; then fail \"$D already exists and is not empty\"; fi\n";
    }
    s += "T=\ncreated=0\nreloaded=0\napply_web() {\n";
    s += &apply;
    s += "\n}\nundo_create() {\n  trap - EXIT HUP INT TERM PIPE\n  if [ -n \"$T\" ]; then rm -f -- \"$T\"; fi\n  if [ -n \"$enabled\" ] && [ -L \"$enabled\" ] && [ \"$(readlink -f \"$enabled\")\" = \"$(readlink -f \"$C\")\" ]; then unlink \"$enabled\"; fi\n  rm -f -- \"$C\"\n  if [ \"$created\" = 1 ]; then rm -rf -- \"$D\"; fi\n  if [ \"$reloaded\" = 1 ]; then ( apply_web ) >/dev/null 2>&1 || true; fi\n  exit 1\n}\ntrap undo_create EXIT\ntrap 'exit 1' HUP INT TERM PIPE\n";
    if !existing && site.kind != "proxy" {
        s += &format!("mkdir -p {PROJECTS_ROOT}\n");
        s += "if [ ! -e \"$D\" ]; then mkdir \"$D\"; created=1; fi\n";
        s += &format!(
            "echo 'Creating site folder...'; mkdir -p {r}; printf '<!doctype html><title>{name}</title><h1>{name}</h1><p>Your site is live.</p>' > {r}/index.html\n",
            r = sq(root)
        );
        s += web_user_snippet(nginx);
        s += "if [ -n \"$U\" ] && [ \"$U\" != root ] && id -u \"$U\" >/dev/null 2>&1; then chown -R \"$U\" \"$D\"; fi\n";
    }
    if site.kind != "proxy" {
        s += &format!("[ -d {} ] || fail 'The site folder is missing. Build the project first.'\n", sq(root));
    }
    s += "T=\"$(dirname \"$C\")/.$(basename \"$C\").edgepane-new\"\n";
    s += "echo '@B64@' | base64 -d > \"$T\"\n";
    if site.kind == "php" {
        s += "sed -i \"s#__SOCK__#$SOCK#\" \"$T\"\n";
    }
    if !nginx {
        // the modules the site needs are stock files, so they go in first; the test below needs them
        if site.kind == "proxy" {
            s += "a2enmod proxy proxy_http >/dev/null 2>&1 || true\n";
        }
        if is_free_name(&site.domain) {
            s += "a2enmod headers >/dev/null 2>&1 || true\n";
        }
        if site.kind == "php" {
            s += "a2enmod proxy proxy_fcgi >/dev/null 2>&1 || true\n";
        }
    }
    // The new file is proved good while it is still a dotfile no include pattern matches. Only a file that passed is
    // renamed into place; a kill (which cannot be caught) before that point leaves nothing live.
    s += &format!("echo 'Testing {} configuration...'\nstage_rc=0; stage_test \"$T\" || stage_rc=$?\n[ \"$stage_rc\" != 2 ] || fail 'Could not stage the new web server configuration for validation.'\n[ \"$stage_rc\" = 0 ] || fail 'The web server rejected the new configuration.'\n", if nginx { "nginx" } else { "Apache" });
    s += "mv -- \"$T\" \"$C\"\nT=\n";
    if nginx {
        s += "if [ -n \"$L\" ]; then ln -sf \"$C\" \"$L\"; fi\n";
        s += "nginx -t 2>&1\n";
    } else {
        s += &format!("if [ \"$L\" = 1 ]; then a2ensite {} >/dev/null; fi\n", sq(&format!("{name}.conf")));
        s += "(apache2ctl configtest || apachectl configtest) 2>&1\n";
    }
    s += "reloaded=1\n( apply_web )\ntrap - EXIT HUP INT TERM PIPE\n";
    s += &format!("echo; echo 'Done. {} is configured at {}'\n", name, site.domain);
    s
}

#[tauri::command]
pub async fn site_create(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: NewSite) -> Res<()> {
    let name = site.name.trim().to_string();
    if name.is_empty() || name.starts_with('-') || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
        return Err("Name may only contain letters, numbers, - and _, and cannot start with -".into());
    }
    let domain = site.domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if !valid_host(&domain) {
        return Err("Enter a valid domain, e.g. example.com".into());
    }
    if !["nginx", "apache"].contains(&site.server.as_str()) || !["static", "php", "proxy"].contains(&site.kind.as_str()) {
        return Err("Unsupported server or site type".into());
    }
    // Cloning a repository or starting an app from here ran as the SSH login user (often root). That is the job of the
    // Websites deploy flow, which builds as the site's own account.
    if !site.repo.as_deref().unwrap_or("").trim().is_empty() || site.app.is_some() {
        return Err("Deploying from a Git repository, or running an app, is not done from this form any more. Use Deploy from Git in Websites, which builds the site as its own account, then connect its address.".into());
    }
    let _ = (&site.branch, site.install_runtime);
    let sub = deploy::check_subdir(site.subdir.as_deref().unwrap_or(""))?;
    let existing = match site.root.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        None => None,
        Some(_) if site.kind == "proxy" => return Err("A site that forwards to a port has no folder of its own".into()),
        Some(r) => Some(existing_root(r)?),
    };
    let c = conn(&state, &id)?;

    let dir = existing.clone().unwrap_or_else(|| format!("{PROJECTS_ROOT}/{name}"));
    let root = if sub.is_empty() { dir.clone() } else { format!("{dir}/{sub}") };
    let allow_ip = match site.allow_ip.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => Some(client_ip(v)?),
        None => None,
    };
    let site = NewSite { domain, allow_ip, ..site };
    if site.kind == "proxy" && site.port.unwrap_or(0) == 0 {
        return Err("Check the domain and application port.".into());
    }
    let mut conf = if site.server == "nginx" { nginx_conf(&site, &root) } else { apache_conf(&site, &root) };
    if let Some(deployment) = &site.deployment_id {
        if !crate::sitedeploy::valid_site_id(deployment) { return Err("Invalid deployment reference".into()); }
        let deployments = crate::sitedeploy::deploy_status(state.clone(), id.clone()).await?;
        let spec = deployments.iter().find(|d| &d.id == deployment).and_then(|d| d.spec.as_ref()).ok_or("Deployment unavailable. Refresh before connecting.")?;
        if !deployment_route_matches(spec, &site.kind, site.port, &root) { return Err("Deployment routing changed. Refresh before connecting.".into()); }
        conf = format!("# edgepane-deployment: {deployment}\n{conf}");
    }

    // Everything that can be refused is refused before the server is touched.
    let scan = sites_list(state.clone(), id.clone()).await?;
    require_readable(&scan)?;
    if let Some((d, file)) = name_conflict(scan.sites.iter(), std::slice::from_ref(&site.domain), &[]) {
        return Err(format!("{d} is already configured on this server ({file})."));
    }
    let own_upstream = format!("http://127.0.0.1:{}/", site.port.unwrap_or(0));
    if let Some(why) = route_conflict(
        scan.sites.iter(),
        if site.kind == "proxy" { None } else { Some(root.as_str()) },
        if site.kind == "proxy" { Some(own_upstream.as_str()) } else { None },
    ) {
        return Err(why);
    }
    if let Some(deployment) = &site.deployment_id {
        if let Some(o) = scan.sites.iter().find(|s| s.deployment_id.as_ref() == Some(deployment)) {
            return Err(format!("The deployment {deployment} is already connected to {}.", o.file));
        }
    }
    let s = create_script(&site, &name, &dir, &root, existing.is_some()).replace("@B64@", &b64(&conf));

    tokio::spawn(async move { c.run_job(&app, &job, &s, true).await });
    Ok(())
}

#[cfg(test)]
mod root_tests {
    use super::existing_root;

    #[test]
    fn serves_only_a_plain_folder_outside_the_system() {
        assert_eq!(existing_root(" /var/www/shop/ ").unwrap(), "/var/www/shop");
        assert_eq!(existing_root("/home/deploy/app//").unwrap(), "/home/deploy/app");
        for bad in ["", "/", "/var", "var/www/x", "/etc/nginx", "/usr/share/x", "/var/www/../etc", "/var/www/a b", "/var/www/$x", "/tmp/x"] {
            assert!(existing_root(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod free_address_tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn site(server: &str, domain: &str, allow: Option<&str>) -> NewSite {
        serde_json::from_value(serde_json::json!({ "server": server, "name": "shop", "domain": domain, "kind": "static", "allowIp": allow })).unwrap()
    }
    fn v4(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires Ubuntu nginx and apache2 binaries, run explicitly in CI"]
    fn generated_website_routes_pass_server_validation() {
        use std::{fs, process::Command};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let config = dir.path().join("web.conf");
        fs::copy("/etc/nginx/fastcgi_params", dir.path().join("fastcgi_params")).unwrap();
        for server in ["nginx", "apache"] {
            for kind in ["static", "php", "proxy"] {
                let mut site = site(server, "shop.test", None);
                site.kind = kind.into();
                site.port = Some(3100);
                let original = if server == "nginx" { nginx_conf(&site, root) } else { apache_conf(&site, root) }
                    .replace("__SOCK__", "/run/php/test.sock");
                let added = add_alias(server, &original, "shop.test", "other.test").unwrap();
                let names = parse_site(server, &added).unwrap().domains;
                let promoted = edit_aliases(server, &added, &names, "other.test", "primary").unwrap();
                let names = parse_site(server, &promoted).unwrap().domains;
                let removed = edit_aliases(server, &promoted, &names, "shop.test", "remove").unwrap();
                assert_eq!(parse_site(server, &removed).unwrap().domains, ["other.test"]);
                for route in [original, added, promoted, removed] {
                    let output = if server == "nginx" {
                        let paths = ["client_body", "proxy", "fastcgi", "uwsgi", "scgi"]
                            .map(|k| format!("{k}_temp_path {root}/{k};")).join("\n");
                        fs::write(&config, format!("pid {root}/pid;\nerror_log stderr;\nevents {{}}\nhttp {{ access_log off;\n{paths}\n{route}\n}}\n")).unwrap();
                        Command::new("/usr/sbin/nginx").args(["-t", "-e", "stderr", "-p", root, "-c"]).arg(&config).output().unwrap()
                    } else {
                        let modules = ["mpm_event", "authz_core", "authz_host", "proxy", "proxy_http", "headers"]
                            .map(|m| format!("LoadModule {m}_module /usr/lib/apache2/modules/mod_{m}.so")).join("\n");
                        fs::write(&config, format!("ServerRoot {root}\nErrorLog {root}/error.log\nServerName localhost\n{modules}\n{route}")).unwrap();
                        Command::new("/usr/sbin/apache2").args(["-t", "-f"]).arg(&config).output().unwrap()
                    };
                    assert!(output.status.success(), "{server} {kind}: {}\n{route}", String::from_utf8_lossy(&output.stderr));
                }
            }
        }
    }

    #[test]
    fn only_a_real_single_address_is_accepted() {
        assert_eq!(client_ip(" 203.0.113.7 ").unwrap(), "203.0.113.7");
        assert_eq!(client_ip("2001:db8::1").unwrap(), "2001:db8::1");
        for bad in ["", "x", "1.2.3.4; rm -rf /", "1.2.3.4 5.6.7.8", "0.0.0.0", "::", "224.0.0.1", "ff02::1", "10.0.0.0/8"] {
            assert!(client_ip(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn free_names_are_recognised_and_valid() {
        assert!(is_free_name("shop.203-0-113-7.sslip.io"));
        assert!(is_free_name("SHOP.203-0-113-7.SSLIP.IO."));
        assert!(!is_free_name("sslip.io.example.com") && !is_free_name("shop.example.com"));
        assert!(valid_domain("shop.203-0-113-7.sslip.io"));
    }

    #[test]
    fn a_free_site_is_limited_and_asks_search_engines_to_skip_it() {
        let n = nginx_conf(&site("nginx", "shop.203-0-113-7.sslip.io", Some("198.51.100.4")), "/var/www/shop");
        assert!(n.contains("allow 198.51.100.4;\n    deny all;") && n.contains("add_header X-Robots-Tag \"noindex, nofollow\" always;"));
        let a = apache_conf(&site("apache", "shop.203-0-113-7.sslip.io", Some("198.51.100.4")), "/var/www/shop");
        assert!(a.contains("Require ip 198.51.100.4") && a.contains("Header set X-Robots-Tag"));
        // an ordinary domain is untouched, and a free one made public has no access lines
        let plain = nginx_conf(&site("nginx", "shop.example.com", None), "/var/www/shop");
        assert!(!plain.contains("edgepane:access") && !plain.contains("X-Robots-Tag"));
        let open = nginx_conf(&site("nginx", "shop.203-0-113-7.sslip.io", None), "/var/www/shop");
        assert!(!open.contains("edgepane:access") && open.contains("X-Robots-Tag"));
    }

    #[test]
    fn changing_access_gives_the_same_file_as_creating_it_that_way() {
        for server in ["nginx", "apache"] {
            let make = |ip: Option<&str>| {
                let s = site(server, "shop.203-0-113-7.sslip.io", ip);
                if server == "nginx" { nginx_conf(&s, "/var/www/shop") } else { apache_conf(&s, "/var/www/shop") }
            };
            let (open, mine, other) = (make(None), make(Some("198.51.100.4")), make(Some("198.51.100.9")));
            assert_eq!(apply_access(server, &open, Some("198.51.100.4")).unwrap(), mine, "{server} add");
            assert_eq!(apply_access(server, &mine, Some("198.51.100.9")).unwrap(), other, "{server} replace");
            assert_eq!(apply_access(server, &mine, None).unwrap(), open, "{server} remove");
            assert_eq!(apply_access(server, &open, None).unwrap(), open, "{server} nothing to remove");
            assert_eq!(access_of(&mine).as_deref(), Some("198.51.100.4"), "{server} read back");
            assert_eq!(access_of(&open), None);
        }
    }

    #[test]
    fn a_file_with_several_sites_or_broken_markers_is_left_alone() {
        let two = "server {\n    server_name a.test;\n}\nserver {\n    server_name b.test;\n}\n";
        assert!(apply_access("nginx", two, Some("198.51.100.4")).is_err());
        assert!(apply_access("nginx", two, None).is_ok(), "taking nothing out of a file is always fine");
        let torn = "server {\n    server_name a.test;\n    # edgepane:access begin\n    allow 1.2.3.4;\n}\n";
        assert!(apply_access("nginx", torn, None).is_err());
        assert!(apply_access("nginx", "# edgepane:access end\nserver {\n}\n", None).is_err());
        // a custom multi-line server_name has no safe place to anchor
        assert!(apply_access("nginx", "server {\n    server_name a.test\n      b.test;\n}\n", Some("198.51.100.4")).is_err());
    }

    #[test]
    fn the_public_address_is_preferred_and_a_private_one_is_flagged() {
        assert!(private_v4(v4("10.1.2.3")) && private_v4(v4("192.168.0.9")) && private_v4(v4("172.20.0.1")) && private_v4(v4("100.64.1.1")) && private_v4(v4("127.0.0.1")) && private_v4(v4("169.254.1.1")));
        assert!(!private_v4(v4("203.0.113.7")) && !private_v4(v4("100.128.0.1")) && !private_v4(v4("172.32.0.1")));
        // the address the connection points at wins when it is public
        assert_eq!(pick_address(Some(v4("203.0.113.7")), &[v4("10.0.0.4")]), (Some(v4("203.0.113.7")), false));
        // a private or tunnelled address gives way to the server's own public one
        assert_eq!(pick_address(Some(v4("10.0.0.4")), &[v4("10.0.0.4"), v4("198.51.100.20")]), (Some(v4("198.51.100.20")), false));
        assert_eq!(pick_address(Some(v4("127.0.0.1")), &[v4("198.51.100.20")]), (Some(v4("198.51.100.20")), false));
        // only private ones: use it and say so; nothing usable: nothing
        assert_eq!(pick_address(Some(v4("192.168.1.5")), &[]), (Some(v4("192.168.1.5")), true));
        assert_eq!(pick_address(Some(v4("127.0.0.1")), &[v4("10.0.0.4")]), (Some(v4("10.0.0.4")), true));
        assert_eq!(pick_address(Some(v4("127.0.0.1")), &[]), (None, false));
        assert_eq!(pick_address(None, &[]), (None, false));
    }

    #[test]
    fn the_probe_output_is_read_and_junk_is_ignored() {
        let (me, addrs) = parse_probe("@@CLIENT 198.51.100.4\n@@ADDR 10.0.0.4\n@@ADDR 203.0.113.7\nnoise\n@@ADDR nope\n");
        assert_eq!(me, Some("198.51.100.4".parse().unwrap()));
        assert_eq!(addrs, vec![v4("10.0.0.4"), v4("203.0.113.7")]);
        assert_eq!(parse_probe("@@CLIENT \n").0, None, "SSH_CLIENT is empty when unset");
        assert_eq!(parse_probe("@@CLIENT 127.0.0.1\n").0, None, "a tunnel's loopback says nothing about the user");
        assert_eq!(parse_probe("@@CLIENT 2001:db8::5\n").0, Some("2001:db8::5".parse().unwrap()));
    }

    #[test]
    fn the_probe_script_parses() {
        let Ok(probe) = std::process::Command::new("sh").arg("-c").arg("true").output() else { return };
        if !probe.status.success() {
            return;
        }
        let mut child = std::process::Command::new("sh").arg("-n").stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), ADDRESS_PROBE.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
}

#[cfg(test)]
mod website_tests {
    use super::super::configs::shell_test::{have_sh, parses, run};
    use super::*;

    fn site(server: &str, text: &str) -> Site {
        parse_site(server, text).unwrap()
    }
    fn named(server: &str, file: &str, text: &str) -> Site {
        let mut s = site(server, text);
        s.file = file.into();
        s.name = file.rsplit('/').next().unwrap().into();
        s.id = format!("{server}:{}", s.name);
        s.enabled = true;
        s
    }
    fn new_site(server: &str, kind: &str) -> NewSite {
        serde_json::from_value(serde_json::json!({ "server": server, "name": "shop", "domain": "shop.test", "kind": kind, "port": 3000 })).unwrap()
    }

    #[test]
    fn a_site_forwards_to_what_its_root_location_forwards_to() {
        let t = "server {\n server_name a.test;\n location / { proxy_pass http://127.0.0.1:3000; }\n location /api { proxy_pass http://127.0.0.1:4000; }\n}\n";
        let s = site("nginx", t);
        assert_eq!((s.kind.as_str(), s.upstream.as_deref(), s.upstream_count), ("proxy", Some("http://127.0.0.1:3000"), 2));
        // the order of the locations does not matter
        let t = "server {\n server_name a.test;\n location /api {\n  proxy_pass http://127.0.0.1:4000;\n }\n location / {\n  proxy_pass http://127.0.0.1:3000;\n }\n}\n";
        let s = site("nginx", t);
        assert_eq!((s.upstream.as_deref(), s.upstream_count), (Some("http://127.0.0.1:3000"), 2));
    }

    #[test]
    fn a_folder_with_one_proxied_location_is_not_a_proxy_site() {
        let t = "server {\n server_name a.test;\n root /var/www/a;\n location /api { proxy_pass http://127.0.0.1:4000; }\n}\n";
        let s = site("nginx", t);
        assert_eq!((s.kind.as_str(), s.upstream.as_deref(), s.upstream_count), ("static", None, 1));
        assert_eq!(s.root.as_deref(), Some("/var/www/a"));
        // a regex or exact location does not cover the site either
        let s = site("nginx", "server {\n server_name a.test;\n location = /ping { proxy_pass http://127.0.0.1:5000; }\n location ~ ^/x { proxy_pass http://127.0.0.1:5001; }\n}\n");
        assert_eq!((s.kind.as_str(), s.upstream.as_deref(), s.upstream_count), ("other", None, 2));
    }

    #[test]
    fn several_server_blocks_in_one_file_are_merged_and_counted() {
        let pair = "server {\n listen 80;\n server_name a.test;\n return 301 https://$host$request_uri;\n}\nserver {\n listen 443 ssl;\n server_name a.test;\n location / { proxy_pass http://127.0.0.1:3000; }\n}\n";
        let s = site("nginx", pair);
        assert_eq!((s.ports.as_slice(), s.domains.as_slice(), s.upstream_count, s.kind.as_str()), (["80".to_string(), "443".to_string()].as_slice(), ["a.test".to_string()].as_slice(), 1, "proxy"));
        let two = "server {\n server_name a.test;\n location / { proxy_pass http://127.0.0.1:3000; }\n}\nserver {\n server_name b.test;\n location / { proxy_pass http://127.0.0.1:4000; }\n}\n";
        let s = site("nginx", two);
        assert_eq!((s.upstream.as_deref(), s.upstream_count), (Some("http://127.0.0.1:3000"), 2));
        assert_eq!(s.domains, ["a.test", "b.test"]);
    }

    #[test]
    fn apache_forwarding_is_read_the_same_way() {
        let t = "<VirtualHost *:80>\n ServerName a.test\n ProxyPass /static !\n ProxyPass /api http://127.0.0.1:4000/\n ProxyPass / http://127.0.0.1:3000/\n</VirtualHost>\n";
        let s = site("apache", t);
        assert_eq!((s.kind.as_str(), s.upstream.as_deref(), s.upstream_count), ("proxy", Some("http://127.0.0.1:3000/"), 2));
        let t = "<VirtualHost *:80>\n ServerName a.test\n DocumentRoot /var/www/a\n ProxyPass /api http://127.0.0.1:4000/\n</VirtualHost>\n";
        let s = site("apache", t);
        assert_eq!((s.kind.as_str(), s.upstream.as_deref(), s.upstream_count), ("static", None, 1));
        let t = "<VirtualHost *:80>\n ServerName a.test\n <Location \"/\">\n  ProxyPass http://127.0.0.1:3000/\n </Location>\n</VirtualHost>\n";
        assert_eq!(site("apache", t).upstream.as_deref(), Some("http://127.0.0.1:3000/"));
    }

    #[test]
    fn the_deployment_comment_counts_only_at_the_top_of_the_file() {
        let top = "# edgepane-deployment: shop\nserver {\n server_name a.test;\n}\n";
        assert_eq!(site("nginx", top).deployment_id.as_deref(), Some("shop"));
        let inside = "server {\n server_name a.test;\n # edgepane-deployment: shop\n}\n";
        assert_eq!(site("nginx", inside).deployment_id, None);
        let bad = "# edgepane-deployment: ../etc\nserver {\n server_name a.test;\n}\n";
        assert_eq!(site("nginx", bad).deployment_id, None);
    }

    #[test]
    fn a_deployment_named_by_two_unrelated_files_is_flagged_but_a_pair_is_not() {
        let mk = |d: &str| format!("# edgepane-deployment: shop\nserver {{\n server_name {d};\n}}\n");
        let mut sites = vec![named("nginx", "/etc/nginx/conf.d/a.conf", &mk("a.test")), named("nginx", "/etc/nginx/conf.d/b.conf", &mk("b.test"))];
        link_siblings(&mut sites);
        mark_ambiguous(&mut sites);
        assert!(sites.iter().all(|s| s.deployment_ambiguous));
        let mut pair = vec![named("nginx", "/etc/nginx/conf.d/a.conf", &mk("a.test")), named("nginx", "/etc/nginx/conf.d/a-ssl.conf", &mk("A.test."))];
        link_siblings(&mut pair);
        mark_ambiguous(&mut pair);
        assert!(pair.iter().all(|s| !s.deployment_ambiguous));
        assert_eq!(pair[0].siblings, ["/etc/nginx/conf.d/a-ssl.conf"]);
    }

    #[test]
    fn files_with_the_same_addresses_are_siblings_and_others_are_not() {
        let plain = "<VirtualHost *:80>\n ServerName shop.test\n ServerAlias www.shop.test\n</VirtualHost>\n";
        let ssl = "<IfModule mod_ssl.c>\n<VirtualHost *:443>\n ServerName shop.test\n ServerAlias www.shop.test\n SSLCertificateFile /etc/letsencrypt/live/shop.test/fullchain.pem\n</VirtualHost>\n</IfModule>\n";
        let other = "<VirtualHost *:80>\n ServerName shop.test\n</VirtualHost>\n";
        let mut sites = vec![
            named("apache", "/etc/apache2/sites-available/shop.conf", plain),
            named("apache", "/etc/apache2/sites-available/shop-le-ssl.conf", ssl),
            named("apache", "/etc/apache2/sites-available/other.conf", other),
            named("nginx", "/etc/nginx/conf.d/shop.conf", "server {\n server_name shop.test www.shop.test;\n}\n"),
        ];
        link_siblings(&mut sites);
        assert_eq!(sites[0].siblings, ["/etc/apache2/sites-available/shop-le-ssl.conf"]);
        assert_eq!(sites[1].siblings, ["/etc/apache2/sites-available/shop.conf"]);
        assert!(sites[2].siblings.is_empty() && sites[3].siblings.is_empty(), "a different address set or another server is not a sibling");
        assert!(sites[1].certbot);
    }

    #[test]
    fn the_list_output_is_read_with_unreadable_files_noted() {
        let out = "@@SRV nginx active\n@@TOOL git\n@@SITE on /etc/nginx/sites-enabled/a\nserver {\n server_name a.test;\n}\n@@SITE on /etc/nginx/conf.d/a\n@@UNREADABLE /etc/nginx/conf.d/a\n@@SITE on /etc/apache2/sites-enabled/nginx-proxy.conf\n<VirtualHost *:80>\n ServerName p.test\n</VirtualHost>\n@@SITE on /etc/apache2/sites-enabled/old\n<VirtualHost *:80>\n ServerName old.test\n</VirtualHost>\n";
        let scan = parse_sites_output(out);
        assert_eq!(scan.unreadable, ["/etc/nginx/conf.d/a"]);
        assert!(require_readable(&scan).is_err());
        let by_file = |f: &str| scan.sites.iter().find(|s| s.file == f).unwrap();
        // the server comes from the folder, not from a word in the file name
        assert_eq!(by_file("/etc/apache2/sites-enabled/nginx-proxy.conf").server, "apache");
        // Apache ignores a file whose name does not end in .conf
        let old = by_file("/etc/apache2/sites-enabled/old");
        assert!(!old.enabled && !old.can_toggle);
        assert!(by_file("/etc/apache2/sites-enabled/nginx-proxy.conf").enabled);
    }

    #[test]
    fn two_files_with_one_name_still_get_distinct_ids() {
        let block = "server {\n server_name a.test;\n}\n";
        let out = format!("@@SITE on /etc/nginx/sites-enabled/a\n{block}@@SITE on /etc/nginx/conf.d/a\n{block}@@SITE on /etc/nginx/sites-enabled/b\n{block}");
        let scan = parse_sites_output(&out);
        let mut ids: Vec<&str> = scan.sites.iter().map(|s| s.id.as_str()).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert_eq!(scan.sites.iter().find(|s| s.file.ends_with("/b")).unwrap().id, "nginx:b");
    }

    #[test]
    fn certbot_managed_files_refuse_a_new_name_but_plain_ones_take_it() {
        let nginx = "server {\n server_name shop.test;\n listen 443 ssl; # managed by Certbot\n}\nserver {\n if ($host = shop.test) { return 301 https://$host$request_uri; } # managed by Certbot\n server_name shop.test;\n return 404; # managed by Certbot\n}\n";
        assert!(add_alias("nginx", nginx, "shop.test", "extra.test").unwrap_err().contains("Certbot"));
        let apache = "<VirtualHost *:443>\n ServerName shop.test\n Include /etc/letsencrypt/options-ssl-apache.conf\n</VirtualHost>\n";
        assert!(add_alias("apache", apache, "shop.test", "extra.test").is_err());
        assert!(add_alias("nginx", "server {\n server_name shop.test;\n}\n", "shop.test", "extra.test").is_ok());
        // removing a name is still allowed
        let names = vec!["shop.test".to_string(), "x.test".to_string()];
        assert!(edit_aliases("nginx", "server {\n server_name shop.test x.test; # managed by Certbot\n}\n", &names, "x.test", "remove").is_ok());
    }

    #[test]
    fn alias_names_compare_without_case_or_a_final_dot() {
        let names = vec!["shop.test".to_string(), "Other.test".to_string()];
        let cfg = "server {\n server_name shop.test Other.test;\n}\n";
        let out = edit_aliases("nginx", cfg, &names, "other.TEST.", "remove").unwrap();
        assert_eq!(site("nginx", &out).domains, ["shop.test"]);
    }

    #[test]
    fn new_site_names_are_real_host_names() {
        for good in ["example.com", "shop.203-0-113-7.sslip.io", "*.example.com", "localhost"] {
            assert!(valid_host(good), "{good}");
        }
        for bad in ["*", "_", "a..b", "*.*", "foo.*", "-a.test", "a-.test", "a b.test", "a_b.test", "", ".", "a;b"] {
            assert!(!valid_host(bad), "{bad}");
        }
    }

    #[test]
    fn a_name_folder_or_port_that_another_site_has_is_a_conflict() {
        let a = named("nginx", "/etc/nginx/conf.d/a.conf", "server {\n server_name a.test;\n root /var/www/a/;\n}\n");
        let p = named("nginx", "/etc/nginx/conf.d/p.conf", "server {\n server_name p.test;\n location / { proxy_pass http://localhost:3000/; }\n}\n");
        let all = [a, p];
        assert_eq!(name_conflict(all.iter(), &["A.test.".into()], &[]).unwrap().1, "/etc/nginx/conf.d/a.conf");
        assert!(name_conflict(all.iter(), &["A.test".into()], &["/etc/nginx/conf.d/a.conf".into()]).is_none());
        assert!(route_conflict(all.iter(), Some("/var/www/a"), None).unwrap().contains("a.conf"));
        assert!(route_conflict(all.iter(), None, Some("http://127.0.0.1:3000/")).unwrap().contains("p.conf"));
        assert!(route_conflict(all.iter(), Some("/var/www/b"), Some("http://127.0.0.1:3001/")).is_none());
        // a remote upstream is not a port on this machine
        assert!(route_conflict(all.iter(), None, Some("http://backend:3000")).is_none());
    }

    #[test]
    fn access_lines_are_only_changed_when_it_is_clear_which_site_they_belong_to() {
        let vhost = |name: &str, ip: Option<&str>| format!("<VirtualHost *:80>\n    ServerName {name}\n{}</VirtualHost>\n", access_block("apache", ip));
        let two_blocks = format!("{}{}", vhost("a.test", Some("198.51.100.4")), vhost("b.test", Some("198.51.100.9")));
        assert!(apply_access("apache", &two_blocks, None).is_err(), "removing must not strip both sites' lines");
        assert!(apply_access("apache", &two_blocks, Some("198.51.100.7")).is_err());
        // one limited site next to an unlimited one: removing the only block is clear, adding to a two-site file is not
        let mixed = format!("{}{}", vhost("a.test", Some("198.51.100.4")), vhost("b.test", None));
        assert_eq!(apply_access("apache", &mixed, None).unwrap(), format!("{}{}", vhost("a.test", None), vhost("b.test", None)));
        assert!(apply_access("apache", &mixed, Some("198.51.100.7")).is_err());
        assert_eq!(access_of(&two_blocks).as_deref(), Some("198.51.100.4"));
    }

    #[test]
    fn archived_halves_of_one_website_do_not_block_each_other() {
        let (a_file, b_file) = ("/etc/apache2/sites-available/shop.conf", "/etc/apache2/sites-available/shop-le-ssl.conf");
        let plain = "<VirtualHost *:80>\n ServerName Shop.test.\n</VirtualHost>\n";
        let ssl = "<VirtualHost *:443>\n ServerName shop.test\n</VirtualHost>\n";
        let live_a = named("apache", a_file, plain);
        let archived_b = site("apache", ssl);
        let entry = ArchivedSite { archive: "/etc/apache2/.edgepane-site-AAAAAAAA".into(), original: b_file.into(), domains: archived_b.domains.clone(), group: Some("0123456789abcdef".into()), members: vec![a_file.into(), b_file.into()] };
        assert_eq!(restore_conflict(std::slice::from_ref(&live_a), &archived_b, &entry), None);
        // the same archive without a group is an ordinary conflict, even though the final dot differs
        let alone = ArchivedSite { members: vec![b_file.into()], group: None, ..entry };
        assert!(restore_conflict(std::slice::from_ref(&live_a), &archived_b, &alone).unwrap().contains("shop.test"));
        // a file that merely has the same name but other addresses is not the same website
        let imposter = named("apache", a_file, "<VirtualHost *:80>\n ServerName shop.test other.test\n</VirtualHost>\n");
        let grouped = ArchivedSite { members: vec![a_file.into(), b_file.into()], group: Some("0123456789abcdef".into()), ..alone };
        assert!(restore_conflict(std::slice::from_ref(&imposter), &archived_b, &grouped).is_some());
    }

    #[test]
    fn an_archived_site_without_addresses_conflicts_with_another_one_on_its_port() {
        let archived = site("nginx", "server {\n listen 80 default_server;\n root /var/www/x;\n}\n");
        let entry = ArchivedSite { archive: String::new(), original: "/etc/nginx/conf.d/x.conf".into(), domains: vec![], group: None, members: vec![] };
        let other = named("nginx", "/etc/nginx/conf.d/y.conf", "server {\n listen 80 default_server;\n root /var/www/y;\n}\n");
        assert!(restore_conflict(std::slice::from_ref(&other), &archived, &entry).unwrap().contains("y.conf"));
        let named_site = named("nginx", "/etc/nginx/conf.d/z.conf", "server {\n listen 80;\n server_name z.test;\n root /var/www/z;\n}\n");
        assert_eq!(restore_conflict(std::slice::from_ref(&named_site), &archived, &entry), None);
    }

    #[test]
    fn archive_listings_carry_the_group_and_ignore_damaged_lines() {
        let cfg = base64::engine::general_purpose::STANDARD.encode("server {\n server_name shop.test;\n}\n");
        let good = format!("/etc/nginx/.edgepane-site-AAAAAAAA|/etc/nginx/conf.d/shop.conf|0123456789abcdef|/etc/nginx/conf.d/shop.conf,/etc/nginx/conf.d/shop-ssl.conf,|{cfg}");
        let old = format!("/etc/nginx/.edgepane-site-BBBBBBBB|/etc/nginx/conf.d/old.conf|||{cfg}");
        let evil = format!("/etc/nginx/.edgepane-site-CCCCCCCC|/etc/nginx/conf.d/x.conf|zzzz|/etc/passwd,|{cfg}");
        let wrong_service = format!("/etc/httpd/.edgepane-site-DDDDDDDD|/etc/nginx/conf.d/shop.conf|||{cfg}");
        let parsed = parse_archives(&format!("{good}\n{old}\n{evil}\n{wrong_service}\nnonsense\n"));
        let entries: Vec<&ArchivedSite> = parsed.iter().map(|(a, _)| a).collect();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].group.as_deref(), Some("0123456789abcdef"));
        assert_eq!(entries[0].members.len(), 2);
        assert_eq!((entries[1].group.clone(), entries[1].members.clone()), (None, vec!["/etc/nginx/conf.d/old.conf".to_string()]));
        assert_eq!((entries[2].group.clone(), entries[2].members.clone()), (None, vec!["/etc/nginx/conf.d/x.conf".to_string()]));
    }

    #[test]
    fn creating_a_site_checks_before_it_writes_and_undoes_what_it_wrote() {
        for (server, kind) in [("nginx", "static"), ("nginx", "php"), ("nginx", "proxy"), ("apache", "static"), ("apache", "php"), ("apache", "proxy")] {
            let s = new_site(server, kind);
            let script = create_script(&s, "shop", "/var/www/edgepane/shop", "/var/www/edgepane/shop/public", false);
            if have_sh() {
                parses(&script);
            }
            let at = |needle: &str| script.find(needle).unwrap_or_else(|| panic!("{server} {kind}: missing {needle}"));
            // every refusal comes before the first thing that changes the machine
            if kind != "proxy" {
                assert!(at("already exists and is not empty") < at("mkdir -p /var/www/edgepane"), "{server} {kind}");
                assert!(at("mkdir -p '/var/www/edgepane/shop/public'") > at("trap undo_create EXIT"));
                assert!(at("[ -d '/var/www/edgepane/shop/public' ]") < at("base64 -d"));
            }
            if kind == "php" {
                assert!(at("PHP-FPM socket not found") < at("trap undo_create EXIT"));
            }
            assert!(at("already exists\"") < at("trap undo_create EXIT"));
            assert!(at("trap 'exit 1' HUP INT TERM PIPE") > 0);
            // the finished file appears under its real name in one rename
            assert!(at("edgepane-new") < at("mv -- \"$T\" \"$C\""));
            assert!(at("mv -- \"$T\" \"$C\"") < at("reloaded=1"));
            assert!(script.contains("rm -rf -- \"$D\""), "a folder this run made must go with a failed run");
            assert!(!script.contains("systemctl reload nginx 2>/dev/null || systemctl start"), "a failed reload is not success");
        }
        let blank = create_script(&new_site("nginx", "static"), "shop", "/var/www/edgepane/shop", "/var/www/edgepane/shop/public", false);
        assert!(blank.contains("mkdir -p '/var/www/edgepane/shop/public'; printf") && blank.contains("'/var/www/edgepane/shop/public'/index.html"), "the page goes into the served folder");
        let linked = create_script(&new_site("nginx", "static"), "shop", "/srv/shop", "/srv/shop/dist", true);
        assert!(!linked.contains("rm -rf") || !linked.contains("created=1"), "a folder that was already there is never removed");
    }

    #[test]
    fn the_web_server_is_reloaded_and_proved_running_or_the_step_fails() {
        let apply = web_apply("nginx", false);
        assert!(apply.contains("systemctl is-active -q") && apply.contains("systemctl reload") && !apply.contains("|| systemctl start"));
        assert!(apply.contains(NOT_RUNNING));
        assert!(web_apply("apache2 httpd", true).contains("systemctl start"));
        if have_sh() {
            parses(&apply);
            parses(&web_apply("apache2 httpd", true));
        }
    }

    #[test]
    fn switching_sites_on_and_off_parses_and_undoes_itself() {
        if !have_sh() {
            return;
        }
        let names = vec!["shop.conf".to_string(), "shop-le-ssl.conf".to_string()];
        for enable in [true, false] {
            let script = toggle_script("apache2", "apache", "apache2ctl configtest", &names, enable);
            parses(&format!("{script}exit 0\n"));
            assert!(script.contains("undo()") && script.contains("shop-le-ssl.conf"));
        }
    }

    fn root_of(dir: &std::path::Path) -> String {
        let (ok, out) = run(dir, "pwd", b"");
        assert!(ok);
        out.trim().to_string()
    }

    #[test]
    fn deleting_a_site_in_two_files_archives_both_together_and_a_failure_puts_both_back() {
        if !have_sh() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("etc/nginx/conf.d")).unwrap();
        let root = root_of(dir.path());
        let (http, https) = ("server {\n listen 80;\n server_name shop.test;\n}\n", "server {\n listen 443 ssl;\n server_name shop.test;\n}\n");
        std::fs::write(dir.path().join("etc/nginx/conf.d/shop.conf"), http).unwrap();
        std::fs::write(dir.path().join("etc/nginx/conf.d/shop-ssl.conf"), https).unwrap();
        let f1 = format!("{root}/etc/nginx/conf.d/shop.conf");
        let f2 = format!("{root}/etc/nginx/conf.d/shop-ssl.conf");
        let entries = [(f1.as_str(), http), (f2.as_str(), https)];
        let backups = format!("{root}/etc/nginx");
        let hidden = |d: &std::path::Path| std::fs::read_dir(d.join("etc/nginx")).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(".edgepane-site-")).collect::<Vec<_>>();

        parses(&deletion_script_with(&entries, &backups, "nginx -t", &web_apply("nginx", false)));

        // the web server refuses the result: both files come back and no archive is left behind
        let (ok, out) = run(dir.path(), &deletion_script_with(&entries, &backups, "false", "true"), b"");
        assert!(!ok, "{out}");
        assert_eq!(std::fs::read_to_string(dir.path().join("etc/nginx/conf.d/shop.conf")).unwrap(), http);
        assert_eq!(std::fs::read_to_string(dir.path().join("etc/nginx/conf.d/shop-ssl.conf")).unwrap(), https);
        assert!(hidden(dir.path()).is_empty(), "{:?}", hidden(dir.path()));

        // a file that changed since the user looked is refused before anything moves
        let stale = [(f1.as_str(), "server { server_name other.test; }\n"), (f2.as_str(), https)];
        let (ok, out) = run(dir.path(), &deletion_script_with(&stale, &backups, "true", "true"), b"");
        assert!(!ok && out.contains("Configuration changed"), "{out}");
        assert!(hidden(dir.path()).is_empty());

        let (ok, out) = run(dir.path(), &deletion_script_with(&entries, &backups, "true", "true"), b"");
        assert!(ok, "{out}");
        assert!(!dir.path().join("etc/nginx/conf.d/shop.conf").exists() && !dir.path().join("etc/nginx/conf.d/shop-ssl.conf").exists());
        let archives = hidden(dir.path());
        assert_eq!(archives.len(), 2);
        let read = |a: &str, f: &str| std::fs::read_to_string(dir.path().join("etc/nginx").join(a).join(f)).unwrap();
        let groups: Vec<String> = archives.iter().map(|a| read(a, "group").trim().to_string()).collect();
        assert_eq!(groups[0], groups[1]);
        assert!(groups[0].len() == 16 && groups[0].bytes().all(|b| b.is_ascii_hexdigit()), "{groups:?}");
        for a in &archives {
            let members = read(a, "members");
            assert!(members.contains(&f1) && members.contains(&f2));
            assert!(read(a, "original").trim() == f1 || read(a, "original").trim() == f2);
        }
        let first = out.lines().last().unwrap();
        assert!(first.ends_with("/config") && first.contains(".edgepane-site-"), "{out}");
    }

    struct Restore {
        dir: tempfile::TempDir,
        root: String,
    }

    impl Restore {
        /// An archived half of a two-file website (`shop-ssl.conf`) whose other half is `shop.conf`.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("etc/nginx/conf.d")).unwrap();
            std::fs::create_dir_all(dir.path().join("etc/nginx/.edgepane-site-AAAAAAAA")).unwrap();
            let root = root_of(dir.path());
            let a = dir.path().join("etc/nginx/.edgepane-site-AAAAAAAA");
            std::fs::write(a.join("config"), "server {\n listen 443 ssl;\n server_name shop.test;\n}\n").unwrap();
            std::fs::write(a.join("original"), format!("{root}/etc/nginx/conf.d/shop-ssl.conf\n")).unwrap();
            std::fs::write(a.join("group"), "0123456789abcdef\n").unwrap();
            std::fs::write(a.join("members"), format!("{root}/etc/nginx/conf.d/shop.conf\n{root}/etc/nginx/conf.d/shop-ssl.conf\n")).unwrap();
            Restore { dir, root }
        }
        fn live(&self, name: &str, text: &str) {
            std::fs::write(self.dir.path().join("etc/nginx/conf.d").join(name), text).unwrap();
        }
        fn run(&self, exempt: &[String]) -> (bool, String) {
            let r = &self.root;
            let script = restore_script(&format!("{r}/etc/nginx/.edgepane-site-AAAAAAAA"), &format!("{r}/etc/nginx/conf.d/shop-ssl.conf"), &["shop.test".into()], exempt, &format!("{r}/etc/nginx/conf.d/*.conf"), "true", "true", "stage_test() { return 0; }\n");
            run(self.dir.path(), &script, b"")
        }
        fn archived(&self) -> bool {
            self.dir.path().join("etc/nginx/.edgepane-site-AAAAAAAA").exists()
        }
        fn target(&self) -> std::path::PathBuf {
            self.dir.path().join("etc/nginx/conf.d/shop-ssl.conf")
        }
    }

    #[test]
    fn the_restore_script_parses() {
        if !have_sh() {
            return;
        }
        parses(&restore_script("/etc/nginx/.edgepane-site-AAAAAAAA", "/etc/nginx/sites-enabled/shop", &["shop.test".into(), "*.shop.test".into()], &["/etc/nginx/sites-enabled/shop-ssl".into()], SITE_GLOBS, "nginx -t", &web_apply("nginx", false), super::configs::stage_fn("nginx")));
    }

    #[test]
    fn restore_refuses_an_occupied_location_and_leaves_the_archive_alone() {
        if !have_sh() {
            return;
        }
        let t = Restore::new();
        t.live("shop-ssl.conf", "server { listen 443; server_name else.test; }\n");
        let (ok, out) = t.run(&[]);
        assert!(!ok && out.contains("already exists"), "{out}");
        assert!(t.archived(), "nothing may be lost when a restore is refused");
        assert_eq!(std::fs::read_to_string(t.target()).unwrap(), "server { listen 443; server_name else.test; }\n");
    }

    #[test]
    fn restore_checks_the_addresses_again_on_the_server() {
        if !have_sh() {
            return;
        }
        let t = Restore::new();
        // somebody added this address after the app last looked
        t.live("newcomer.conf", "server {\n  server_name Shop.test.;\n}\n");
        let (ok, out) = t.run(&[]);
        assert!(!ok && out.contains("shop.test is now used by"), "{out}");
        assert!(t.archived() && !t.target().exists());
        // the other half of the same website is expected to be there
        let t = Restore::new();
        t.live("shop.conf", "server {\n  listen 80;\n  server_name shop.test;\n}\n");
        let (ok, out) = t.run(&[format!("{}/etc/nginx/conf.d/shop.conf", t.root)]);
        assert!(ok, "{out}");
        assert!(!t.archived() && t.target().exists());
    }

    #[test]
    fn a_site_is_pointed_at_its_current_link_and_back_by_whole_path_names_only() {
        let (code, live) = ("/var/www/shop", "/var/www/shop-releases/current");
        let nginx = "server {\n    root /var/www/shop/dist;\n    location /old { alias /var/www/shop-old/x; }\n    # /var/www/shop2 is another site\n    access_log /var/log/shop.log;\n}\n";
        let out = retarget_paths(nginx, code, live).unwrap();
        assert!(out.contains("root /var/www/shop-releases/current/dist;"), "{out}");
        assert!(out.contains("alias /var/www/shop-old/x;") && out.contains("/var/www/shop2 is another site"), "other folders keep their names: {out}");
        let apache = "<VirtualHost *:80>\n    DocumentRoot \"/var/www/shop/dist\"\n    <Directory \"/var/www/shop/dist\">\n        Require all granted\n    </Directory>\n</VirtualHost>\n";
        let out = retarget_paths(apache, code, live).unwrap();
        assert_eq!(out.matches("/var/www/shop-releases/current/dist").count(), 2, "{out}");
        // and back again
        assert_eq!(retarget_paths(&retarget_paths(nginx, code, live).unwrap(), live, code).unwrap(), nginx);
        // a trailing slash on either does not matter, and a folder the file never names is no change
        assert!(retarget_paths(nginx, "/var/www/shop/", "/x/").unwrap().contains("root /x/dist;"));
        assert!(retarget_paths(nginx, "/srv/other", live).is_none());
        assert!(retarget_paths(nginx, "", live).is_none());
    }

    #[test]
    fn a_site_built_in_releases_is_the_same_website_before_and_after_it_is_pointed_at_current() {
        let spec = crate::sitedeploy::DeploySpec { releases: true, serve: "static".into(), publish_dir: "dist".into(), dir: "/var/www/shop".into(), ..Default::default() };
        assert!(deployment_route_matches(&spec, "static", None, "/var/www/shop/dist"));
        assert!(deployment_route_matches(&spec, "static", None, "/var/www/shop-releases/current/dist"));
        assert!(!deployment_route_matches(&spec, "static", None, "/var/www/other/dist"));
        let plain = crate::sitedeploy::DeploySpec { releases: false, ..spec };
        assert!(deployment_route_matches(&plain, "static", None, "/var/www/shop/dist"));
        assert!(!deployment_route_matches(&plain, "static", None, "/var/www/shop-releases/current/dist"));
    }

    #[test]
    fn restore_puts_the_file_back_and_clears_the_archive() {
        if !have_sh() {
            return;
        }
        let t = Restore::new();
        let (ok, out) = t.run(&[]);
        assert!(ok, "{out}");
        assert!(std::fs::read_to_string(t.target()).unwrap().contains("listen 443"));
        assert!(!t.archived());
    }

    #[test]
    fn a_restore_that_stopped_after_linking_is_finished_not_refused() {
        if !have_sh() {
            return;
        }
        let t = Restore::new();
        std::fs::hard_link(t.dir.path().join("etc/nginx/.edgepane-site-AAAAAAAA/config"), t.target()).unwrap();
        let (ok, out) = t.run(&[]);
        assert!(ok, "{out}");
        assert!(!t.archived() && t.target().exists());
    }
}


/// The generated scripts and configurations run against REAL nginx and Apache.
///
/// `#[ignore]` and gated again by `EDGEPANE_TEST_REAL_SERVERS=1`, because they change `/etc/nginx` and `/etc/apache2`
/// (only files named `ep-test*`, removed afterwards) and use port 80. They need root and nginx and Apache installed:
/// natively on a Linux machine or CI container, or on Windows through the default WSL distribution (`wsl.exe -u root`).
/// Without systemd, a small `systemctl` stand-in drives the servers directly. They serialise themselves; run with
/// `EDGEPANE_TEST_REAL_SERVERS=1 cargo test --bin edgepane real_ -- --ignored --test-threads=1`.
#[cfg(test)]
mod real_server_tests {
    use super::configs::{checked_script, save_payload, stage_fn, FileEdit};
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::{Mutex, MutexGuard};

    static SERIAL: Mutex<()> = Mutex::new(());
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// The ports the servers listen on. Port 80 and 443 unless a machine already uses them (WSL with mirrored networking
    /// shares them with Windows): `EDGEPANE_TEST_HTTP_PORT` and `EDGEPANE_TEST_HTTPS_PORT` move the suite's own servers.
    fn port() -> u16 {
        std::env::var("EDGEPANE_TEST_HTTP_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(80)
    }
    fn tls_port() -> u16 {
        std::env::var("EDGEPANE_TEST_HTTPS_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(443)
    }
    fn on_port(conf: String) -> String {
        if port() == 80 {
            return conf;
        }
        let p = port();
        conf.replace("listen 80;", &format!("listen {p};")).replace("listen [::]:80;", &format!("listen [::]:{p};")).replace("<VirtualHost *:80>", &format!("<VirtualHost *:{p}>"))
    }

    fn gate() -> Option<MutexGuard<'static, ()>> {
        if std::env::var_os("EDGEPANE_TEST_REAL_SERVERS").is_none() {
            eprintln!("skipped: set EDGEPANE_TEST_REAL_SERVERS=1 (needs root, nginx and Apache)");
            return None;
        }
        let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        // these tests use the Debian layout (sites-available and sites-enabled); Red Hat family machines are skipped
        let (debian, _) = exec("[ -d /etc/nginx/sites-available ] && [ -d /etc/apache2/sites-available ] && command -v curl >/dev/null", b"", false);
        if !debian {
            eprintln!("skipped: needs nginx and apache2 with the Debian sites-available layout, and curl");
            return None;
        }
        Some(guard)
    }

    /// Stands in for systemd where there is none (CI containers): just enough of `systemctl` for web_apply.
    const PRELUDE: &str = r##"if [ ! -d /run/systemd/system ]; then
mkdir -p /tmp/ep-test-ws-bin
cat > /tmp/ep-test-ws-bin/systemctl <<'SHIM'
#!/bin/sh
sub=$1; shift
while [ $# -gt 0 ] && [ "${1#-}" != "$1" ]; do shift; done
unit=${1:-}
ctl=apachectl; command -v apache2ctl >/dev/null 2>&1 && ctl=apache2ctl
case "$sub:$unit" in
  cat:nginx) command -v nginx >/dev/null 2>&1 ;;
  cat:apache2) command -v apache2ctl >/dev/null 2>&1 ;;
  cat:httpd) command -v httpd >/dev/null 2>&1 ;;
  is-active:nginx) pgrep -x nginx >/dev/null ;;
  is-active:apache2|is-active:httpd) pgrep -x "$unit" >/dev/null ;;
  reload:nginx) nginx -s reload ;;
  start:nginx) nginx ;;
  stop:nginx) nginx -s stop; for i in 1 2 3 4 5 6 7 8 9 10; do pgrep -x nginx >/dev/null || break; sleep 0.3; done; true ;;
  reload:apache2|reload:httpd) $ctl graceful ;;
  start:apache2|start:httpd) $ctl start ;;
  stop:apache2|stop:httpd) $ctl stop; for i in 1 2 3 4 5 6 7 8 9 10; do pgrep -x "$unit" >/dev/null || break; sleep 0.3; done; true ;;
  *) exit 1 ;;
esac
SHIM
chmod +x /tmp/ep-test-ws-bin/systemctl
export PATH=/tmp/ep-test-ws-bin:$PATH
fi
mkdir -p /tmp/ep-test-ws-run
"##;

    /// Run `script` (as root, when `need_root`) feeding `stdin`; returns success and stdout plus stderr.
    fn exec(script: &str, stdin: &[u8], need_root: bool) -> (bool, String) {
        use std::io::Write;
        let full = format!("{PRELUDE}\n{script}");
        let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut cmd;
        let mut file = None;
        if cfg!(windows) {
            let f = std::env::temp_dir().join(format!("ep-test-{}-{n}.sh", std::process::id()));
            std::fs::write(&f, full.replace("\r\n", "\n")).unwrap();
            let p = f.to_string_lossy().replace('\\', "/");
            let wsl = format!("/mnt/{}{}", p[..1].to_lowercase(), &p[2..]);
            assert!(!wsl.contains(' '), "the temp directory must not contain spaces: {wsl}");
            cmd = Command::new("wsl.exe");
            cmd.args(["-u", "root", "-e", "sh", "-c", &format!("mkdir -p /tmp/ep-test-ws-run && cp {wsl} /tmp/ep-test-ws-run/s{n}.sh && sh /tmp/ep-test-ws-run/s{n}.sh; rc=$?; rm -f /tmp/ep-test-ws-run/s{n}.sh; exit $rc")]);
            file = Some(f);
        } else {
            if need_root {
                let id = Command::new("id").arg("-u").output().unwrap();
                assert_eq!(String::from_utf8_lossy(&id.stdout).trim(), "0", "the real-server tests must run as root");
            }
            cmd = Command::new("sh");
            cmd.args(["-c", &full]);
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        let data = stdin.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = input.write_all(&data);
        });
        let out = child.wait_with_output().unwrap();
        let _ = writer.join();
        if let Some(f) = file {
            let _ = std::fs::remove_file(f);
        }
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    fn root(script: &str, stdin: &[u8]) -> (bool, String) {
        exec(script, stdin, true)
    }

    fn ok(script: &str) -> String {
        let (good, out) = root(script, b"");
        assert!(good, "{script}\n--> {out}");
        out
    }

    struct Srv {
        server: &'static str,
        svc: &'static str,
        dir: &'static str,
        ext: &'static str,
    }
    const NGINX: Srv = Srv { server: "nginx", svc: "nginx", dir: "/etc/nginx", ext: "" };
    const APACHE: Srv = Srv { server: "apache", svc: "apache2", dir: "/etc/apache2", ext: ".conf" };

    impl Srv {
        fn available(&self, name: &str) -> String {
            format!("{}/sites-available/{name}{}", self.dir, self.ext)
        }
        fn enabled(&self, name: &str) -> String {
            format!("{}/sites-enabled/{name}{}", self.dir, self.ext)
        }
        fn check(&self) -> &'static str {
            if self.server == "nginx" { "nginx -t" } else { "apache2ctl configtest" }
        }
        /// The check the app passes to a save.
        fn save_check(&self) -> String {
            web_check(self.server).unwrap().unwrap()
        }
        fn apply(&self) -> String {
            web_apply(service_units(self.server), false)
        }
        /// Stop both servers and delete everything this suite may have left (only names starting ep-test).
        fn clean(&self) {
            self.wipe();
            self.prepare();
        }
        /// Off port 80 the distribution's own default sites and `Listen` lines are put aside (and put back by `restore`).
        fn prepare(&self) {
            if port() == 80 {
                return;
            }
            ok(&format!(
                r#"mkdir -p /etc/nginx/ep-test-ws-aside /etc/apache2/ep-test-ws-aside
[ -L /etc/nginx/sites-enabled/default ] && mv /etc/nginx/sites-enabled/default /etc/nginx/ep-test-ws-aside/default
[ -L /etc/apache2/sites-enabled/000-default.conf ] && mv /etc/apache2/sites-enabled/000-default.conf /etc/apache2/ep-test-ws-aside/000-default.conf
if [ -f /etc/apache2/ports.conf ]; then
  [ -f /etc/apache2/ports.conf.ep-test-ws-bak ] || cp -p /etc/apache2/ports.conf /etc/apache2/ports.conf.ep-test-ws-bak
  sed -E 's/^([[:space:]]*Listen[[:space:]]+)80$/\1{p}/; s/^([[:space:]]*Listen[[:space:]]+)443$/\1{t}/' /etc/apache2/ports.conf.ep-test-ws-bak > /etc/apache2/ports.conf
fi
true"#,
                p = port(),
                t = tls_port()
            ));
        }
        fn restore(&self) {
            ok(r#"[ -L /etc/nginx/ep-test-ws-aside/default ] && mv /etc/nginx/ep-test-ws-aside/default /etc/nginx/sites-enabled/default
[ -L /etc/apache2/ep-test-ws-aside/000-default.conf ] && mv /etc/apache2/ep-test-ws-aside/000-default.conf /etc/apache2/sites-enabled/000-default.conf
[ -f /etc/apache2/ports.conf.ep-test-ws-bak ] && mv /etc/apache2/ports.conf.ep-test-ws-bak /etc/apache2/ports.conf
rmdir /etc/nginx/ep-test-ws-aside /etc/apache2/ep-test-ws-aside 2>/dev/null
rm -rf /tmp/ep-test-ws-mods /tmp/ep-test-ws-run /tmp/ep-test-ws-bin /tmp/ep-test-ws-calls
true"#);
        }
        fn wipe(&self) {
            ok(&format!("EP_PORT={}\n{}", port(), r#"systemctl stop nginx >/dev/null 2>&1 || true
systemctl stop apache2 >/dev/null 2>&1 || true
pkill -x nginx >/dev/null 2>&1 || true; pkill -x apache2 >/dev/null 2>&1 || true; pkill -x httpd >/dev/null 2>&1 || true
for d in /etc/nginx /etc/apache2; do
  rm -f "$d"/sites-enabled/ep-test* "$d"/sites-available/ep-test* "$d"/sites-available/.ep-test* "$d"/sites-enabled/.ep-test* "$d"/.edgepane-stage.* "$d"/conf.d/ep-test*
  for a in "$d"/.edgepane-site-*; do [ -d "$a" ] && grep -q ep-test "$a/original" 2>/dev/null && rm -rf "$a"; done
done
rm -rf /var/www/edgepane/ep-test* /etc/ep-test /tmp/ep-test-ws-run/* /tmp/ep-test-ws-calls
rmdir /var/www/edgepane 2>/dev/null || true
if [ -f /tmp/ep-test-ws-mods ]; then for f in /etc/apache2/mods-enabled/*; do b=$(basename "$f"); grep -qx "$b" /tmp/ep-test-ws-mods || rm -f "$f"; done; fi
for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do ss -ltn 2>/dev/null | grep -q ":$EP_PORT " || break; sleep 0.5; done
true"#));
            // remember which Apache modules were on before the suite touched anything
            ok("[ -f /tmp/ep-test-ws-mods ] || ls /etc/apache2/mods-enabled > /tmp/ep-test-ws-mods 2>/dev/null || true");
        }
        fn read(&self, path: &str) -> String {
            ok(&format!("cat {}", sq(path)))
        }
        fn stop(&self) {
            ok(&format!("systemctl stop {} >/dev/null 2>&1 || true; pkill -x {} >/dev/null 2>&1 || true", self.svc, self.svc));
        }
    }

    /// Runs `body` and always cleans up after it, passing a failure on.
    fn guarded(s: &Srv, body: impl FnOnce() + std::panic::UnwindSafe) {
        s.clean();
        let res = std::panic::catch_unwind(body);
        s.wipe();
        s.restore();
        if let Err(e) = res {
            std::panic::resume_unwind(e);
        }
    }

    fn new_site(server: &str, name: &str, domain: &str, kind: &str, allow: Option<&str>) -> NewSite {
        serde_json::from_value(serde_json::json!({ "server": server, "name": name, "domain": domain, "kind": kind, "port": 3100, "allowIp": allow })).unwrap()
    }

    fn create(s: &Srv, name: &str, domain: &str, kind: &str, allow: Option<&str>, pre: &str, tweak: impl Fn(String) -> String) -> (bool, String) {
        let site = new_site(s.server, name, domain, kind, allow);
        let dir = format!("{PROJECTS_ROOT}/{name}");
        let conf = on_port(tweak(if s.server == "nginx" { nginx_conf(&site, &dir) } else { apache_conf(&site, &dir) }));
        let script = create_script(&site, name, &dir, &dir, false).replace("@B64@", &b64(&conf));
        root(&format!("{pre}\n{script}"), b"")
    }

    /// The HTTP status and the whole response for a request to the local server.
    fn get(host: &str, from: Option<&str>, tls: bool) -> (u16, String) {
        let iface = from.map(|f| format!("--interface {f}")).unwrap_or_default();
        let (p, t) = (port(), tls_port());
        let url = if tls { format!("-k --resolve {host}:{t}:127.0.0.1 https://{host}:{t}/") } else { format!("-H 'Host: {host}' http://127.0.0.1:{p}/") };
        let (_, out) = root(&format!("curl -s -i -m 8 {iface} {url}"), b"");
        let code = out.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
        (code, out)
    }
    /// Whether `host` is answered by the site called `name` (a name no site has falls to the server's first site, so the
    /// body has to say whose it is).
    fn served(host: &str, name: &str) -> bool {
        let (code, body) = get(host, None, false);
        code == 200 && body.contains(&format!("<h1>{name}</h1>"))
    }

    /// Saves through the same script the app uses, with the check and reload the app passes.
    fn save(s: &Srv, files: Vec<FileEdit>) -> (bool, String) {
        let script = checked_script(&files, Some(&s.save_check()), Some(&s.apply()));
        root(&script, &save_payload(&files))
    }
    fn edit(path: &str, content: &str, expected: &str) -> FileEdit {
        FileEdit { path: path.into(), content: content.into(), expected: Some(expected.into()), temp_link: None }
    }
    fn break_config(s: &Srv, text: &str) -> String {
        let broken = if s.server == "nginx" { text.replacen("server {", "server {\n    bogus_directive on;", 1) } else { text.replace("</VirtualHost>", "") };
        assert_ne!(broken, text);
        broken
    }

    #[test]
    #[ignore = "real nginx and Apache as root; EDGEPANE_TEST_REAL_SERVERS=1"]
    fn real_nginx_site_lifecycle() {
        let Some(_g) = gate() else { return };
        guarded(&NGINX, || lifecycle(&NGINX));
    }
    #[test]
    #[ignore = "real nginx and Apache as root; EDGEPANE_TEST_REAL_SERVERS=1"]
    fn real_apache_site_lifecycle() {
        let Some(_g) = gate() else { return };
        guarded(&APACHE, || lifecycle(&APACHE));
    }

    fn lifecycle(s: &Srv) {
        let (a, a_host) = ("ep-test-a", "ep-test-a.test");
        // a site that sorts first answers every name no other site has, so "not served" can be told from "served"
        let (good, out) = create(s, "ep-test-0", "ep-test-0.test", "static", None, "", |c| c);
        assert!(good, "{out}");
        // create: a static site, then a free-address site limited to 127.0.0.1
        let (good, out) = create(s, a, a_host, "static", None, "", |c| c);
        assert!(good && out.contains("Done."), "{out}");
        assert!(served(a_host, a), "a created site is served");
        let b_host = "ep-test-b.127-0-0-1.sslip.io";
        let (good, out) = create(s, "ep-test-b", b_host, "static", Some("127.0.0.1"), "", |c| c);
        assert!(good, "{out}");
        let (code, resp) = get(b_host, None, false);
        assert_eq!(code, 200, "{resp}");
        assert!(resp.to_ascii_lowercase().contains("x-robots-tag: noindex, nofollow"), "the robots header is sent: {resp}");
        assert_eq!(get(b_host, Some("127.0.0.2"), false).0, 403, "another address is refused by the access block");
        // changing the access (as site_access does) flips who is let in
        let b_file = s.enabled("ep-test-b");
        let old = s.read(&b_file);
        let new = apply_access(s.server, &old, Some("127.0.0.2")).unwrap();
        let (good, out) = save(s, vec![edit(&b_file, &new, &old)]);
        assert!(good, "{out}");
        assert_eq!(get(b_host, None, false).0, 403);
        assert_eq!(get(b_host, Some("127.0.0.2"), false).0, 200);
        let old = new;
        let new = apply_access(s.server, &old, None).unwrap();
        let (good, out) = save(s, vec![edit(&b_file, &new, &old)]);
        assert!(good, "{out}");
        assert_eq!(get(b_host, Some("127.0.0.2"), false).0, 200, "open to everyone again");

        // alias: add, serve, promote, remove
        let a_file = s.enabled(a);
        let old = s.read(&a_file);
        let added = add_alias(s.server, &old, a_host, "ep-test-a2.test").unwrap();
        let (good, out) = save(s, vec![edit(&a_file, &added, &old)]);
        assert!(good, "{out}");
        assert!(served("ep-test-a2.test", a) && served(a_host, a));
        let names = parse_site(s.server, &added).unwrap().domains;
        let promoted = edit_aliases(s.server, &added, &names, "ep-test-a2.test", "primary").unwrap();
        let (good, out) = save(s, vec![edit(&a_file, &promoted, &added)]);
        assert!(good, "{out}");
        let names = parse_site(s.server, &promoted).unwrap().domains;
        let removed = edit_aliases(s.server, &promoted, &names, a_host, "remove").unwrap();
        let (good, out) = save(s, vec![edit(&a_file, &removed, &promoted)]);
        assert!(good, "{out}");
        assert!(served("ep-test-a2.test", a));
        assert!(!served(a_host, a), "a removed alias is no longer served");
        let (good, out) = save(s, vec![edit(&a_file, &old, &removed)]);
        assert!(good, "{out}");
        assert!(served(a_host, a));

        // a broken save is refused, rolled back, and the site keeps being served
        let broken = break_config(s, &old);
        let (good, out) = save(s, vec![edit(&a_file, &broken, &old)]);
        assert!(!good && out.contains("validation failed"), "{out}");
        assert_eq!(s.read(&a_file), old, "the previous configuration is back");
        assert!(served(a_host, a));

        // switch off and on
        let toggle = |enable: bool| root(&format!("{}exit 0\n", toggle_script(s.svc, s.server, s.check(), &[format!("{a}{}", s.ext)], enable)), b"");
        let (good, out) = toggle(false);
        assert!(good, "{out}");
        assert!(!served(a_host, a), "a disabled site is not served");
        // editing a disabled site: proved good without ever linking it in, and a bad edit is refused
        let avail = s.available(a);
        let cur = s.read(&avail);
        let logger = "ln() { echo \"ln $*\" >> /tmp/ep-test-ws-calls; command ln \"$@\"; }\n";
        let mut fe = edit(&avail, &add_alias(s.server, &cur, a_host, "ep-test-a3.test").unwrap(), &cur);
        fe.temp_link = Some((avail.clone(), s.enabled(a)));
        let script = format!("{logger}{}", checked_script(std::slice::from_ref(&fe), Some(&s.save_check()), Some(&s.apply())));
        let (good, out) = root(&script, &save_payload(&[fe]));
        assert!(good, "{out}");
        assert!(s.read(&avail).contains("ep-test-a3.test"));
        assert!(!ok("cat /tmp/ep-test-ws-calls 2>/dev/null || true").contains("ep-test"), "a disabled site is tested without being linked in");
        assert!(!served("ep-test-a3.test", a), "and stays off");
        let before = s.read(&avail);
        let mut bad = edit(&avail, &break_config(s, &before), &before);
        bad.temp_link = Some((avail.clone(), s.enabled(a)));
        let script = checked_script(std::slice::from_ref(&bad), Some(&s.save_check()), Some(&s.apply()));
        let (good, out) = root(&script, &save_payload(&[bad]));
        assert!(!good && out.contains("validation failed"), "{out}");
        assert_eq!(s.read(&avail), before);
        assert!(ok(&format!("[ ! -e {} ] && echo none", sq(&s.enabled(a)))).contains("none"), "no link is left");
        let (good, out) = toggle(true);
        assert!(good, "{out}");
        assert!(served(a_host, a) && served("ep-test-a3.test", a), "switched back on");

        // delete and restore
        let current = s.read(&a_file);
        let (good, out) = root(&deletion_script(&[(a_file.as_str(), current.as_str())]).unwrap(), b"");
        assert!(good, "{out}");
        assert!(!served(a_host, a), "a deleted site is gone");
        let archive = out.lines().rev().find(|l| l.contains("/.edgepane-site-")).unwrap().trim().trim_end_matches("/config").to_string();
        assert!(ok(&format!("[ -f {}/config ] && echo yes", sq(&archive))).contains("yes"));
        let domains = parse_site(s.server, &current).unwrap().domains;
        let (_, _, test) = deletion_target(&a_file).unwrap();
        let (good, out) = root(&restore_script(&archive, &a_file, &domains, &[], SITE_GLOBS, test, &s.apply(), stage_fn(s.server)), b"");
        assert!(good, "{out}");
        assert!(served(a_host, a), "a restored site is served again");
        assert_eq!(s.read(&a_file), current);
        assert!(ok(&format!("[ ! -e {} ] && echo gone", sq(&archive))).contains("gone"), "the archive is used up");

        // a stopped server saves without being started
        s.stop();
        let old = s.read(&a_file);
        let new = add_alias(s.server, &old, a_host, "ep-test-a4.test").unwrap();
        let (good, out) = save(s, vec![edit(&a_file, &new, &old)]);
        assert!(good && out.contains(NOT_RUNNING), "{out}");
        assert!(s.read(&a_file).contains("ep-test-a4.test"));
        let (_, up) = root(&format!("systemctl is-active -q {} && echo up || echo down", s.svc), b"");
        assert!(up.contains("down"), "the server was left stopped: {up}");
        // and a stopped server does not stop a site from being deleted either
        let current = s.read(&a_file);
        let (good, out) = root(&deletion_script(&[(a_file.as_str(), current.as_str())]).unwrap(), b"");
        assert!(good, "{out}");
    }

    #[test]
    #[ignore = "real nginx and Apache as root; EDGEPANE_TEST_REAL_SERVERS=1"]
    fn real_atomic_save_survives_concurrent_reloads() {
        let Some(_g) = gate() else { return };
        for s in [&NGINX, &APACHE] {
            guarded(s, || {
                let (good, out) = create(s, "ep-test-c", "ep-test-c.test", "static", None, "", |c| c);
                assert!(good, "{out}");
                let f = s.enabled("ep-test-c");
                let one = s.read(&f);
                let two = add_alias(s.server, &one, "ep-test-c.test", "ep-test-c2.test").unwrap();
                let mut setup = String::new();
                for (tag, from, to) in [("ab", &one, &two), ("ba", &two, &one)] {
                    let files = [edit(&f, to, from)];
                    let script = checked_script(&files, Some(&s.save_check()), Some(&s.apply()));
                    setup += &format!(
                        "echo {} | base64 -d > /tmp/ep-test-ws-run/{tag}.sh\necho {} | base64 -d > /tmp/ep-test-ws-run/{tag}.in\n",
                        b64(&script),
                        b64(&String::from_utf8(save_payload(&files)).unwrap())
                    );
                }
                let run = format!(
                    r#"{setup}
( for i in $(seq 1 60); do curl -s -o /dev/null -w '%{{http_code}}\n' -m 8 -H 'Host: ep-test-c.test' http://127.0.0.1:{port}/; done > /tmp/ep-test-ws-run/codes ) &
c=$!
( for i in $(seq 1 25); do systemctl reload {svc} >/dev/null 2>&1; sleep 0.2; done ) &
r=$!
bad=0
for i in 1 2 3 4 5 6; do
  sh /tmp/ep-test-ws-run/ab.sh < /tmp/ep-test-ws-run/ab.in >/tmp/ep-test-ws-run/o1 2>&1 || {{ bad=1; cat /tmp/ep-test-ws-run/o1; }}
  sh /tmp/ep-test-ws-run/ba.sh < /tmp/ep-test-ws-run/ba.in >/tmp/ep-test-ws-run/o2 2>&1 || {{ bad=1; cat /tmp/ep-test-ws-run/o2; }}
done
wait $c $r
echo "saves_failed=$bad"
sort /tmp/ep-test-ws-run/codes | uniq -c
"#,
                    svc = s.svc,
                    port = port()
                );
                let out = ok(&run);
                assert!(out.contains("saves_failed=0"), "{out}");
                let counts: Vec<&str> = out.lines().filter(|l| l.trim_start().chars().next().map_or(false, |c| c.is_ascii_digit())).collect();
                assert!(counts.len() == 1 && counts[0].trim().ends_with("200"), "every request during the saves and reloads was answered: {out}");
                assert_eq!(s.read(&f), one, "the file ends whole");
            });
        }
    }

    #[test]
    #[ignore = "real nginx and Apache as root; EDGEPANE_TEST_REAL_SERVERS=1"]
    fn real_an_untested_file_is_never_put_where_the_server_reads_it() {
        let Some(_g) = gate() else { return };
        for s in [&NGINX, &APACHE] {
            guarded(s, || {
                let name = "ep-test-k";
                let host = "ep-test-k.test";
                let calls = "mv() { echo \"mv $*\" >> /tmp/ep-test-ws-calls; command mv \"$@\"; }\nln() { echo \"ln $*\" >> /tmp/ep-test-ws-calls; command ln \"$@\"; }\n";
                // a configuration the server rejects: refused, and neither moved into place nor linked
                let (good, out) = create(s, name, host, "static", None, calls, |c| break_config(s, &c));
                assert!(!good, "{out}");
                let log = ok("cat /tmp/ep-test-ws-calls 2>/dev/null || true");
                assert!(!log.contains(name), "nothing was moved or linked under the site's name: {log}");
                let listing = ok(&format!("ls -A {d}/sites-enabled {d}/sites-available", d = s.dir));
                assert!(!listing.contains(name), "nothing is left behind: {listing}");
                // a kill (which no trap can catch) while the server is testing the staged file leaves nothing live
                let killer = if s.server == "nginx" {
                    "nginx() { case \"$1\" in -V) command nginx \"$@\" ;; *) kill -9 $$ ;; esac; }\n"
                } else {
                    "apache2ctl() { case \"$1\" in -V) command apache2ctl \"$@\" ;; *) kill -9 $$ ;; esac; }\n"
                };
                let (good, _) = create(s, name, host, "static", None, killer, |c| c);
                assert!(!good, "the script was killed");
                let listing = ok(&format!("ls -A {d}/sites-enabled {d}/sites-available", d = s.dir));
                assert!(!listing.lines().any(|l| l.starts_with(name)), "no file with the site's name exists: {listing}");
                let (good, out) = root(&format!("{} 2>&1", s.check()), b"");
                assert!(good, "the server's configuration is still valid after the kill: {out}");
                s.clean();
                // When the layout cannot be staged, it must still leave both directories unchanged.
                let site = new_site(s.server, name, host, "static", None);
                let dir = format!("{PROJECTS_ROOT}/{name}");
                let conf = on_port(if s.server == "nginx" { nginx_conf(&site, &dir) } else { apache_conf(&site, &dir) });
                let script = create_script(&site, name, &dir, &dir, false).replace("@B64@", &b64(&conf)).replace("\nstage_test() {", "\nstage_test_real() {");
                let (good, out) = root(&format!("stage_test() {{ return 2; }}\n{script}"), b"");
                assert!(!good && out.contains("Could not stage"), "{out}");
                let listing = ok(&format!("ls -A {d}/sites-enabled {d}/sites-available", d = s.dir));
                assert!(!listing.contains(name), "nothing is left behind: {listing}");
            });
        }
    }

    #[test]
    #[ignore = "real nginx and Apache as root; EDGEPANE_TEST_REAL_SERVERS=1"]
    fn real_saving_a_file_the_server_already_reads_is_proved_before_the_swap() {
        let Some(_g) = gate() else { return };
        for s in [&NGINX, &APACHE] {
            guarded(s, || {
                let (name, host) = ("ep-test-o", "ep-test-o.test");
                let (good, out) = create(s, name, host, "static", None, "", |c| c);
                assert!(good, "{out}");
                ok(&format!("systemctl start {}", s.svc));
                let file = s.enabled(name);
                let live = s.read(&file);
                let calls = "mv() { echo \"mv $*\" >> /tmp/ep-test-ws-calls; command mv \"$@\"; }\n";
                let swapped = |log: &str| log.lines().any(|l| l.starts_with("mv") && l.contains("edgepane-new"));
                // a configuration the server rejects: refused before anything is swapped, the file never changes
                let files = vec![edit(&file, &break_config(s, &live), &live)];
                let script = checked_script(&files, Some(&s.save_check()), Some(&s.apply()));
                let (good, out) = root(&format!("{calls}{script}"), &save_payload(&files));
                assert!(!good && out.contains("Configuration validation failed"), "{out}");
                assert!(!out.contains("previous configuration was restored"), "nothing had been swapped, so nothing is restored: {out}");
                let log = ok("cat /tmp/ep-test-ws-calls 2>/dev/null || true");
                assert!(!swapped(&log), "the rejected file was never moved into place: {log}");
                assert_eq!(s.read(&file), live);
                // a kill (which no trap can catch) while the server tests the staged copy leaves the file as it was
                let killer = if s.server == "nginx" {
                    "nginx() { case \"$1\" in -V) command nginx \"$@\" ;; *) kill -9 $$ ;; esac; }\n"
                } else {
                    "apache2ctl() { case \"$1\" in -V) command apache2ctl \"$@\" ;; *) kill -9 $$ ;; esac; }\n"
                };
                let changed = live.replacen(host, "ep-test-o2.test", 1);
                let files = vec![edit(&file, &changed, &live)];
                let script = checked_script(&files, Some(&s.save_check()), Some(&s.apply()));
                let (good, _) = root(&format!("{calls}{killer}{script}"), &save_payload(&files));
                assert!(!good, "the script was killed");
                assert_eq!(s.read(&file), live, "the live file is untouched after the kill");
                // a kill cannot clean up after itself: what it leaves is hidden from the server's include patterns
                ok(&format!("rm -f {d}/.edgepane-stage.* {d}/sites-available/.ep-test-o*.edgepane-*; true", d = s.dir));
                // a good change goes through, and the staged test did not leave anything behind
                let files = vec![edit(&file, &changed, &live)];
                let (good, out) = save(s, files);
                assert!(good, "{out}");
                assert_eq!(s.read(&file), changed);
                let stray = ok(&format!("ls -A {d} {d}/sites-available | grep -c edgepane-stage || true", d = s.dir));
                assert_eq!(stray.trim(), "0", "no staging file is left behind");
                // when the layout cannot be staged it falls back to testing after the swap, and still restores on a failure
                let current = s.read(&file);
                let back = current.replacen("ep-test-o2.test", host, 1);
                let nostage = "stage_over() { return 2; }\n";
                let files = vec![edit(&file, &break_config(s, &current), &current)];
                let script = checked_script(&files, Some(&s.save_check()), Some(&s.apply())).replace("\nstage_over() {", "\nstage_over_real() {");
                let (good, out) = root(&format!("{nostage}{script}"), &save_payload(&files));
                assert!(!good && out.contains("previous configuration was restored"), "{out}");
                assert_eq!(s.read(&file), current);
                let files = vec![edit(&file, &back, &current)];
                let script = checked_script(&files, Some(&s.save_check()), Some(&s.apply())).replace("\nstage_over() {", "\nstage_over_real() {");
                let (good, out) = root(&format!("{nostage}{script}"), &save_payload(&files));
                assert!(good, "{out}");
                assert_eq!(s.read(&file), back);
            });
        }
    }

    #[test]
    #[ignore = "real nginx and Apache as root; EDGEPANE_TEST_REAL_SERVERS=1"]
    fn real_a_site_pointed_at_its_current_link_follows_each_switch() {
        let Some(_g) = gate() else { return };
        for s in [&NGINX, &APACHE] {
            guarded(s, || {
                let (name, host) = ("ep-test-cur", "ep-test-cur.test");
                let base = "/var/www/edgepane/ep-test-cur-releases";
                // two releases and a `current` link on the first, the way the runner leaves them; the site is created the
                // ordinary way, reading its own folder
                let pre = format!(
                    "mkdir -p {base}/r1 {base}/r2 {base}/.done\necho '<h1>release-one</h1>' > {base}/r1/index.html\necho '<h1>release-two</h1>' > {base}/r2/index.html\nln -sfn r1 {base}/current\nchmod -R a+rX /var/www/edgepane"
                );
                let (good, out) = create(s, name, host, "static", None, &pre, |c| c);
                assert!(good, "{out}");
                ok(&format!("systemctl start {}", s.svc));
                assert!(served(host, name), "it serves its own folder first");

                // point it at the link, through the same save the app uses
                let file = s.enabled(name);
                let live = s.read(&file);
                let own = format!("/var/www/edgepane/{name}");
                let link = format!("{base}/current");
                let moved = retarget_paths(&live, &own, &link).expect("the configuration names its folder");
                assert!(moved.contains(&link) && !moved.contains(&format!("{own}/")) && !moved.contains(&format!("{own};")), "{moved}");
                let (good, out) = save(s, vec![edit(&file, &moved, &live)]);
                assert!(good, "{out}");
                let (code, body) = get(host, None, false);
                assert!(code == 200 && body.contains("release-one"), "served through the link: {code} {body}");

                // a switch is picked up by the very next request, with no reload
                ok(&format!("ln -sfn r2 {base}/current.new && mv -Tf {base}/current.new {base}/current"));
                let (code, body) = get(host, None, false);
                assert!(code == 200 && body.contains("release-two"), "after the switch: {code} {body}");
                ok(&format!("ln -sfn r1 {base}/current.new && mv -Tf {base}/current.new {base}/current"));
                let (code, body) = get(host, None, false);
                assert!(code == 200 && body.contains("release-one"), "and back: {code} {body}");

                // a request in flight while the link flips never sees a missing file
                let hammer = format!(
                    "n=0; bad=0; while [ $n -lt 200 ]; do n=$((n+1)); c=$(curl -s -o /dev/null -w '%{{http_code}}' -m 5 -H 'Host: {host}' http://127.0.0.1:{p}/); [ \"$c\" = 200 ] || bad=$((bad+1)); done; echo bad=$bad",
                    p = port()
                );
                let flip = format!("i=0; while [ $i -lt 100 ]; do i=$((i+1)); t=r1; [ $((i%2)) = 0 ] && t=r2; ln -sfn $t {base}/current.new && mv -Tf {base}/current.new {base}/current; done");
                let out = ok(&format!("( {flip} ) & {hammer}; wait"));
                assert!(out.contains("bad=0"), "no request failed while the link was switched: {out}");

                // and back to its own folder
                let now = s.read(&file);
                let back = retarget_paths(&now, &link, &own).unwrap();
                let (good, out) = save(s, vec![edit(&file, &back, &now)]);
                assert!(good, "{out}");
                assert!(served(host, name));
                ok(&format!("rm -rf {base}"));
            });
        }
    }

    #[test]
    #[ignore = "real nginx and Apache as root; EDGEPANE_TEST_REAL_SERVERS=1"]
    fn real_an_archived_site_is_not_restored_over_a_conflicting_domain_and_comes_back_once_it_is_cleared() {
        let Some(_g) = gate() else { return };
        for s in [&NGINX, &APACHE] {
            guarded(s, || {
                let (name, host) = ("ep-test-ar", "ep-test-ar.test");
                let (good, out) = create(s, name, host, "static", None, "", |c| c);
                assert!(good, "{out}");
                // application data the restore must never touch
                ok(&format!("echo precious > /var/www/edgepane/{name}/data.txt; chmod a+r /var/www/edgepane/{name}/data.txt"));
                ok(&format!("systemctl start {}", s.svc));
                assert!(served(host, name));
                let file = s.enabled(name);
                let original = s.read(&file);
                let (good, out) = root(&deletion_script(&[(file.as_str(), original.as_str())]).unwrap(), b"");
                assert!(good, "{out}");
                assert!(!served(host, name), "the site is off");
                let archives = ok("for a in /etc/nginx/.edgepane-site-* /etc/apache2/.edgepane-site-*; do [ -d \"$a\" ] && grep -q ep-test-ar \"$a/original\" && echo \"$a $(cat \"$a/original\")\"; done; true");
                let line = archives.lines().next().expect("the deleted site was archived").to_string();
                let (archive, orig) = line.split_once(' ').unwrap();
                let (_, _, test) = deletion_target(&file).unwrap();
                let restore = || root(&restore_script(archive, orig, &[host.to_string()], &[], SITE_GLOBS, test, &s.apply(), stage_fn(s.server)), b"");

                // somebody else now answers for the same address: the restore is refused and changes nothing
                let (good, out) = create(s, "ep-test-ar-other", host, "static", None, "", |c| c);
                assert!(good, "{out}");
                let other_file = s.enabled("ep-test-ar-other");
                let other = s.read(&other_file);
                let (good, out) = restore();
                assert!(!good && out.contains(&format!("The address {host} is now used by")), "{out}");
                assert!(ok(&format!("[ -e '{file}' ] && echo there || echo gone")).contains("gone"), "nothing was put back");
                assert!(ok(&format!("[ -d '{archive}' ] && echo kept")).contains("kept"), "the archive is still there to retry");
                assert_eq!(s.read(&other_file), other, "the other site is untouched");
                assert_eq!(ok(&format!("cat /var/www/edgepane/{name}/data.txt")).trim(), "precious");

                // the conflict is cleared (the other site is removed) and the same restore now works
                let (good, out) = root(&deletion_script(&[(other_file.as_str(), other.as_str())]).unwrap(), b"");
                assert!(good, "{out}");
                let (good, out) = restore();
                assert!(good, "{out}");
                assert_eq!(s.read(&file), original, "the original configuration is back, byte for byte");
                assert!(served(host, name), "and it serves again");
                assert_eq!(ok(&format!("cat /var/www/edgepane/{name}/data.txt")).trim(), "precious", "application data unchanged");
                assert!(ok(&format!("[ -d '{archive}' ] && echo kept || echo cleared")).contains("cleared"), "the archive is consumed by a good restore");
            });
        }
    }

    #[test]
    #[ignore = "real nginx and Apache as root; EDGEPANE_TEST_REAL_SERVERS=1"]
    fn real_a_two_file_certbot_style_site_is_deleted_and_restored_together() {
        let Some(_g) = gate() else { return };
        for s in [&NGINX, &APACHE] {
            guarded(s, || pair_steps(s));
        }
    }

    fn pair_steps(s: &Srv) {
        let host = "ep-test-le.test";
        let (n80, n443) = ("ep-test-le", "ep-test-le-le-ssl");
        let tls = tls_port();
        let p = port();
        let (c80, c443) = if s.server == "nginx" {
            (
                format!("server {{\n    listen {p};\n    server_name {host};\n    return 301 https://$host$request_uri;\n}}\n"),
                format!("server {{\n    listen {tls} ssl;\n    server_name {host};\n    root /var/www/edgepane/ep-test-le;\n    ssl_certificate /etc/ssl/certs/ssl-cert-snakeoil.pem;\n    ssl_certificate_key /etc/ssl/private/ssl-cert-snakeoil.key;\n    # managed by Certbot\n    location / {{ try_files $uri $uri/index.html =404; }}\n}}\n"),
            )
        } else {
            (
                format!("<VirtualHost *:{p}>\n    ServerName {host}\n    Redirect permanent / https://{host}/\n</VirtualHost>\n"),
                format!("<VirtualHost *:{tls}>\n    ServerName {host}\n    DocumentRoot /var/www/edgepane/ep-test-le\n    <Directory /var/www/edgepane/ep-test-le>\n        Require all granted\n    </Directory>\n    SSLEngine on\n    SSLCertificateFile /etc/ssl/certs/ssl-cert-snakeoil.pem\n    SSLCertificateKeyFile /etc/ssl/private/ssl-cert-snakeoil.key\n    # managed by Certbot\n</VirtualHost>\n"),
            )
        };
        let mut setup = String::from("mkdir -p /var/www/edgepane/ep-test-le\necho '<h1>Your site is live</h1>' > /var/www/edgepane/ep-test-le/index.html\nchmod a+rX /var/www/edgepane /var/www/edgepane/ep-test-le\n");
        if s.server == "apache" {
            setup += "a2enmod ssl >/dev/null 2>&1\n";
        }
        ok(&setup);
        for (name, text) in [(n80, &c80), (n443, &c443)] {
            ok(&format!("echo {} | base64 -d > {a}\nln -s {a} {e}", b64(text), a = sq(&s.available(name)), e = sq(&s.enabled(name))));
        }
        // both files pass the server's own test, and the pair is read as one website
        let (good, out) = root(&format!("{} 2>&1", s.check()), b"");
        assert!(good, "{out}");
        let (p80, p443) = (parse_site(s.server, &c80).unwrap(), parse_site(s.server, &c443).unwrap());
        assert_eq!(p80.domains, p443.domains);
        ok(&format!("systemctl start {}", s.svc));
        let (code, resp) = get(host, None, false);
        assert_eq!(code, 301, "{resp}");
        let (code, resp) = get(host, None, true);
        assert_eq!(code, 200, "{resp}");
        // retire both as one website, then bring both back
        let (f80, f443) = (s.enabled(n80), s.enabled(n443));
        let (t80, t443) = (s.read(&f80), s.read(&f443));
        let (good, out) = root(&deletion_script(&[(f80.as_str(), t80.as_str()), (f443.as_str(), t443.as_str())]).unwrap(), b"");
        assert!(good, "{out}");
        assert_ne!(get(host, None, true).0, 200, "the whole website is off");
        let archives = ok("for a in /etc/nginx/.edgepane-site-* /etc/apache2/.edgepane-site-*; do [ -d \"$a\" ] && grep -q ep-test \"$a/original\" && echo \"$a $(cat \"$a/original\") $(cat \"$a/group\")\"; done; true");
        let lines: Vec<Vec<&str>> = archives.lines().map(|l| l.split_whitespace().collect()).filter(|p: &Vec<&str>| p.len() == 3).collect();
        assert_eq!(lines.len(), 2, "{archives}");
        assert_eq!(lines[0][2], lines[1][2], "one group");
        let (_, _, test) = deletion_target(&f80).unwrap();
        for l in &lines {
            let exempt: Vec<String> = lines.iter().filter(|o| o[1] != l[1]).map(|o| o[1].to_string()).collect();
            let (good, out) = root(&restore_script(l[0], l[1], &[host.to_string()], &exempt, SITE_GLOBS, test, &s.apply(), stage_fn(s.server)), b"");
            assert!(good, "{out}");
        }
        assert_eq!(get(host, None, false).0, 301);
        assert_eq!(get(host, None, true).0, 200, "the restored pair serves HTTPS again");
        assert_eq!(s.read(&f80), t80);
        assert_eq!(s.read(&f443), t443);
    }

    /// Every generated route (static, PHP, proxy; add, promote and remove an alias; plain and free address with the
    /// access block) passes the real server's own test. Needs only the binaries (no root, no ports), finds Apache as
    /// `apache2` or `httpd` and its modules under Debian or Red Hat paths, so it runs on Ubuntu and Rocky alike; on
    /// Windows it goes through WSL.
    #[test]
    #[ignore = "requires nginx and Apache (apache2 or httpd) binaries, run explicitly in CI"]
    fn generated_website_routes_pass_server_validation() {
        if cfg!(not(any(target_os = "linux", windows))) {
            return;
        }
        let mut routes: Vec<(String, String, String)> = Vec::new();
        for server in ["nginx", "apache"] {
            for kind in ["static", "php", "proxy"] {
                for (free, allow) in [(false, None), (true, Some("198.51.100.4"))] {
                    let domain = if free { "shop.203-0-113-7.sslip.io" } else { "shop.test" };
                    let site = new_site(server, "shop", domain, kind, allow);
                    let original = if server == "nginx" { nginx_conf(&site, "/var/www/ep-test-routes") } else { apache_conf(&site, "/var/www/ep-test-routes") }.replace("__SOCK__", "/run/php/test.sock");
                    let added = add_alias(server, &original, domain, "other.test").unwrap();
                    let names = parse_site(server, &added).unwrap().domains;
                    let promoted = edit_aliases(server, &added, &names, "other.test", "primary").unwrap();
                    let names = parse_site(server, &promoted).unwrap().domains;
                    let removed = edit_aliases(server, &promoted, &names, domain, "remove").unwrap();
                    assert_eq!(parse_site(server, &removed).unwrap().domains, ["other.test"]);
                    for (step, route) in [("original", original), ("added", added), ("promoted", promoted), ("removed", removed)] {
                        routes.push((server.into(), format!("{server}-{kind}-{}-{step}", if free { "free" } else { "plain" }), route));
                    }
                }
            }
        }
        let mut script = String::from(
            r##"W=$(mktemp -d /tmp/ep-test-routes.XXXXXX)
bad=0
NG=$(command -v nginx || { [ -x /usr/sbin/nginx ] && echo /usr/sbin/nginx; } || true)
AP=$(command -v apache2 || command -v httpd || { [ -x /usr/sbin/apache2 ] && echo /usr/sbin/apache2; } || { [ -x /usr/sbin/httpd ] && echo /usr/sbin/httpd; } || true)
MODS=
for d in /usr/lib/apache2/modules /usr/lib64/httpd/modules /usr/lib/httpd/modules /usr/libexec/apache2; do [ -d "$d" ] && { MODS=$d; break; }; done
[ -n "$NG" ] && [ -n "$AP" ] && [ -n "$MODS" ] || { echo "missing nginx, apache2/httpd or the Apache modules directory"; exit 3; }
FP=/etc/nginx/fastcgi_params; [ -f "$FP" ] || FP=/dev/null
cp "$FP" "$W/fastcgi_params" 2>/dev/null || true
for m in mpm_event authz_core authz_host proxy proxy_http proxy_fcgi headers unixd log_config; do
  [ -f "$MODS/mod_$m.so" ] && printf 'LoadModule %s_module %s/mod_%s.so\n' "$m" "$MODS" "$m"
done > "$W/modules.conf"
"##,
        );
        for (i, (server, label, route)) in routes.iter().enumerate() {
            script += &format!("echo {} | base64 -d > \"$W/r{i}.conf\"\n", b64(route));
            script += &if server == "nginx" {
                format!(
                    "{{ printf 'pid %s/pid;\\nerror_log stderr;\\nevents {{}}\\nhttp {{ access_log off;\\n' \"$W\"; for k in client_body proxy fastcgi uwsgi scgi; do printf '%s_temp_path %s/%s;\\n' \"$k\" \"$W\" \"$k\"; done; cat \"$W/r{i}.conf\"; printf '}}\\n'; }} > \"$W/n{i}.conf\"\n\"$NG\" -t -e stderr -p \"$W\" -c \"$W/n{i}.conf\" >\"$W/o{i}\" 2>&1 && echo 'ok {label}' || {{ bad=1; echo 'FAIL {label}'; cat \"$W/o{i}\"; cat \"$W/r{i}.conf\"; }}\n"
                )
            } else {
                format!(
                    "{{ printf 'ServerRoot %s\\nErrorLog %s/error.log\\nServerName localhost\\n' \"$W\" \"$W\"; cat \"$W/modules.conf\" \"$W/r{i}.conf\"; }} > \"$W/a{i}.conf\"\n\"$AP\" -t -f \"$W/a{i}.conf\" >\"$W/o{i}\" 2>&1 && echo 'ok {label}' || {{ bad=1; echo 'FAIL {label}'; cat \"$W/o{i}\"; cat \"$W/r{i}.conf\"; }}\n"
                )
            };
        }
        script += "rm -rf \"$W\"\n[ \"$bad\" = 0 ]\n";
        let (good, out) = exec(&script, b"", false);
        assert!(good, "{out}");
        assert_eq!(out.lines().filter(|l| l.starts_with("ok ")).count(), routes.len(), "{out}");
    }
}

#[cfg(test)]
mod staging_order_tests {
    use super::*;

    fn before(script: &str, first: &str, second: &str) {
        let (a, b) = (script.find(first).unwrap_or_else(|| panic!("missing {first}")), script.find(second).unwrap_or_else(|| panic!("missing {second}")));
        assert!(a < b, "{first} must come before {second}");
    }

    fn new_site(server: &str) -> NewSite {
        serde_json::from_value(serde_json::json!({ "server": server, "name": "shop", "domain": "shop.test", "kind": "static" })).unwrap()
    }

    #[test]
    fn a_new_site_is_tested_while_still_a_dotfile_and_only_then_put_in_place() {
        for server in ["nginx", "apache"] {
            let s = create_script(&new_site(server), "shop", "/var/www/edgepane/shop", "/var/www/edgepane/shop", false);
            if super::configs::shell_test::have_sh() {
                super::configs::shell_test::parses(&s);
            }
            before(&s, "stage_test \"$T\"", "mv -- \"$T\" \"$C\"");
            before(&s, "mv -- \"$T\" \"$C\"", "reloaded=1");
        }
    }

    #[test]
    fn switching_a_site_on_tests_it_before_the_link_is_made() {
        for (service, server, check) in [("nginx", "nginx", "nginx -t"), ("apache2", "apache", "apache2ctl configtest")] {
            let s = toggle_script(service, server, check, &["shop".to_string()], true);
            before(&s, "stage_test \"$@\"", "ln -s --");
            let off = toggle_script(service, server, check, &["shop".to_string()], false);
            assert!(!off.contains("stage_test \"$@\""), "switching off has nothing new to test");
        }
    }

    #[test]
    fn restoring_a_site_tests_the_archive_before_it_is_linked_back() {
        let s = restore_script("/etc/nginx/.edgepane-site-AAAAAAAA", "/etc/nginx/sites-enabled/shop", &["shop.test".into()], &[], SITE_GLOBS, "nginx -t", &web_apply("nginx", false), super::configs::stage_fn("nginx"));
        before(&s, "stage_test \"$d/config\"", "ln -- \"$d/config\" \"$target\"");
    }
}
