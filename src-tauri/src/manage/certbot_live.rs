//! HTTPS against a REAL certbot and a REAL ACME server (Pebble, Let's Encrypt's own test CA), on a real nginx and Apache.
//!
//! This is acceptance row 11 (`scripts/acceptance/wsl-row11.sh`). It needs root on a Debian-family machine with systemd,
//! certbot (with the nginx and Apache plugins), pebble, nginx, Apache and curl. `wsl-row11.sh up` starts Pebble and
//! moves the web servers to high ports; this test then drives the text the application itself generates:
//!
//! * the site configuration (`nginx_conf`, `apache_conf`, `create_script`, `add_alias`),
//! * the certbot request script (`certs::letsencrypt_script`), renew, delete, automatic renewal and scan scripts,
//! * the application's own readers on what certbot wrote (`parse_site`, `certbot_managed`, `parse_sites_output`,
//!   `add_alias`, `deletion_script`, `restore_script`, `certs::parse_scan`).
//!
//! The only edits made to the generated scripts are the flags that point certbot at Pebble (see `pebble`). Nothing
//! here talks to Let's Encrypt. Run: `EDGEPANE_TEST_CERTBOT_LIVE=1 cargo test --bin edgepane certbot_live -- --ignored
//! --test-threads=1 --nocapture` (on Windows it goes through `wsl.exe -u root`).
use super::*;
use crate::certs;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static CALLS: AtomicUsize = AtomicUsize::new(0);

/// Written by `wsl-row11.sh up`: PEB_ACME, PEB_ROOT, EP_HTTP, EP_TLS and REQUESTS_CA_BUNDLE.
const ENV: &str = "/tmp/ep-test-pebble/env";

/// Run `script` as root on the Linux machine (through WSL on Windows) with the Pebble environment loaded.
fn exec(script: &str) -> (bool, String) {
    let full = format!(". {ENV}\n{script}");
    let n = CALLS.fetch_add(1, Ordering::SeqCst);
    let mut cmd;
    let mut file = None;
    if cfg!(windows) {
        let f = std::env::temp_dir().join(format!("ep-test-cb-{}-{n}.sh", std::process::id()));
        std::fs::write(&f, full.replace("\r\n", "\n")).unwrap();
        let p = f.to_string_lossy().replace('\\', "/");
        let wsl = format!("/mnt/{}{}", p[..1].to_lowercase(), &p[2..]);
        assert!(!wsl.contains(' '), "the temp directory must not contain spaces: {wsl}");
        cmd = Command::new("wsl.exe");
        cmd.args(["-u", "root", "-e", "sh", "-c", &format!("mkdir -p /tmp/ep-test-pebble/run && cp {wsl} /tmp/ep-test-pebble/run/s{n}.sh && sh /tmp/ep-test-pebble/run/s{n}.sh; rc=$?; rm -f /tmp/ep-test-pebble/run/s{n}.sh; exit $rc")]);
        file = Some(f);
    } else {
        let id = Command::new("id").arg("-u").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&id.stdout).trim(), "0", "this test must run as root");
        cmd = Command::new("sh");
        cmd.args(["-c", &full]);
    }
    let out = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap().wait_with_output().unwrap();
    if let Some(f) = file {
        let _ = std::fs::remove_file(f);
    }
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace('\0', "");
    (out.status.success(), format!("{}{}", text(&out.stdout), text(&out.stderr)))
}

fn ok(script: &str) -> String {
    let (good, out) = exec(script);
    assert!(good, "{script}\n--> {out}");
    out
}

fn gate() -> bool {
    if std::env::var_os("EDGEPANE_TEST_CERTBOT_LIVE").is_none() {
        eprintln!("skipped: set EDGEPANE_TEST_CERTBOT_LIVE=1 after `scripts/acceptance/wsl-row11.sh up`");
        return false;
    }
    let (up, out) = exec("[ -f /tmp/ep-test-pebble/pebble.pid ] && kill -0 \"$(cat /tmp/ep-test-pebble/pebble.pid)\" && command -v certbot >/dev/null");
    assert!(up, "Pebble is not running: run scripts/acceptance/wsl-row11.sh up first. {out}");
    true
}

