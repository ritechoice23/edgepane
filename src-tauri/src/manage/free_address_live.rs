// Free-address checks that need real web servers and a real sshd (scripts/acceptance/wsl-row10.sh). A child module of
// `sites`, test-only, so it can call the same private functions the app calls.
//
// Nothing here starts a server. The two ignored tests only hand data across the line between the app's code and a shell:
//   emit_row10_fixtures   writes the configuration text the app generates (and the save scripts it sends) to files
//   verify_row10_results  reads what the real servers and sshd printed and runs the app's own parser over it
// The ordinary tests at the bottom pin the defects that the live run found.
use super::*;
use std::path::{Path, PathBuf};

/// A name in the form the app makes for a loopback address (`<site>.<a-b-c-d>.sslip.io`).
const DOMAIN: &str = "ep-free.127-0-0-1.sslip.io";
/// Where the shell keeps the private web servers' files.
const BASE: &str = "/tmp/ep-test-fa";
const UPSTREAM_PORT: u16 = 39080;

fn fa_site(server: &str, kind: &str, allow: Option<&str>) -> NewSite {
    serde_json::from_value(serde_json::json!({ "server": server, "name": "ep-free", "domain": DOMAIN, "kind": kind, "port": UPSTREAM_PORT, "allowIp": allow })).unwrap()
}

/// What `site_create` writes, moved to a private port the way the existing real-server tests do it.
fn fa_conf(server: &str, kind: &str, allow: Option<&str>, port: u16) -> String {
    let s = fa_site(server, kind, allow);
    let root = format!("{BASE}/www");
    let c = if server == "nginx" { nginx_conf(&s, &root) } else { apache_conf(&s, &root) };
    c.replace("listen 80;", &format!("listen {port};")).replace("listen [::]:80;", &format!("listen [::]:{port};")).replace("<VirtualHost *:80>", &format!("<VirtualHost *:{port}>"))
}

fn put(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text.replace("\r\n", "\n")).unwrap();
}

/// A site file broken the way a real mistake would be, so the web server's own test refuses it.
fn broken(server: &str, text: &str) -> String {
    let b = if server == "nginx" { text.replacen("server {", "server {\n    bogus_directive on;", 1) } else { text.replace("</VirtualHost>", "") };
    assert_ne!(b, text);
    b
}

