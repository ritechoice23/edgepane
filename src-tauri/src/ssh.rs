//! SSH connection layer: connect + auth, host-key pinning, command execution
//! (with optional sudo), SFTP, and interactive PTY shells.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::Engine;
use russh::keys::*;
use russh::*;
use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;

use crate::store::Store;

// ---------------------------------------------------------------- known hosts

/// Trust-on-first-use host key store: `host:port` -> SHA256 fingerprint.
/// Lives in the data folder (`known_hosts.json`) so it follows the folder to another machine; when the folder
/// changes, the new folder's file is loaded. A copy from before this moved (in the app's own folder) is adopted once.
pub struct KnownHosts {
    store: Arc<Store>,
    legacy: PathBuf,
    state: Mutex<(PathBuf, HashMap<String, String>)>,
}

impl KnownHosts {
    pub fn load(store: Arc<Store>, legacy: PathBuf) -> Self {
        let this = Self { store, legacy, state: Mutex::new((PathBuf::new(), HashMap::new())) };
        this.sync(&mut this.state.lock().unwrap());
        this
    }

    fn sync(&self, st: &mut (PathBuf, HashMap<String, String>)) {
        let path = self.store.root().join("known_hosts.json");
        if st.0 == path {
            return;
        }
        let from = if path.exists() { path.clone() } else { self.legacy.clone() };
        let map = std::fs::read_to_string(from).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        *st = (path, map);
    }

    fn get(&self, id: &str) -> Option<String> {
        let mut st = self.state.lock().unwrap();
        self.sync(&mut st);
        st.1.get(id).cloned()
    }

    fn set(&self, id: &str, fp: &str) {
        let mut st = self.state.lock().unwrap();
        self.sync(&mut st);
        st.1.insert(id.to_string(), fp.to_string());
        if let Some(dir) = st.0.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&st.0, serde_json::to_string_pretty(&st.1).unwrap_or_default());
    }
}

#[derive(Clone, Debug)]
enum HostKeyOutcome {
    Unknown(String),
    Mismatch { expected: String, got: String },
}

pub struct Client {
    host_id: String,
    known: Arc<KnownHosts>,
    accept: Option<String>,
    outcome: Arc<Mutex<Option<HostKeyOutcome>>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let fp = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                key.fingerprint(HashAlg::Sha256).to_string()
            }
            PublicKeyOrCertificate::Certificate(c) => {
                c.public_key().fingerprint(HashAlg::Sha256).to_string()
            }
        };
        match self.known.get(&self.host_id) {
            Some(expected) if expected == fp => Ok(true),
            Some(expected) => {
                *self.outcome.lock().unwrap() =
                    Some(HostKeyOutcome::Mismatch { expected, got: fp });
                Ok(false)
            }
            None if self.accept.as_deref() == Some(fp.as_str()) => {
                self.known.set(&self.host_id, &fp);
                Ok(true)
            }
            None => {
                *self.outcome.lock().unwrap() = Some(HostKeyOutcome::Unknown(fp));
                Ok(false)
            }
        }
    }
}