/// The only changes the harness makes to a generated script: where certbot finds the test CA (Pebble, not Let's
/// Encrypt) and the high ports the web servers listen on. Everything else is the application's text, byte for byte.
fn pebble(script: &str) -> String {
    let flags = "--server \"$PEB_ACME\" --http-01-port \"$EP_HTTP\" --https-port \"$EP_TLS\"";
    let out = script
        .replace("certbot --nginx ", &format!("certbot {flags} --nginx "))
        // certbot-apache always uses port 443 (it ignores --https-port) and 443 is Windows' under WSL: see wsl-row11.sh
        .replace("certbot --apache ", &format!("certbot {flags} --apache-ctl \"$EP_APACHECTL\" --apache "));
    assert_ne!(out, script, "no certbot request line to point at Pebble");
    out
}

struct Sv {
    server: &'static str,
    svc: &'static str,
    dir: &'static str,
    ext: &'static str,
    name: &'static str,
    host: &'static str,
    alias: &'static str,
}
const NG: Sv = Sv { server: "nginx", svc: "nginx", dir: "/etc/nginx", ext: "", name: "ep-test-cb-ng", host: "ep-cert-ng.127-0-0-1.sslip.io", alias: "www.ep-cert-ng.127-0-0-1.sslip.io" };
const AP: Sv = Sv { server: "apache", svc: "apache2", dir: "/etc/apache2", ext: ".conf", name: "ep-test-cb-ap", host: "ep-cert-ap.127-0-0-1.sslip.io", alias: "www.ep-cert-ap.127-0-0-1.sslip.io" };

impl Sv {
    fn available(&self, name: &str) -> String {
        format!("{}/sites-available/{name}{}", self.dir, self.ext)
    }
    fn test_cmd(&self) -> &'static str {
        if self.server == "nginx" { "nginx -t" } else { "apache2ctl configtest" }
    }
    fn apply(&self) -> String {
        web_apply(service_units(self.server), false)
    }
    fn read(&self, path: &str) -> String {
        ok(&format!("cat {}", sq(path)))
    }
    /// Remove everything this test may have left: its sites, archives and certificates (only names starting ep-test-cb or ep-cert).
    fn wipe(&self) {
        ok(&format!(
            r#"systemctl stop {svc} >/dev/null 2>&1 || true
for n in {names}; do rm -f {d}/sites-enabled/$n* {d}/sites-available/$n* {d}/sites-available/.$n* {d}/sites-enabled/.$n*; done
for a in {d}/.edgepane-site-*; do [ -d "$a" ] && grep -q ep-test-cb "$a/original" 2>/dev/null && rm -rf "$a"; done
rm -rf /var/www/edgepane/ep-test-cb*
for h in {host} ep-cert-neg.no-such-host.example.com; do [ -d /etc/letsencrypt/live/$h ] && certbot delete --non-interactive --cert-name $h >/dev/null 2>&1; done
rm -f /etc/letsencrypt/renewal/ep-cert-* /etc/cron.d/certbot-renew.ep-test-aside
true"#,
            svc = self.svc,
            d = self.dir,
            names = format!("{} {}-neg", self.name, self.name),
            host = self.host
        ));
    }
    fn http_get(&self, host: &str) -> (u16, String) {
        let (_, out) = exec(&format!("curl -s -i -m 8 -H 'Host: {host}' http://127.0.0.1:$EP_HTTP/"));
        (code(&out), out)
    }
    /// HTTPS through the Pebble root, as a browser that trusts only the test CA would.
    fn https_get(&self, host: &str) -> (u16, String) {
        let (_, out) = exec(&format!("curl -sS -i -m 8 --cacert \"$PEB_ROOT\" --resolve {host}:$EP_TLS:127.0.0.1 https://{host}:$EP_TLS/ 2>&1"));
        (code(&out), out)
    }
    /// The serial of the certificate the server hands out right now.
    fn served_serial(&self, host: &str) -> String {
        let (_, out) = exec(&format!("echo | openssl s_client -connect 127.0.0.1:$EP_TLS -servername {host} 2>/dev/null | openssl x509 -noout -serial"));
        out.trim().to_string()
    }
    fn file_serial(&self, host: &str) -> String {
        ok(&format!("openssl x509 -noout -serial -in /etc/letsencrypt/live/{host}/cert.pem")).trim().to_string()
    }
    fn create(&self, name: &str, host: &str, alias: Option<&str>) -> String {
        let site: NewSite = serde_json::from_value(serde_json::json!({ "server": self.server, "name": name, "domain": host, "kind": "static", "port": 3100, "allowIp": null })).unwrap();
        let dir = format!("{PROJECTS_ROOT}/{name}");
        let mut conf = if self.server == "nginx" { nginx_conf(&site, &dir) } else { apache_conf(&site, &dir) };
        if let Some(a) = alias {
            conf = add_alias(self.server, &conf, host, a).unwrap();
        }
        // the web servers listen on high ports here, exactly as the existing real-server tests do
        conf = conf.replace("listen 80;", "listen 38080;").replace("listen [::]:80;", "listen [::]:38080;").replace("<VirtualHost *:80>", "<VirtualHost *:38080>");
        let script = create_script(&site, name, &dir, &dir, false).replace("@B64@", &b64(&conf));
        ok(&script);
        conf
    }
}

