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

#[cfg(test)]
#[path = "ssh_file_transfer_test.rs"]
mod file_transfer_test;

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

    /// Pin the key the person just verified for a bastion. Refuses when a different key is already pinned, so a
    /// changed key can never be accepted this way.
    pub fn pin_new(&self, host: &str, port: u16, fp: &str) -> Result<(), String> {
        let id = format!("{}:{}", host.to_lowercase(), port);
        match self.get(&id) {
            Some(old) if old == fp => Ok(()),
            Some(_) => Err("A different host key is already pinned for that server.".into()),
            None => {
                self.set(&id, fp);
                Ok(())
            }
        }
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

#[derive(Deserialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Auth {
    Password { password: String },
    Key { path: String, passphrase: Option<String> },
    /// private key text taken from the vault
    KeyData { pem: String, passphrase: Option<String> },
    /// keys held by the OS SSH agent (Windows OpenSSH agent, Pageant, or `SSH_AUTH_SOCK`); nothing is stored by EdgePane
    Agent,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConnectReq {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Auth,
    pub sudo_password: Option<String>,
    /// the user Files and the Editor act as when sudo is on (`sudo -u`); never comes from the UI's connect form
    #[serde(skip)]
    pub run_as: Option<String>,
    pub accept_fingerprint: Option<String>,
    /// id of a saved server to connect through (a bastion). The command layer turns it into `jump`.
    #[serde(default)]
    pub jump_id: Option<String>,
    /// the bastion to reach `host` through; never comes from the UI
    #[serde(skip)]
    pub jump: Option<Box<ConnectReq>>,
}

impl ConnectReq {
    /// Overwrite the secrets in this request (and its bastions') before it is dropped.
    pub fn wipe(&mut self) {
        use zeroize::Zeroize;
        match &mut self.auth {
            Auth::Password { password } => password.zeroize(),
            Auth::KeyData { pem, passphrase } => {
                pem.zeroize();
                passphrase.iter_mut().for_each(|p| p.zeroize());
            }
            Auth::Key { passphrase, .. } => passphrase.iter_mut().for_each(|p| p.zeroize()),
            Auth::Agent => {}
        }
        self.sudo_password.iter_mut().for_each(|p| p.zeroize());
        if let Some(j) = self.jump.as_mut() {
            j.wipe();
        }
    }
}

pub enum ShellCmd {
    Input(Vec<u8>),
    Resize(u32, u32),
    Close,
}

pub struct Conn {
    handle: client::Handle<Client>,
    /// the sudo password for this connection; can be set or forgotten while connected (memory only)
    sudo_password: Mutex<Option<String>>,
    /// the user Files and the Editor act as when sudo is on; `None` means root
    acting: Mutex<Option<String>>,
    pub is_root: bool,
    shells: Mutex<HashMap<String, mpsc::UnboundedSender<ShellCmd>>>,
    /// the bastion this connection runs through; kept so it lives as long as we do
    _jump: Option<Arc<Conn>>,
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

/// The command that runs a script which arrives on standard input. The text is written to a private file (mode 600,
/// removed when the run ends, however it ends) and run from there with nothing left to read on its own standard
/// input. The script is therefore never part of a command line: not in `ps`, not in `/proc/*/cmdline`, not in the
/// sudo log. What the script holds (environment values, credentials) stays between the connection and that file.
const SCRIPT_RUNNER: &str = "umask 077; f=$(mktemp /tmp/edgepane-run.XXXXXXXX) || exit 1; trap 'rm -f \"$f\"' EXIT; trap 'exit 1' HUP INT TERM PIPE; cat > \"$f\" || exit 1; sh \"$f\" </dev/null";

/// The first line of a job's output: the command itself when it is one line, a note when it is a script.
fn job_header(cmd: &str) -> String {
    let first = cmd.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    if cmd.lines().count() > 1 { "$ (running setup script)\n".to_string() } else { format!("$ {first}\n") }
}

/// The command line for running `cmd` under `sudo` with a saved password, to be fed `password\n` first.
///
/// `sudo -S` reads the password only when it asks for one. With `NOPASSWD`, or a ticket that is still valid, it
/// never reads, and the password line would stay in the input for the command to find (written into a credential
/// file by `cat > file`, or run as a command by `sh -s`). So the first line is read here, always; when sudo needs
/// no password the line is thrown away, and when it does it is handed to `sudo -S` followed by the rest of the input.
fn sudo_with_saved_password(who: &str, cmd: &str) -> String {
    let c = sq(cmd);
    let script = format!(
        "IFS= read -r EP_PW; if sudo -n {who}true 2>/dev/null; then unset EP_PW; exec sudo -n {who}sh -c {c}; fi; {{ printf '%s\\n' \"$EP_PW\"; unset EP_PW; cat; }} | sudo -S -p '' {who}sh -c {c}"
    );
    format!("sh -c {}", sq(&script))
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

/// How many bastions deep a connection may go.
pub const MAX_JUMPS: usize = 3;

/// Host keys that bastions actually offered and the person has not yet approved. `trust_jump_host` pins only a key
/// found here, so the page can never make the app trust a key the server did not present.
fn offered_jump_keys() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static M: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = std::sync::OnceLock::new();
    M.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn jump_key_id(host: &str, port: u16) -> String {
    format!("{}:{}", host.to_lowercase(), port)
}

/// Pin the key a bastion offered, once the person has approved it. Fails when the server never offered that key.
pub fn approve_offered_jump_key(known: &KnownHosts, host: &str, port: u16, fp: &str) -> Result<(), String> {
    let id = jump_key_id(host, port);
    let offered = offered_jump_keys().lock().unwrap().get(&id).cloned();
    if offered.as_deref() != Some(fp) {
        return Err("That host key was not offered by this server. Connect again to see its key.".into());
    }
    known.pin_new(host, port, fp)?;
    offered_jump_keys().lock().unwrap().remove(&id);
    Ok(())
}

/// A key file must be on this computer. A path like \\server\share\key makes Windows contact that server and
/// send it the user's sign-in hash, so network and device paths are never opened.
pub fn is_network_path(p: &str) -> bool {
    let p = p.trim();
    p.starts_with("\\\\") || p.starts_with("//") || p.starts_with("\\/") || p.starts_with("/\\")
}

/// Tag a failure from a bastion hop so the UI can say which server it was about and the target is not blamed.
fn jump_error(host: &str, port: u16, e: String) -> String {
    if e.starts_with("JUMP_") || e.starts_with("Jump server ") {
        return e;
    }
    if let Some(fp) = e.strip_prefix("HOSTKEY_UNKNOWN|") {
        offered_jump_keys().lock().unwrap().insert(jump_key_id(host, port), fp.to_string());
        return format!("JUMP_HOSTKEY_UNKNOWN|{fp}|{host}:{port}");
    }
    if let Some(rest) = e.strip_prefix("HOSTKEY_MISMATCH|") {
        return format!("JUMP_HOSTKEY_MISMATCH|{rest}|{host}:{port}");
    }
    format!("Jump server {host}: {e}")
}

/// Offer the keys of the running SSH agent to the server until one is accepted.
async fn agent_auth(handle: &mut client::Handle<Client>, user: &str) -> Result<bool, String> {
    use russh::keys::agent::{client::AgentClient, AgentIdentity};
    #[cfg(windows)]
    let mut agent = match AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
        Ok(a) => a.dynamic(),
        Err(_) => AgentClient::connect_pageant()
            .await
            .map_err(|_| "No SSH agent is running. Start the \"OpenSSH Authentication Agent\" Windows service or Pageant, and add your key to it.".to_string())?
            .dynamic(),
    };
    #[cfg(unix)]
    let mut agent = AgentClient::connect_env()
        .await
        .map_err(|_| "No SSH agent is running (SSH_AUTH_SOCK is not set).".to_string())?
        .dynamic();
    let ids = agent.request_identities().await.map_err(|e| format!("The SSH agent did not answer: {e}"))?;
    if ids.is_empty() {
        return Err("The SSH agent has no keys loaded. Add one with ssh-add, then try again.".into());
    }
    let hash = handle.best_supported_rsa_hash().await.map_err(|e| e.to_string())?.flatten();
    for id in ids {
        if let AgentIdentity::PublicKey { key, .. } = id {
            if let Ok(r) = handle.authenticate_publickey_with(user.to_string(), key, hash, &mut agent).await {
                if r.success() {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// A Unix account name that is safe to put on a command line.
pub fn valid_unix_user(u: &str) -> bool {
    let b = u.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0] != b'-'
        && b.iter().enumerate().all(|(i, c)| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-' || *c == b'.' || (*c == b'$' && i == b.len() - 1))
}

/// Run `cmd` as another user from a root shell (no password needed).
fn as_user_script(user: &str, cmd: &str) -> String {
    format!(
        "if command -v runuser >/dev/null 2>&1; then runuser -u {u} -- sh -c {c}; else su -s /bin/sh {u} -c {c}; fi",
        u = sq(user),
        c = sq(cmd)
    )
}

fn ok_or_stderr(o: ExecOut) -> Result<String, String> {
    if o.code == Some(0) {
        Ok(o.stdout)
    } else {
        let msg = o.stderr.trim();
        Err(if msg.is_empty() { format!("Command failed (exit {:?})", o.code) } else { msg.to_string() })
    }
}

/// What a finished `sudo true` says about the account: ok, password (one is needed), wrong (it was not accepted),
/// denied (not allowed to use sudo), missing (sudo is not installed) or error.
pub fn classify_sudo(o: &ExecOut) -> &'static str {
    if o.code == Some(0) {
        return "ok";
    }
    let t = o.stderr.to_lowercase();
    if t.contains("incorrect password") || t.contains("sorry, try again") || t.contains("authentication failure") {
        "wrong"
    } else if t.contains("not in the sudoers") || t.contains("may not run sudo") || t.contains("is not allowed to") {
        "denied"
    } else if t.contains("a password is required") || t.contains("no tty present") || t.contains("a terminal is required") {
        "password"
    } else if t.contains("command not found") || (t.contains("not found") && t.contains("sudo")) {
        "missing"
    } else {
        "error"
    }
}

impl Conn {
    /// Whether the SSH session has ended (the server went away or keepalives failed).
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    pub async fn connect(req: ConnectReq, known: Arc<KnownHosts>) -> Result<Conn, String> {
        Box::pin(Self::connect_inner(req, known)).await
    }

    async fn connect_inner(req: ConnectReq, known: Arc<KnownHosts>) -> Result<Conn, String> {
        let host_id = format!("{}:{}", req.host.to_lowercase(), req.port);
        let outcome = Arc::new(Mutex::new(None));
        let handler = Client {
            host_id,
            known: known.clone(),
            accept: req.accept_fingerprint.clone(),
            outcome: outcome.clone(),
        };
        let config = Arc::new(client::Config {
            keepalive_interval: Some(Duration::from_secs(30)),
            keepalive_max: 4,
            ..Default::default()
        });

        // Through a bastion: sign in there first, then open a channel from it to the target and speak SSH over that.
        let mut jump_conn: Option<Arc<Conn>> = None;
        let mut jump_stream = None;
        if let Some(j) = req.jump.clone() {
            let (jh, jp) = (j.host.clone(), j.port);
            let jc = Arc::new(Box::pin(Self::connect_inner(*j, known.clone())).await.map_err(|e| jump_error(&jh, jp, e))?);
            let ch = tokio::time::timeout(Duration::from_secs(15), jc.handle.channel_open_direct_tcpip(req.host.clone(), req.port as u32, "127.0.0.1", 0))
                .await
                .map_err(|_| format!("Jump server {jh} timed out opening {}:{}", req.host, req.port))?
                .map_err(|_| format!("Jump server {jh} could not reach {}:{}. Check the address from that server and that SSH is listening there.", req.host, req.port))?;
            jump_stream = Some(ch.into_stream());
            jump_conn = Some(jc);
        }

        let connecting = async {
            match jump_stream {
                Some(s) => client::connect_stream(config, s, handler).await,
                None => client::connect(config, (req.host.as_str(), req.port), handler).await,
            }
        };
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
            Auth::Agent => agent_auth(&mut handle, &req.user).await?,
            Auth::Key { .. } | Auth::KeyData { .. } => {
                if let Auth::Key { path, .. } = &req.auth {
                    if is_network_path(path) {
                        return Err("Key files on network shares are not used. Copy the key to this computer and choose it there.".into());
                    }
                }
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
                Auth::Agent => "Sign-in failed: the server did not accept any key held by your SSH agent for that user. Check the user name and that the right key is loaded (ssh-add -l).".into(),
                _ => "Sign-in failed: the server did not accept this key for that user. Check the user name, the key file and its passphrase.".into(),
            });
        }

        let mut conn = Conn {
            handle,
            sudo_password: Mutex::new(req.sudo_password.filter(|p| !p.is_empty())),
            acting: Mutex::new(req.run_as.clone().filter(|u| valid_unix_user(u))),
            is_root: false,
            shells: Mutex::new(HashMap::new()),
            _jump: jump_conn,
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
        self.wrap_as(cmd, sudo, None)
    }

    /// Like `wrap`, but a sudo command runs as the user chosen in the top bar ("Run as") instead of root.
    /// Only the Files and Editor calls use this; administration (firewall, users, services...) always runs as root.
    pub fn wrap_ui(&self, cmd: &str, sudo: bool) -> (String, Vec<u8>) {
        let who = self.acting();
        self.wrap_as(cmd, sudo, who.as_deref())
    }

    fn wrap_as(&self, cmd: &str, sudo: bool, user: Option<&str>) -> (String, Vec<u8>) {
        if !sudo {
            return (format!("sh -c {}", sq(cmd)), Vec::new());
        }
        let user = user.filter(|u| valid_unix_user(u));
        if self.is_root {
            return match user {
                // root needs no password to become another user
                Some(u) => (format!("sh -c {}", sq(&as_user_script(u, cmd))), Vec::new()),
                None => (format!("sh -c {}", sq(cmd)), Vec::new()),
            };
        }
        let who = user.map(|u| format!("-u {} ", sq(u))).unwrap_or_default();
        match self.sudo_password.lock().unwrap().clone() {
            Some(pw) => (sudo_with_saved_password(&who, cmd), format!("{pw}\n").into_bytes()),
            None => (format!("sudo -n {who}sh -c {}", sq(cmd)), Vec::new()),
        }
    }

    // ------------------------------------------------------------ sudo state

    pub fn has_sudo_password(&self) -> bool {
        self.sudo_password.lock().unwrap().is_some()
    }

    pub fn set_sudo_password(&self, pw: Option<String>) {
        *self.sudo_password.lock().unwrap() = pw.filter(|p| !p.is_empty());
    }

    pub fn acting(&self) -> Option<String> {
        self.acting.lock().unwrap().clone()
    }

    pub fn set_acting(&self, user: Option<String>) {
        *self.acting.lock().unwrap() = user.filter(|u| valid_unix_user(u));
    }

    /// Type the saved sudo password (and Enter) into an open terminal. The password never reaches the page.
    pub fn fill_sudo(&self, term: &str) -> Result<(), String> {
        let pw = self.sudo_password.lock().unwrap().clone().ok_or("No sudo password is saved for this server.")?;
        self.shell_send(term, ShellCmd::Input(format!("{pw}\n").into_bytes()));
        Ok(())
    }

    /// Whether `password` (or, when `None`, what is saved) lets this user run sudo. One word: ok, password, wrong,
    /// denied, missing or error. Asks the server once, so a wrong guess counts as one failed attempt.
    pub async fn check_sudo(&self, password: Option<&str>) -> Result<&'static str, String> {
        if self.is_root {
            return Ok("ok");
        }
        let o = match password {
            Some(pw) => {
                let line = format!("sh -c {}", sq("sudo -k 2>/dev/null; sudo -S -p '' true"));
                self.exec_collect(&line, Some(format!("{pw}\n").into_bytes())).await?
            }
            None => self.run("true", true, None).await?,
        };
        Ok(classify_sudo(&o))
    }

    async fn exec_collect(&self, line: &str, stdin: Option<Vec<u8>>) -> Result<ExecOut, String> {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = self
            .exec_with(line, stdin, |s, d| match s {
                Stream::Out => out.extend_from_slice(d),
                Stream::Err => err.extend_from_slice(d),
            })
            .await?;
        Ok(ExecOut { stdout: String::from_utf8_lossy(&out).into_owned(), stderr: String::from_utf8_lossy(&err).into_owned(), code })
    }

    /// Run a command to completion and collect its output.
    pub async fn run(
        &self,
        cmd: &str,
        sudo: bool,
        stdin: Option<Vec<u8>>,
    ) -> Result<ExecOut, String> {
        self.run_wrapped(self.wrap(cmd, sudo), stdin).await
    }

    /// Run a (possibly long) script with its text on standard input instead of the command line, so it cannot be
    /// read from the process list. For scripts that hold secrets or that nothing else needs to feed with input.
    pub async fn run_script(&self, script: &str, sudo: bool) -> Result<ExecOut, String> {
        self.run_wrapped(self.wrap(SCRIPT_RUNNER, sudo), Some(script.as_bytes().to_vec())).await
    }

    /// `run`, as the user chosen in "Run as" when sudo is on (Files and the Editor).
    pub async fn run_ui(&self, cmd: &str, sudo: bool, stdin: Option<Vec<u8>>) -> Result<ExecOut, String> {
        self.run_wrapped(self.wrap_ui(cmd, sudo), stdin).await
    }

    async fn run_wrapped(&self, wrapped: (String, Vec<u8>), stdin: Option<Vec<u8>>) -> Result<ExecOut, String> {
        let (line, mut prefix) = wrapped;
        let stdin = match (prefix.is_empty(), stdin) {
            (true, s) => s,
            (false, s) => {
                prefix.extend(s.unwrap_or_default());
                Some(prefix)
            }
        };
        self.exec_collect(&line, stdin).await
    }

    /// Run `cmd` and turn a non-zero exit into an error carrying stderr.
    /// This connection runs through a bastion, so the address it was made to is not one the internet sees.
    pub fn via_jump(&self) -> bool {
        self._jump.is_some()
    }

    pub async fn run_ok(&self, cmd: &str, sudo: bool) -> Result<String, String> {
        ok_or_stderr(self.run(cmd, sudo, None).await?)
    }

    /// `run_ok`, as the user chosen in "Run as" when sudo is on (Files and the Editor).
    pub async fn run_ok_ui(&self, cmd: &str, sudo: bool) -> Result<String, String> {
        ok_or_stderr(self.run_ui(cmd, sudo, None).await?)
    }

    /// Stream a (possibly long) job to the frontend as `job-output` / `job-done` events.
    pub async fn run_job(&self, app: &AppHandle, job: &str, cmd: &str, sudo: bool) {
        let (code, error) = self.stream_job(app, job, cmd, sudo).await;
        let _ = app.emit("job-done", json!({ "job": job, "code": code, "error": error }));
    }

    /// `run_job` without ending the job: streams the output as `job-output` events and returns (exit code, error),
    /// so a job made of several steps can share one log and send `job-done` itself.
    ///
    /// The script is sent on standard input (see `SCRIPT_RUNNER`), never as part of the command line.
    pub async fn stream_job(&self, app: &AppHandle, job: &str, cmd: &str, sudo: bool) -> (i64, Option<String>) {
        self.stream_with(app, job, SCRIPT_RUNNER, job_header(cmd), sudo, Some(cmd.as_bytes().to_vec())).await
    }

    pub(crate) async fn stream_input(&self, app: &AppHandle, job: &str, cmd: &str, sudo: bool, input: Option<Vec<u8>>) -> (i64, Option<String>) {
        self.stream_with(app, job, cmd, job_header(cmd), sudo, input).await
    }

    /// Run `cmd` (the command line) with `input` on its standard input, streaming the output as job events.
    async fn stream_with(&self, app: &AppHandle, job: &str, cmd: &str, header: String, sudo: bool, input: Option<Vec<u8>>) -> (i64, Option<String>) {
        let (line, mut prefix) = self.wrap(cmd, sudo);
        if let Some(data) = input { prefix.extend(data); }
        let stdin = if prefix.is_empty() { None } else { Some(prefix) };
        let emit = |stream: &str, text: String| {
            let _ = app.emit("job-output", json!({ "job": job, "stream": stream, "data": text }));
        };
        emit("out", header);
        let res = self
            .exec_with(&line, stdin, |s, d| {
                let name = if s == Stream::Out { "out" } else { "err" };
                emit(name, String::from_utf8_lossy(d).into_owned());
            })
            .await;
        match res {
            Ok(c) => (c.map(|c| c as i64).unwrap_or(-1), None),
            Err(e) => (-1, Some(e)),
        }
    }

    // -------------------------------------------------------------- transfers

    pub async fn transfer_file(
        &self,
        request: &crate::commands::TransferRequest,
        sudo: bool,
        mut cancel: tokio::sync::watch::Receiver<bool>,
        progress: impl Fn(u64, u64),
    ) -> Result<(), String> {
        use std::io::Write;
        use tokio::io::AsyncReadExt;

        let local = std::path::Path::new(&request.local);
        let mut source = if request.upload {
            let metadata = tokio::fs::symlink_metadata(local).await.map_err(|e| e.to_string())?;
            if !metadata.is_file() { return Err("Choose a regular local file".into()); }
            Some(tokio::fs::File::open(local).await.map_err(|e| e.to_string())?)
        } else { None };
        let total = match &source {
            Some(file) => file.metadata().await.map_err(|e| e.to_string())?.len(),
            None => request.size,
        };
        let mut staged = if request.upload { None } else {
            if !request.replace && local.symlink_metadata().is_ok() {
                return Err("Destination already exists".into());
            }
            let parent = local.parent().ok_or("Choose a local destination folder")?;
            Some(tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?)
        };
        let command = if request.upload {
            let check = crate::commands::upload_check(&request.remote, request.replace);
            tokio::select! {
                _ = cancel.changed() => return Err("Transfer canceled".into()),
                result = self.run_ok_ui(&check, sudo) => { result?; }
            }
            crate::commands::upload_script(&request.remote, total, request.replace)
        } else {
            let path = sq(&request.remote);
            format!("[ -f {path} ] || {{ echo 'Choose a regular remote file' >&2; exit 1; }}; cat -- {path}")
        };
        let (line, prefix) = self.wrap_ui(&command, sudo);
        let mut channel = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        progress(0, total);
        let result = tokio::select! {
            biased;
            _ = cancel.changed() => Err("Transfer canceled".to_string()),
            result = async {
                channel.exec(true, line.as_str()).await.map_err(|e| e.to_string())?;
                if !prefix.is_empty() {
                    channel.data(&prefix[..]).await.map_err(|e| e.to_string())?;
                }
                let mut bytes = 0;
                let mut reported = std::time::Instant::now();
                if let Some(source) = &mut source {
                    let mut chunk = vec![0; 128 * 1024];
                    loop {
                        let len = source.read(&mut chunk).await.map_err(|e| e.to_string())?;
                        if len == 0 { break; }
                        channel.data(&chunk[..len]).await.map_err(|e| e.to_string())?;
                        bytes += len as u64;
                        if reported.elapsed() >= Duration::from_millis(150) {
                            progress(bytes, total);
                            reported = std::time::Instant::now();
                        }
                    }
                }
                if request.upload {
                    channel.eof().await.map_err(|e| e.to_string())?;
                }
                let (mut code, mut error) = (None, Vec::new());
                while let Some(message) = channel.wait().await {
                    match message {
                        ChannelMsg::Data { data } => {
                            if let Some(file) = &mut staged {
                                file.write_all(&data).map_err(|e| e.to_string())?;
                                bytes += data.len() as u64;
                                if reported.elapsed() >= Duration::from_millis(150) {
                                    progress(bytes, total);
                                    reported = std::time::Instant::now();
                                }
                            }
                        }
                        ChannelMsg::ExtendedData { data, .. } if error.len() < 4096 => error.extend_from_slice(&data),
                        ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                        _ => {}
                    }
                }
                if code != Some(0) {
                    let error = String::from_utf8_lossy(&error);
                    return Err(if error.trim().is_empty() { "Transfer did not finish".into() } else { error.trim().to_owned() });
                }
                if let Some(file) = staged.take() {
                    file.as_file().sync_all().map_err(|e| e.to_string())?;
                    let saved = if request.replace { file.persist(local) } else { file.persist_noclobber(local) };
                    saved.map_err(|e| if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                        "Destination already exists".into()
                    } else { e.error.to_string() })?;
                }
                progress(bytes, bytes);
                Ok(())
            } => result,
        };
        if result.is_err() { let _ = channel.close().await; }
        result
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
        self.forward_on(0, host, port).await
    }

    /// Like `forward`, but on a chosen local port (`0` picks a free one). Only `127.0.0.1` is ever bound, so a
    /// tunnel is never reachable from the network.
    pub async fn forward_on(self: &Arc<Self>, bind: u16, host: String, port: u16) -> Result<(u16, tokio::task::JoinHandle<()>), String> {
        // Fail early, with a useful message, when the server cannot reach the target.
        let probe = self
            .handle
            .channel_open_direct_tcpip(host.clone(), port as u32, "127.0.0.1", 0)
            .await
            .map_err(|_| format!("The server could not open {host}:{port}. Is the service running and listening there?"))?;
        let _ = probe.close().await;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", bind)).await.map_err(|e| {
            if bind != 0 {
                format!("Port {bind} on this computer is already in use. Pick another port.")
            } else {
                e.to_string()
            }
        })?;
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
    fn bastion_failures_name_the_bastion() {
        assert_eq!(jump_error("gw", 22, "HOSTKEY_UNKNOWN|SHA256:abc".into()), "JUMP_HOSTKEY_UNKNOWN|SHA256:abc|gw:22");
        assert_eq!(jump_error("gw", 2200, "HOSTKEY_MISMATCH|a|b".into()), "JUMP_HOSTKEY_MISMATCH|a|b|gw:2200");
        assert!(jump_error("gw", 22, "Sign-in failed: nope".into()).starts_with("Jump server gw: Sign-in failed"));
        // an inner bastion's error passes through unchanged instead of being re-labelled
        assert_eq!(jump_error("outer", 22, "JUMP_HOSTKEY_UNKNOWN|fp|inner:22".into()), "JUMP_HOSTKEY_UNKNOWN|fp|inner:22");
    }

    #[test]
    fn a_pinned_bastion_key_cannot_be_replaced() {
        let dir = std::env::temp_dir().join(format!("edgepane-pin-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let store = Arc::new(crate::store::Store::new(&dir, &dir));
        let known = KnownHosts::load(store, dir.join("legacy.json"));
        assert!(known.pin_new("GW.example.com", 22, "SHA256:one").is_ok());
        assert!(known.pin_new("gw.example.com", 22, "SHA256:one").is_ok());
        assert!(known.pin_new("gw.example.com", 22, "SHA256:two").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn network_key_paths_are_refused() {
        assert!(is_network_path(r"\\evil.example\share\id_rsa"));
        assert!(is_network_path("//evil.example/share/id"));
        assert!(is_network_path(r"  \\?\UNC\evil\x"));
        assert!(!is_network_path(r"C:\Users\me\.ssh\id"));
        assert!(!is_network_path("~/.ssh/id_ed25519"));
        assert!(!is_network_path("/home/me/key"));
    }

    #[test]
    fn only_a_key_the_bastion_offered_can_be_pinned() {
        let dir = std::env::temp_dir().join(format!("edgepane-offered-{}", std::process::id()));
        let store = std::sync::Arc::new(crate::store::Store::new(&dir, &dir));
        let known = KnownHosts::load(store, dir.join("legacy.json"));
        // nothing offered yet: refused
        assert!(approve_offered_jump_key(&known, "gw-offered.example.com", 22, "SHA256:forged").is_err());
        let _ = jump_error("gw-offered.example.com", 22, "HOSTKEY_UNKNOWN|SHA256:real".into());
        assert!(approve_offered_jump_key(&known, "gw-offered.example.com", 22, "SHA256:forged").is_err());
        assert!(approve_offered_jump_key(&known, "GW-offered.example.com", 22, "SHA256:real").is_ok());
        // approval is single-use
        assert!(approve_offered_jump_key(&known, "gw-offered.example.com", 22, "SHA256:real").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unix_user_names_are_checked() {
        assert!(valid_unix_user("deploy"));
        assert!(valid_unix_user("www-data"));
        assert!(valid_unix_user("john.doe"));
        assert!(valid_unix_user("host$"));
        assert!(!valid_unix_user(""));
        assert!(!valid_unix_user("-rf"));
        assert!(!valid_unix_user("a b"));
        assert!(!valid_unix_user("a;reboot"));
        assert!(!valid_unix_user("$(id)"));
        assert!(!valid_unix_user(&"a".repeat(33)));
    }

    #[test]
    fn sudo_failures_are_told_apart() {
        let out = |code: Option<u32>, err: &str| ExecOut { stdout: String::new(), stderr: err.into(), code };
        assert_eq!(classify_sudo(&out(Some(0), "")), "ok");
        assert_eq!(classify_sudo(&out(Some(1), "sudo: a password is required")), "password");
        assert_eq!(classify_sudo(&out(Some(1), "sudo: no tty present and no askpass program specified")), "password");
        assert_eq!(classify_sudo(&out(Some(1), "sudo: 1 incorrect password attempt")), "wrong");
        assert_eq!(classify_sudo(&out(Some(1), "Sorry, try again.")), "wrong");
        assert_eq!(classify_sudo(&out(Some(1), "alice is not in the sudoers file.")), "denied");
        assert_eq!(classify_sudo(&out(Some(127), "sh: 1: sudo: not found")), "missing");
        assert_eq!(classify_sudo(&out(Some(1), "something else")), "error");
    }

    #[test]
    fn acting_as_another_user_quotes_everything() {
        let s = as_user_script("bob", "cat -- '/a b'");
        assert!(s.contains("runuser -u 'bob' -- sh -c "));
        assert!(s.contains("su -s /bin/sh 'bob' -c "));
        assert!(!s.contains("cat -- '/a b'"), "the command must stay quoted");
    }

    #[test]
    fn connect_errors_explain_the_fix() {
        assert!(explain_connect_error("h", 22, "Connection refused").contains("SSH service"));
        assert!(explain_connect_error("h", 22, "failed to lookup address").contains("Could not connect to h:22"));
    }

    /// Run `line` in a POSIX shell with `input` on its standard input; `None` when this machine has no `sh`.
    fn sh_run(line: &str, input: &[u8], path: Option<&std::path::Path>, env: &[(&str, &str)]) -> Option<(i32, String, String)> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(line).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(dir) = path {
            let mut parts = vec![dir.to_path_buf()];
            parts.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
            cmd.env("PATH", std::env::join_paths(parts).ok()?);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().ok()?;
        let mut stdin = child.stdin.take()?;
        let data = input.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        });
        let out = child.wait_with_output().ok()?;
        let _ = writer.join();
        Some((out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()))
    }

    /// A directory holding a stand-in `sudo` that behaves as `FAKE_SUDO` says: `nopasswd` runs the command and never
    /// reads its input; `password` refuses `-n` and, with `-S`, reads one line and compares it with "right".
    fn fake_sudo_dir() -> Option<tempfile::TempDir> {
        let dir = tempfile::tempdir().ok()?;
        let script = "#!/bin/sh\nn=0; S=0\nwhile [ $# -gt 0 ]; do case \"$1\" in -n) n=1; shift;; -S) S=1; shift;; -p|-u) shift 2;; *) break;; esac; done\ncase \"${FAKE_SUDO:-}\" in\n nopasswd) exec \"$@\";;\n password)\n  if [ \"$n\" = 1 ]; then echo 'sudo: a password is required' >&2; exit 1; fi\n  if [ \"$S\" = 1 ]; then IFS= read -r pw; [ \"$pw\" = right ] || { echo 'sudo: incorrect password' >&2; exit 1; }; exec \"$@\"; fi\n  exit 1;;\nesac\nexit 2\n";
        let path = dir.path().join("sudo");
        std::fs::write(&path, script).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).ok()?;
        }
        // make sure this machine can run it at all
        let (code, out, _) = sh_run("sudo -n sh -c 'echo ready'", b"", Some(dir.path()), &[("FAKE_SUDO", "nopasswd")])?;
        (code == 0 && out.trim() == "ready").then_some(dir)
    }

    /// The saved sudo password goes to sudo only when sudo asks for it. Without that, a passwordless sudo leaves the
    /// password line in the input, where `cat > file` writes it into a credential file and `sh -s` runs it.
    #[test]
    fn a_saved_sudo_password_never_reaches_the_command() {
        let Some(dir) = fake_sudo_dir() else {
            eprintln!("skipped: no usable sh here");
            return;
        };
        for who in ["", "-u 'bob' "] {
            let line = sudo_with_saved_password(who, "cat");
            let feed = b"right\ncredential-line\nmore";
            let (code, out, err) = sh_run(&line, feed, Some(dir.path()), &[("FAKE_SUDO", "nopasswd")]).unwrap();
            assert_eq!((code, out.as_str()), (0, "credential-line\nmore"), "passwordless sudo: {err}");
            let (code, out, err) = sh_run(&line, feed, Some(dir.path()), &[("FAKE_SUDO", "password")]).unwrap();
            assert_eq!((code, out.as_str()), (0, "credential-line\nmore"), "sudo that asks: {err}");
            let (code, out, _) = sh_run(&line, b"wrong\ncredential-line", Some(dir.path()), &[("FAKE_SUDO", "password")]).unwrap();
            assert!(code != 0 && !out.contains("credential-line"), "a wrong password stops the command");
        }
        // a script read by `sh -s` does not run the password as a command
        let line = sudo_with_saved_password("", "sh -s");
        let (code, out, err) = sh_run(&line, b"right\necho from-script\n", Some(dir.path()), &[("FAKE_SUDO", "nopasswd")]).unwrap();
        assert_eq!((code, out.trim()), (0, "from-script"), "{err}");
        assert!(!err.contains("right"), "the password was run as a command: {err}");
        // the password is never part of the command line
        assert!(!sudo_with_saved_password("", "cat").contains("right"));
    }

    /// A script sent on standard input runs from a private file: output and exit status come back, the file is gone
    /// afterwards, and nothing the script reads from its input is the script itself.
    #[test]
    fn a_script_on_standard_input_runs_and_leaves_nothing_behind() {
        let Some((code, out, _)) = sh_run(SCRIPT_RUNNER, b"echo \"mode: $(stat -c %a \"$0\" 2>/dev/null || echo ?)\"; echo \"file: $0\"; cat; echo \"input ended\"\nexit 7\n", None, &[]) else {
            eprintln!("skipped: no sh here");
            return;
        };
        assert_eq!(code, 7, "the script's exit status is the job's");
        assert!(out.contains("input ended"), "{out}");
        let file = out.lines().find_map(|l| l.strip_prefix("file: ")).expect("the script knows its file");
        assert!(file.contains("edgepane-run."), "{file}");
        assert!(!std::path::Path::new(file).exists(), "the script file is removed: {file}");
        if let Some(mode) = out.lines().find_map(|l| l.strip_prefix("mode: ")).filter(|m| *m != "?") {
            assert_eq!(mode, "600", "only its owner can read the script");
        }
        // what the command line holds is the same short text whatever the script is
        assert!(!SCRIPT_RUNNER.contains("export") && SCRIPT_RUNNER.len() < 300);
        assert_eq!(job_header("apt-get update\n"), "$ apt-get update\n");
        assert_eq!(job_header("a\nb\n"), "$ (running setup script)\n");
    }

    /// Runs the generated script in a real POSIX shell: content lands, mode survives, no temp file is left.
    #[cfg(unix)]
    #[cfg_attr(target_os = "macos", ignore = "runs a script generated for Linux servers (GNU mv, chmod, stat); the Linux jobs run it")]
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
