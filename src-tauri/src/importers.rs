//! Bring servers in from other tools: PuTTY (saved sessions in the Windows registry), FileZilla (its site manager)
//! and any CSV or JSON file. The OpenSSH config has its own module (`sshconfig`) because of jump hosts.
//!
//! Names, addresses, ports, user names and key file paths come across. A saved password (FileZilla, or a password
//! column) is imported only when the user ticks the box, and goes straight into the encrypted vault: it is never
//! sent to the page or written to the server list. With a key file it is saved as that key's passphrase. Nothing in
//! the source is changed.

use std::collections::HashMap;

use serde::Serialize;
use tauri::State;

use crate::commands::{read_profiles, write_profiles, AppState, Profile, Res};

/// One server read from a source, before it is checked.
#[derive(Clone, Default, PartialEq)]
struct Parsed {
    name: String,
    host: String,
    port: u16,
    user: Option<String>,
    key_path: Option<String>,
    /// the saved password (or, with a key file, its passphrase). Goes only into the encrypted vault, never to the page.
    password: Option<String>,
}

// Saved passwords are wiped from memory as soon as the entry is dropped.
impl Drop for Parsed {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.iter_mut().for_each(|p| p.zeroize());
    }
}

// A password must not end up in a log or a panic message by way of {:?}.
impl std::fmt::Debug for Parsed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parsed").field("name", &self.name).field("host", &self.host).field("port", &self.port).field("user", &self.user).field("key_path", &self.key_path).field("password", &self.password.as_ref().map(|_| "<hidden>")).finish()
    }
}

/// What a parser found.
#[derive(Default, Debug)]
struct Outcome {
    items: Vec<Parsed>,
    /// entries that were left out, each with the reason
    skipped: Vec<String>,
    /// saved passwords the source held that could not be read (FileZilla protects them with a master password)
    unreadable: usize,
    notes: Vec<String>,
}

const MAX_FILE: u64 = 2 * 1024 * 1024;
/// More servers than this in one import is not a server list; the dialog would also be unusable.
const MAX_SERVERS: usize = 2000;

// ------------------------------------------------------------------ checks

/// A server needs a sane address, port, user name and key path. Imported files are not trusted, so these are
/// allow-lists of characters rather than lists of bad ones. Returns the reason when something does not pass.
fn check(p: &Parsed) -> Result<(), String> {
    let host_ok = |c: char| c.is_ascii_alphanumeric() || ".-_:[]%".contains(c);
    if p.host.is_empty() || p.host.len() > 253 || p.host.starts_with('-') || !p.host.chars().all(host_ok) {
        return Err(format!("“{}” is not a usable address", p.host.chars().take(60).collect::<String>()));
    }
    if p.port == 0 {
        return Err("the port is not valid".into());
    }
    if let Some(u) = &p.user {
        let user_ok = |c: char| c.is_ascii_alphanumeric() || "._-@\\+".contains(c);
        if u.is_empty() || u.len() > 64 || u.starts_with('-') || !u.chars().all(user_ok) {
            return Err(format!("“{}” is not a usable user name", u.chars().take(60).collect::<String>()));
        }
    }
    if let Some(k) = &p.key_path {
        if crate::ssh::is_network_path(k) {
            return Err("its key file is on a network share, which is not used".into());
        }
        if k.len() > 500 || k.chars().any(char::is_control) {
            return Err("its key file path is not valid".into());
        }
    }
    Ok(())
}

fn text(s: Option<&str>) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