fn ctl(s: &Sv) -> &'static str {
    if s.server == "apache" { " --apache-ctl \"$EP_APACHECTL\"" } else { "" }
}

fn code(out: &str) -> u16 {
    out.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0)
}

/// The application's own listing of the server's websites (`SITES_SCRIPT` and its parser).
fn site_list() -> Sites {
    parse_sites_output(&ok(SITES_SCRIPT))
}

fn certs_json() -> serde_json::Value {
    let out = ok(certs::SCAN);
    serde_json::to_value(certs::parse_scan(&out)).unwrap()
}

fn cert_of(scan: &serde_json::Value, name: &str) -> Option<serde_json::Value> {
    scan["certs"].as_array().unwrap().iter().find(|c| c["name"] == name).cloned()
}

#[test]
#[ignore = "real certbot against Pebble, nginx and Apache, as root; EDGEPANE_TEST_CERTBOT_LIVE=1 after wsl-row11.sh up"]
fn real_certbot_nginx_against_pebble() {
    if !gate() {
        return;
    }
    run(&NG);
}

#[test]
#[ignore = "real certbot against Pebble, nginx and Apache, as root; EDGEPANE_TEST_CERTBOT_LIVE=1 after wsl-row11.sh up"]
fn real_certbot_apache_against_pebble() {
    if !gate() {
        return;
    }
    run(&AP);
}

fn run(s: &Sv) {
    s.wipe();
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| flow(s)));
    s.wipe();
    if let Err(e) = res {
        std::panic::resume_unwind(e);
    }
}

