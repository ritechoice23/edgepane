//! Pieces shared by everything that puts an application on a server: the Websites app (a new site from a Git
//! repository) and the PM2 app (starting, redeploying). Each check and each script lives here once, so the two
//! apps cannot drift apart.
//!
//! Every value that ends up in a shell script is validated first and single-quoted with `sq`.

use base64::Engine;
use serde::Deserialize;
use serde_json::json;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::commands::Res;
use crate::manage::valid_path;
use crate::ssh::{sq, Conn};

// ---------------------------------------------------------------- validation

/// A Linux account name.
pub fn valid_user(s: &str) -> bool {
    let mut ch = s.chars();
    s.len() <= 32 && ch.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// A PM2 process name.
pub fn valid_proc_name(s: &str) -> bool {
    let mut ch = s.chars();
    s.len() <= 64 && ch.next().is_some_and(|c| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

pub fn valid_env_name(s: &str) -> bool {
    let mut ch = s.chars();
    s.len() <= 128 && ch.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A Git address: https, ssh or scp-style (`git@host:path`). Plain http is refused (the code that gets built and run
/// would travel unprotected), and so is a password or token written into the address, for any scheme: it would end
/// up in the repository's config, in process lists and in logs. `ssh://git@host/...` may name the account `git`.
pub fn check_repo(repo: &str) -> Res<()> {
    const SHAPE: &str = "Repository must be an https://, ssh:// or git@ URL";
    if repo.len() > 500 || repo.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return Err(SHAPE.into());
    }
    // what sits between `scheme://` and the first `/`, `?` or `#`
    let authority = |rest: &str| rest.split(['/', '?', '#']).next().unwrap_or("").to_string();
    if let Some(rest) = repo.strip_prefix("https://") {
        let a = authority(rest);
        if a.contains('@') {
            return Err("Do not put a user name, password or token in the repository address. Connect an account instead.".into());
        }
        return if a.is_empty() { Err(SHAPE.into()) } else { Ok(()) };
    }
    if let Some(rest) = repo.strip_prefix("ssh://") {
        let a = authority(rest);
        return match a.rsplit_once('@') {
            Some((userinfo, _)) if userinfo.contains(':') => Err("Do not put a password in the repository address. Use an SSH key or a connected account.".into()),
            Some((userinfo, host)) if !userinfo.is_empty() && !host.is_empty() => Ok(()),
            None if !a.is_empty() => Ok(()),
            _ => Err(SHAPE.into()),
        };
    }
    match repo.strip_prefix("git@") {
        Some(rest) if rest.split_once(':').is_some_and(|(host, path)| !host.is_empty() && !path.is_empty()) => Ok(()),
        _ => Err(SHAPE.into()),
    }
}

/// A branch or tag name; empty means "the default branch".
pub fn check_branch(branch: &str) -> Res<()> {
    if !branch.is_empty() && !crate::commands::safe_name(&branch.replace('/', "_")) {
        return Err("Invalid branch name".into());
    }
    Ok(())
}

/// A folder inside the site folder (such as `public`), without leading or trailing slashes.
pub fn check_subdir(sub: &str) -> Res<String> {
    let sub = sub.trim().trim_matches('/').to_string();
    if !sub.is_empty() && !valid_path(&format!("/{sub}")) {
        return Err("Web root folder has invalid characters".into());
    }
    Ok(sub)
}

/// `git clone` of one branch into `dest` (a shell word such as `"$D"`). Never asks for a password.
pub fn clone_cmd(repo: &str, branch: &str, dest: &str) -> String {
    let b = if branch.is_empty() { String::new() } else { format!("-b {} ", sq(branch)) };
    format!("GIT_TERMINAL_PROMPT=0 git clone --depth 1 {b}-- {} {dest}", sq(repo))
}

// ------------------------------------------------------------ running as a user

/// The account a connection signs in as, and its home folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Me {
    pub user: String,
    pub home: String,
}

fn me_cache() -> &'static Mutex<HashMap<String, Me>> {
    static C: OnceLock<Mutex<HashMap<String, Me>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Who this connection is, found once and remembered.
pub async fn me(id: &str, c: &Conn) -> Res<Me> {
    if let Some(m) = me_cache().lock().unwrap().get(id).cloned() {
        return Ok(m);
    }
    let out = c.run_ok("id -un; echo \"$HOME\"", false).await?;
    let mut l = out.lines();
    let m = Me { user: l.next().unwrap_or("").trim().to_string(), home: l.next().unwrap_or("").trim().to_string() };
    if !valid_user(&m.user) {
        return Err("Could not tell which account this connection uses".into());
    }
    me_cache().lock().unwrap().insert(id.to_string(), m.clone());
    Ok(m)
}

/// Puts the account's own tool folders on PATH. A non-interactive SSH command never reads `.bashrc`, so Node
/// installed with nvm, Volta or Bun would otherwise be invisible. Needs `H` (the account's home) to be set.
const TOOL_PATH: &str = r#"V=$(cat "$H/.nvm/alias/default" 2>/dev/null)
NB=""
case "$V" in v[0-9]*|[0-9]*) V=${V#v}; NB=$(ls -1d "$H"/.nvm/versions/node/v$V*/bin 2>/dev/null | sort -V 2>/dev/null | tail -n 1);; esac
[ -n "$NB" ] || NB=$(ls -1d "$H"/.nvm/versions/node/*/bin 2>/dev/null | sort -V 2>/dev/null | tail -n 1)
PATH="$PATH:/usr/local/bin:/usr/local/sbin:/usr/sbin:/sbin:$H/.local/bin:$H/.npm-global/bin:$H/.volta/bin:$H/.bun/bin:$H/.yarn/bin"
[ -n "$NB" ] && PATH="$NB:$PATH"
export PATH
cd "$H" 2>/dev/null || cd /
"#;

/// The start of every script that runs as `user`: their home, and the folders their tools live in.
pub fn prelude(user: &str) -> String {
    format!(
        "U={}\nH=$(getent passwd \"$U\" 2>/dev/null | cut -d: -f6)\n[ -n \"$H\" ] || H=$(eval echo \"~$U\")\nexport HOME=\"$H\"\n{TOOL_PATH}",
        sq(user)
    )
}

/// A here-document delimiter that is no line of `body`, so nothing in the script can end the document early.
fn heredoc_tag(body: &str) -> String {
    let mut tag = "EDGEPANE_EOF".to_string();
    let mut n = 0;
    while body.lines().any(|l| l.trim_end_matches('\r') == tag) {
        n += 1;
        tag = format!("EDGEPANE_EOF_{n}");
    }
    tag
}

/// `command`, with `script` as its standard input (a quoted here-document: nothing in it is expanded). The command
/// line stays short and holds none of the script, so what the script contains (environment values, a build
/// command) is not visible in the process list. Ends without a newline; the caller adds one.
pub(crate) fn with_script(command: &str, script: &str) -> String {
    let tag = heredoc_tag(script);
    let nl = if script.ends_with('\n') { "" } else { "\n" };
    format!("{command} <<'{tag}'\n{script}{nl}{tag}")
}

/// Run `script` as `user` from a root shell. The script goes in on standard input, not on the command line.
pub fn su(user: &str, script: &str) -> String {
    with_script(&format!("cd / && su -s /bin/sh -c 'sh -s' {}", sq(user)), script)
}

/// `su`, or a plain shell when the account is root.
pub fn run_in(user: &str, script: &str) -> String {
    if user == "root" {
        with_script("sh -s", script)
    } else {
        su(user, script)
    }
}

/// What a script for `user` is, and whether it needs administrator rights: `me` runs as themselves, any other
/// account through root.
pub fn as_user(me: &str, user: &str, script: &str) -> (String, bool) {
    let full = format!("{}{script}", prelude(user));
    if me == user {
        (full, false)
    } else {
        (su(user, &full), true)
    }
}

// ------------------------------------------------------------------ audit text

/// Characters a token is made of.
fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Hide the credentials in one word of a command: well-known token prefixes, `user:password@` in an address, and
/// the value of `NAME=value` when the name says it is a secret.
fn mask_word(w: &str) -> String {
    let mut w = w.to_string();
    for prefix in ["github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "glpat-", "xoxb-", "xoxp-", "xoxa-", "xoxs-", "sk-", "AKIA"] {
        let mut from = 0;
        while let Some(off) = w[from..].find(prefix) {
            let i = from + off;
            // a prefix only counts at the start of a word-like run ("task-x" is not an sk- key)
            if w[..i].chars().next_back().is_some_and(token_char) {
                from = i + prefix.len();
                continue;
            }
            let end = w[i..].find(|c: char| !token_char(c)).map_or(w.len(), |n| i + n);
            w.replace_range(i..end, "***");
            from = i + 3;
        }
    }
    if let Some(i) = w.find("://") {
        let rest = &w[i + 3..];
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if let Some(at) = authority.rfind('@') {
            w.replace_range(i + 3..i + 3 + at, "***");
        }
    }
    if let Some((name, _)) = w.split_once('=') {
        let n = name.to_ascii_uppercase();
        if ["PASS", "SECRET", "TOKEN", "KEY", "PWD", "CRED", "AUTH"].iter().any(|k| n.contains(k)) {
            return format!("{name}=***");
        }
    }
    w
}

/// A command (or a few lines of script) as it may be written to the audit log: one line, with the credentials in it
/// hidden, cut to its first 200 characters. The log shows what was run without becoming a second place secrets live.
pub fn audit_text(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    // set after a word that says the next one is a secret (`Bearer x`, `--password x`) or an open quote around one
    let (mut hide_next, mut open_quote) = (false, None::<char>);
    for w in text.split_whitespace() {
        if let Some(q) = open_quote {
            if w.ends_with(q) {
                open_quote = None;
            }
            continue;
        }
        if hide_next {
            hide_next = false;
            out.push("***".into());
            continue;
        }
        let lower = w.to_ascii_lowercase();
        hide_next = ["bearer", "basic", "--password", "--passwd", "--token", "--secret", "--api-key"].contains(&lower.as_str());
        let masked = mask_word(w);
        // a quoted secret with spaces in it: `TOKEN='a b'`
        if masked.ends_with("=***")
            && let Some((_, v)) = w.split_once('=')
            && let Some(q) = v.chars().next().filter(|c| matches!(c, '\'' | '"'))
            && !(v.len() > 1 && v.ends_with(q))
        {
            open_quote = Some(q);
        }
        out.push(masked);
    }
    let one = out.join(" ");
    if one.chars().count() > 200 {
        format!("{}…", one.chars().take(200).collect::<String>())
    } else {
        one
    }
}

// ----------------------------------------------------------------- the app

#[derive(Deserialize, serde::Serialize, Clone, Debug, Default, PartialEq)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

/// How to run one Node app under PM2.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppSpec {
    /// the PM2 process name
    pub name: String,
    /// auto (work it out in the folder), npm (an npm script), script (a file) or ecosystem (a PM2 config file)
    #[serde(default)]
    pub mode: String,
    /// the npm script, the file or the ecosystem file, depending on `mode`
    #[serde(default)]
    pub script: Option<String>,
    /// node (default), bun, python3, bash or none (the file is a program)
    #[serde(default)]
    pub interpreter: Option<String>,
    #[serde(default)]
    pub cluster: bool,
    /// cluster workers; every CPU core when empty
    #[serde(default)]
    pub instances: Option<u32>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    /// restart when memory passes this, such as 300M
    #[serde(default)]
    pub max_memory: Option<String>,
    #[serde(default = "yes")]
    pub autorestart: bool,
    /// install dependencies before starting
    #[serde(default)]
    pub install: bool,
    /// a command to run after installing, such as `npm run build`
    #[serde(default)]
    pub build: Option<String>,
    /// also save these settings as ecosystem.config.cjs in the folder
    #[serde(default)]
    pub ecosystem: bool,
}

fn yes() -> bool {
    true
}

const ECOSYSTEM_FILE: &str = "ecosystem.config.cjs";

fn script_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && !s.starts_with('/') && !s.starts_with('-') && !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c))
}

/// Check every field and fill in the defaults. The returned spec is the only one the scripts below accept.
pub fn check_app(mut s: AppSpec) -> Res<AppSpec> {
    if !valid_proc_name(&s.name) {
        return Err("The app name may only contain letters, numbers, - _ and .".into());
    }
    if s.mode.is_empty() {
        s.mode = "auto".into();
    }
    let script = s.script.take().map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
    match s.mode.as_str() {
        "auto" => {}
        "npm" => {
            let v = script.unwrap_or_else(|| "start".into());
            if !(v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || ":_-".contains(c))) {
                return Err("The npm script name has invalid characters".into());
            }
            s.script = Some(v);
        }
        "script" | "ecosystem" => {
            let v = script.ok_or("Enter the file to start")?;
            if !script_name_ok(&v) {
                return Err("The start file must be a path inside the app folder, with letters, numbers and _ . / -".into());
            }
            s.script = Some(v);
        }
        _ => return Err("Unknown start mode".into()),
    }
    if let Some(i) = s.interpreter.take().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
        if !["node", "bun", "python3", "bash", "none"].contains(&i.as_str()) {
            return Err("Unsupported interpreter".into());
        }
        if i != "node" {
            s.interpreter = Some(i);
        }
    }
    if s.cluster && (s.mode == "npm" || s.mode == "ecosystem") {
        return Err("Cluster mode needs a start file: PM2 cannot cluster an npm script or a PM2 config file".into());
    }
    if s.cluster && s.interpreter.is_some() {
        return Err("Cluster mode only works with Node".into());
    }
    if let Some(n) = s.instances {
        if !s.cluster {
            s.instances = None;
        } else if n == 0 || n > 64 {
            return Err("Workers must be between 1 and 64".into());
        }
    }
    if s.port == Some(0) {
        return Err("Port must be between 1 and 65535".into());
    }
    if s.env.len() > 100 {
        return Err("Too many environment variables".into());
    }
    let mut seen = std::collections::HashSet::new();
    for e in &s.env {
        if !valid_env_name(&e.name) {
            return Err(format!("“{}” is not a valid variable name", e.name));
        }
        if !seen.insert(e.name.clone()) {
            return Err(format!("{} is set twice", e.name));
        }
        if e.value.len() > 4096 || e.value.contains(['\0', '\n', '\r']) {
            return Err(format!("The value of {} must be one line of text", e.name));
        }
    }
    if let Some(m) = s.max_memory.take().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
        let (digits, unit) = m.split_at(m.len().saturating_sub(1));
        if !(["K", "M", "G"].contains(&unit) && !digits.is_empty() && digits.len() <= 5 && digits.chars().all(|c| c.is_ascii_digit())) {
            return Err("Memory limit looks like 300M or 1G".into());
        }
        s.max_memory = Some(m);
    }
    s.build = s.build.take().map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
    if let Some(b) = &s.build
        && (b.len() > 300 || b.chars().any(|c| c.is_control()))
    {
        return Err("The build command must be one line of text".into());
    }
    if s.ecosystem && s.mode == "auto" {
        return Err("Choose how the app starts before saving it as a PM2 config file".into());
    }
    if s.ecosystem && s.mode == "ecosystem" {
        return Err("The app already starts from a PM2 config file".into());
    }
    Ok(s)
}

/// The command line options PM2 takes for settings that apply to any kind of app.
fn common_flags(s: &AppSpec) -> String {
    let mut f = format!("--name {}", sq(&s.name));
    if let Some(m) = &s.max_memory {
        f += &format!(" --max-memory-restart {}", sq(m));
    }
    if !s.autorestart {
        f += " --no-autorestart";
    }
    f
}

/// The options that only make sense when PM2 runs a file directly.
fn file_flags(s: &AppSpec) -> String {
    let mut f = String::new();
    if let Some(i) = &s.interpreter {
        f += &format!(" --interpreter {}", sq(i));
    }
    if s.cluster {
        f += &format!(" -i {}", s.instances.map(|n| n.to_string()).unwrap_or_else(|| "max".into()));
    }
    f
}

/// The text of the PM2 config file for an app whose start is already decided.
pub fn ecosystem_text(s: &AppSpec, dir: &str) -> String {
    let mut app = serde_json::Map::new();
    app.insert("name".into(), json!(s.name));
    match s.mode.as_str() {
        "npm" => {
            app.insert("script".into(), json!("npm"));
            app.insert("args".into(), json!(format!("run {}", s.script.as_deref().unwrap_or("start"))));
        }
        _ => {
            app.insert("script".into(), json!(s.script.clone().unwrap_or_default()));
            if let Some(i) = &s.interpreter {
                app.insert("interpreter".into(), json!(i));
            }
        }
    }
    app.insert("cwd".into(), json!(dir));
    if s.cluster {
        app.insert("exec_mode".into(), json!("cluster"));
        app.insert("instances".into(), s.instances.map(|n| json!(n)).unwrap_or(json!("max")));
    }
    if let Some(m) = &s.max_memory {
        app.insert("max_memory_restart".into(), json!(m));
    }
    app.insert("autorestart".into(), json!(s.autorestart));
    let env: serde_json::Map<String, serde_json::Value> = env_list(s).into_iter().map(|(k, v)| (k, json!(v))).collect();
    if !env.is_empty() {
        app.insert("env".into(), serde_json::Value::Object(env));
    }
    let body = serde_json::to_string_pretty(&json!({ "apps": [app] })).unwrap_or_default();
    format!("module.exports = {body};\n")
}

/// The variables to give the app: the ones entered, plus PORT when a port is chosen and PORT is not set yet.
fn env_list(s: &AppSpec) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = s.env.iter().map(|e| (e.name.clone(), e.value.clone())).collect();
    if let Some(p) = s.port
        && !v.iter().any(|(k, _)| k == "PORT")
    {
        v.push(("PORT".into(), p.to_string()));
    }
    v
}

// ------------------------------------------------------------------- scripts

/// Small shell functions every app script uses. `pm2_state NAME CWD` prints online, the first status that is not
/// online, or `missing`. `jl` is `pm2 jlist` reduced to its JSON line (PM2 may print notices around it).
pub const FUNCS: &str = r#"jl() { pm2 jlist 2>/dev/null | grep -E '^\[(\{|\])' | tail -n 1; }
pm2_state() { jl | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{let a=[];try{a=JSON.parse(s)}catch(e){}const m=a.filter(p=>(process.argv[1]&&p.name===process.argv[1])||p.pm2_env.pm_cwd===process.argv[2]);const bad=m.find(p=>p.pm2_env.status!=="online");console.log(m.length?(bad?bad.pm2_env.status:"online"):"missing")})' "$1" "$2"; }
"#;

/// Stop with a clear message when a tool the script needs is not there.
const NEED_TOOLS: &str = r#"command -v node >/dev/null 2>&1 || { echo "Node.js was not found for this user. Install it first."; exit 1; }
command -v pm2 >/dev/null 2>&1 || { echo "PM2 was not found for this user. Install it first."; exit 1; }
"#;

/// Refuse to start when something already listens on the port.
fn port_check(port: u16) -> String {
    format!("if ss -ltn 2>/dev/null | awk '{{print $4}}' | grep -Eq ':{port}$'; then echo \"Port {port} is already in use by another program.\"; exit 1; fi\n")
}

/// Wait, then make sure the app stays online. On failure print the end of its logs; with `cleanup` the process
/// that was just created is removed again so nothing half-started is left behind.
fn verify(name_expr: &str, cleanup: bool) -> String {
    let mut s = String::new();
    s += "echo 'Checking that the app stays up...'\n";
    s += "ST=missing; for i in 1 2; do sleep 3; ST=$(pm2_state \"$PN\" \"$PC\"); [ \"$ST\" = online ] || break; done\n";
    s += "if [ \"$ST\" != online ]; then\n  echo \"The app did not stay online (status: $ST). Last log lines:\"\n";
    s += &format!("  pm2 logs {name_expr} --nostream --lines 25 2>&1 | tail -n 60\n");
    // `${PN:+"$PN"}`: the name when there is one, nothing for a config file that starts several apps
    if cleanup {
        s += "  [ -n \"$PN\" ] && pm2 delete \"$PN\" >/dev/null 2>&1 || true\n";
    }
    s += "  exit 1\nfi\n";
    s
}

/// Install dependencies with whatever the project uses, trusting its lock file.
pub const INSTALL: &str = r#"echo 'Installing dependencies...'
if [ -f pnpm-lock.yaml ] && command -v pnpm >/dev/null 2>&1; then pnpm install --frozen-lockfile
elif [ -f yarn.lock ] && command -v yarn >/dev/null 2>&1; then yarn install --frozen-lockfile
elif [ -f package-lock.json ]; then npm ci
elif [ -f package.json ]; then echo 'Note: no lock file (package-lock.json, yarn.lock or pnpm-lock.yaml) was found, so the newest matching version of every package is installed. Commit a lock file to get the same packages on every deploy.'; npm install
else echo 'No package.json here: nothing to install.'; fi
"#;

/// Decide how an `auto` app starts, from what is in the current folder. Sets M (mode) and S (script).
const RESOLVE_AUTO: &str = r#"E=$(ls ecosystem.config.js ecosystem.config.cjs ecosystem.config.mjs 2>/dev/null | head -n 1)
if [ -n "$E" ]; then M=ecosystem; S=$E
elif [ -f package.json ] && node -e 'const p=require("./package.json");process.exit(p.scripts&&p.scripts.start?0:1)' 2>/dev/null; then M=npm; S=start
else
  F=$(node -e 'try{const m=require("./package.json").main;if(m)console.log(m)}catch(e){}' 2>/dev/null)
  case "$F" in -*|/*|*..*) F="";; esac
  [ -n "$F" ] && [ -f "$F" ] || F=$(ls server.js index.js app.js main.js dist/server.js dist/index.js dist/main.js 2>/dev/null | head -n 1)
  [ -n "$F" ] || { echo "Could not tell how to start this app: it has no start script, no main file and no PM2 config. Choose how it starts."; exit 1; }
  M=script; S=$F
fi
echo "Starting with: $M $S"
"#;

/// Everything that turns a folder with code into a running PM2 app, for the account the script runs as (the caller
/// puts `prelude` in front). Leaves the current folder at `dir`.
///
/// Order matters: dependencies are installed before the variables are set, so a NODE_ENV=production entered for the
/// app cannot make the installer skip the tools the build needs.
pub fn app_steps(s: &AppSpec, dir: &str, cleanup: bool) -> Res<String> {
    let s = check_app(s.clone())?;
    if !valid_path(dir) {
        return Err("The folder has invalid characters".into());
    }
    let mut t = String::from("set -e\n");
    t += FUNCS;
    t += NEED_TOOLS;
    t += &format!("D={}\n[ -d \"$D\" ] || {{ echo \"Folder $D does not exist\"; exit 1; }}\ncd \"$D\"\nPC=$(pwd -P)\n", sq(dir));
    let by_name = s.mode != "ecosystem";
    t += &format!("PN={}\n", if by_name { sq(&s.name) } else { "''".into() });
    if by_name {
        t += "[ \"$(pm2_state \"$PN\" '')\" = missing ] || { echo \"PM2 already has an app named $PN. Choose another name.\"; exit 1; }\n";
    }
    if let Some(p) = s.port {
        t += &port_check(p);
    }
    if s.install {
        t += INSTALL;
    }
    for (k, v) in env_list(&s) {
        t += &format!("export {k}={}\n", sq(&v));
    }
    if let Some(b) = &s.build {
        t += &format!("echo 'Building...'\n{b}\n");
    }
    t += &format!("M={}\nS={}\n", sq(&s.mode), sq(s.script.as_deref().unwrap_or("")));
    if s.mode == "auto" {
        t += RESOLVE_AUTO;
    }
    if s.ecosystem {
        let text = ecosystem_text(&s, dir);
        t += &format!(
            "[ ! -e {ECOSYSTEM_FILE} ] || {{ echo '{ECOSYSTEM_FILE} already exists in this folder. Remove it or turn off saving the config.'; exit 1; }}\n(umask 077; echo {} | base64 -d > {ECOSYSTEM_FILE})\necho 'Saved {ECOSYSTEM_FILE}'\nM=ecosystem; S={ECOSYSTEM_FILE}\n",
            sq(&base64::engine::general_purpose::STANDARD.encode(text.as_bytes()))
        );
    }
    let common = common_flags(&s);
    let file = file_flags(&s);
    t += "case \"$M\" in\n";
    t += "  ecosystem) pm2 start \"$S\" ;;\n";
    t += &format!("  npm) pm2 start npm {common} -- run \"$S\" ;;\n");
    t += &format!("  *) pm2 start \"$S\" {common}{file} ;;\nesac\n");
    t += &verify("${PN:+\"$PN\"}", cleanup && by_name);
    t += "pm2 save --force\n";
    Ok(t)
}

/// Install Node.js and npm with the server's package manager. Distribution packages are not always the newest
/// release; the version is printed so that is visible.
const INSTALL_NODE: &str = r#"echo 'Installing Node.js and npm...'
if command -v apt-get >/dev/null 2>&1; then export DEBIAN_FRONTEND=noninteractive; apt-get update && apt-get install -y nodejs npm
elif command -v dnf >/dev/null 2>&1; then dnf install -y nodejs npm
elif command -v yum >/dev/null 2>&1; then yum install -y nodejs npm
elif command -v pacman >/dev/null 2>&1; then pacman -Sy --noconfirm nodejs npm
elif command -v apk >/dev/null 2>&1; then apk add --no-cache nodejs npm
elif command -v zypper >/dev/null 2>&1; then zypper --non-interactive install nodejs npm
else echo 'No supported package manager found. Install Node.js yourself, then try again.'; exit 1; fi
command -v node >/dev/null 2>&1 && command -v npm >/dev/null 2>&1 || { echo 'Node.js did not install.'; exit 1; }
echo "Node.js $(node -v) is ready."
"#;

/// The PM2 release installed by the one-click setup. Pinned so a new (or hijacked) release is never fetched into a
/// root or deploy account without this app being updated first.
pub const PM2_VERSION: &str = "6.0.14";

/// The install command for PM2: the pinned release, and without running any package's install scripts.
pub fn pm2_install_cmd() -> String {
    format!("npm install -g --ignore-scripts pm2@{PM2_VERSION}")
}

/// The start of a script that runs as root and has to know about `user`: who they are and where their home is, read
/// from the system's account database. Nothing that comes from the account is exported or put on PATH, and HOME stays
/// root's own, so root never runs a program the account could have replaced and never writes into the account's
/// home. Whatever has to run with the account's tools goes through `run_in`.
fn root_view(user: &str) -> String {
    format!("U={}\nH=$(getent passwd \"$U\" 2>/dev/null | cut -d: -f6)\n[ -n \"$H\" ] || {{ echo 'That account was not found on this server.'; exit 1; }}\nPATH=\"$PATH:/usr/local/bin:/usr/local/sbin:/usr/sbin:/sbin\"\nexport PATH\n", sq(user))
}

/// Root-script text that defines `look`, which sets NODE_P, NPM_P and PM2_P to what the account itself would run
/// (empty when it has none), and calls it once. The answers come from the account, so root only compares them with
/// text and never executes them.
fn account_facts(user: &str) -> String {
    let probe = format!("{}echo \"node=$(command -v node)\"\necho \"npm=$(command -v npm)\"\necho \"pm2=$(command -v pm2)\"\n", prelude(user));
    format!(
        "acct_facts() {{\n{}\n}}\nfact() {{ printf '%s\\n' \"$TOOLS\" | sed -n \"s/^$1=//p\" | head -n 1; }}\nlook() {{ TOOLS=$(acct_facts 2>/dev/null) || TOOLS=''; NODE_P=$(fact node); NPM_P=$(fact npm); PM2_P=$(fact pm2); }}\nlook\n",
        run_in(user, &probe)
    )
}

/// A root script that makes sure `user` has node, npm and pm2, installing what is missing when `install` is set
/// (and stopping with a clear message when it is not). Node under the user's own home (nvm, Volta) gets PM2 as that
/// user; Node from the system gets PM2 system-wide, installed by root with root's own tools and home.
pub fn ensure_runtime(user: &str, install: bool) -> Res<String> {
    if !valid_user(user) {
        return Err("Invalid user name".into());
    }
    let mut t = root_view(user);
    t += &account_facts(user);
    t += "if [ -z \"$NODE_P\" ] || [ -z \"$NPM_P\" ]; then\n";
    if install {
        t += INSTALL_NODE;
        t += "look\n";
    } else {
        t += "  echo 'Node.js is not installed on this server. Tick the option to install it, or install it from Packages.'; exit 1\n";
    }
    t += "fi\n";
    t += "if [ -z \"$PM2_P\" ]; then\n";
    if install {
        let as_owner = format!("{}{}", prelude(user), pm2_install_cmd());
        t += "  echo 'Installing PM2...'\n  case \"$NPM_P\" in\n";
        t += &format!("    \"$H\"/*)\n{}\n      ;;\n", run_in(user, &as_owner));
        t += &format!("    *) {} ;;\n  esac\n", pm2_install_cmd());
        t += "  look\n";
        t += "  [ -n \"$PM2_P\" ] || { echo 'PM2 did not install for this user.'; exit 1; }\n";
    } else {
        t += "  echo 'PM2 is not installed for this user. Tick the option to install it, or install it from the Node (PM2) app.'; exit 1\n";
    }
    t += "fi\n";
    Ok(t)
}

/// The steps of a new Node site, from an empty folder to a running PM2 app: create the folder for the app's owner,
/// make sure the runtime is there, clone, install, build, start and keep it across reboots. Runs as root; the app
/// itself is cloned, built and started as `user`, so it never runs with more rights than they have.
pub fn node_app_job(user: &str, dir: &str, repo: &str, branch: &str, spec: &AppSpec, install_runtime: bool) -> Res<String> {
    if !valid_user(user) {
        return Err("Invalid user name".into());
    }
    let steps = app_steps(spec, dir, true)?;
    check_repo(repo)?;
    check_branch(branch)?;
    let inner = format!("{}set -e\ncd {}\necho 'Cloning repository...'\n{}\n{steps}", prelude(user), sq(dir), clone_cmd(repo, branch, "."));
    let run_inner = run_in(user, &inner);
    let boot = startup_script(user)?;
    let mut t = String::new();
    t += &format!("mkdir -p \"$D\"\nchown {} \"$D\"\n", sq(user));
    t += "trap 'rc=$?; [ $rc -eq 0 ] || echo \"The folder $D was kept so you can look at it. Remove it (and delete the app from PM2 if it had started) before trying again.\"' EXIT\n";
    t += "trap 'exit 1' HUP INT TERM PIPE\n";
    t += &format!("(\n{}) || exit 1\n", ensure_runtime(user, install_runtime)?);
    t += &run_inner;
    t += "\n";
    t += &format!("(\n{boot}) || echo 'Could not set PM2 up to start at boot. Use the Node (PM2) app to do it.'\n");
    Ok(t)
}

/// True for a path that is safe to write into a systemd unit and a shell test: absolute, plain characters only.
const SAFE_PATH: &str = "printf '%s' \"$1\" | grep -Eq '^/[A-Za-z0-9_./+@-]+$' && case \"$1\" in *..*) return 1;; esac";

/// Make PM2 start at boot for `user`, once. Runs as root; does nothing without systemd or when it is already set up.
///
/// Root never runs the account's PM2 here. The account's own shell finds its `pm2` and `node`; root checks that what
/// came back is a plain path inside the account's home or a system folder, and writes the systemd unit by hand with
/// those absolute paths and `User=`: at boot systemd starts PM2 as the account, never as root, and nothing is
/// written into the account's home by root.
pub fn startup_script(user: &str) -> Res<String> {
    if !valid_user(user) {
        return Err("Invalid user name".into());
    }
    let mut t = String::new();
    t += "if ! command -v systemctl >/dev/null 2>&1; then echo 'systemd was not found: PM2 will not start by itself after a reboot.'; exit 0; fi\n";
    t += &format!("if systemctl is-enabled {} >/dev/null 2>&1; then echo 'PM2 already starts at boot.'; exit 0; fi\n", sq(&format!("pm2-{user}")));
    t += &root_view(user);
    t += &account_facts(user);
    t += "[ -n \"$PM2_P\" ] && [ -n \"$NODE_P\" ] || { echo 'PM2 was not found for this user.'; exit 1; }\n";
    t += &format!("safe() {{ {SAFE_PATH}; }}\n");
    t += "for P in \"$PM2_P\" \"$NODE_P\" \"$H\"; do safe \"$P\" || { echo 'PM2 or Node.js is installed at a path that cannot be used in a start-up service.'; exit 1; }; done\n";
    t += "for P in \"$PM2_P\" \"$NODE_P\"; do case \"$P\" in \"$H\"/*|/usr/*|/opt/*|/snap/*) ;; *) echo 'PM2 or Node.js is installed outside the account and the system folders, so it is not used at boot.'; exit 1;; esac; [ -f \"$P\" ] || { echo \"$P does not exist.\"; exit 1; }; done\n";
    t += "echo 'Setting PM2 up to start at boot...'\n";
    t += "UNIT=\"/etc/systemd/system/pm2-$U.service\"\n";
    t += "NB=$(dirname \"$NODE_P\")\n";
    t += "TMP=$(umask 077; mktemp /etc/systemd/system/.pm2-unit.XXXXXX) || exit 1\n";
    t += "trap 'rm -f \"$TMP\"' EXIT\n";
    t += "trap 'exit 1' HUP INT TERM PIPE\n";
    t += "cat > \"$TMP\" <<EOF\n[Unit]\nDescription=PM2 process manager for $U\nDocumentation=https://pm2.keymetrics.io/\nAfter=network.target\n\n[Service]\nType=forking\nUser=$U\nLimitNOFILE=infinity\nLimitNPROC=infinity\nLimitCORE=infinity\nEnvironment=PATH=$NB:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\nEnvironment=PM2_HOME=$H/.pm2\nPIDFile=$H/.pm2/pm2.pid\nRestart=on-failure\n\nExecStart=$PM2_P resurrect\nExecReload=$PM2_P reload all\nExecStop=$PM2_P kill\n\n[Install]\nWantedBy=multi-user.target\nEOF\n";
    t += "chmod 644 \"$TMP\"\n";
    t += "mv -f \"$TMP\" \"$UNIT\"\n";
    t += "systemctl daemon-reload\n";
    t += "systemctl enable \"pm2-$U\" 2>&1\n";
    t += "echo \"PM2 will start $U's saved apps at boot.\"\n";
    Ok(t)
}

/// Turn start-at-boot off for `user`: remove the unit `startup_script` wrote. Nothing of the account's is run, and
/// the apps that are running now keep running until the next reboot.
pub fn unstartup_script(user: &str) -> Res<String> {
    if !valid_user(user) {
        return Err("Invalid user name".into());
    }
    let unit = sq(&format!("pm2-{user}"));
    let file = sq(&format!("/etc/systemd/system/pm2-{user}.service"));
    Ok(format!("command -v systemctl >/dev/null 2>&1 || {{ echo 'This server does not use systemd.'; exit 1; }}\nsystemctl disable {unit} 2>&1 || true\nrm -f -- {file}\nsystemctl daemon-reload\nsystemctl reset-failed {unit} >/dev/null 2>&1 || true\necho 'PM2 will no longer start by itself after a reboot.'\n"))
}

/// Keep a repository up to date and rebuild: refuses before touching anything when the pull does not apply cleanly.
/// The process is reloaded last.
pub fn redeploy_steps(ids: &[u32], dir: &str, name: &str, install: bool, build: Option<&str>) -> Res<String> {
    if !valid_path(dir) {
        return Err("The app folder has invalid characters".into());
    }
    if ids.is_empty() {
        return Err("Nothing to redeploy".into());
    }
    if let Some(b) = build
        && (b.len() > 300 || b.chars().any(|c| c.is_control()))
    {
        return Err("The build command must be one line of text".into());
    }
    let list = ids.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
    let mut t = String::from("set -e\n");
    t += FUNCS;
    t += NEED_TOOLS;
    t += "command -v git >/dev/null 2>&1 || { echo 'Git is not installed on this server.'; exit 1; }\n";
    t += &format!("D={}\n[ -d \"$D\" ] || {{ echo \"Folder $D does not exist\"; exit 1; }}\ncd \"$D\"\nPC=$(pwd -P)\n", sq(dir));
    t += "git rev-parse --is-inside-work-tree >/dev/null 2>&1 || { echo \"$D is not a Git repository, so there is nothing to pull.\"; exit 1; }\n";
    t += "echo 'Pulling the latest code...'\n";
    t += "GIT_TERMINAL_PROMPT=0 git pull --ff-only || { echo; echo 'The pull did not apply, so nothing was changed. Fix the repository (local edits, a diverged branch or no access) and try again.'; exit 1; }\n";
    if install {
        t += INSTALL;
    }
    if let Some(b) = build {
        t += &format!("echo 'Building...'\n{b}\n");
    }
    t += "echo 'Reloading the app...'\n";
    t += &format!("pm2 reload {list}\n");
    t += &format!("PN={}\n", sq(name));
    t += &verify("${PN:+\"$PN\"}", false);
    t += "pm2 save --force\n";
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> AppSpec {
        AppSpec { name: "api".into(), mode: "script".into(), script: Some("server.js".into()), autorestart: true, ..Default::default() }
    }

    #[test]
    fn names_are_validated() {
        assert!(valid_user("deploy") && valid_user("_svc") && valid_user("app.user-1"));
        for bad in ["", "1abc", "a b", "a;b", "$(id)", "a/b", &"a".repeat(33)] {
            assert!(!valid_user(bad), "{bad}");
        }
        assert!(valid_proc_name("api-1.v2") && !valid_proc_name("-x") && !valid_proc_name("a b") && !valid_proc_name(""));
        assert!(valid_env_name("NODE_ENV") && valid_env_name("_x1") && !valid_env_name("1X") && !valid_env_name("A-B") && !valid_env_name("A=B"));
    }

    #[test]
    fn repos_and_branches_are_checked() {
        assert!(check_repo("https://github.com/a/b.git").is_ok() && check_repo("git@github.com:a/b.git").is_ok());
        assert!(check_repo("ssh://git@github.com/a/b.git").is_ok() && check_repo("ssh://git@host:2222/a/b").is_ok() && check_repo("ssh://host/a/b").is_ok());
        for bad in ["file:///etc", "-oProxy", "https://a b", "ftp://x", "", "git@", "git@host", "git@:a", "https://", "ssh://", "git@host:a\nb"] {
            assert!(check_repo(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn repositories_never_use_plain_http_or_carry_credentials() {
        // http is refused outright: what is fetched would be built and run
        assert!(check_repo("http://github.com/a/b.git").is_err());
        assert!(check_repo("HTTP://github.com/a/b.git").is_err());
        // a token, user name or password in the address is refused for every scheme
        for bad in [
            "https://ghp_abcdefghijklmnopqrstuvwxyz0123456789@github.com/a/b.git",
            "https://user:pw@github.com/a/b.git",
            "https://x-access-token:ghs_abcdef@github.com/a/b.git",
            "https://github.com@evil.example/a/b.git",
            "ssh://git:secret@github.com/a/b.git",
            "https://github.com\\@evil.example/a/b",
        ] {
            let e = check_repo(bad).err();
            assert!(e.as_deref().is_some_and(|m| !m.contains("ghp_") && !m.contains("secret")), "{bad} -> {e:?}");
        }
        // an @ later in the path is not user information
        assert!(check_repo("https://github.com/a/b@c.git").is_ok());
        assert!(check_branch("").is_ok() && check_branch("release/1.2").is_ok());
        assert!(check_branch("a;b").is_err() && check_branch("--upload-pack=x").is_err());
        assert_eq!(check_subdir(" /public/ ").unwrap(), "public");
        assert!(check_subdir("../x").is_err());
    }

    #[test]
    fn clone_never_prompts_and_quotes_input() {
        let c = clone_cmd("https://x/y'z.git", "main", "\"$D\"");
        assert!(c.starts_with("GIT_TERMINAL_PROMPT=0 git clone --depth 1 -b 'main' -- "));
        assert!(c.contains("'https://x/y'\\''z.git'"));
        assert!(clone_cmd("https://x/y.git", "", ".").contains("--depth 1 -- 'https://x/y.git' ."));
    }

    #[test]
    fn running_as_another_user_goes_through_su() {
        let (own, sudo) = as_user("deploy", "deploy", "pm2 jlist");
        assert!(!sudo && own.contains("pm2 jlist") && !own.contains("su -s"));
        let (other, sudo) = as_user("deploy", "web", "pm2 jlist");
        assert!(sudo && other.starts_with("cd / && su -s /bin/sh -c 'sh -s' 'web' <<'EDGEPANE_EOF'\n") && other.ends_with("\nEDGEPANE_EOF"));
        assert!(other.contains("pm2 jlist"));
        let (root_to_user, sudo) = as_user("root", "web", "x");
        assert!(sudo && root_to_user.contains("su -s"));
    }

    #[test]
    fn app_spec_is_normalised() {
        let s = check_app(AppSpec { name: "api".into(), ..Default::default() }).unwrap();
        assert_eq!((s.mode.as_str(), s.script, s.interpreter), ("auto", None, None));
        let s = check_app(AppSpec { name: "api".into(), mode: "npm".into(), ..Default::default() }).unwrap();
        assert_eq!(s.script.as_deref(), Some("start"));
        let s = check_app(AppSpec { interpreter: Some("node".into()), max_memory: Some(" 300M ".into()), ..spec() }).unwrap();
        assert_eq!((s.interpreter, s.max_memory.as_deref()), (None, Some("300M")));
        // workers mean nothing without cluster mode
        assert_eq!(check_app(AppSpec { instances: Some(3), ..spec() }).unwrap().instances, None);
    }

    #[test]
    fn bad_app_specs_are_refused() {
        let bad: Vec<AppSpec> = vec![
            AppSpec { name: "a b".into(), ..spec() },
            AppSpec { mode: "shell".into(), ..spec() },
            AppSpec { script: Some("../x.js".into()), ..spec() },
            AppSpec { script: Some("/etc/passwd".into()), ..spec() },
            AppSpec { script: Some("a;b.js".into()), ..spec() },
            AppSpec { script: None, ..spec() },
            AppSpec { mode: "npm".into(), script: Some("a b".into()), ..spec() },
            AppSpec { interpreter: Some("perl".into()), ..spec() },
            AppSpec { cluster: true, mode: "npm".into(), script: Some("start".into()), ..spec() },
            AppSpec { cluster: true, interpreter: Some("bun".into()), ..spec() },
            AppSpec { cluster: true, instances: Some(65), ..spec() },
            AppSpec { port: Some(0), ..spec() },
            AppSpec { max_memory: Some("3GB".into()), ..spec() },
            AppSpec { max_memory: Some("M".into()), ..spec() },
            AppSpec { env: vec![EnvVar { name: "A B".into(), value: "x".into() }], ..spec() },
            AppSpec { env: vec![EnvVar { name: "A".into(), value: "x\ny".into() }], ..spec() },
            AppSpec { env: vec![EnvVar { name: "A".into(), value: "1".into() }, EnvVar { name: "A".into(), value: "2".into() }], ..spec() },
            AppSpec { build: Some("make\nrm -rf /".into()), ..spec() },
            AppSpec { ecosystem: true, mode: "auto".into(), script: None, ..spec() },
            AppSpec { ecosystem: true, mode: "ecosystem".into(), script: Some("e.config.js".into()), ..spec() },
        ];
        for (i, s) in bad.into_iter().enumerate() {
            assert!(check_app(s).is_err(), "case {i} was accepted");
        }
    }

    #[test]
    fn start_script_for_a_file() {
        let s = AppSpec { port: Some(3000), max_memory: Some("300M".into()), install: true, build: Some("npm run build".into()), env: vec![EnvVar { name: "NODE_ENV".into(), value: "production".into() }], ..spec() };
        let t = app_steps(&s, "/var/www/api", true).unwrap();
        assert!(t.contains("D='/var/www/api'"));
        assert!(t.contains("PN='api'"));
        assert!(t.contains("pm2 start \"$S\" --name 'api' --max-memory-restart '300M'"));
        assert!(t.contains("export NODE_ENV='production'\n"));
        assert!(t.contains("export PORT='3000'\n"));
        assert!(t.contains("grep -Eq ':3000$'"));
        assert!(t.contains("pm2 delete \"$PN\""), "a failed start is cleaned up");
        assert!(t.trim_end().ends_with("pm2 save --force"));
        let at = |needle: &str| t.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        assert!(at("Installing dependencies") < at("export NODE_ENV") && at("export NODE_ENV") < at("Building...") && at("Building...") < at("pm2 start \"$S\""));
    }

    #[test]
    fn an_explicit_port_variable_wins() {
        let s = AppSpec { port: Some(3000), env: vec![EnvVar { name: "PORT".into(), value: "4000".into() }], ..spec() };
        let t = app_steps(&s, "/srv/a", false).unwrap();
        assert!(t.contains("export PORT='4000'") && !t.contains("export PORT='3000'"));
    }

    #[test]
    fn values_with_quotes_stay_inside_the_quotes() {
        let s = AppSpec { env: vec![EnvVar { name: "SECRET".into(), value: "a'; rm -rf /; echo '".into() }], ..spec() };
        let t = app_steps(&s, "/srv/a", false).unwrap();
        assert!(t.contains("export SECRET='a'\\''; rm -rf /; echo '\\'''\n"));
    }

    #[test]
    fn cluster_and_interpreter_flags() {
        let c = app_steps(&AppSpec { cluster: true, instances: Some(4), ..spec() }, "/srv/a", false).unwrap();
        assert!(c.contains(" -i 4"));
        let max = app_steps(&AppSpec { cluster: true, ..spec() }, "/srv/a", false).unwrap();
        assert!(max.contains(" -i max"));
        let b = app_steps(&AppSpec { interpreter: Some("bun".into()), ..spec() }, "/srv/a", false).unwrap();
        assert!(b.contains("--interpreter 'bun'"));
        let n = app_steps(&AppSpec { autorestart: false, ..spec() }, "/srv/a", false).unwrap();
        assert!(n.contains("--no-autorestart"));
    }

    #[test]
    fn npm_and_ecosystem_modes() {
        let n = app_steps(&AppSpec { mode: "npm".into(), script: Some("serve".into()), ..spec() }, "/srv/a", false).unwrap();
        assert!(n.contains("M='npm'") && n.contains("S='serve'") && n.contains("pm2 start npm --name 'api' -- run \"$S\""));
        let e = app_steps(&AppSpec { mode: "ecosystem".into(), script: Some("ecosystem.config.js".into()), ..spec() }, "/srv/a", true).unwrap();
        assert!(e.contains("PN=''") && !e.contains("pm2 delete"), "a config file may start several apps, so none is removed by name");
        assert!(!e.contains("already has an app named"));
    }

    #[test]
    fn auto_mode_looks_in_the_folder() {
        let t = app_steps(&AppSpec { mode: "auto".into(), script: None, ..spec() }, "/srv/a", false).unwrap();
        assert!(t.contains("ecosystem.config.js") && t.contains("p.scripts&&p.scripts.start") && t.contains("Could not tell how to start"));
    }

    #[test]
    fn saved_config_is_valid_javascript_data() {
        let s = AppSpec { cluster: true, instances: Some(2), max_memory: Some("1G".into()), port: Some(8080), ..spec() };
        let text = ecosystem_text(&s, "/srv/a");
        assert!(text.starts_with("module.exports = {") && text.trim_end().ends_with("};"));
        let body = text.trim_start_matches("module.exports = ").trim_end().trim_end_matches(';');
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        let a = &v["apps"][0];
        assert_eq!((a["name"].as_str(), a["script"].as_str(), a["exec_mode"].as_str(), a["instances"].as_u64()), (Some("api"), Some("server.js"), Some("cluster"), Some(2)));
        assert_eq!((a["max_memory_restart"].as_str(), a["env"]["PORT"].as_str(), a["cwd"].as_str()), (Some("1G"), Some("8080"), Some("/srv/a")));
        let n = ecosystem_text(&AppSpec { mode: "npm".into(), script: Some("serve".into()), ..spec() }, "/srv/a");
        assert!(n.contains("\"script\": \"npm\"") && n.contains("\"args\": \"run serve\""));
    }

    #[test]
    fn saved_config_never_overwrites() {
        let t = app_steps(&AppSpec { ecosystem: true, ..spec() }, "/srv/a", false).unwrap();
        assert!(t.contains("[ ! -e ecosystem.config.cjs ]") && t.contains("umask 077") && t.contains("M=ecosystem; S=ecosystem.config.cjs"));
    }

    #[test]
    fn folder_must_be_a_clean_path() {
        assert!(app_steps(&spec(), "relative", false).is_err());
        assert!(app_steps(&spec(), "/srv/../etc", false).is_err());
        assert!(app_steps(&spec(), "/srv/a b", false).is_err());
    }

    #[test]
    fn redeploy_refuses_when_the_pull_fails() {
        let t = redeploy_steps(&[1, 2], "/srv/app", "app", true, Some("npm run build")).unwrap();
        let at = |needle: &str| t.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        assert!(t.contains("git pull --ff-only || {") && t.contains("exit 1; }"));
        assert!(at("git pull") < at("Installing dependencies") && at("Installing dependencies") < at("Building...") && at("Building...") < at("pm2 reload 1 2"));
        assert!(redeploy_steps(&[], "/srv/app", "a", false, None).is_err());
        assert!(redeploy_steps(&[1], "srv/app", "a", false, None).is_err());
        assert!(redeploy_steps(&[1], "/srv/app", "a", false, Some("x\ny")).is_err());
    }

    /// The text of a script outside its here-documents: what the shell running the script itself executes.
    fn outside_heredocs(script: &str) -> String {
        let (mut out, mut tag) = (String::new(), None::<String>);
        for l in script.lines() {
            match &tag {
                Some(t) if l == t => tag = None,
                Some(_) => {}
                None => {
                    out += l;
                    out.push('\n');
                    if let Some(i) = l.find("<<'") {
                        tag = l[i + 3..].split('\'').next().map(str::to_string);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn runtime_is_only_installed_when_allowed() {
        let ask = ensure_runtime("deploy", false).unwrap();
        assert!(!ask.contains("apt-get") && !ask.contains("npm install -g") && ask.contains("Tick the option"));
        let go = ensure_runtime("deploy", true).unwrap();
        assert!(go.contains("apt-get install -y nodejs npm") && go.contains(&pm2_install_cmd()));
        // Node under the user's home gets PM2 as that user, never as root
        assert!(go.contains("\"$H\"/*)\ncd / && su -s /bin/sh -c 'sh -s' 'deploy' <<'EDGEPANE_EOF'\n"));
        assert!(ensure_runtime("a b", true).is_err());
    }

    #[test]
    fn pm2_is_pinned_and_installed_without_install_scripts() {
        let cmd = pm2_install_cmd();
        assert!(cmd.starts_with("npm install -g --ignore-scripts pm2@") && !cmd.ends_with("@") && cmd.contains(PM2_VERSION));
        assert!(PM2_VERSION.chars().all(|c| c.is_ascii_digit() || c == '.'), "an exact version, not a range or a tag");
        // every PM2 install the setup scripts make goes through it
        let go = ensure_runtime("deploy", true).unwrap();
        assert_eq!(go.matches("pm2@").count(), 2);
        assert!(!go.replace(&cmd, "").contains("install -g pm2"));
    }

    #[test]
    fn root_never_runs_the_accounts_tools_or_uses_its_home() {
        // everything root itself executes: the setup scripts without the here-documents handed to `su`
        let scripts = [
            ("ensure_runtime", ensure_runtime("deploy", true).unwrap()),
            ("startup", startup_script("deploy").unwrap()),
            ("node job", node_app_job("deploy", "/var/www/x", "https://x/y.git", "main", &spec(), true).unwrap()),
            ("node job as root", node_app_job("root", "/var/www/x", "https://x/y.git", "", &spec(), true).unwrap()),
        ];
        for (what, s) in &scripts {
            let root_text = outside_heredocs(s);
            assert!(!root_text.contains("export HOME"), "{what}: root exports the account's home");
            assert!(!root_text.contains(".nvm") && !root_text.contains(".volta") && !root_text.contains(".npm-global") && !root_text.contains("TOOL_PATH"), "{what}: the account's folders are on root's PATH");
            assert!(!root_text.contains("pm2 startup") && !root_text.contains("pm2 save"), "{what}: root runs pm2");
            assert!(!root_text.contains("\npm2 ") && !root_text.contains("\nnode "), "{what}: root runs the account's pm2 or node");
        }
        // the account's own tools are still used, as the account
        let go = ensure_runtime("deploy", true).unwrap();
        assert!(go.contains("export HOME=") && go.contains("su -s /bin/sh -c 'sh -s' 'deploy'"));
    }

    #[test]
    fn a_node_site_runs_the_app_as_its_owner() {
        let t = node_app_job("deploy", "/var/www/x", "https://x/y.git", "main", &spec(), true).unwrap();
        let at = |needle: &str| t.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        assert!(t.contains("chown 'deploy' \"$D\""));
        assert!(at("chown") < at("npm install -g --ignore-scripts pm2@") && at("npm install -g --ignore-scripts pm2@") < at("Cloning repository") && at("Cloning repository") < at("pm2 start"));
        assert!(t.contains("su -s /bin/sh -c 'sh -s' 'deploy'"), "the clone and the app are run as the owner, not as root");
        assert!(t.contains("The folder $D was kept"));
        assert!(t.contains("systemctl enable \"pm2-$U\""), "set to start at boot");
        assert!(t.contains("trap 'exit 1' HUP INT TERM PIPE"));
        // a bad spec stops before any script is built
        assert!(node_app_job("deploy", "/var/www/x", "https://x/y.git", "", &AppSpec { name: "a b".into(), ..spec() }, true).is_err());
        assert!(node_app_job("deploy", "/var/www/x", "http://x/y.git", "", &spec(), true).is_err());
    }

    #[test]
    fn app_variables_are_not_on_any_command_line() {
        let s = AppSpec { env: vec![EnvVar { name: "DB_PASSWORD".into(), value: "hunter2-unique".into() }], ..spec() };
        for user in ["deploy", "root"] {
            let t = node_app_job(user, "/var/www/x", "https://x/y.git", "", &s, false).unwrap();
            // the value is only ever inside a here-document (standard input), never in text the shell runs as a command line
            assert!(t.contains("export DB_PASSWORD='hunter2-unique'"));
            assert!(!outside_heredocs(&t).contains("hunter2-unique"), "{user}");
        }
        let (full, _) = as_user("a", "b", &app_steps(&s, "/srv/a", false).unwrap());
        assert!(!outside_heredocs(&full).contains("hunter2-unique"));
    }

    #[test]
    fn startup_is_set_up_once_without_running_the_accounts_pm2() {
        let t = startup_script("deploy").unwrap();
        assert!(t.contains("systemctl is-enabled 'pm2-deploy'"));
        assert!(t.contains("User=$U") && t.contains("ExecStart=$PM2_P resurrect") && t.contains("systemctl enable \"pm2-$U\""));
        assert!(!t.contains("pm2 startup"), "the unit is written by hand");
        assert!(t.contains("grep -Eq '^/[A-Za-z0-9_./+@-]+$'"), "the paths the account reports are checked before they are written down");
        assert!(startup_script("a b").is_err());
        let off = unstartup_script("deploy").unwrap();
        assert!(off.contains("systemctl disable 'pm2-deploy'") && off.contains("rm -f -- '/etc/systemd/system/pm2-deploy.service'") && !off.contains("pm2 unstartup"));
        assert!(unstartup_script("a;b").is_err());
    }

    #[test]
    fn a_script_handed_to_su_cannot_end_its_own_here_document() {
        let nasty = "echo a\nEDGEPANE_EOF\necho INJECTED\nEDGEPANE_EOF_1\n";
        let c = su("web", nasty);
        assert!(c.contains("<<'EDGEPANE_EOF_2'\n") && c.ends_with("\nEDGEPANE_EOF_2"), "{c}");
        let Ok(probe) = std::process::Command::new("sh").arg("-c").arg("true").output() else { return };
        if !probe.status.success() {
            return;
        }
        // the same wrapper around `cat`: the script comes out exactly as it went in, injected line and all
        let run = std::process::Command::new("sh").arg("-c").arg(with_script("cat", nasty)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), nasty);
    }

    #[test]
    fn audit_text_is_short_and_masked() {
        let long = format!("npm run build {}", "x".repeat(500));
        assert!(audit_text(&long).chars().count() <= 201 + 1);
        for (raw, secret) in [
            ("curl -H 'Authorization: Bearer abcdef123456' https://x", "abcdef123456"),
            ("git clone https://user:pw12345@github.com/a/b", "pw12345"),
            ("git clone https://ghp_abcdefghijklmnopqrstuvwxyz0123456789@github.com/a/b", "ghp_abcdefghijklmnopqrstuvwxyz0123456789"),
            ("export API_TOKEN=s3cr3tvalue && run", "s3cr3tvalue"),
            ("mysql --password=hunter2 -e x", "hunter2"),
            ("echo github_pat_11ABCDEFG0abcdefghijklmnop_qrstuvwxyz", "github_pat_11ABCDEFG0abcdefghijklmnop_qrstuvwxyz"),
        ] {
            let a = audit_text(raw);
            assert!(!a.contains(secret), "{raw} -> {a}");
        }
        assert_eq!(audit_text("  npm run build\n"), "npm run build");
        assert_eq!(audit_text("line one\nline two"), "line one line two");
    }

    /// The generated scripts must at least be valid shell. Skipped where there is no `sh`.
    #[test]
    fn generated_scripts_parse_as_shell() {
        let Ok(probe) = std::process::Command::new("sh").arg("-c").arg("true").output() else { return };
        if !probe.status.success() {
            return;
        }
        let full = AppSpec { port: Some(3000), install: true, build: Some("npm run build".into()), env: vec![EnvVar { name: "A".into(), value: "it's".into() }], ecosystem: true, cluster: true, ..spec() };
        let scripts = vec![
            app_steps(&full, "/srv/a", true).unwrap(),
            app_steps(&AppSpec { mode: "auto".into(), script: None, ecosystem: false, cluster: false, ..full.clone() }, "/srv/a", false).unwrap(),
            app_steps(&AppSpec { mode: "npm".into(), script: None, ecosystem: false, cluster: false, ..full.clone() }, "/srv/a", false).unwrap(),
            redeploy_steps(&[3], "/srv/a", "a", true, Some("npm run build")).unwrap(),
            startup_script("deploy").unwrap(),
            startup_script("root").unwrap(),
            unstartup_script("deploy").unwrap(),
            ensure_runtime("deploy", true).unwrap(),
            ensure_runtime("root", false).unwrap(),
            format!("D=/var/www/x\n{}", node_app_job("deploy", "/var/www/x", "https://x/y.git", "main", &spec(), true).unwrap()),
            format!("D=/var/www/x\n{}", node_app_job("root", "/var/www/x", "https://x/y.git", "", &spec(), false).unwrap()),
            format!("{}echo hi", prelude("deploy")),
            as_user("a", "b", "echo hi").0,
        ];
        for (i, s) in scripts.iter().enumerate() {
            let mut child = std::process::Command::new("sh").arg("-n").stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
            std::io::Write::write_all(child.stdin.as_mut().unwrap(), s.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "script {i} does not parse: {}\n{s}", String::from_utf8_lossy(&out.stderr));
        }
    }
}