// ------------------------------------------------------------------- PuTTY

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Read the output of `reg query HKCU\Software\SimonTatham\PuTTY\Sessions /s`.
fn parse_putty(reg: &str) -> Outcome {
    let mut out = Outcome::default();
    let mut sessions: Vec<(String, HashMap<String, String>)> = Vec::new();
    for line in reg.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with("HKEY_") {
            // one saved session per subkey of ...\Sessions
            match line.split_once("\\Sessions\\") {
                Some((_, name)) if !name.contains('\\') => sessions.push((url_decode(name.trim()), HashMap::new())),
                _ => sessions.push((String::new(), HashMap::new())),
            }
            continue;
        }
        let t = line.trim_start();
        let Some(at) = t.find("    REG_") else { continue };
        let (name, rest) = (&t[..at], &t[at + 4..]);
        let data = rest.split_once("    ").map(|(_, d)| d.trim_end()).unwrap_or("");
        let ty = rest.split_whitespace().next().unwrap_or("");
        let value = if ty == "REG_DWORD" { u32::from_str_radix(data.trim_start_matches("0x"), 16).map(|n| n.to_string()).unwrap_or_default() } else { data.to_string() };
        if let Some((_, map)) = sessions.last_mut() {
            map.insert(name.to_string(), value);
        }
    }
    for (name, v) in sessions.into_iter().filter(|(n, _)| !n.is_empty()) {
        if name == "Default Settings" {
            continue;
        }
        let proto = v.get("Protocol").map(|p| p.to_lowercase()).unwrap_or_else(|| "ssh".into());
        if proto != "ssh" {
            out.skipped.push(format!("{name}: a {proto} session, not SSH"));
            continue;
        }
        let mut host = v.get("HostName").cloned().unwrap_or_default();
        let mut user = text(v.get("UserName").map(String::as_str));
        if user.is_none() {
            // PuTTY accepts user@host in the host box
            if let Some((u, h)) = host.clone().split_once('@') {
                user = text(Some(u));
                host = h.to_string();
            }
        }
        if host.trim().is_empty() {
            out.skipped.push(format!("{name}: no host name"));
            continue;
        }
        if v.get("ProxyMethod").is_some_and(|m| m != "0") && v.get("ProxyHost").is_some_and(|h| !h.is_empty()) {
            out.notes.push(format!("{name} uses a proxy in PuTTY. The proxy is not imported."));
        }
        out.items.push(Parsed {
            name: name.clone(),
            host: host.trim().to_string(),
            port: v.get("PortNumber").and_then(|p| p.parse().ok()).filter(|p| *p > 0).unwrap_or(22),
            user,
            key_path: text(v.get("PublicKeyFile").map(String::as_str)),
            password: None,
        });
    }
    out
}

/// PuTTY's saved sessions as `reg query` prints them (Windows only).
#[cfg(windows)]
fn putty_text() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new("reg").args(["query", r"HKCU\Software\SimonTatham\PuTTY\Sessions", "/s"]).creation_flags(0x0800_0000).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(not(windows))]
fn putty_text() -> Option<String> {
    None
}

// -------------------------------------------------------------- FileZilla

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// The text of the first `<tag>…</tag>` in `s`.
fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = s.find(&open)? + open.len();
    let end = s[start..].find(&format!("</{name}>"))? + start;
    Some(&s[start..end])
}

enum Pass {
    None,
    Plain(String),
    /// protected with a master password, or in a form this cannot read
    Unreadable,
}

/// A site's saved password. FileZilla stores it base64-encoded, not encrypted, unless a master password is set
/// (`encoding="crypt"`), which cannot be read without that password.
fn filezilla_password(block: &str) -> Pass {
    let Some(at) = block.find("<Pass") else { return Pass::None };
    let rest = &block[at + 5..];
    let Some(close) = rest.find('>') else { return Pass::None };
    let (attrs, after) = (&rest[..close], &rest[close + 1..]);
    if attrs.ends_with('/') {
        return Pass::None; // <Pass/>
    }
    let body = after.split("</Pass>").next().unwrap_or("");
    if body.trim().is_empty() {
        return Pass::None;
    }
    if attrs.contains("encoding=\"base64\"") {
        use base64::Engine;
        return match base64::engine::general_purpose::STANDARD.decode(body.trim()).ok().and_then(|b| String::from_utf8(b).ok()) {
            Some(p) if !p.is_empty() => Pass::Plain(p),
            _ => Pass::Unreadable,
        };
    }
    if attrs.contains("encoding=") {
        return Pass::Unreadable;
    }
    Pass::Plain(xml_unescape(body.trim()))
}

