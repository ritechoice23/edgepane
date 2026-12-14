use super::*;

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Site {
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
    /// serve a folder that is already on the server (code fetched by a deploy) instead of creating or cloning one
    root: Option<String>,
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
    let existing = match site.root.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        None => None,
        Some(_) if site.kind == "proxy" => return Err("A site that forwards to a port has no folder of its own".into()),
        Some(_) if site.app.is_some() || !repo.is_empty() => return Err("A folder that is already on the server cannot be cloned again".into()),
        Some(r) => Some(existing_root(r)?),
    };
    let c = conn(&state, &id)?;

    let dir = existing.clone().unwrap_or_else(|| format!("{PROJECTS_ROOT}/{name}"));
    let root = if sub.is_empty() { dir.clone() } else { format!("{dir}/{sub}") };
    let site = NewSite { domain: site.domain.trim().to_string(), ..site };
    let conf = if site.server == "nginx" { nginx_conf(&site, &root) } else { apache_conf(&site, &root) };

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