// ------------------------------------------------------------------ connect

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Auth {
    Password { password: String },
    Key { path: String, passphrase: Option<String> },
    /// private key text taken from the vault
    KeyData { pem: String, passphrase: Option<String> },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectReq {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Auth,
    pub sudo_password: Option<String>,
    pub accept_fingerprint: Option<String>,
}

pub enum ShellCmd {
    Input(Vec<u8>),
    Resize(u32, u32),
    Close,
}

pub struct Conn {
    handle: client::Handle<Client>,
    sudo_password: Option<String>,
    pub is_root: bool,
    shells: Mutex<HashMap<String, mpsc::UnboundedSender<ShellCmd>>>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Stream {
    Out,
    Err,
}

pub struct ExecOut {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<u32>,
}

/// Single-quote a string for POSIX shells.
pub fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Shell script that writes stdin to `remote` all-or-nothing: the data goes to a temporary file next to the
/// target and is moved into place only once it is complete, so a dropped connection or a full disk never leaves
/// a truncated config behind. The existing owner and mode are kept and symlinks are followed. When the folder
/// is not writable it falls back to writing the file in place (the old behaviour).
pub fn atomic_write_script(remote: &str) -> String {
    format!(
        "p={p}; r=$(readlink -f -- \"$p\" 2>/dev/null) || r=; [ -n \"$r\" ] || r=$p\n\
         t=\"$r.edgepane-$$.tmp\"\n\
         if ( : > \"$t\" ) 2>/dev/null; then\n\
         trap 'rm -f -- \"$t\"' EXIT\n\
         cat > \"$t\" || exit 1\n\
         if [ -e \"$r\" ]; then chmod --reference=\"$r\" -- \"$t\" 2>/dev/null; chown --reference=\"$r\" -- \"$t\" 2>/dev/null; fi\n\
         mv -f -- \"$t\" \"$r\"\n\
         else\n\
         cat > \"$r\"\n\
         fi",
        p = sq(remote)
    )
}

/// Turn a low-level connection failure into something a person can act on.
fn explain_connect_error(host: &str, port: u16, raw: &str) -> String {
    let l = raw.to_lowercase();
    let hint = if l.contains("refused") {
        "Nothing is accepting SSH connections there. Check the port and that the SSH service is running."
    } else if l.contains("resolve") || l.contains("no such host") || l.contains("not known") || l.contains("dns") {
        "The address could not be found. Check the spelling of the host name."
    } else if l.contains("unreachable") || l.contains("no route") {
        "The network cannot reach that address. Check your connection, VPN or the server's IP."
    } else if l.contains("reset") || l.contains("closed") || l.contains("eof") {
        "The server closed the connection. A firewall, fail2ban or a wrong port can cause this."
    } else {
        "Check the address, the port and that you are online."
    };
    format!("Could not connect to {host}:{port}. {hint} ({raw})")
}

pub fn expand_home(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(p)
}

impl Conn {
    pub async fn connect(req: ConnectReq, known: Arc<KnownHosts>) -> Result<Conn, String> {
        let host_id = format!("{}:{}", req.host.to_lowercase(), req.port);
        let outcome = Arc::new(Mutex::new(None));
        let handler = Client {
            host_id,
            known,
            accept: req.accept_fingerprint.clone(),
            outcome: outcome.clone(),
        };
        let config = Arc::new(client::Config {
            keepalive_interval: Some(Duration::from_secs(30)),
            keepalive_max: 4,
            ..Default::default()
        });

        let connecting = client::connect(config, (req.host.as_str(), req.port), handler);
        let mut handle = match tokio::time::timeout(Duration::from_secs(15), connecting).await {
            Err(_) => return Err(format!("Timed out connecting to {}:{}", req.host, req.port)),
            Ok(Ok(h)) => h,
            Ok(Err(e)) => {
                let o = outcome.lock().unwrap().clone();
                return Err(match o {
                    Some(HostKeyOutcome::Unknown(fp)) => format!("HOSTKEY_UNKNOWN|{fp}"),
                    Some(HostKeyOutcome::Mismatch { expected, got }) => {
                        format!("HOSTKEY_MISMATCH|{expected}|{got}")
                    }
                    None => explain_connect_error(&req.host, req.port, &e.to_string()),
                });
            }
        };

        let authed = match &req.auth {
            Auth::Password { password } => handle
                .authenticate_password(req.user.clone(), password.clone())
                .await
                .map_err(|e| e.to_string())?
                .success(),
            Auth::Key { .. } | Auth::KeyData { .. } => {
                let key = match &req.auth {
                    Auth::Key { path, passphrase } => load_secret_key(expand_home(path), passphrase.as_deref()),
                    Auth::KeyData { pem, passphrase } => decode_secret_key(pem, passphrase.as_deref()),
                    _ => unreachable!(),
                }
                .map_err(|e| format!("Could not load key: {e}"))?;
                let hash = handle
                    .best_supported_rsa_hash()
                    .await
                    .map_err(|e| e.to_string())?
                    .flatten();
                handle
                    .authenticate_publickey(
                        req.user.clone(),
                        PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                    )
                    .await
                    .map_err(|e| e.to_string())?
                    .success()
            }
        };
        if !authed {
            return Err(match &req.auth {
                Auth::Password { .. } => "Sign-in failed: the user name or password was not accepted. The server may also have password sign-in turned off; try an SSH key.".into(),
                _ => "Sign-in failed: the server did not accept this key for that user. Check the user name, the key file and its passphrase.".into(),
            });
        }

        let mut conn = Conn {
            handle,
            sudo_password: req.sudo_password.filter(|p| !p.is_empty()),
            is_root: false,
            shells: Mutex::new(HashMap::new()),
        };
        conn.is_root = conn
            .run("id -u", false, None)
            .await
            .map(|o| o.stdout.trim() == "0")
            .unwrap_or(false);
        Ok(conn)
    }

    /// Run a command, streaming each output chunk to `sink`. Returns the exit code.
    pub async fn exec_with(
        &self,
        cmd: &str,
        stdin: Option<Vec<u8>>,
        mut sink: impl FnMut(Stream, &[u8]),
    ) -> Result<Option<u32>, String> {
        let mut ch = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        ch.exec(true, cmd).await.map_err(|e| e.to_string())?;
        if let Some(data) = stdin {
            ch.data(&data[..]).await.map_err(|e| e.to_string())?;
            ch.eof().await.map_err(|e| e.to_string())?;
        }
        let mut code = None;
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::Data { data } => sink(Stream::Out, &data[..]),
                ChannelMsg::ExtendedData { data, .. } => sink(Stream::Err, &data[..]),
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                _ => {}
            }
        }
        Ok(code)
    }

    /// Wrap `cmd` for `sh -c`, optionally under sudo. Returns the command line and stdin prefix.
    pub fn wrap(&self, cmd: &str, sudo: bool) -> (String, Vec<u8>) {
        if sudo && !self.is_root {
            match &self.sudo_password {
                Some(pw) => (
                    format!("sudo -S -p '' sh -c {}", sq(cmd)),
                    format!("{pw}\n").into_bytes(),
                ),
                None => (format!("sudo -n sh -c {}", sq(cmd)), Vec::new()),
            }
        } else {
            (format!("sh -c {}", sq(cmd)), Vec::new())
        }
    }

    /// Run a command to completion and collect its output.
    pub async fn run(
        &self,
        cmd: &str,
        sudo: bool,
        stdin: Option<Vec<u8>>,
    ) -> Result<ExecOut, String> {
        let (line, mut prefix) = self.wrap(cmd, sudo);
        let stdin = match (prefix.is_empty(), stdin) {
            (true, s) => s,
            (false, s) => {
                prefix.extend(s.unwrap_or_default());
                Some(prefix)
            }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = self
            .exec_with(&line, stdin, |s, d| match s {
                Stream::Out => out.extend_from_slice(d),
                Stream::Err => err.extend_from_slice(d),
            })
            .await?;
        Ok(ExecOut {
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
            code,
        })
    }

    /// Run `cmd` and turn a non-zero exit into an error carrying stderr.
    pub async fn run_ok(&self, cmd: &str, sudo: bool) -> Result<String, String> {
        let o = self.run(cmd, sudo, None).await?;
        if o.code == Some(0) {
            Ok(o.stdout)
        } else {
            let msg = o.stderr.trim();
            Err(if msg.is_empty() { format!("Command failed (exit {:?})", o.code) } else { msg.to_string() })
        }
    }

    /// Stream a (possibly long) job to the frontend as `job-output` / `job-done` events.
    pub async fn run_job(&self, app: &AppHandle, job: &str, cmd: &str, sudo: bool) {
        let (line, prefix) = self.wrap(cmd, sudo);
        let stdin = if prefix.is_empty() { None } else { Some(prefix) };
        let emit = |stream: &str, text: String| {
            let _ = app.emit("job-output", json!({ "job": job, "stream": stream, "data": text }));
        };
        let first = cmd.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        emit("out", if cmd.lines().count() > 1 { "$ (running setup script)\n".to_string() } else { format!("$ {first}\n") });
        let res = self
            .exec_with(&line, stdin, |s, d| {
                let name = if s == Stream::Out { "out" } else { "err" };
                emit(name, String::from_utf8_lossy(d).into_owned());
            })
            .await;
        let (code, error) = match res {
            Ok(c) => (c.map(|c| c as i64).unwrap_or(-1), None),
            Err(e) => (-1, Some(e)),
        };
        let _ = app.emit("job-done", json!({ "job": job, "code": code, "error": error }));
    }

    // -------------------------------------------------------------- transfers

    /// Stream a local file to `remote` (via `cat`), optionally under sudo.
    pub async fn upload(&self, local: &str, remote: &str, sudo: bool) -> Result<(), String> {
        let file = tokio::fs::File::open(local).await.map_err(|e| e.to_string())?;
        let (line, prefix) = self.wrap(&atomic_write_script(remote), sudo);
        let mut ch = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        ch.exec(true, line.as_str()).await.map_err(|e| e.to_string())?;
        if !prefix.is_empty() {
            ch.data(&prefix[..]).await.map_err(|e| e.to_string())?;
        }
        ch.data(file).await.map_err(|e| e.to_string())?;
        ch.eof().await.map_err(|e| e.to_string())?;
        let (mut code, mut err) = (None, Vec::new());
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::ExtendedData { data, .. } => err.extend_from_slice(&data[..]),
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                _ => {}
            }
        }
        if code == Some(0) { Ok(()) } else { Err(String::from_utf8_lossy(&err).trim().to_string()) }
    }

    /// Stream `remote` (via `cat`) into a local file, optionally under sudo.
    pub async fn download(&self, remote: &str, local: &str, sudo: bool) -> Result<(), String> {
        use std::io::Write;
        let mut file = std::fs::File::create(local).map_err(|e| e.to_string())?;
        let (line, prefix) = self.wrap(&format!("cat {}", sq(remote)), sudo);
        let stdin = if prefix.is_empty() { None } else { Some(prefix) };
        let (mut err, mut werr) = (Vec::new(), None);
        let code = self
            .exec_with(&line, stdin, |s, d| match s {
                Stream::Out => {
                    if werr.is_none() {
                        if let Err(e) = file.write_all(d) { werr = Some(e.to_string()); }
                    }
                }
                Stream::Err => err.extend_from_slice(d),
            })
            .await?;
        if let Some(e) = werr { return Err(e); }
        if code == Some(0) { Ok(()) } else { Err(String::from_utf8_lossy(&err).trim().to_string()) }
    }

    /// Run `cmd` and write its stdout to a local file (backups). Returns stderr text on failure.
    pub async fn pipe_out(&self, cmd: &str, local: &str, sudo: bool) -> Result<(), String> {
        use std::io::Write;
        let mut file = std::fs::File::create(local).map_err(|e| e.to_string())?;
        let (line, prefix) = self.wrap(cmd, sudo);
        let stdin = if prefix.is_empty() { None } else { Some(prefix) };
        let (mut err, mut werr) = (Vec::new(), None);
        let code = self
            .exec_with(&line, stdin, |s, d| match s {
                Stream::Out => {
                    if werr.is_none() {
                        if let Err(e) = file.write_all(d) {
                            werr = Some(e.to_string());
                        }
                    }
                }
                Stream::Err => err.extend_from_slice(d),
            })
            .await?;
        if let Some(e) = werr {
            return Err(e);
        }
        if code == Some(0) {
            Ok(())
        } else {
            let _ = std::fs::remove_file(local);
            Err(String::from_utf8_lossy(&err).trim().to_string())
        }
    }

    /// Feed a local file to `cmd` on its stdin (restores). Returns the command's stderr on failure.
    pub async fn pipe_in(&self, local: &str, cmd: &str, sudo: bool) -> Result<(), String> {
        let file = tokio::fs::File::open(local).await.map_err(|e| e.to_string())?;
        let (line, prefix) = self.wrap(cmd, sudo);
        let mut ch = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        ch.exec(true, line.as_str()).await.map_err(|e| e.to_string())?;
        if !prefix.is_empty() {
            ch.data(&prefix[..]).await.map_err(|e| e.to_string())?;
        }
        ch.data(file).await.map_err(|e| e.to_string())?;
        ch.eof().await.map_err(|e| e.to_string())?;
        let (mut code, mut err) = (None, Vec::new());
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::ExtendedData { data, .. } => err.extend_from_slice(&data[..]),
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                _ => {}
            }
        }
        if code == Some(0) { Ok(()) } else { Err(String::from_utf8_lossy(&err).trim().to_string()) }
    }

    // ----------------------------------------------------------------- tunnel

    /// Listen on a free `127.0.0.1` port and forward every connection through this SSH session to
    /// `host:port` as the server sees it. Returns the local port and the task that serves it (abort it to close).
    pub async fn forward(self: &Arc<Self>, host: String, port: u16) -> Result<(u16, tokio::task::JoinHandle<()>), String> {
        // Fail early, with a useful message, when the server cannot reach the target.
        let probe = self
            .handle
            .channel_open_direct_tcpip(host.clone(), port as u32, "127.0.0.1", 0)
            .await
            .map_err(|_| format!("The server could not open {host}:{port}. Is the database running and listening there?"))?;
        let _ = probe.close().await;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| e.to_string())?;
        let local = listener.local_addr().map_err(|e| e.to_string())?.port();
        let conn = self.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, peer)) = listener.accept().await else { break };
                let (conn, host) = (conn.clone(), host.clone());
                tokio::spawn(async move {
                    if let Ok(ch) = conn.handle.channel_open_direct_tcpip(host, port as u32, "127.0.0.1", peer.port() as u32).await {
                        let mut stream = ch.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut sock, &mut stream).await;
                    }
                });
            }
        });
        Ok((local, task))
    }

    // ------------------------------------------------------------------ shell

    pub async fn open_shell(
        self: &Arc<Self>,
        app: AppHandle,
        term: String,
        cols: u32,
        rows: u32,
    ) -> Result<(), String> {
        let mut ch = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        ch.request_pty(true, "xterm-256color", cols, rows, 0, 0, &[])
            .await
            .map_err(|e| e.to_string())?;
        ch.request_shell(true).await.map_err(|e| e.to_string())?;

        let (tx, mut rx) = mpsc::unbounded_channel::<ShellCmd>();
        self.shells.lock().unwrap().insert(term.clone(), tx);

        let conn = self.clone();
        tokio::spawn(async move {
            let b64 = base64::engine::general_purpose::STANDARD;
            loop {
                tokio::select! {
                    msg = ch.wait() => match msg {
                        Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                            let _ = app.emit("shell-data", json!({ "term": term, "data": b64.encode(&data[..]) }));
                        }
                        Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                        _ => {}
                    },
                    cmd = rx.recv() => match cmd {
                        Some(ShellCmd::Input(d)) => { let _ = ch.data(&d[..]).await; }
                        Some(ShellCmd::Resize(c, r)) => { let _ = ch.window_change(c, r, 0, 0).await; }
                        Some(ShellCmd::Close) | None => { let _ = ch.close().await; break; }
                    },
                }
            }
            conn.shells.lock().unwrap().remove(&term);
            let _ = app.emit("shell-closed", json!({ "term": term }));
        });
        Ok(())
    }

    pub fn shell_send(&self, term: &str, cmd: ShellCmd) {
        if let Some(tx) = self.shells.lock().unwrap().get(term) {
            let _ = tx.send(cmd);
        }
    }

    pub async fn disconnect(&self) {
        let terms: Vec<_> = self.shells.lock().unwrap().keys().cloned().collect();
        for t in terms {
            self.shell_send(&t, ShellCmd::Close);
        }
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, "", "English")
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_quotes_hostile_paths() {
        let s = atomic_write_script("/etc/a b/it's;rm -rf x");
        assert!(s.starts_with(r"p='/etc/a b/it'\''s;rm -rf x'"));
        assert!(s.contains("mv -f -- \"$t\" \"$r\""));
    }

    #[test]
    fn connect_errors_explain_the_fix() {
        assert!(explain_connect_error("h", 22, "Connection refused").contains("SSH service"));
        assert!(explain_connect_error("h", 22, "failed to lookup address").contains("Could not connect to h:22"));
    }

    /// Runs the generated script in a real POSIX shell: content lands, mode survives, no temp file is left.
    #[cfg(unix)]
    #[test]
    fn atomic_write_replaces_file_and_keeps_mode() {
        use std::{io::Write, os::unix::fs::PermissionsExt, process::{Command, Stdio}};
        let dir = std::env::temp_dir().join(format!("edgepane-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("conf");
        std::fs::write(&target, "old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();
        let mut child = Command::new("sh").arg("-c").arg(atomic_write_script(target.to_str().unwrap())).stdin(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"new contents").unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new contents");
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