/// Read FileZilla's `sitemanager.xml`. Only SFTP sites are SSH servers.
fn parse_filezilla(xml: &str) -> Outcome {
    let mut out = Outcome::default();
    for block in xml.split("<Server>").skip(1) {
        let block = block.split("</Server>").next().unwrap_or(block);
        let get = |n: &str| tag(block, n).map(xml_unescape);
        let name = text(get("Name").as_deref()).or_else(|| text(get("Host").as_deref())).unwrap_or_default();
        let proto = get("Protocol").unwrap_or_else(|| "0".into());
        if proto.trim() != "1" {
            let kind = match proto.trim() {
                "0" => "FTP",
                "3" | "4" => "FTP over TLS",
                "6" => "WebDAV",
                "7" => "Amazon S3",
                _ => "not SFTP",
            };
            out.skipped.push(format!("{name}: {kind}, not SSH"));
            continue;
        }
        let Some(host) = text(get("Host").as_deref()) else {
            out.skipped.push(format!("{name}: no host name"));
            continue;
        };
        let password = match filezilla_password(block) {
            Pass::None => None,
            Pass::Plain(p) => Some(p),
            Pass::Unreadable => {
                out.unreadable += 1;
                None
            }
        };
        out.items.push(Parsed {
            name,
            host,
            port: get("Port").and_then(|p| p.trim().parse().ok()).filter(|p| *p > 0).unwrap_or(22),
            user: text(get("User").as_deref()),
            key_path: text(get("Keyfile").as_deref()),
            password,
        });
    }
    out
}

fn filezilla_path() -> Option<std::path::PathBuf> {
    let base = if cfg!(windows) { std::env::var_os("APPDATA").map(std::path::PathBuf::from)?.join("FileZilla") } else if cfg!(target_os = "macos") { crate::ssh::expand_home("~/.config/filezilla") } else { crate::ssh::expand_home("~/.config/filezilla") };
    Some(base.join("sitemanager.xml"))
}

// ----------------------------------------------------------- CSV and JSON

/// A header or JSON key reduced to lower-case letters and digits, matched against what it usually means.
fn field_of(header: &str) -> Option<&'static str> {
    let n: String = header.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    Some(match n.as_str() {
        "name" | "label" | "title" | "alias" | "displayname" | "sessionname" | "nickname" => "name",
        "host" | "hostname" | "address" | "ip" | "ipaddress" | "server" | "hostip" | "hostnameip" | "hostaddress" | "hostnameoraddress" => "host",
        "port" | "sshport" | "portnumber" => "port",
        "user" | "username" | "login" | "loginname" | "remoteuser" => "user",
        "key" | "keyfile" | "keypath" | "identityfile" | "privatekey" | "privatekeyfile" | "publickeyfile" | "sshkey" | "identity" => "key",
        "protocol" | "type" | "connectiontype" => "protocol",
        "password" | "pass" | "pwd" | "passphrase" | "secret" => "password",
        // organising columns: accepted and dropped
        "group" | "groups" | "folder" | "subgroup" | "tags" | "tag" | "notes" | "note" | "comment" | "comments" | "description" | "color" | "id" => "ignore",
        _ => return None,
    })
}

/// Split CSV text into rows. Handles quoted fields, doubled quotes and line breaks inside quotes.
fn csv_rows(text: &str, delim: char) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == delim && !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    rows
}

fn pick_delimiter(first_line: &str) -> char {
    [',', ';', '\t'].into_iter().max_by_key(|d| first_line.matches(*d).count()).unwrap_or(',')
}

