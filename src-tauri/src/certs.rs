//! SSL / TLS certificates: find what is already on the server, renew and remove
//! Let's Encrypt certificates, and put HTTPS on a website (Let's Encrypt, a
//! certificate you supply, or a self-signed one). Everything is plain SSH exec.
//! Private keys are never read back to this machine.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::commands::{conn, safe_name, AppState, Res};
use crate::manage::{b64, read_conf_file, valid_domain, valid_path};
use crate::ssh::sq;

// ---------------------------------------------------------------- discovery

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cert {
    /// Primary certificate file (the full chain when there is one).
    path: String,
    /// Other files that hold the same certificate (cert.pem, the file a site points at...).
    paths: Vec<String>,
    /// Let's Encrypt certificate name (the folder under /etc/letsencrypt/live), when managed by certbot.
    name: Option<String>,
    /// letsencrypt | caddy | acme.sh | self-signed | custom
    kind: String,
    /// How certbot renews it: nginx, apache, webroot, standalone, manual...
    auth: Option<String>,
    subject: String,
    issuer: String,
    domains: Vec<String>,
    not_before: String,
    not_after: String,
    expires: i64,
    days_left: i64,
    self_signed: bool,
    fingerprint: String,
    /// A website's config points at this certificate (so its expiry matters).
    used: bool,
}

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CertScan {
    tools: Vec<String>,
    /// timer | cron | none: whether something renews certificates automatically.
    renewal: String,
    certs: Vec<Cert>,
    /// Certificate files that website configs point at, readable or not.
    used_files: usize,
}

/// Pull the CN out of an openssl name, in both the new ("CN = a.com, O = x") and old ("/CN=a.com/O=x") format.
fn cn_of(name: &str) -> String {
    let n = name.trim();
    let Some(i) = n.find("CN") else { return String::new() };
    let rest = n[i + 2..].trim_start();
    let Some(rest) = rest.strip_prefix('=') else { return String::new() };
    rest.trim_start().split(|c| c == ',' || c == '/').next().unwrap_or("").trim().to_string()
}

fn live_name(path: &str) -> Option<String> {
    let r = path.strip_prefix("/etc/letsencrypt/live/")?;
    r.split('/').next().filter(|s| !s.is_empty()).map(String::from)
}

fn finish(mut c: Cert, now: i64, auths: &[(String, String)]) -> Cert {
    c.self_signed = !c.subject.is_empty() && c.subject == c.issuer;
    if c.domains.is_empty() {
        let cn = cn_of(&c.subject);
        if !cn.is_empty() {
            c.domains.push(cn);
        }
    }
    c.name = live_name(&c.path);
    c.auth = c.name.as_ref().and_then(|n| auths.iter().find(|(a, _)| a == n).map(|(_, v)| v.clone()));
    let iss = c.issuer.to_ascii_lowercase();
    c.kind = if c.name.is_some() || iss.contains("let's encrypt") || iss.contains("letsencrypt") {
        "letsencrypt"
    } else if c.path.contains("/caddy/") {
        "caddy"
    } else if c.path.contains(".acme.sh") {
        "acme.sh"
    } else if c.self_signed {
        "self-signed"
    } else {
        "custom"
    }
    .into();
    c.days_left = if c.expires > 0 { (c.expires - now).div_euclid(86400) } else { 0 };
    c
}

pub(crate) fn parse_scan(out: &str) -> CertScan {
    let mut scan = CertScan { renewal: "none".into(), ..Default::default() };
    let mut now = 0i64;
    let mut auths: Vec<(String, String)> = Vec::new();
    let mut raw: Vec<Cert> = Vec::new();
    let mut used: Vec<String> = Vec::new();
    let mut in_san = false;
    for line in out.lines() {
        if let Some(r) = line.strip_prefix("@@NOW ") {
            now = r.trim().parse().unwrap_or(0);
        } else if let Some(r) = line.strip_prefix("@@TOOL ") {
            scan.tools.push(r.trim().into());
        } else if let Some(r) = line.strip_prefix("@@RENEW ") {
            scan.renewal = r.trim().into();
        } else if let Some(r) = line.strip_prefix("@@AUTH ") {
            let (n, a) = r.split_once(' ').unwrap_or((r, ""));
            auths.push((n.into(), a.trim().into()));
        } else if let Some(r) = line.strip_prefix("@@USED ") {
            if !used.iter().any(|u| u == r.trim()) {
                used.push(r.trim().into());
            }
        } else if let Some(r) = line.strip_prefix("@@CERT ") {
            in_san = false;
            raw.push(Cert { path: r.trim().into(), ..Default::default() });
        } else if let Some(c) = raw.last_mut() {
            if let Some(r) = line.strip_prefix("@@EPOCH ") {
                c.expires = r.trim().parse().unwrap_or(0);
            } else if let Some(r) = line.strip_prefix("subject=") {
                c.subject = r.trim().into();
            } else if let Some(r) = line.strip_prefix("issuer=") {
                c.issuer = r.trim().into();
            } else if let Some(r) = line.strip_prefix("notBefore=") {
                c.not_before = r.trim().into();
            } else if let Some(r) = line.strip_prefix("notAfter=") {
                c.not_after = r.trim().into();
            } else if let Some((k, v)) = line.split_once('=') {
                if k.to_ascii_lowercase().contains("fingerprint") {
                    c.fingerprint = v.trim().into();
                }
            } else if line.contains("Subject Alternative Name") {
                in_san = true;
            } else if in_san {
                for t in line.split(',') {
                    if let Some(d) = t.trim().strip_prefix("DNS:") {
                        if !c.domains.iter().any(|x| x == d) {
                            c.domains.push(d.into());
                        }
                    }
                }
                in_san = false;
            }
        }
    }

    // The same certificate is often reachable through several files; fold them together.
    let mut certs: Vec<Cert> = Vec::new();
    for c in raw {
        if c.not_after.is_empty() {
            continue; // not a readable certificate
        }
        if let Some(e) = certs.iter_mut().find(|e| !c.fingerprint.is_empty() && e.fingerprint == c.fingerprint) {
            let prefer = c.path.ends_with("fullchain.pem") && !e.path.ends_with("fullchain.pem");
            if prefer {
                e.paths.push(std::mem::replace(&mut e.path, c.path.clone()));
            } else {
                e.paths.push(c.path.clone());
            }
            continue;
        }
        certs.push(c);
    }
    scan.used_files = used.len();
    scan.certs = certs
        .into_iter()
        .map(|mut c| {
            c.used = used.iter().any(|u| *u == c.path || c.paths.contains(u));
            finish(c, now, &auths)
        })
        .collect();
    scan.certs.sort_by_key(|c| c.expires);
    scan
}