fn flow(s: &Sv) {
    let (host, alias) = (s.host, s.alias);
    let nginx = s.server == "nginx";
    let plugin_pkg = if nginx { "python3-certbot-nginx" } else { "python3-certbot-apache" };
    eprintln!("== {}: site made by the application's own configuration text", s.server);
    let before = s.create(s.name, host, Some(alias));
    let (c, body) = s.http_get(host);
    assert_eq!(c, 200, "{body}");
    assert!(body.contains(&format!("<h1>{}</h1>", s.name)), "{body}");
    assert_eq!(s.http_get(alias).0, 200, "the alias answers too");

    // (a) issuance with the plugin; the Apache run starts without its plugin so the application's installer step runs for real
    if !nginx {
        ok(&format!("DEBIAN_FRONTEND=noninteractive apt-get remove -y {plugin_pkg} >/dev/null 2>&1; ! certbot plugins 2>&1 | grep -qi '^\\* apache'"));
    }
    let script = certs::letsencrypt_script(s.server, "ep-test@example.com", &[host.to_string(), alias.to_string()], true);
    let (good, out) = exec(&format!("set -e\n{}", pebble(&script)));
    eprintln!("---- request output\n{out}\n----");
    assert!(good, "{out}");
    assert!(out.contains("Certificate installed."), "{out}");
    assert!(out.contains("Successfully received certificate"), "{out}");
    assert_eq!(out.contains("Installing certbot..."), !nginx, "the installer step runs only when the plugin is missing: {out}");
    ok(&format!("certbot plugins 2>&1 | grep -qi '^\\* {}'", if nginx { "nginx" } else { "apache" }));
    ok(&format!("test -f /etc/letsencrypt/live/{host}/fullchain.pem && test -f /etc/letsencrypt/live/{host}/privkey.pem && test -f /etc/letsencrypt/renewal/{host}.conf"));
    let (c, resp) = s.https_get(host);
    assert_eq!(c, 200, "{resp}");
    assert!(resp.contains(&format!("<h1>{}</h1>", s.name)), "{resp}");
    assert_eq!(s.https_get(alias).0, 200, "the alias is on the certificate");
    let cert = ok(&format!("echo | openssl s_client -connect 127.0.0.1:$EP_TLS -servername {host} 2>/dev/null | openssl x509 -noout -subject -issuer -serial -ext subjectAltName"));
    eprintln!("served certificate:\n{cert}");
    assert!(cert.contains(host) && cert.contains(&format!("DNS:{alias}")), "{cert}");

    // (b) what the application does with the file certbot edited
    let list = site_list();
    let mine: Vec<&Site> = list.sites.iter().filter(|x| x.file.contains(s.name)).collect();
    assert!(!mine.is_empty(), "the site list shows the site");
    let site = mine.iter().find(|x| x.ssl).unwrap_or_else(|| panic!("one file carries the HTTPS listener: {mine:?}\n{}\n{}", ok(&format!("cat {}/sites-enabled/*", s.dir)), list.unreadable.join(",")));
    assert!(site.certbot, "the app sees a Certbot-managed site");
    assert!(site.domains.iter().any(|d| d == host) && site.domains.iter().any(|d| d == alias), "{:?}", site.domains);
    assert!(site.cert.as_deref().unwrap_or("").starts_with(&format!("/etc/letsencrypt/live/{host}/")), "{:?}", site.cert);
    let file = site.file.clone();
    let text = s.read(&file);
    assert!(parse_site(s.server, &text).is_some_and(|p| p.certbot));
    assert!(certbot_managed(&text));
    let err = add_alias(s.server, &text, host, "new.ep-cert.127-0-0-1.sslip.io").unwrap_err();
    assert_eq!(err, certbot_refusal(), "adding a name is refused with the documented message");
    // site_add_domain edits every file of the website (an Apache pair), so one refusal refuses the whole change. Certbot
    // leaves the plain-HTTP Apache file with only Rewrite lines and no "managed by Certbot" marker, so on its own it is not refused.
    let mut refused = 0;
    for m in &mine {
        let t = s.read(&m.file);
        assert!(parse_site(s.server, &t).is_some(), "{}", m.file);
        if certbot_managed(&t) {
            assert_eq!(add_alias(s.server, &t, host, "x.example.com").unwrap_err(), certbot_refusal());
            refused += 1;
        }
    }
    assert!(refused >= 1, "some file of the website is recognised as Certbot-managed");
    assert!(!nginx || mine.len() == 1, "certbot edits the single nginx file in place");
    assert!(nginx || mine.len() == 2, "certbot's Apache plugin writes a second -le-ssl file: {:?}", mine.iter().map(|m| &m.file).collect::<Vec<_>>());
    let (good, out) = exec(&format!("{} 2>&1", s.test_cmd()));
    assert!(good, "{out}");

    // delete, then restore, the certbot-edited website (all its files together, like site_delete)
    let mut files: Vec<(String, String)> = vec![(file.clone(), text.clone())];
    for sib in &site.siblings {
        files.push((sib.clone(), s.read(sib)));
    }
    let pairs: Vec<(&str, &str)> = files.iter().map(|(f, t)| (f.as_str(), t.as_str())).collect();
    let (good, out) = exec(&deletion_script(&pairs).unwrap());
    assert!(good, "{out}");
    assert_ne!(s.https_get(host).0, 200, "the whole website is off");
    let archives = ok(ARCHIVES_SCRIPT);
    let found: Vec<(ArchivedSite, Site)> = parse_archives(&archives).into_iter().filter(|(a, _)| a.original.contains(s.name)).collect();
    assert_eq!(found.len(), files.len(), "{archives}");
    let (_, _, test) = deletion_target(&file).unwrap();
    assert!(found.iter().any(|(_, a)| a.certbot), "an archived copy is still read as Certbot-managed");
    for (entry, _) in &found {
        let exempt: Vec<String> = entry.members.iter().filter(|m| **m != entry.original).cloned().collect();
        let (good, out) = exec(&restore_script(&entry.archive, &entry.original, &entry.domains, &exempt, SITE_GLOBS, test, &s.apply(), super::configs::stage_fn(s.server)));
        assert!(good, "{out}");
    }
    for (f, t) in &files {
        assert_eq!(&s.read(f), t, "{f} comes back byte for byte");
    }
    let (c, resp) = s.https_get(host);
    assert_eq!(c, 200, "the restored website serves HTTPS again: {resp}");
    assert!([200, 301].contains(&s.http_get(host).0), "plain HTTP still answers");
    assert_ne!(before, text, "certbot did change the file");

    // (f) the application's scan of the certificate
    let scan = certs_json();
    let c = cert_of(&scan, host).unwrap_or_else(|| panic!("{scan}"));
    assert_eq!(c["kind"], "letsencrypt");
    assert_eq!(c["auth"], s.server, "the renewal type certbot recorded");
    assert_eq!(c["domains"], serde_json::json!([host, alias]));
    assert_eq!(c["used"], true, "a site's config points at it");
    assert_eq!(c["selfSigned"], false);
    assert!(c["daysLeft"].as_i64().unwrap() > 300, "{c}");
    assert!(c["expires"].as_i64().unwrap() > 0 && c["notAfter"].as_str().unwrap().contains("GMT"), "{c}");
    assert_eq!(scan["renewal"], "timer", "certbot.timer is what renews on this machine");
    assert!(scan["tools"].as_array().unwrap().iter().any(|t| t == "certbot"));
    eprintln!("scan: {c}");

    // (c) renewal: the application's renew script replaces the certificate and the server serves the new one
    let old = s.file_serial(host);
    assert_eq!(s.served_serial(host), old);
    let renew = certs::renew_script(Some(host), false, true).unwrap();
    let (good, out) = exec(&format!("set -e\n{}", renew.replace("certbot renew --non-interactive", &format!("certbot renew --non-interactive{}", ctl(s)))));
    eprintln!("---- renew output\n{out}\n----");
    assert!(good, "{out}");
    let new = s.file_serial(host);
    assert_ne!(new, old, "force renewal replaced the certificate");
    assert_eq!(s.served_serial(host), new, "and the web server serves the new one");
    assert_eq!(s.https_get(host).0, 200);
    // The reload the application appends is what makes the server pick the certificate up when certbot's own
    // installer does not (`--installer none`): without it the old certificate is still served, with it the new one.
    let no_installer = |t: &str| t.replace("certbot renew --non-interactive", &format!("certbot renew --non-interactive --installer none --authenticator {}{}", s.server, ctl(s)));
    let without_reload: String = renew.lines().filter(|l| !l.starts_with("systemctl reload")).collect::<Vec<_>>().join("\n");
    assert_ne!(without_reload.len(), renew.len(), "the reload lines were found");
    let (good, out) = exec(&format!("set -e\n{}", no_installer(&without_reload)));
    assert!(good, "{out}");
    let (stale_new, stale_served) = (s.file_serial(host), s.served_serial(host));
    assert_ne!(stale_new, new, "renewed again");
    assert_eq!(stale_served, new, "control: with no reload the server still serves the previous certificate");
    let (good, out) = exec(&format!("set -e\n{}", no_installer(&renew)));
    assert!(good, "{out}");
    let (again_file, again_served) = (s.file_serial(host), s.served_serial(host));
    assert_ne!(again_file, stale_new);
    assert_eq!(again_served, again_file, "the application's reload serves the new certificate");
    // a dry run (the app's "test renewal") against the same test CA
    let dry = certs::renew_script(None, true, false).unwrap();
    let (good, out) = exec(&dry.replace("certbot renew --non-interactive", &format!("certbot renew --non-interactive --server \"$PEB_ACME\"{}", ctl(s))));
    assert!(good && out.contains("simulated renewal"), "{out}");

    // (d) automatic renewal: the timer branch for real, then the cron branch with the timer hidden
    let (good, out) = exec(certs::AUTORENEW);
    assert!(good, "{out}");
    assert!(out.contains("certbot.timer is enabled."), "{out}");
    let timers = ok("systemctl list-timers certbot.timer --no-pager; systemctl is-enabled certbot.timer");
    assert!(timers.contains("certbot.timer") && timers.trim_end().ends_with("enabled"), "{timers}");
    ok("systemd-analyze verify /usr/lib/systemd/system/certbot.timer /usr/lib/systemd/system/certbot.service");
    if nginx {
        cron_branch(s, host);
    }

    // (e) delete: the website goes first (a site may not point at a certificate that is removed), then the certificate
    let (good, out) = exec(&deletion_script(&pairs).unwrap());
    assert!(good, "{out}");
    let del = certs::delete_script(host).unwrap();
    let (good, out) = exec(&format!("set -e\n{del}"));
    eprintln!("---- delete output\n{out}\n----");
    assert!(good, "{out}");
    let left = ok(&format!("ls /etc/letsencrypt/live /etc/letsencrypt/archive /etc/letsencrypt/renewal"));
    assert!(!left.contains(host), "{left}");
    let scan = certs_json();
    assert!(cert_of(&scan, host).is_none(), "{scan}");

    if nginx {
        negative(s);
    }
}