/// Turn rows of `(field, value)` into servers. `unknown` lists headers nobody recognised.
fn from_records(records: Vec<(String, Vec<(&'static str, String)>)>, unknown: Vec<String>) -> Outcome {
    let mut out = Outcome::default();
    if !unknown.is_empty() {
        let list: Vec<_> = unknown.iter().take(6).cloned().collect();
        out.notes.push(format!("Columns that were not recognised and ignored: {}.", list.join(", ")));
    }
    for (label, fields) in records {
        let get = |f: &str| fields.iter().find(|(k, v)| *k == f && !v.trim().is_empty()).map(|(_, v)| v.trim().to_string());
        if let Some(proto) = get("protocol") {
            let p = proto.to_lowercase();
            if !matches!(p.as_str(), "ssh" | "ssh2" | "sftp" | "ssh-2" | "0") && p.chars().all(|c| c.is_alphabetic()) {
                out.skipped.push(format!("{label}: a {p} entry, not SSH"));
                continue;
            }
        }
        let Some(host) = get("host") else {
            out.skipped.push(format!("{label}: no address"));
            continue;
        };
        let port = match get("port") {
            None => 22,
            Some(p) => match p.parse::<u16>() {
                Ok(n) if n > 0 => n,
                _ => {
                    out.skipped.push(format!("{label}: port “{p}” is not valid"));
                    continue;
                }
            },
        };
        out.items.push(Parsed { name: get("name").unwrap_or_else(|| host.clone()), host, port, user: get("user"), key_path: get("key"), password: get("password") });
    }
    out
}

fn parse_csv(text: &str) -> Outcome {
    let text = text.trim_start_matches('\u{feff}');
    let delim = pick_delimiter(text.lines().next().unwrap_or(""));
    let mut rows = csv_rows(text, delim).into_iter();
    let Some(head) = rows.next() else { return Outcome::default() };
    let cols: Vec<Option<&'static str>> = head.iter().map(|h| field_of(h)).collect();
    let unknown: Vec<String> = head.iter().zip(&cols).filter(|(h, c)| c.is_none() && !h.trim().is_empty()).map(|(h, _)| h.trim().to_string()).collect();
    if !cols.contains(&Some("host")) {
        let mut o = Outcome::default();
        o.notes.push("No column for the address was found. Name it host, hostname, address or ip.".into());
        return o;
    }
    let records = rows
        .enumerate()
        .map(|(i, r)| {
            let fields: Vec<(&'static str, String)> = cols.iter().zip(r).filter_map(|(c, v)| c.map(|c| (c, v))).collect();
            (format!("Row {}", i + 2), fields)
        })
        .collect();
    from_records(records, unknown)
}

fn json_str(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn parse_json(text: &str) -> Outcome {
    let v: serde_json::Value = match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(v) => v,
        Err(e) => {
            let mut o = Outcome::default();
            o.notes.push(format!("The file is not valid JSON: {e}"));
            return o;
        }
    };
    let list = match &v {
        serde_json::Value::Array(a) => Some(a),
        serde_json::Value::Object(o) => ["hosts", "servers", "sessions", "items", "connections"].iter().find_map(|k| o.get(*k).and_then(|x| x.as_array())),
        _ => None,
    };
    let Some(list) = list else {
        let mut o = Outcome::default();
        o.notes.push("Expected a list of servers, or an object with a hosts or servers list.".into());
        return o;
    };
    let mut unknown: Vec<String> = Vec::new();
    let records = list
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let obj = item.as_object()?;
            let mut fields = Vec::new();
            for (k, val) in obj {
                match (field_of(k), json_str(val)) {
                    (Some(f), Some(s)) => fields.push((f, s)),
                    (None, _) if !unknown.contains(k) => unknown.push(k.clone()),
                    _ => {}
                }
            }
            Some((format!("Entry {}", i + 1), fields))
        })
        .collect();
    from_records(records, unknown)
}

/// CSV or JSON, told apart by the first character.
fn parse_file(text: &str) -> Outcome {
    match text.trim_start_matches('\u{feff}').trim_start().chars().next() {
        Some('[') | Some('{') => parse_json(text),
        _ => parse_csv(text),
    }
}

// --------------------------------------------------------- commands (glue)

fn read_text(path: &std::path::Path) -> Res<String> {
    let meta = std::fs::metadata(path).map_err(|_| "That file could not be opened".to_string())?;
    if meta.len() > MAX_FILE {
        return Err("That file is larger than 2 MB, so it is probably not a server list".into());
    }
    let bytes = std::fs::read(path).map_err(|_| "That file could not be read".to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn outcome(source: &str, path: Option<&str>) -> Res<Outcome> {
    match source {
        "putty" => Ok(putty_text().map(|t| parse_putty(&t)).unwrap_or_default()),
        "filezilla" => Ok(filezilla_path().and_then(|p| read_text(&p).ok()).map(|t| parse_filezilla(&t)).unwrap_or_default()),
        "file" => {
            let p = path.ok_or("Choose a file first")?;
            if crate::ssh::is_network_path(p) {
                return Err("Files on network shares are not opened. Copy the file to this computer first.".into());
            }
            Ok(parse_file(&read_text(&crate::ssh::expand_home(p))?))
        }
        _ => Err("Unknown source".into()),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub index: usize,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub key_path: Option<String>,
    /// the source has a saved password for it (the password itself is never sent to the page)
    pub has_password: bool,
    /// a server with the same address, port and user is already saved (or repeats an earlier entry)
    pub saved: bool,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Scan {
    pub candidates: Vec<Candidate>,
    pub skipped: Vec<String>,
    /// passwords that could not be read (FileZilla master password)
    pub passwords_unreadable: usize,
    pub notes: Vec<String>,
}

fn same(p: &Profile, c: &Parsed) -> bool {
    let user = c.user.as_deref().unwrap_or("root");
    p.host.eq_ignore_ascii_case(&c.host) && p.port == c.port && p.user == user
}

/// Check an outcome and mark what is already saved. The index of each candidate is its place in `Outcome::items`,
/// which is what `import_commit` is given back.
fn build_scan(o: Outcome, saved: &[Profile]) -> (Scan, Vec<Parsed>) {
    let mut scan = Scan { skipped: o.skipped, passwords_unreadable: o.unreadable, notes: o.notes, ..Default::default() };
    let mut kept: Vec<Parsed> = Vec::new();
    let total = o.items.len();
    for p in o.items.into_iter().take(MAX_SERVERS) {
        if let Err(why) = check(&p) {
            scan.skipped.push(format!("{}: {why}", p.name));
            continue;
        }
        let dup = saved.iter().any(|s| same(s, &p)) || kept.iter().any(|k| k.host.eq_ignore_ascii_case(&p.host) && k.port == p.port && k.user == p.user);
        scan.candidates.push(Candidate { index: kept.len(), name: p.name.clone(), host: p.host.clone(), port: p.port, user: p.user.clone(), key_path: p.key_path.clone(), has_password: p.password.is_some(), saved: dup });
        kept.push(p);
    }
    if total > MAX_SERVERS {
        scan.notes.push(format!("Only the first {MAX_SERVERS} of {total} entries are shown."));
    }
    (scan, kept)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub id: &'static str,
    pub label: &'static str,
    pub count: usize,
    /// where it was found, or why nothing was
    pub detail: String,
}

/// Look in the places other tools keep their servers and say what is there, so the import dialog can open on a
/// source that has something to offer. Nothing is imported.
#[tauri::command]
pub fn import_discover() -> Vec<Found> {
    let ssh_count = crate::sshconfig::entries(&std::fs::read_to_string(crate::ssh::expand_home("~/.ssh/config")).unwrap_or_default()).len();
    let putty = outcome("putty", None).map(|o| o.items.len()).unwrap_or(0);
    let fz_path = filezilla_path();
    let fz = outcome("filezilla", None).map(|o| o.items.len()).unwrap_or(0);
    vec![
        Found { id: "ssh", label: "SSH config", count: ssh_count, detail: if ssh_count > 0 { "~/.ssh/config".into() } else { "No hosts in ~/.ssh/config".into() } },
        Found {
            id: "putty",
            label: "PuTTY",
            count: putty,
            detail: if !cfg!(windows) { "PuTTY sessions are read on Windows only".into() } else if putty > 0 { "Saved sessions in the registry".into() } else { "No saved SSH sessions found".into() },
        },
        Found {
            id: "filezilla",
            label: "FileZilla",
            count: fz,
            detail: match (fz > 0, fz_path) {
                (true, Some(p)) => p.display().to_string(),
                _ => "No SFTP sites found in the site manager".into(),
            },
        },
        Found { id: "file", label: "CSV / JSON file", count: 0, detail: "Choose a file".into() },
    ]
}

#[tauri::command]
pub fn import_scan(state: State<'_, AppState>, source: String, path: Option<String>) -> Res<Scan> {
    let o = outcome(&source, path.as_deref())?;
    Ok(build_scan(o, &read_profiles(&state)).0)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Added {
    pub added: usize,
    pub skipped: usize,
    pub notes: Vec<String>,
}

/// Save the chosen candidates. The source is read again here rather than trusting what the page sends back.
#[tauri::command]
pub fn import_commit(state: State<'_, AppState>, source: String, path: Option<String>, indexes: Vec<usize>, with_passwords: bool) -> Res<Added> {
    let _g = state.profiles_io.lock().unwrap();
    let mut profiles = read_profiles(&state);
    let (_, kept) = build_scan(outcome(&source, path.as_deref())?, &profiles);
    let (mut added, mut skipped) = (0usize, 0usize);
    let mut secrets: Vec<(String, crate::vault::Secret)> = Vec::new();
    for i in indexes {
        let Some(p) = kept.get(i) else { continue };
        if profiles.iter().any(|s| same(s, p)) {
            skipped += 1;
            continue;
        }
        added += 1;
        let id = crate::sshconfig::new_id(added);
        if let (true, Some(pw)) = (with_passwords, p.password.clone()) {
            // with a key file the saved password is the key's passphrase
            let s = if p.key_path.is_some() { crate::vault::Secret { passphrase: Some(pw), ..Default::default() } } else { crate::vault::Secret { password: Some(pw), ..Default::default() } };
            secrets.push((id.clone(), s));
        }
        profiles.push(Profile {
            id,
            name: p.name.clone(),
            host: p.host.clone(),
            port: p.port,
            user: p.user.clone().unwrap_or_else(|| "root".into()),
            auth: if p.key_path.is_some() { "key".into() } else { "password".into() },
            key_path: p.key_path.clone(),
            jump: None,
            accent: None,
            meta: None,
        });
    }
    let mut notes = Vec::new();
    if added > 0 {
        // the vault first: if it is locked nothing is written and the page can ask for the master password
        let saved = secrets.len();
        let ids: Vec<String> = secrets.iter().map(|(id, _)| id.clone()).collect();
        if saved > 0 {
            state.vault.put_many(secrets)?;
        }
        if let Err(e) = write_profiles(&state, &profiles) {
            // do not leave passwords in the vault for servers that were never saved
            ids.iter().for_each(|id| {
                let _ = state.vault.remove(id);
            });
            return Err(e);
        }
        if saved > 0 {
            notes.push(format!("{saved} {} saved in the encrypted vault.", if saved == 1 { "password was" } else { "passwords were" }));
        } else {
            notes.push("EdgePane asks for passwords when you connect.".into());
        }
    }
    Ok(Added { added, skipped, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = r#"
HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\Default%20Settings
    HostName    REG_SZ

HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\Web%20Server%20%231
    HostName    REG_SZ    203.0.113.10
    PortNumber    REG_DWORD    0x16
    Protocol    REG_SZ    ssh
    UserName    REG_SZ    deploy
    PublicKeyFile    REG_SZ    C:\Users\me\keys\web.ppk

HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\db
    HostName    REG_SZ    admin@db.example.com
    PortNumber    REG_DWORD    0x8ae
    Protocol    REG_SZ    ssh
    PublicKeyFile    REG_SZ

HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\old-router
    HostName    REG_SZ    192.168.1.1
    Protocol    REG_SZ    telnet

HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\proxied
    HostName    REG_SZ    10.1.1.1
    Protocol    REG_SZ    ssh
    ProxyMethod    REG_DWORD    0x5
    ProxyHost    REG_SZ    gw.example.com

HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\empty
    Protocol    REG_SZ    ssh
"#;

    #[test]
    fn putty_sessions_are_read() {
        let o = parse_putty(REG);
        let names: Vec<_> = o.items.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Web Server #1", "db", "proxied"]);
        let web = &o.items[0];
        assert_eq!((web.host.as_str(), web.port, web.user.as_deref()), ("203.0.113.10", 22, Some("deploy")));
        assert_eq!(web.key_path.as_deref(), Some(r"C:\Users\me\keys\web.ppk"));
    }

    #[test]
    fn putty_user_at_host_hex_ports_and_skips() {
        let o = parse_putty(REG);
        let db = &o.items[1];
        assert_eq!((db.host.as_str(), db.user.as_deref(), db.port, db.key_path.clone()), ("db.example.com", Some("admin"), 2222, None));
        assert!(o.skipped.iter().any(|s| s.contains("old-router") && s.contains("telnet")));
        assert!(o.skipped.iter().any(|s| s.contains("empty")));
        assert!(o.notes.iter().any(|n| n.contains("proxied")));
    }

    #[test]
    fn putty_garbage_gives_nothing() {
        assert!(parse_putty("").items.is_empty());
        assert!(parse_putty("ERROR: The system was unable to find the specified registry key or value.").items.is_empty());
    }

    #[test]
    fn url_decoding_is_forgiving() {
        assert_eq!(url_decode("a%20b%2"), "a b%2");
        assert_eq!(url_decode("100%"), "100%");
        assert_eq!(url_decode("caf%C3%A9"), "café");
    }

    const FZ: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<FileZilla3 version="3.66.0" platform="windows"><Servers>
<Folder expanded="1">Clients
<Server><Host>sftp.example.com</Host><Port>2222</Port><Protocol>1</Protocol><Type>0</Type><User>alice</User><Pass encoding="base64">c2VjcmV0</Pass><Logontype>1</Logontype><Name>Client &amp; Co</Name></Server>
<Server><Host>ftp.example.com</Host><Port>21</Port><Protocol>0</Protocol><User>bob</User><Name>Old FTP</Name></Server>
</Folder>
<Server><Host>10.0.0.9</Host><Protocol>1</Protocol><Keyfile>C:\keys\id.ppk</Keyfile><Logontype>5</Logontype><User>root</User><Name>Key site</Name></Server>
<Server><Protocol>1</Protocol><Name>Broken</Name></Server>
<Server><Host>ftps.example.com</Host><Protocol>4</Protocol><Name>Secure FTP</Name></Server>
</Servers></FileZilla3>"#;

    #[test]
    fn filezilla_keeps_sftp_sites_only() {
        let o = parse_filezilla(FZ);
        let names: Vec<_> = o.items.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Client & Co", "Key site"]);
        assert_eq!((o.items[0].port, o.items[0].user.as_deref()), (2222, Some("alice")));
        assert_eq!((o.items[1].port, o.items[1].key_path.as_deref()), (22, Some(r"C:\keys\id.ppk")));
        assert!(o.skipped.iter().any(|s| s.contains("Old FTP") && s.contains("FTP")));
        assert!(o.skipped.iter().any(|s| s.contains("Secure FTP")));
        assert!(o.skipped.iter().any(|s| s.contains("Broken")));
    }

    #[test]
    fn filezilla_base64_passwords_are_read_and_hidden_from_debug() {
        let o = parse_filezilla(FZ);
        assert_eq!(o.items[0].password.as_deref(), Some("secret"));
        assert_eq!(o.items[1].password, None);
        assert_eq!(o.unreadable, 0);
        assert!(!format!("{o:?}").contains("secret"));
    }

    #[test]
    fn filezilla_password_forms() {
        let p = |x: &str| filezilla_password(&format!("<Host>h</Host>{x}<User>u</User>"));
        assert!(matches!(p("<Pass encoding=\"base64\">cGFzcyAmIG9r</Pass>"), Pass::Plain(s) if s == "pass & ok"));
        assert!(matches!(p("<Pass encoding=\"crypt\" encryption=\"x\">AAAA</Pass>"), Pass::Unreadable));
        assert!(matches!(p("<Pass encoding=\"base64\">!!!notbase64</Pass>"), Pass::Unreadable));
        assert!(matches!(p("<Pass>plain &amp; simple</Pass>"), Pass::Plain(s) if s == "plain & simple"));
        assert!(matches!(p("<Pass/>"), Pass::None));
        assert!(matches!(p("<Pass encoding=\"base64\"></Pass>"), Pass::None));
        assert!(matches!(p(""), Pass::None));
    }

    #[test]
    fn csv_with_common_headers_and_quotes() {
        let csv = "Label,Hostname/IP,Port,Username,Password,Groups,Protocol\r\n\"Web, main\",10.0.0.1,2200,deploy,hunter2,Prod,ssh\r\nDB,db.example.com,,,,Prod,ssh\r\nRouter,192.168.0.1,23,admin,x,Lab,telnet\r\n";
        let o = parse_csv(csv);
        assert_eq!(o.items.len(), 2);
        assert_eq!((o.items[0].name.as_str(), o.items[0].port, o.items[0].user.as_deref()), ("Web, main", 2200, Some("deploy")));
        assert_eq!((o.items[1].port, o.items[1].user.clone()), (22, None));
        // the telnet row's password is counted too: it was in the file
        assert_eq!(o.items[0].password.as_deref(), Some("hunter2"));
        assert_eq!(o.items[1].password, None);
        assert!(o.skipped.iter().any(|s| s.contains("telnet")));
    }

    #[test]
    fn csv_delimiters_bom_and_missing_columns() {
        let o = parse_csv("\u{feff}name;host;port\nweb;10.0.0.1;22\n");
        assert_eq!(o.items.len(), 1);
        assert!(parse_csv("name,notes\nx,y\n").notes.iter().any(|n| n.contains("address")));
        let t = parse_csv("host\tfoo\tuser\n1.2.3.4\tbar\tme\n");
        assert_eq!(t.items[0].user.as_deref(), Some("me"));
        assert!(t.notes.iter().any(|n| n.contains("foo")));
    }

    #[test]
    fn csv_bad_ports_and_blank_rows() {
        let o = parse_csv("host,port\n1.1.1.1,99999\n\n2.2.2.2,22\n");
        assert_eq!(o.items.len(), 1);
        assert!(o.skipped.iter().any(|s| s.contains("99999")));
    }

    #[test]
    fn json_arrays_and_wrapped_lists() {
        let a = parse_file(r#"[{"name":"web","host":"10.0.0.1","port":2200,"user":"deploy","key":"~/.ssh/id","password":"x","group":"g"},{"address":"db"}]"#);
        assert_eq!(a.items.len(), 2);
        assert_eq!((a.items[0].port, a.items[0].password.as_deref()), (2200, Some("x")));
        assert_eq!(a.items[1].name, "db");
        let w = parse_file(r#"{"servers":[{"ip":"1.2.3.4"}]}"#);
        assert_eq!(w.items.len(), 1);
        assert!(parse_file("[1,2").notes[0].contains("not valid JSON"));
        assert!(parse_file(r#"{"x":1}"#).items.is_empty());
    }

    #[test]
    fn hostile_values_are_refused() {
        let bad = |host: &str, user: Option<&str>| check(&Parsed { name: "x".into(), host: host.into(), port: 22, user: user.map(String::from), key_path: None, password: None });
        assert!(bad("ok.example.com", Some("root")).is_ok());
        assert!(bad("a b", None).is_err());
        assert!(bad("-oProxyCommand=x", None).is_err());
        assert!(bad("host;rm -rf /", None).is_err());
        assert!(bad("h$(id)", None).is_err());
        assert!(bad("h\nx", None).is_err());
        assert!(bad("h", Some("a;b")).is_err());
        assert!(bad("h", Some("$(id)")).is_err());
        assert!(bad("h", Some("DOMAIN\\me")).is_ok());
        assert!(bad("h", Some("me@example.com")).is_ok());
        assert!(bad("fe80::1%eth0", None).is_ok());
        let key = |k: &str| check(&Parsed { host: "h".into(), port: 22, name: String::new(), user: None, key_path: Some(k.into()), password: None });
        assert!(key(r"C:\Users\me\id.ppk").is_ok());
        assert!(key(r"\\evil.example\share\id").is_err());
        assert!(key("//evil.example/share/id").is_err());
        assert!(bad("h", Some("-x")).is_err());
        assert!(bad("h", Some("a b")).is_err());
        assert!(bad("", None).is_err());
        assert!(check(&Parsed { host: "h".into(), port: 0, name: String::new(), user: None, key_path: None, password: None }).is_err());
    }

    #[test]
    fn duplicates_are_marked_not_dropped() {
        let saved = vec![Profile { id: "s1".into(), name: "old".into(), host: "10.0.0.1".into(), port: 22, user: "root".into(), auth: "password".into(), key_path: None, jump: None, accent: None, meta: None }];
        let o = Outcome {
            items: vec![
                Parsed { name: "a".into(), host: "10.0.0.1".into(), port: 22, user: None, key_path: None, password: None },
                Parsed { name: "b".into(), host: "10.0.0.2".into(), port: 22, user: Some("u".into()), key_path: None, password: None },
                Parsed { name: "c".into(), host: "10.0.0.2".into(), port: 22, user: Some("u".into()), key_path: None, password: None },
                Parsed { name: "bad".into(), host: "a b".into(), port: 22, user: None, key_path: None, password: None },
            ],
            ..Default::default()
        };
        let (scan, kept) = build_scan(o, &saved);
        let flags: Vec<_> = scan.candidates.iter().map(|c| c.saved).collect();
        assert_eq!(flags, [true, false, true]);
        assert_eq!(kept.len(), 3);
        assert_eq!(scan.skipped.len(), 1);
    }
}