#[test]
#[ignore = "writes the fixtures used by scripts/acceptance/wsl-row10.sh"]
fn emit_row10_fixtures() {
    let out = PathBuf::from(std::env::var("EP_EMIT_OUT").expect("EP_EMIT_OUT")).join("row10");
    std::fs::create_dir_all(&out).unwrap();
    let port: u16 = std::env::var("EP_FA_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(39000);
    assert!((39000..39100).contains(&port));
    for server in ["nginx", "apache"] {
        let site_file = format!("{BASE}/{server}/conf.d/10-site.conf");
        for kind in ["static", "proxy"] {
            // what a new free-address site gets: limited to the address the user connects from (here 127.0.0.1)
            let private = fa_conf(server, kind, Some("127.0.0.1"), port);
            put(&out, &format!("{server}.{kind}.private.conf"), &private);
            // site_access does exactly this to the file: apply_access with the new address, or with none
            let via = |ip: Option<&str>| apply_access(server, &private, ip).unwrap();
            put(&out, &format!("{server}.{kind}.open.conf"), &via(None));
            put(&out, &format!("{server}.{kind}.ip2.conf"), &via(client_ip("127.0.0.2").ok().as_deref()));
            put(&out, &format!("{server}.{kind}.v6.conf"), &via(client_ip("::1").ok().as_deref()));
            // an open site created without any access block must equal "private, then opened"
            assert_eq!(fa_conf(server, kind, None, port), via(None), "{server} {kind}: creating open and opening later give the same file");
        }
        // the save the app sends for a change of access, and for a file the server refuses
        let private = fa_conf(server, "static", Some("127.0.0.1"), port);
        let check = if server == "nginx" { format!("nginx -p {BASE}/nginx -c {BASE}/nginx/nginx.conf -t 2>&1") } else { format!("apache2 -t -f {BASE}/apache/httpd.conf -d {BASE}/apache 2>&1") };
        let apply = if server == "nginx" { format!("nginx -p {BASE}/nginx -c {BASE}/nginx/nginx.conf -s reload") } else { format!("apache2 -k graceful -f {BASE}/apache/httpd.conf -d {BASE}/apache") };
        for (name, content) in [("ok", apply_access(server, &private, Some("127.0.0.2")).unwrap()), ("bad", broken(server, &private))] {
            let files = [super::super::configs::FileEdit { path: site_file.clone(), content, expected: Some(private.clone()), temp_link: None }];
            let script = super::super::configs::checked_script(&files, Some(&check), Some(&apply));
            put(&out, &format!("{server}.save-{name}.sh"), &script);
            std::fs::write(out.join(format!("{server}.save-{name}.payload")), super::super::configs::save_payload(&files)).unwrap();
        }
    }
    // addresses site_access must refuse before it touches anything (the file is read only after this check)
    let refused = ["999.1.1.1", "0.0.0.0", "::", "224.0.0.1", "1.2.3.4; deny all", "1.2.3.4\nallow all", "1.2.3.4/24", "example.com", "", "all", "1.2.3"];
    let mut report = String::new();
    for bad in refused {
        let r = client_ip(bad);
        assert!(r.is_err(), "{bad:?} must be refused, got {r:?}");
        report += &format!("refused {:?}\n", bad);
    }
    put(&out, "badip.txt", &report);
    std::fs::write(out.join("probe.sh"), ADDRESS_PROBE).unwrap();
    // the command line Conn::wrap_as builds for a command that needs no sudo
    std::fs::write(out.join("probe.cmd"), format!("sh -c {}", crate::ssh::sq(ADDRESS_PROBE))).unwrap();
    // the shell reads the fixture names back from here so the script and the test cannot drift apart
    put(&out, "domain", DOMAIN);
}

/// What the shell captured, read by the app's own parser. Files in EP_ROW10_RESULTS (all printed by the app's probe through a
/// real sshd, except addr.probe, which is the probe run directly on the machine):
///   direct.probe  source 127.0.0.2     user.probe  source 198.18.0.7 (public-looking)    eth.probe  this machine's private address
///   dual.probe    sshd on both families, reached over IPv4     v6.probe  over IPv6 (optional)
///   jump.probe    through a bastion whose address is 198.18.0.9      addr.probe  real `ip -4 -o addr show scope global`
#[test]
#[ignore = "reads what scripts/acceptance/wsl-row10.sh captured"]
fn verify_row10_results() {
    let dir = PathBuf::from(std::env::var("EP_ROW10_RESULTS").expect("EP_ROW10_RESULTS"));
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap_or_else(|e| panic!("{n}: {e}"));
    let first = |n: &str| read(n).lines().next().unwrap_or("").to_string();
    let ip = |n: &str| read(n).trim().parse::<std::net::IpAddr>().unwrap();
    let mut said = String::new();
    let mut line = |what: &str, _file: &str, me: Option<std::net::IpAddr>, first: String| said += &format!("{what}: sshd gave {first:?}; the app reads {me:?}\n");

    // a loopback source parses as "unknown": the app cannot offer 127.0.0.2 as "your address", by design
    let (me, _) = parse_probe(&read("direct.probe"));
    line("source 127.0.0.2", "direct.probe", me, first("direct.probe"));
    assert!(read("direct.probe").contains("@@CLIENT 127.0.0.2\n"), "{}", read("direct.probe"));
    assert_eq!(me, None);
    // a public-looking source is accepted, and accepted again as an access address
    let user = ip("expect-user");
    let (me, _) = parse_probe(&read("user.probe"));
    line("source 198.18.0.7", "user.probe", me, first("user.probe"));
    assert_eq!(me, Some(user));
    assert_eq!(client_ip(&user.to_string()).unwrap(), user.to_string());
    if dir.join("expect-eth").exists() {
        let eth = ip("expect-eth");
        let (me, _) = parse_probe(&read("eth.probe"));
        line("source = the private address", "eth.probe", me, first("eth.probe"));
        assert_eq!(me, Some(eth));
        assert_eq!(client_ip(&eth.to_string()).unwrap(), eth.to_string());
    }
    // no ::ffff: form: it would never match an IPv4 socket and would lock the user out of their own site
    let (me, _) = parse_probe(&read("dual.probe"));
    line("dual-stack sshd over IPv4", "dual.probe", me, first("dual.probe"));
    assert!(!read("dual.probe").contains("::ffff:"));
    if dir.join("v6.probe").exists() {
        let (me, _) = parse_probe(&read("v6.probe"));
        line("over IPv6", "v6.probe", me, first("v6.probe"));
        let me = me.expect("an IPv6 source is read");
        assert!(me.is_ipv6());
        assert_eq!(client_ip(&me.to_string()).unwrap(), me.to_string());
    }
    // a bastion: the parser alone would take its address for the user's; site_address throws it away
    let bastion = ip("expect-bastion");
    let (me, _) = parse_probe(&read("jump.probe"));
    line("through a bastion", "jump.probe", me, first("jump.probe"));
    assert_eq!(me, Some(bastion), "the parser cannot tell a bastion from the user; only Conn::via_jump() can");
    assert_ne!(me, Some(user));
    let reported = client_to_show(true, me);
    assert_eq!(reported, None, "through a bastion the address is never offered as the user's");
    assert_eq!(client_to_show(false, me), Some(bastion.to_string()), "(a direct connection would offer it)");

    // the server-address half: the app's script on this machine
    let (me, addrs) = parse_probe(&read("addr.probe"));
    let (picked, private) = pick_address(None, &addrs);
    said += &format!("ip -4 -o addr show scope global gave {addrs:?} (SSH_CLIENT unset: {me:?}); picked {picked:?}, private={private}\n");
    assert!(!addrs.is_empty());
    // whichever kind of machine this is: a public address is chosen and not flagged; with only private ones the app says so
    match addrs.iter().find(|a| !private_v4(**a)) {
        Some(public) => {
            assert_eq!((picked, private), (Some(*public), false), "a public address is preferred over the private ones");
            said += &format!("this machine has a public address ({public}): the app picked it and did not flag it\n");
        }
        None => {
            assert!(private && picked.is_some(), "only private addresses: the app uses one and flags it");
            said += "this machine has only private addresses: the app flagged the choice as private\n";
        }
    }
    assert_eq!(me, None);
    std::fs::write(dir.join("verify.txt"), &said).unwrap();
    println!("{said}");
}

#[test]
fn the_noindex_header_is_sent_on_error_pages_too() {
    // a refused request is a 403 page: without `always` (Apache) it would carry no header at all
    let apache = fa_conf("apache", "static", Some("127.0.0.1"), 80);
    assert!(apache.contains("Header always set X-Robots-Tag \"noindex, nofollow\""), "{apache}");
    let nginx = fa_conf("nginx", "static", Some("127.0.0.1"), 80);
    assert!(nginx.contains("add_header X-Robots-Tag \"noindex, nofollow\" always;"), "{nginx}");
}

#[test]
fn the_wsl_nat_machine_has_no_public_address() {
    // real output of the probe on the WSL2 test machine while it was behind NAT (a `lo` address of the DNS stub and eth)
    let (me, addrs) = parse_probe("@@CLIENT \n@@ADDR 10.255.255.254\n@@ADDR 10.0.23.191\n");
    assert_eq!(me, None);
    let (picked, private) = pick_address(None, &addrs);
    assert!(private, "no public address: the app says so");
    assert!(picked.is_some_and(private_v4));
}