pub(crate) const SCAN: &str = r#"
echo "@@NOW $(date +%s)"
command -v certbot >/dev/null 2>&1 && echo "@@TOOL certbot"
command -v openssl >/dev/null 2>&1 && echo "@@TOOL openssl"
{ [ -x /root/.acme.sh/acme.sh ] || [ -x "$HOME/.acme.sh/acme.sh" ]; } && echo "@@TOOL acme.sh"
if systemctl list-timers --all 2>/dev/null | grep -Eq 'certbot|acme'; then echo "@@RENEW timer"
elif grep -rqsE 'certbot|acme' /etc/cron.d /etc/cron.daily /var/spool/cron 2>/dev/null; then echo "@@RENEW cron"
else echo "@@RENEW none"; fi
for f in /etc/letsencrypt/renewal/*.conf; do
  [ -f "$f" ] || continue
  echo "@@AUTH $(basename "$f" .conf) $(sed -n 's/^authenticator *= *//p' "$f" | head -1)"
done
USED=$(grep -rhsE '^[[:space:]]*(ssl_certificate|SSLCertificateFile)[[:space:]]' /etc/nginx /etc/apache2 /etc/httpd 2>/dev/null \
  | sed -E 's/^[[:space:]]*[A-Za-z_]+[[:space:]]+//; s/[;"'"'"'].*$//; s/[[:space:]]+$//' | sort -u)