/// The cron entry the application writes when there is no systemd timer: it parses, and its command (with the deploy
/// hook) really runs `certbot renew` and reloads the web server. Run with cron's own tiny environment.
fn cron_branch(s: &Sv, host: &str) {
    let shim = "/tmp/ep-test-pebble/shim";
    ok(&format!(
        "mkdir -p {shim}\ncat > {shim}/systemctl <<'SHIM'\n#!/bin/sh\n[ \"$1\" = list-unit-files ] && exit 0\nexec /usr/bin/systemctl \"$@\"\nSHIM\nchmod +x {shim}/systemctl\n[ ! -e /etc/cron.d/certbot-renew ] || mv /etc/cron.d/certbot-renew /etc/cron.d/certbot-renew.ep-test-aside"
    ));
    let (good, out) = exec(&format!("PATH={shim}:$PATH\n{}", certs::AUTORENEW));
    assert!(good && out.contains("Added /etc/cron.d/certbot-renew"), "{out}");
    let cron = ok("cat /etc/cron.d/certbot-renew; stat -c '%a' /etc/cron.d/certbot-renew");
    ok("rm -f /etc/cron.d/certbot-renew; [ ! -e /etc/cron.d/certbot-renew.ep-test-aside ] || mv /etc/cron.d/certbot-renew.ep-test-aside /etc/cron.d/certbot-renew");
    let mut lines = cron.lines();
    let entry = lines.next().unwrap();
    assert_eq!(lines.next(), Some("644"), "{cron}");
    let f: Vec<&str> = entry.splitn(7, ' ').collect();
    assert_eq!(f.len(), 7, "{entry}");
    assert_eq!(&f[..6], ["17", "3,15", "*", "*", "*", "root"], "{entry}");
    let cmd = f[6];
    assert!(cmd.starts_with("certbot renew --quiet --deploy-hook \"") && cmd.ends_with('"'), "{cmd}");
    // run the command as cron would (/bin/sh, a bare environment), forcing the renewal and turning certbot's own
    // installer off so that only the deploy hook can make the server pick the certificate up
    let old = s.file_serial(host);
    let run = format!("env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin SHELL=/bin/sh REQUESTS_CA_BUNDLE=\"$REQUESTS_CA_BUNDLE\" /bin/sh -c {}", sq(&format!("{cmd} --installer none --authenticator nginx --no-random-sleep-on-renew --force-renewal --cert-name {host}")));
    let (good, out) = exec(&run);
    assert!(good, "{out}");
    let new = s.file_serial(host);
    assert_ne!(new, old, "the cron command renewed the certificate");
    assert_eq!(s.served_serial(host), new, "and its deploy hook reloaded the web server");
}

