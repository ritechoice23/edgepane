use super::*;

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    deployment_id: Option<String>,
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
    pub(super) upstream: Option<String>,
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

pub(super) fn parse_site(server: &str, text: &str) -> Option<Site> {
    let mut s = Site { server: server.into(), ..Default::default() };
    s.deployment_id = text.lines().find_map(|line| line.trim().strip_prefix("# edgepane-deployment: ")
        .filter(|id| crate::sitedeploy::valid_site_id(id)).map(str::to_owned));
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
                Some("access_log") => add_site_log(&mut s, l, "Access log"),
                Some("error_log") => add_site_log(&mut s, l, "Error log"),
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
                Some("customlog") => add_site_log(&mut s, l, "Access log"),
                Some("errorlog") => add_site_log(&mut s, l, "Error log"),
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
    let out = c.run_ok(script, false).await?;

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
            s.access = access_of(&text);
            sites.push(s);
        }
    }
    Ok(Sites { servers, tools, sites })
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

fn deletion_script(file: &str, content: &str) -> Res<String> {
    let (_, service, test) = deletion_target(file)?;
    let header = format!("set -eu\nf={}\nexpected={}\nservice={}\ncheck() {{ {}; }}\n", sq(file), sq(&b64(content)), service, test);
    Ok(header + r#"
fail() { echo "$1" >&2; exit 1; }
config=$f
link=
active=yes
case "$f" in
  */sites-enabled/*)
    available="${f%/*/*}/sites-available/${f##*/}"
    if [ -L "$f" ]; then
      [ "$(readlink -f -- "$f")" = "$available" ] || fail "This site uses a shared or custom link. Review its configuration first."
      link=$f
      config=$available
    elif [ -e "$available" ]; then
      fail "Two separate configurations have this name. Review them first."
    fi ;;
  */sites-available/*)
    active=no
    enabled="${f%/*/*}/sites-enabled/${f##*/}"
    if [ -e "$enabled" ] || [ -L "$enabled" ]; then fail "Website status changed. Refresh and retry."; fi ;;
esac
[ -f "$config" ] && [ ! -L "$config" ] || fail "Expected a regular website configuration."
[ "$(base64 < "$config" | tr -d '\n')" = "$expected" ] || fail "Configuration changed. Refresh and retry."
for other in "${config%/*/*}"/sites-enabled/* "${config%/*/*}"/conf.d/*.conf; do
  [ "$other" = "$f" ] && continue
  if [ "$other" -ef "$config" ]; then fail "Another website uses this configuration."; fi
done
umask 077
backup=$(mktemp -d "/etc/$service/.edgepane-site-XXXXXXXX")
printf '%s\n' "$f" > "$backup/original"
restore() {
  trap - EXIT HUP INT TERM
  if [ -f "$backup/config" ]; then mv -- "$backup/config" "$config"; fi
  if [ -L "$backup/link" ]; then mv -- "$backup/link" "$link"; fi
  echo "Deletion failed. Configuration restored." >&2
}
trap restore EXIT
trap 'exit 1' HUP INT TERM
if [ -n "$link" ]; then mv -- "$link" "$backup/link"; fi
mv -- "$config" "$backup/config"
if [ "$active" = yes ]; then
  check >&2
  systemctl reload "$service"
fi
trap - EXIT HUP INT TERM
echo "$backup/config"
"#)
}