echo "$USED" | while read -r u; do [ -n "$u" ] && echo "@@USED $u"; done
{
  ls /etc/letsencrypt/live/*/fullchain.pem 2>/dev/null
  ls /root/.acme.sh/*/fullchain.cer "$HOME"/.acme.sh/*/fullchain.cer 2>/dev/null
  find /var/lib/caddy /root/.local/share/caddy -name '*.crt' 2>/dev/null
  echo "$USED"
} | sort -u | while read -r f; do
  [ -f "$f" ] || continue
  echo "@@CERT $f"
  openssl x509 -in "$f" -noout -subject -issuer -startdate -enddate -fingerprint -sha256 -ext subjectAltName 2>/dev/null
  e=$(openssl x509 -in "$f" -noout -enddate 2>/dev/null | cut -d= -f2)
  echo "@@EPOCH $(date -d "$e" +%s 2>/dev/null)"
done
"#;

pub(crate) async fn scan(c: &crate::ssh::Conn) -> Res<CertScan> {
    // Certificate folders are root-only, so try with sudo first and fall back to what this user can read.
    let mut out = c.run(SCAN, true, None).await.map(|o| o.stdout).unwrap_or_default();
    if !out.contains("@@NOW") {
        out = c.run_ok(SCAN, false).await?;
    }
    Ok(parse_scan(&out))
}

#[tauri::command]
pub async fn certs_scan(state: State<'_, AppState>, id: String) -> Res<CertScan> {
    let c = conn(&state, &id)?;
    scan(&c).await
}

/// Days before expiry at which a certificate that a website uses starts raising an alert.
const ALERT_DAYS: i64 = 14;

/// What the "certs" alert should do after a scan: `None` when the scan cannot tell (the certificates
/// sites use were not readable), otherwise (message and severity when it should fire, keep-active flag).
pub(crate) fn expiry_want(scan: &CertScan) -> Option<(Option<(String, &'static str)>, bool)> {
    let used: Vec<&Cert> = scan.certs.iter().filter(|c| c.used).collect();
    if scan.used_files > 0 && used.is_empty() {
        return None;
    }
    let mut due: Vec<&Cert> = used.iter().copied().filter(|c| c.days_left <= ALERT_DAYS).collect();
    due.sort_by_key(|c| c.days_left);
    let hold = used.iter().any(|c| c.days_left <= ALERT_DAYS + 3);
    let Some(w) = due.first() else { return Some((None, hold)) };
    let name = w.domains.first().cloned().unwrap_or_else(|| w.path.clone());
    let when = match w.days_left {
        d if d < 0 => format!("expired {} day{} ago", -d, if d == -1 { "" } else { "s" }),
        0 => "expires today".to_string(),
        d => format!("expires in {d} day{}", if d == 1 { "" } else { "s" }),
    };
    let more = if due.len() > 1 { format!(" (+{} more)", due.len() - 1) } else { String::new() };
    let sev = if w.days_left <= 3 { "crit" } else { "warn" };
    Some((Some((format!("Certificate for {name} {when}{more}"), sev)), hold))
}

// --------------------------------------------------------------- preflight

#[derive(Serialize, Default, Debug)]
pub struct DnsCheck {
    domain: String,
    ips: Vec<String>,
}

#[derive(Serialize, Default, Debug)]
pub struct Preflight {
    dns: Vec<DnsCheck>,
    local: Vec<String>,
    port80: bool,
    port443: bool,
    certbot: bool,
}

fn check_domains(domains: &[String]) -> Res<()> {
    if domains.is_empty() || domains.len() > 20 {
        return Err("Choose between 1 and 20 domains".into());
    }
    for d in domains {
        if !valid_domain(d) {
            return Err(format!("'{d}' is not a valid domain"));
        }
    }
    Ok(())
}

/// What the server can say about whether Let's Encrypt will be able to validate these domains.
#[tauri::command]
pub async fn https_preflight(state: State<'_, AppState>, id: String, domains: Vec<String>) -> Res<Preflight> {
    check_domains(&domains)?;
    let c = conn(&state, &id)?;
    let mut s = String::new();
    for d in &domains {
        s += &format!("echo \"@@DNS {d} $(getent ahosts {} 2>/dev/null | awk '{{print $1}}' | sort -u | tr '\\n' ' ')\"\n", sq(d));
    }
    s += "echo \"@@LOCAL $(hostname -I 2>/dev/null)\"\n";
    s += "ss -ltn 2>/dev/null | grep -Eq ':80[[:space:]]' && echo '@@P80'\n";
    s += "ss -ltn 2>/dev/null | grep -Eq ':443[[:space:]]' && echo '@@P443'\n";
    s += "command -v certbot >/dev/null 2>&1 && echo '@@CERTBOT'\n";
    let out = c.run_ok(&s, false).await.unwrap_or_default();
    let mut p = Preflight::default();
    for l in out.lines() {
        if let Some(r) = l.strip_prefix("@@DNS ") {
            let mut it = r.split_whitespace();
            if let Some(d) = it.next() {
                p.dns.push(DnsCheck { domain: d.into(), ips: it.map(String::from).collect() });
            }
        } else if let Some(r) = l.strip_prefix("@@LOCAL") {
            p.local = r.split_whitespace().map(String::from).collect();
        } else if l.starts_with("@@P80") {
            p.port80 = true;
        } else if l.starts_with("@@P443") {
            p.port443 = true;
        } else if l.starts_with("@@CERTBOT") {
            p.certbot = true;
        }
    }
    Ok(p)
}

// ----------------------------------------------------------- renew / remove

fn valid_cert_name(n: &str) -> bool {
    !n.is_empty() && n.len() < 120 && !n.starts_with('-') && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

const RELOAD: &str = "systemctl reload nginx 2>/dev/null || true\nsystemctl reload apache2 2>/dev/null || systemctl reload httpd 2>/dev/null || true\n";

/// Renew one Let's Encrypt certificate (or all when `name` is empty). `dry` only tests renewal.
#[tauri::command]
pub async fn certs_renew(app: AppHandle, state: State<'_, AppState>, id: String, job: String, name: Option<String>, dry: bool, force: bool) -> Res<()> {
    let cmd = renew_script(name.as_deref(), dry, force)?;
    let c = conn(&state, &id)?;
    tokio::spawn(async move { c.run_job(&app, &job, &cmd, true).await });
    Ok(())
}

/// The script `certs_renew` sends. Over SSH there is no terminal, so without `--no-random-sleep-on-renew` certbot
/// waits a random 0 to 8 minutes before it renews anything, even when the user just pressed Renew.
pub(crate) fn renew_script(name: Option<&str>, dry: bool, force: bool) -> Res<String> {
    let mut cmd = String::from("command -v certbot >/dev/null 2>&1 || { echo 'certbot is not installed on this server.'; exit 1; }\ncertbot renew --non-interactive --no-random-sleep-on-renew");
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        if !valid_cert_name(n) {
            return Err("Invalid certificate name".into());
        }
        cmd += &format!(" --cert-name {}", sq(n));
    }
    if dry {
        cmd += " --dry-run";
    } else if force {
        cmd += " --force-renewal";
    }
    cmd += "\n";
    if !dry {
        cmd += RELOAD;
    }
    Ok(cmd)
}

/// Delete a certificate certbot manages. Sites still pointing at it must be changed first.
#[tauri::command]
pub async fn certs_delete(app: AppHandle, state: State<'_, AppState>, id: String, job: String, name: String) -> Res<()> {
    let cmd = delete_script(&name)?;
    let c = conn(&state, &id)?;
    tokio::spawn(async move { c.run_job(&app, &job, &cmd, true).await });
    Ok(())
}

/// The script `certs_delete` sends.
pub(crate) fn delete_script(name: &str) -> Res<String> {
    if !valid_cert_name(name) {
        return Err("Invalid certificate name".into());
    }
    Ok(format!("certbot delete --non-interactive --cert-name {}\n", sq(name)))
}

/// Make sure something renews Let's Encrypt certificates on its own.
#[tauri::command]
pub async fn certs_autorenew(app: AppHandle, state: State<'_, AppState>, id: String, job: String) -> Res<()> {
    let cmd = AUTORENEW.to_string();
    let c = conn(&state, &id)?;
    tokio::spawn(async move { c.run_job(&app, &job, &cmd, true).await });
    Ok(())
}

/// The script `certs_autorenew` sends.
pub(crate) const AUTORENEW: &str = "command -v certbot >/dev/null 2>&1 || { echo 'certbot is not installed on this server.'; exit 1; }
if systemctl list-unit-files certbot.timer 2>/dev/null | grep -q certbot.timer; then
  systemctl enable --now certbot.timer && echo 'certbot.timer is enabled.'
  systemctl list-timers certbot.timer --no-pager 2>/dev/null
else
  printf '%s\\n' '17 3,15 * * * root certbot renew --quiet --deploy-hook \"systemctl reload nginx 2>/dev/null; systemctl reload apache2 2>/dev/null || systemctl reload httpd 2>/dev/null; true\"' > /etc/cron.d/certbot-renew
  chmod 644 /etc/cron.d/certbot-renew
  echo 'Added /etc/cron.d/certbot-renew (runs twice a day).'
fi
";

// ----------------------------------------------------------- vhost editing

/// Byte ranges of top-level `server { ... }` blocks in an nginx config.
fn nginx_blocks(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let (mut depth, mut i, mut stmt_start) = (0usize, 0usize, 0usize);
    let mut start = None;
    while i < b.len() {
        match b[i] {
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'"' | b'\'' => {
                let q = b[i];
                i += 1;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
            }
            b'{' => {
                if depth == 0 {
                    let stmt = &text[stmt_start..i];
                    let code: String = stmt.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("
");
                    if code.trim() == "server" {
                        start = Some(stmt_start + stmt.rfind("server").unwrap_or(0));
                    }
                }
                depth += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(s) = start.take() {
                        out.push((s, i + 1));
                    }
                    stmt_start = i + 1;
                }
            }
            b';' if depth == 0 => stmt_start = i + 1,
            _ => {}
        }
        i += 1;
    }
    out
}

fn first_token(l: &str) -> String {
    l.split_whitespace().next().unwrap_or("").trim_end_matches(';').to_ascii_lowercase()
}

/// Inner lines of a block (everything between its first `{` and last `}`).
fn inner(block: &str) -> Vec<&str> {
    let a = block.find('{').map(|i| i + 1).unwrap_or(0);
    let z = block.rfind('}').unwrap_or(block.len());
    block[a..z].lines().filter(|l| !l.trim().is_empty()).collect()
}

fn nginx_add_https(text: &str, cert: &str, key: &str, redirect: bool) -> Res<String> {
    let blocks = nginx_blocks(text);
    let pick = blocks.iter().find(|(s, e)| {
        let lines = inner(&text[*s..*e]);
        let listens: Vec<&&str> = lines.iter().filter(|l| first_token(l) == "listen").collect();
        !listens.is_empty() && !listens.iter().any(|l| l.split_whitespace().any(|t| t.trim_end_matches(';') == "ssl"))
    });
    let Some(&(s, e)) = pick else {
        return Err("Could not find a plain HTTP server block in this site's config. Add the certificate in the Config editor instead.".into());
    };
    let lines = inner(&text[s..e]);
    let v6 = lines.iter().any(|l| first_token(l) == "listen" && l.contains("[::]"));
    let mut ssl = String::from("server {\n    listen 443 ssl;\n");
    if v6 {
        ssl += "    listen [::]:443 ssl;\n";
    }
    ssl += &format!("    ssl_certificate {cert};\n    ssl_certificate_key {key};\n");
    for l in lines.iter().filter(|l| first_token(l) != "listen") {
        ssl += l;
        ssl += "\n";
    }
    ssl += "}\n";
    let orig = if redirect {
        let mut r = String::from("server {\n");
        for l in lines.iter().filter(|l| ["listen", "server_name"].contains(&first_token(l).as_str())) {
            r += l;
            r += "\n";
        }
        r += "    return 301 https://$host$request_uri;\n}";
        r
    } else {
        text[s..e].to_string()
    };
    Ok(format!("{}{}\n\n{}{}", &text[..s], orig, ssl, text[e..].trim_start_matches('\n')))
}

/// Byte ranges of `<VirtualHost>` blocks in an Apache config.
fn apache_blocks(text: &str) -> Vec<(usize, usize)> {
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find("<virtualhost") {
        let s = from + i;
        let Some(j) = lower[s..].find("</virtualhost>") else { break };
        let e = s + j + "</virtualhost>".len();
        out.push((s, e));
        from = e;
    }
    out
}

fn apache_add_https(text: &str, domains: &[String], cert: &str, key: &str, redirect: bool) -> Res<String> {
    let blocks = apache_blocks(text);
    let pick = blocks.iter().find(|(s, _)| {
        let head = text[*s..].lines().next().unwrap_or("").trim().trim_end_matches('>').to_string();
        head.split_whitespace().skip(1).any(|a| a.ends_with(":80"))
    });
    let Some(&(s, e)) = pick else {
        return Err("Could not find a plain HTTP <VirtualHost> in this site's config. Add the certificate in the Config editor instead.".into());
    };
    let block = &text[s..e];
    let mut lines = block.lines();
    let head = lines.next().unwrap_or("");
    let body: Vec<&str> = lines.collect();
    let head443 = head.replace(":80", ":443");
    let mut ssl = format!("{head443}\n    SSLEngine on\n    SSLCertificateFile {cert}\n    SSLCertificateKeyFile {key}\n");
    for l in &body {
        ssl += l;
        ssl += "\n";
    }
    let orig = if redirect {
        let primary = body
            .iter()
            .find(|l| first_token(l) == "servername")
            .and_then(|l| l.split_whitespace().nth(1))
            .map(String::from)
            .or_else(|| domains.first().cloned())
            .unwrap_or_default();
        let mut r = format!("{head}\n");
        for l in body.iter().filter(|l| ["servername", "serveralias"].contains(&first_token(l).as_str())) {
            r += l;
            r += "\n";
        }
        r += &format!("    Redirect permanent / https://{primary}/\n</VirtualHost>");
        r
    } else {
        block.to_string()
    };
    Ok(format!("{}{}\n\n{}{}", &text[..s], orig, ssl, text[e..].trim_start_matches('\n')))
}

/// The site already has HTTPS: point it at the new certificate instead of adding a second listener.
fn swap_cert_paths(text: &str, cert: &str, key: &str) -> String {
    let mut out = String::new();
    for l in text.split_inclusive('\n') {
        let ind: String = l.chars().take_while(|c| c.is_whitespace() && *c != '\n').collect();
        let nl = if l.ends_with('\n') { "\n" } else { "" };
        match first_token(l).as_str() {
            "ssl_certificate" => out += &format!("{ind}ssl_certificate {cert};{nl}"),
            "ssl_certificate_key" => out += &format!("{ind}ssl_certificate_key {key};{nl}"),
            "sslcertificatefile" => out += &format!("{ind}SSLCertificateFile {cert}{nl}"),
            "sslcertificatekeyfile" => out += &format!("{ind}SSLCertificateKeyFile {key}{nl}"),
            "sslcertificatechainfile" if !l.trim_start().starts_with('#') => out += &format!("{ind}# {}", l.trim_start()),
            _ => out += l,
        }
    }
    out
}

fn has_cert_lines(text: &str) -> bool {
    text.lines().any(|l| ["ssl_certificate", "sslcertificatefile"].contains(&first_token(l).as_str()))
}

fn rewrite_vhost(server: &str, text: &str, domains: &[String], cert: &str, key: &str, redirect: bool) -> Res<String> {
    if has_cert_lines(text) {
        return Ok(swap_cert_paths(text, cert, key));
    }
    let has_ssl_listener = text.lines().any(|l| first_token(l) == "listen" && l.split_whitespace().any(|t| t.trim_end_matches(';') == "ssl"));
    if has_ssl_listener {
        return Err("This site already listens for HTTPS without a certificate line. Edit it in the Config editor.".into());
    }
    if server == "nginx" {
        nginx_add_https(text, cert, key, redirect)
    } else {
        apache_add_https(text, domains, cert, key, redirect)
    }
}

// --------------------------------------------------------------- add HTTPS

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpsReq {
    server: String,
    name: String,
    file: String,
    domains: Vec<String>,
    /// letsencrypt | custom | selfsigned | existing
    method: String,
    email: Option<String>,
    #[serde(default)]
    agree: bool,
    #[serde(default)]
    redirect: bool,
    cert: Option<String>,
    key: Option<String>,
    chain: Option<String>,
    /// Let's Encrypt certificate name already on the server (method "existing").
    existing: Option<String>,
}

fn valid_email(e: &str) -> bool {
    e.len() < 120 && e.matches('@').count() == 1 && !e.starts_with('@') && !e.ends_with('@') && e.chars().all(|c| c.is_ascii_alphanumeric() || "._%+@-".contains(c))
}

fn pem_ok(s: &str, key: bool) -> bool {
    let t = s.trim();
    if t.len() > 200_000 {
        return false;
    }
    if key {
        t.contains("-----BEGIN") && t.contains("PRIVATE KEY-----") && !t.contains("BEGIN CERTIFICATE")
    } else {
        t.contains("-----BEGIN CERTIFICATE-----") && !t.contains("PRIVATE KEY")
    }
}

fn install_certbot(server: &str) -> String {
    let (deb, rpm, arch) = if server == "nginx" {
        ("certbot python3-certbot-nginx", "certbot python3-certbot-nginx", "certbot certbot-nginx")
    } else {
        ("certbot python3-certbot-apache", "certbot python3-certbot-apache", "certbot certbot-apache")
    };
    let plugin = if server == "nginx" { "nginx" } else { "apache" };
    format!(
        "if ! command -v certbot >/dev/null 2>&1 || ! certbot plugins 2>&1 | grep -qi '^\\* {plugin}'; then
  echo 'Installing certbot...'
  if command -v apt-get >/dev/null 2>&1; then DEBIAN_FRONTEND=noninteractive apt-get install -y {deb}
  elif command -v dnf >/dev/null 2>&1; then dnf install -y {rpm}
  elif command -v yum >/dev/null 2>&1; then yum install -y {rpm}
  elif command -v pacman >/dev/null 2>&1; then pacman -S --noconfirm {arch}
  else echo 'Cannot install certbot automatically on this system. Install it from Packages.'; exit 1; fi
fi
"
    )
}

/// The part of the `site_https` script that gets a Let's Encrypt certificate with the web server's certbot plugin.
pub(crate) fn letsencrypt_script(server: &str, email: &str, domains: &[String], redirect: bool) -> String {
    let mut s = install_certbot(server);
    let ds: String = domains.iter().map(|d| format!(" -d {}", sq(d))).collect();
    s += &format!(
        "echo 'Requesting a certificate...'\ncertbot --{} --non-interactive --agree-tos --no-eff-email -m {}{ds} {}\n",
        if server == "nginx" { "nginx" } else { "apache" },
        sq(email),
        if redirect { "--redirect" } else { "--no-redirect" }
    );
    s += "echo; echo 'Certificate installed. Renewals are handled by certbot.'\n";
    s
}

#[tauri::command]
pub async fn site_https(app: AppHandle, state: State<'_, AppState>, id: String, job: String, req: HttpsReq) -> Res<()> {
    if !["nginx", "apache"].contains(&req.server.as_str()) {
        return Err("Unsupported web server".into());
    }
    if !safe_name(&req.name) || req.name.contains('/') {
        return Err("Invalid site name".into());
    }
    if !valid_path(&req.file) || !["/etc/nginx/", "/etc/apache2/", "/etc/httpd/"].iter().any(|p| req.file.starts_with(p)) {
        return Err("Unexpected site config path".into());
    }
    check_domains(&req.domains)?;
    let nginx = req.server == "nginx";
    let mut s = String::from("set -e\n");

    // Where the certificate ends up and whether this script edits the vhost itself.
    let (cert_path, key_path): (String, String);
    let edit_vhost: bool;

    match req.method.as_str() {
        "letsencrypt" => {
            if req.domains.iter().any(|d| d.contains('*')) {
                return Err("Wildcard certificates need DNS validation, which is not supported here yet. Use specific domains.".into());
            }
            let email = req.email.clone().unwrap_or_default();
            if !valid_email(&email) {
                return Err("Enter a valid email address for expiry notices".into());
            }
            if !req.agree {
                return Err("Accept the Let's Encrypt Subscriber Agreement to continue".into());
            }
            s += &letsencrypt_script(&req.server, &email, &req.domains, req.redirect);
            cert_path = String::new();
            key_path = String::new();
            edit_vhost = false;
        }
        "custom" | "selfsigned" => {
            let dir = format!("/etc/ssl/edgepane/{}", req.name);
            cert_path = format!("{dir}/fullchain.pem");
            key_path = format!("{dir}/privkey.pem");
            s += &format!("umask 077\nD={}\nmkdir -p \"$D\"\n", sq(&dir));
            if req.method == "custom" {
                let (c, k) = (req.cert.clone().unwrap_or_default(), req.key.clone().unwrap_or_default());
                if !pem_ok(&c, false) {
                    return Err("The certificate must be PEM text starting with -----BEGIN CERTIFICATE-----".into());
                }
                if !pem_ok(&k, true) {
                    return Err("The private key must be PEM text containing -----BEGIN … PRIVATE KEY-----".into());
                }
                let chain = req.chain.clone().unwrap_or_default();
                if !chain.trim().is_empty() && !pem_ok(&chain, false) {
                    return Err("The chain must be PEM certificates".into());
                }
                let full = if chain.trim().is_empty() { format!("{}\n", c.trim()) } else { format!("{}\n{}\n", c.trim(), chain.trim()) };
                s += &format!("echo {} | base64 -d > \"$D/fullchain.pem.new\"\n", sq(&b64(&full)));
                s += &format!("echo {} | base64 -d > \"$D/privkey.pem.new\"\n", sq(&b64(&format!("{}\n", k.trim()))));
                s += "echo 'Checking the certificate...'
openssl x509 -in \"$D/fullchain.pem.new\" -noout >/dev/null 2>&1 || { echo 'The certificate could not be read.'; rm -f \"$D\"/*.new; exit 1; }
openssl x509 -in \"$D/fullchain.pem.new\" -noout -checkend 0 >/dev/null || { echo 'This certificate has already expired.'; rm -f \"$D\"/*.new; exit 1; }
A=$(openssl x509 -in \"$D/fullchain.pem.new\" -noout -pubkey 2>/dev/null | openssl md5)
B=$(openssl pkey -in \"$D/privkey.pem.new\" -pubout </dev/null 2>/dev/null | openssl md5)
[ \"$A\" = \"$B\" ] || { echo 'The private key does not match the certificate (or it is protected by a passphrase).'; rm -f \"$D\"/*.new; exit 1; }
mv -f \"$D/fullchain.pem.new\" \"$D/fullchain.pem\"; mv -f \"$D/privkey.pem.new\" \"$D/privkey.pem\"
chmod 644 \"$D/fullchain.pem\"; chmod 600 \"$D/privkey.pem\"
echo 'Certificate saved.'
";
            } else {
                let first = &req.domains[0];
                let san: Vec<String> = req.domains.iter().map(|d| format!("DNS:{d}")).collect();
                s += &format!(
                    "echo 'Generating a self-signed certificate (valid 1 year)...'\nopenssl req -x509 -nodes -newkey rsa:2048 -days 365 -keyout \"$D/privkey.pem\" -out \"$D/fullchain.pem\" -subj {} -addext {} 2>&1\nchmod 644 \"$D/fullchain.pem\"; chmod 600 \"$D/privkey.pem\"\n",
                    sq(&format!("/CN={first}")),
                    sq(&format!("subjectAltName={}", san.join(",")))
                );
            }
            edit_vhost = true;
        }
        "existing" => {
            let n = req.existing.clone().unwrap_or_default();
            if !valid_cert_name(&n) {
                return Err("Choose a Let's Encrypt certificate".into());
            }
            cert_path = format!("/etc/letsencrypt/live/{n}/fullchain.pem");
            key_path = format!("/etc/letsencrypt/live/{n}/privkey.pem");
            s += &format!("[ -f {} ] || {{ echo 'That certificate no longer exists.'; exit 1; }}\n", sq(&cert_path));
            edit_vhost = true;
        }
        _ => return Err("Unknown method".into()),
    }

    let c = conn(&state, &id)?;
    if edit_vhost {
        let text = read_conf_file(&c, &req.file).await?;
        let new = rewrite_vhost(&req.server, &text, &req.domains, &cert_path, &key_path, req.redirect)?;
        let f = sq(&req.file);
        s += &format!("F={f}\ncp -p \"$F\" \"$F.edgepane-bak\"\necho {} | base64 -d > \"$F\"\n", sq(&b64(&new)));
        if nginx {
            s += "echo 'Testing nginx configuration...'\nif ! nginx -t 2>&1; then cp -p \"$F.edgepane-bak\" \"$F\"; echo 'Configuration test failed, the site was left unchanged.'; exit 1; fi\n";
            s += "systemctl reload nginx 2>/dev/null || systemctl start nginx\n";
        } else {
            s += "a2enmod ssl >/dev/null 2>&1 || true\n";
            s += "echo 'Testing Apache configuration...'\nif ! { apache2ctl configtest || apachectl configtest; } 2>&1; then cp -p \"$F.edgepane-bak\" \"$F\"; echo 'Configuration test failed, the site was left unchanged.'; exit 1; fi\n";
            s += "systemctl reload apache2 2>/dev/null || systemctl reload httpd 2>/dev/null || systemctl start apache2 2>/dev/null || systemctl start httpd\n";
        }
        s += "rm -f \"$F.edgepane-bak\"\necho; echo 'HTTPS is now on for this site.'\n";
    }
    tokio::spawn(async move { c.run_job(&app, &job, &s, true).await });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCAN_OUT: &str = "@@NOW 1000000
@@TOOL certbot
@@TOOL openssl
@@RENEW timer
@@AUTH example.com nginx
@@CERT /etc/letsencrypt/live/example.com/fullchain.pem
subject=CN = example.com
issuer=C = US, O = Let's Encrypt, CN = R11
notBefore=Jan  1 00:00:00 2026 GMT
notAfter=Apr  1 00:00:00 2026 GMT
sha256 Fingerprint=AA:BB
X509v3 Subject Alternative Name:
    DNS:example.com, DNS:www.example.com
@@EPOCH 1864000
@@CERT /etc/letsencrypt/live/example.com/cert.pem
subject=CN = example.com
issuer=C = US, O = Let's Encrypt, CN = R11
notBefore=Jan  1 00:00:00 2026 GMT
notAfter=Apr  1 00:00:00 2026 GMT
sha256 Fingerprint=AA:BB
X509v3 Subject Alternative Name:
    DNS:example.com, DNS:www.example.com
@@EPOCH 1864000
@@CERT /etc/ssl/edgepane/app/fullchain.pem
subject=CN = app.local
issuer=CN = app.local
notBefore=Jan  1 00:00:00 2026 GMT
notAfter=Jan  1 00:00:00 2027 GMT
sha256 Fingerprint=CC:DD
@@EPOCH 900000
@@CERT /etc/ssl/broken.pem
";

    #[test]
    fn scan_folds_duplicates_and_classifies() {
        let s = parse_scan(SCAN_OUT);
        assert_eq!(s.tools, vec!["certbot", "openssl"]);
        assert_eq!(s.renewal, "timer");
        assert_eq!(s.certs.len(), 2, "unreadable file skipped, duplicate folded");
        let app = &s.certs[0];
        assert_eq!(app.expires, 900000);
        assert_eq!(app.days_left, -2, "expired before now");
        assert!(app.self_signed);
        assert_eq!(app.kind, "self-signed");
        assert_eq!(app.domains, vec!["app.local"]);
        let le = &s.certs[1];
        assert_eq!(le.kind, "letsencrypt");
        assert_eq!(le.name.as_deref(), Some("example.com"));
        assert_eq!(le.auth.as_deref(), Some("nginx"));
        assert_eq!(le.domains, vec!["example.com", "www.example.com"]);
        assert_eq!(le.path, "/etc/letsencrypt/live/example.com/fullchain.pem");
        assert_eq!(le.paths, vec!["/etc/letsencrypt/live/example.com/cert.pem"]);
        assert_eq!(le.days_left, 10);
    }

    #[test]
    fn a_renewal_the_user_asked_for_does_not_wait_for_certbots_random_delay() {
        for (name, dry, force) in [(None, false, false), (Some("example.com"), false, true), (None, true, false)] {
            let s = renew_script(name, dry, force).unwrap();
            assert!(s.contains("certbot renew --non-interactive --no-random-sleep-on-renew"), "{s}");
        }
        assert!(renew_script(Some("../x"), false, false).is_err());
    }

    #[test]
    fn expiry_alert_rules() {
        let mut s = parse_scan(&format!("{SCAN_OUT}@@USED /etc/letsencrypt/live/example.com/cert.pem\n"));
        // example.com has 10 days left and is used by a site: warn.
        let (fire, hold) = expiry_want(&s).unwrap();
        assert_eq!(fire.as_ref().unwrap().0, "Certificate for example.com expires in 10 days");
        assert_eq!(fire.unwrap().1, "warn");
        assert!(hold);
        // the expired self-signed cert is not used by any site, so it never alerts by itself
        assert!(s.certs.iter().any(|c| c.self_signed && !c.used));
        // 2 days left is critical
        s.certs.iter_mut().find(|c| c.used).unwrap().days_left = 2;
        assert_eq!(expiry_want(&s).unwrap().0.unwrap().1, "crit");
        // a healthy certificate clears the alert, but holds inside the hysteresis band
        s.certs.iter_mut().find(|c| c.used).unwrap().days_left = 16;
        assert_eq!(expiry_want(&s).unwrap(), (None, true));
        s.certs.iter_mut().find(|c| c.used).unwrap().days_left = 60;
        assert_eq!(expiry_want(&s).unwrap(), (None, false));
        // sites use a certificate we could not read: no verdict
        let blind = parse_scan("@@NOW 1\n@@USED /etc/ssl/private/x.pem\n");
        assert!(expiry_want(&blind).is_none());
        // no HTTPS at all: nothing to alert on
        assert_eq!(expiry_want(&parse_scan("@@NOW 1\n")).unwrap(), (None, false));
    }

    #[test]
    fn cn_both_formats() {
        assert_eq!(cn_of("CN = a.com, O = x"), "a.com");
        assert_eq!(cn_of("/C=US/O=x/CN=b.com"), "b.com");
        assert_eq!(cn_of("O = nothing"), "");
    }

    const NGINX: &str = "# my site\nserver {\n    listen 80;\n    listen [::]:80;\n    server_name example.com www.example.com;\n    root /var/www/x;\n    location / { try_files $uri =404; }\n}\n";

    #[test]
    fn nginx_adds_ssl_block_and_redirect() {
        let out = nginx_add_https(NGINX, "/c/full.pem", "/c/key.pem", true).unwrap();
        assert!(out.starts_with("# my site\nserver {\n    listen 80;"));
        assert!(out.contains("return 301 https://$host$request_uri;"));
        assert!(out.contains("listen 443 ssl;\n    listen [::]:443 ssl;\n    ssl_certificate /c/full.pem;\n    ssl_certificate_key /c/key.pem;"));
        assert!(out.contains("root /var/www/x;"));
        assert_eq!(nginx_blocks(&out).len(), 2);
        // the redirect block must not serve content
        let (s, e) = nginx_blocks(&out)[0];
        assert!(!out[s..e].contains("root"));
    }

    #[test]
    fn nginx_without_redirect_keeps_http_block() {
        let out = nginx_add_https(NGINX, "/c", "/k", false).unwrap();
        assert!(out.contains("root /var/www/x;\n    location / { try_files $uri =404; }\n}\n\nserver {\n    listen 443 ssl;"));
        assert!(!out.contains("return 301"));
    }

    #[test]
    fn nginx_blocks_ignore_other_contexts() {
        let t = "upstream app { server 127.0.0.1:3000; }\nmap $a $b { default 1; }\nserver { listen 80; server_name a.com; location / { proxy_pass http://app; } }\n";
        assert_eq!(nginx_blocks(t).len(), 1);
        assert!(nginx_add_https(t, "/c", "/k", true).unwrap().contains("proxy_pass http://app;"));
    }

    const APACHE: &str = "<VirtualHost *:80>\n    ServerName example.com\n    ServerAlias www.example.com\n    DocumentRoot /var/www/x\n</VirtualHost>\n";

    #[test]
    fn apache_adds_ssl_vhost_and_redirect() {
        let d = vec!["example.com".to_string()];
        let out = apache_add_https(APACHE, &d, "/c", "/k", true).unwrap();
        assert!(out.contains("Redirect permanent / https://example.com/"));
        assert!(out.contains("<VirtualHost *:443>\n    SSLEngine on\n    SSLCertificateFile /c\n    SSLCertificateKeyFile /k\n    ServerName example.com"));
        assert_eq!(apache_blocks(&out).len(), 2);
        assert!(out.matches("DocumentRoot").count() == 1, "only the HTTPS vhost serves files");
    }

    #[test]
    fn existing_https_gets_paths_swapped() {
        let t = "server {\n    listen 443 ssl;\n    ssl_certificate /old/a.pem;\n    ssl_certificate_key /old/k.pem;\n}\n";
        let out = rewrite_vhost("nginx", t, &[], "/new/a.pem", "/new/k.pem", true).unwrap();
        assert!(out.contains("ssl_certificate /new/a.pem;") && out.contains("ssl_certificate_key /new/k.pem;"));
        let a = "<VirtualHost *:443>\n  SSLEngine on\n  SSLCertificateFile /old\n  SSLCertificateKeyFile /oldk\n  SSLCertificateChainFile /chain\n</VirtualHost>\n";
        let out = rewrite_vhost("apache", a, &[], "/n", "/nk", false).unwrap();
        assert!(out.contains("SSLCertificateFile /n\n") && out.contains("SSLCertificateKeyFile /nk\n") && out.contains("# SSLCertificateChainFile /chain"));
    }

    #[test]
    fn rejects_unfixable_configs() {
        assert!(nginx_add_https("server { listen 8080 ssl; }", "/c", "/k", false).is_err());
        assert!(rewrite_vhost("nginx", "server { listen 443 ssl; }", &[], "/c", "/k", false).is_err());
    }

    #[test]
    fn input_validation() {
        assert!(valid_email("me@example.com") && !valid_email("me example@x") && !valid_email("a@b@c"));
        assert!(valid_cert_name("example.com") && !valid_cert_name("../x") && !valid_cert_name("-rf"));
        assert!(pem_ok("-----BEGIN CERTIFICATE-----\nx\n-----END CERTIFICATE-----", false));
        assert!(!pem_ok("-----BEGIN PRIVATE KEY-----\nx", false));
        assert!(pem_ok("-----BEGIN PRIVATE KEY-----\nx\n-----END PRIVATE KEY-----", true));
        assert!(!pem_ok("-----BEGIN CERTIFICATE-----", true));
    }
}
