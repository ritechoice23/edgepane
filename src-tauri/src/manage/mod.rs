//! Higher-level server management: websites (nginx / apache) and structured
//! configuration editing. Everything is plain SSH exec, like the rest of the app.

use base64::Engine;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::commands::{conn, safe_name, AppState, Res};
use crate::deploy::{self, AppSpec};
use crate::ssh::sq;

mod sites;
mod configs;

pub use sites::*;
pub use configs::*;

// --------------------------------------------------------------- helpers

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