fn add_alias(server: &str, content: &str, primary: &str, domain: &str) -> Res<String> {
    if !valid_domain(domain) || domain.split('.').enumerate().any(|(i, label)| {
        !(i == 0 && label == "*" && domain.contains('.')) &&
        (label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') ||
         !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    }) {
        return Err("Enter a valid domain name.".into());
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

/// Rewrite only simple host lists shared by every listener. Preserve other directives and comments.
fn edit_aliases(server: &str, content: &str, names: &[String], target: &str, action: &str) -> Res<String> {
    let mut next = names.to_vec();
    if !next.iter().all(|d| valid_domain(d)) { return Err("Use the editor for custom host patterns.".into()); }
    let pos = next.iter().position(|d| d == target).ok_or("Domain no longer present")?;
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

#[tauri::command]
pub async fn site_add_domain(state: State<'_, AppState>, id: String, file: String, primary: String, domain: String, action: Option<String>) -> Res<ApplyResult> {
    let (server, service, _) = deletion_target(&file)?;
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let scan = sites_list(state.clone(), id.clone()).await?;
    let site = scan.sites.iter().find(|s| s.file == file).ok_or("Site changed. Refresh and try again.")?;
    if site.domains.first() != Some(&primary) {
        return Err("Primary address changed. Refresh and try again.".into());
    }
    let action = action.as_deref().unwrap_or("add");
    if action == "add" && scan.sites.iter().any(|s| s.domains.iter().any(|d| d.trim_end_matches('.').eq_ignore_ascii_case(&domain))) {
        return Err("This domain is already configured on this server.".into());
    }
    let c = conn(&state, &id)?;
    if c.acting().is_some() { return Err("Reset the selected account before changing website routing.".into()); }
    let old = read_conf_file(&c, &file).await?;
    let updated = if action == "add" {
        add_alias(server, &old, &primary, &domain)?
    } else {
        edit_aliases(server, &old, &site.domains, &domain, action)?
    };
    let units = if site.enabled { vec![service.to_string()] } else { vec![] };
    state.store.snap_put(&crate::store::meta(&state, &id).key, "file", &file, &old, "before domain change", true);
    let result = super::configs::save_checked(&c, &file, updated, super::configs::check_cmd(server)?, &units, "reload", Some(&old)).await;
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
pub async fn site_delete(state: State<'_, AppState>, id: String, file: String, domains: Vec<String>) -> Res<String> {
    let (server, _, _) = deletion_target(&file)?;
    let c = conn(&state, &id)?;
    let content = read_conf_file(&c, &file).await?;
    let site = parse_site(server, &content).ok_or("This file is no longer a website configuration.")?;
    if site.domains != domains {
        return Err("The website addresses changed. Refresh and review the site.".into());
    }
    let result = c.run_ok(&deletion_script(&file, &content)?, true).await;
    crate::store::audit_for(&state, &id, "user", "websites", "Delete website", &file, result.is_ok(), result.as_deref().unwrap_or("Deletion failed").trim(), None);
    result.map(|path| path.trim().to_string())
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
pub struct ArchivedSite {
    archive: String,
    original: String,
    domains: Vec<String>,
}

fn archive_service(path: &str) -> Res<&'static str> {
    for service in ["nginx", "apache2", "httpd"] {
        if let Some(key) = path.strip_prefix(&format!("/etc/{service}/.edgepane-site-"))
            && key.len() == 8 && key.bytes().all(|b| b.is_ascii_alphanumeric())
        { return Ok(service); }
    }
    Err("Invalid website archive.".into())
}

#[tauri::command]
pub async fn site_archives(state: State<'_, AppState>, id: String) -> Res<Vec<ArchivedSite>> {
    let c = conn(&state, &id)?;
    let output = c.run_ok(r#"for d in /etc/nginx/.edgepane-site-* /etc/apache2/.edgepane-site-* /etc/httpd/.edgepane-site-*; do
  [ -d "$d" ] && [ ! -L "$d" ] && [ -f "$d/config" ] && [ -f "$d/original" ] || continue
  printf '%s|%s|' "$d" "$(cat "$d/original")"
  base64 < "$d/config" | tr -d '\n'
  echo
done"#, true).await?;
    Ok(output.lines().filter_map(|line| {
        let mut fields = line.splitn(3, '|');
        let archive = fields.next()?;
        let original = fields.next()?;
        let (server, service, _) = deletion_target(original).ok()?;
        if archive_service(archive).ok()? != service { return None; }
        let raw = base64::engine::general_purpose::STANDARD.decode(fields.next()?).ok()?;
        let site = parse_site(server, std::str::from_utf8(&raw).ok()?)?;
        Some(ArchivedSite { archive: archive.into(), original: original.into(), domains: site.domains })
    }).collect())
}

#[tauri::command]
pub async fn site_restore(state: State<'_, AppState>, id: String, archive: String) -> Res<()> {
    let service = archive_service(&archive)?;
    let entry = site_archives(state.clone(), id.clone()).await?.into_iter()
        .find(|a| a.archive == archive).ok_or("Archive unavailable. Refresh and try again.")?;
    let (_, _, test) = deletion_target(&entry.original)?;
    let sites = sites_list(state.clone(), id.clone()).await?;
    if sites.sites.iter().any(|s| s.domains.iter().any(|d| entry.domains.iter().any(|v| v.eq_ignore_ascii_case(d)))) {
        return Err("One of the archived domains is now in use.".into());
    }
    let c = conn(&state, &id)?;
    let header = format!("set -eu\nd={}\nf={}\nservice={service}\ncheck() {{ {test}; }}\n", sq(&archive), sq(&entry.original));
    let result = c.run_ok(&(header + r#"
[ ! -L "$d" ] && [ ! -L "$d/config" ] && [ "$(cat "$d/original")" = "$f" ] || exit 1
target=$f
link=
if [ -L "$d/link" ]; then
  case "$f" in */sites-enabled/*) target="${f%/*/*}/sites-available/${f##*/}"; link=$f ;; *) exit 1 ;; esac
fi
for path in "$target" "$f"; do
  if [ -e "$path" ] || [ -L "$path" ]; then echo 'A configuration already exists at this location.' >&2; exit 1; fi
done
ln -- "$d/config" "$target"
undo() {
  if [ -n "$link" ] && [ -L "$link" ] && [ "$(readlink "$link")" = "$target" ]; then unlink "$link"; fi
  if [ "$target" -ef "$d/config" ]; then unlink "$target"; fi
}
trap undo EXIT
trap 'exit 1' HUP INT TERM
if [ -n "$link" ]; then ln -s -- "$target" "$link"; fi
case "$f" in */sites-available/*) ;; *) check >&2; systemctl reload "$service" ;; esac
trap - EXIT HUP INT TERM
rm -f -- "$d/config" "$d/original" "$d/link"
rmdir "$d" || true
"#), true).await;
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

#[tauri::command]
pub async fn site_toggle(state: State<'_, AppState>, id: String, server: String, name: String, enable: bool) -> Res<String> {
    if !safe_name(&name) || name.contains('/') {
        return Err("Invalid site name".into());
    }
    let n = sq(&name);
    let (service, check) = match server.as_str() {
        "nginx" => ("nginx", "nginx -t"),
        "apache" => ("apache2", "apache2ctl configtest"),
        _ => return Err("Unsupported web server".into()),
    };
    let script = format!(r#"set -eu
a=/etc/{service}/sites-available/{n}
e=/etc/{service}/sites-enabled/{n}
[ -f "$a" ] || {{ echo 'No available configuration.' >&2; exit 1; }}
if [ {enable} = true ]; then
  ln -s "$a" "$e"
  trap 'unlink "$e"' EXIT
else
  [ -L "$e" ] && [ "$(readlink -f "$e")" = "$a" ] || {{ echo 'Review the custom configuration link first.' >&2; exit 1; }}
  original=$(readlink "$e")
  unlink "$e"
  trap 'ln -s -- "$original" "$e"' EXIT
fi
{check}
systemctl reload {service}
trap - EXIT
"#);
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
    for line in content.split_inclusive('\n') {
        match line.trim() {
            ACCESS_BEGIN if !skipping => skipping = true,
            ACCESS_END if skipping => skipping = false,
            ACCESS_BEGIN | ACCESS_END => return Err(broken.into()),
            _ if skipping => {}
            _ => kept.push_str(line),
        }
    }
    if skipping {
        return Err(broken.into());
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
    let (server, service, _) = deletion_target(&file)?;
    let ip = match ip.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => Some(client_ip(v)?),
        None => None,
    };
    let scan = sites_list(state.clone(), id.clone()).await?;
    let site = scan.sites.iter().find(|s| s.file == file).ok_or("Site changed. Refresh and try again.")?;
    if site.domains.first() != Some(&primary) {
        return Err("Primary address changed. Refresh and try again.".into());
    }
    let c = conn(&state, &id)?;
    if c.acting().is_some() {
        return Err("Reset the selected account before changing website access.".into());
    }
    let old = read_conf_file(&c, &file).await?;
    let updated = apply_access(server, &old, ip.as_deref())?;
    let units = if site.enabled { vec![service.to_string()] } else { vec![] };
    state.store.snap_put(&crate::store::meta(&state, &id).key, "file", &file, &old, "before access change", true);
    let result = super::configs::save_checked(&c, &file, updated, super::configs::check_cmd(server)?, &units, "reload", Some(&old)).await;
    crate::store::audit_for(&state, &id, "user", "websites", "Website access changed", &file, result.is_ok(), ip.as_deref().unwrap_or("anyone"), None);
    result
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
    let existing = match site.root.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        None => None,
        Some(_) if site.kind == "proxy" => return Err("A site that forwards to a port has no folder of its own".into()),
        Some(_) if site.app.is_some() || !repo.is_empty() => return Err("A folder that is already on the server cannot be cloned again".into()),
        Some(r) => Some(existing_root(r)?),
    };
    let c = conn(&state, &id)?;

    let dir = existing.clone().unwrap_or_else(|| format!("{PROJECTS_ROOT}/{name}"));
    let root = if sub.is_empty() { dir.clone() } else { format!("{dir}/{sub}") };
    let allow_ip = match site.allow_ip.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => Some(client_ip(v)?),
        None => None,
    };
    let site = NewSite { domain: site.domain.trim().trim_end_matches('.').to_ascii_lowercase(), allow_ip, ..site };
    if site.domain.is_empty() || site.kind == "proxy" && site.port.unwrap_or(0) == 0 {
        return Err("Check the domain and application port.".into());
    }
    let mut conf = if site.server == "nginx" { nginx_conf(&site, &root) } else { apache_conf(&site, &root) };
    if let Some(deployment) = &site.deployment_id {
        if !crate::sitedeploy::valid_site_id(deployment) { return Err("Invalid deployment reference".into()); }
        let deployments = crate::sitedeploy::deploy_status(state.clone(), id.clone()).await?;
        let spec = deployments.iter().find(|d| &d.id == deployment).and_then(|d| d.spec.as_ref()).ok_or("Deployment unavailable. Refresh before connecting.")?;
        let folder = std::path::PathBuf::from(crate::sitedeploy::work_dir(spec)).join(&spec.publish_dir);
        let matches = match spec.serve.as_str() {
            "process" | "container" => site.kind == "proxy" && site.port.is_some() && spec.port == site.port,
            "static" => site.kind == "static" && folder == std::path::PathBuf::from(&root),
            "php-fpm" => site.kind == "php" && folder == std::path::PathBuf::from(&root),
            _ => false,
        };
        if !matches { return Err("Deployment routing changed. Refresh before connecting.".into()); }
        conf = format!("# edgepane-deployment: {deployment}\n{conf}");
    }

    let scan = sites_list(state.clone(), id.clone()).await?;
    if scan.sites.iter().any(|s| s.domains.iter().any(|d| d.trim_end_matches('.').eq_ignore_ascii_case(site.domain.trim_end_matches('.')))) {
        return Err("That domain is already configured on this server.".into());
    }
    let mut s = String::from("set -e\n");
    s += &format!("D={}\n", sq(&dir));
    // A plain proxy site has no folder of its own (the app already lives somewhere), so only the others need it empty.
    if existing.is_some() {
        s += "[ -d \"$D\" ] || { echo \"$D does not exist\"; exit 1; }\n";
    } else if site.kind != "proxy" || node_app.is_some() {
        s += "if [ -e \"$D\" ] && [ -n \"$(ls -A \"$D\" 2>/dev/null)\" ]; then echo \"$D already exists and is not empty\"; exit 1; fi\n";
        s += &format!("mkdir -p {PROJECTS_ROOT}\n");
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
    } else if site.kind != "proxy" && existing.is_none() {
        if repo.is_empty() {
            s += &format!(
                "echo 'Creating site folder...'; mkdir -p \"$D\"; printf '<!doctype html><title>{name}</title><h1>{name}</h1><p>Your site is live.</p>' > \"$D/index.html\"\n"
            );
        } else {
            s += &format!("echo 'Cloning repository...'; {}\n", deploy::clone_cmd(&repo, &branch, "\"$D\""));
        }
        s += "U=$(ps -eo user:20,args | awk '/(nginx: worker|apache2|httpd)/ && $1!=\"root\" {print $1; exit}'); [ -n \"$U\" ] && chown -R \"$U\" \"$D\" || true\n";
    }
    if existing.is_some() && site.kind != "proxy" {
        s += &format!("test -d {} || {{ echo 'Publish folder missing. Build the project first.'; exit 1; }}\n", sq(&root));
    }
    if site.kind == "php" {
        s += "SOCK=$(ls /run/php/php*-fpm.sock 2>/dev/null | sort -V | tail -1); [ -z \"$SOCK\" ] && SOCK=/run/php-fpm/www.sock\n";
        s += "[ -S \"$SOCK\" ] || { echo 'PHP-FPM socket not found. Install PHP (Packages) first.'; exit 1; }\n";
    }
    s += &locate.replace("NAME", &name);
    s += "[ -e \"$C\" ] && { echo \"$C already exists\"; exit 1; }\n";
    s += r#"
[ ! -L "$C" ] || exit 1
case "$C" in
  */sites-available/*)
    enabled="${C%/*/*}/sites-enabled/${C##*/}"
    if [ -e "$enabled" ] || [ -L "$enabled" ]; then echo 'An enabled configuration already exists.'; exit 1; fi ;;
  *) enabled= ;;
esac
undo_create() {
  if [ -n "$enabled" ] && [ -L "$enabled" ] && [ "$(readlink -f "$enabled")" = "$C" ]; then unlink "$enabled"; fi
  rm -f -- "$C"
}
trap undo_create EXIT
"#;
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
        if is_free_name(&site.domain) {
            s += "a2enmod headers >/dev/null 2>&1 || true\n";
        }
        if site.kind == "php" {
            s += "a2enmod proxy proxy_fcgi >/dev/null 2>&1 || true\n";
        }
        s += &format!("[ \"$L\" = 1 ] && a2ensite {name}.conf >/dev/null\n");
        s += "(apache2ctl configtest || apachectl configtest) 2>&1\n";
        s += "systemctl reload apache2 2>/dev/null || systemctl reload httpd 2>/dev/null || systemctl start apache2 2>/dev/null || systemctl start httpd\n";
    }
    s += "trap - EXIT\n";
    s += &format!("echo; echo 'Done. {} is configured at {}'\n", name, site.domain);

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