/// A name that does not resolve: certbot's real error reaches the job log, nothing says it worked, the site is untouched.
fn negative(s: &Sv) {
    let host = "ep-cert-neg.no-such-host.example.com";
    let name = format!("{}-neg", s.name);
    let before = s.create(&name, host, None);
    let file = s.available(&name);
    let on_disk = s.read(&file);
    let script = certs::letsencrypt_script(s.server, "ep-test@example.com", &[host.to_string()], true);
    let (good, out) = exec(&format!("set -e\n{}", pebble(&script)));
    eprintln!("---- negative request output\n{out}\n----");
    assert!(!good, "a name that does not resolve must fail: {out}");
    assert!(!out.contains("Certificate installed."), "no success line: {out}");
    assert!(out.contains("Requesting a certificate..."), "{out}");
    assert!(out.contains("Certbot failed to authenticate some domains") && (out.contains("no such host") || out.contains("NXDOMAIN")), "certbot's own reason is in the output: {out}");
    assert!(out.contains(host), "{out}");
    assert_eq!(s.read(&file), on_disk, "the site configuration was left as it was");
    assert_eq!(on_disk, ok(&format!("cat {}", sq(&s.available(&name)))));
    let _ = before;
    ok(&format!("{}", s.test_cmd()));
    assert_eq!(s.http_get(host).0, 200, "and still serves");
    assert!(!ok("ls /etc/letsencrypt/live").contains("ep-cert-neg"), "no certificate was made");
}
