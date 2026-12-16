//! Deploys for websites and apps, whatever they are built with.
//!
//! A deploy is described by a [`DeploySpec`] (where the code is, how it is built, how it runs) and lives on the
//! **server**, next to the site, so the desktop keeps no state: a second computer sees the same sites, and the poller
//! that deploys on a new commit keeps working with EdgePane closed.
//!
//! Per site, `/var/lib/edgepane/deploy/<id>/` holds (all owned by the account that owns the code):
//!
//! | file | what |
//! |---|---|
//! | `spec.json`, `dir`, `unit` | the spec as one line of JSON, the code folder, the service name (readable by anyone, no secrets) |
//! | `run.sh` | the deploy: fetch, fast-forward, stages, restart, health check, rollback. Run by hand, by the app and by cron |
//! | `start.sh`, `stage-*.sh` | the service command and one file per stage script |
//! | `env`, `env.sh` | the environment (`NAME=value`, and shell form), readable by the owner only |
//! | `health.url` | the health check address, readable by the owner only (it may hold a token) |
//! | `last.status`, `history.log`, `pinned`, `bad.sha`, `checked`, `poll.status` | results and bookkeeping |
//! | `trusted`, `verified` | the first deploy was confirmed by a person; a manual deploy has succeeded |
//! | `raw.log`, `run.log`, `runner.pid`, `rc`, `inflight` | the running deploy: its output, its process, its exit code, and a marker that is removed when it records a result |
//!
//! Values that end up in a shell script are validated and single-quoted with `sq`. User scripts are never put into a
//! command line: they are written to files and run with `sh -e` (POSIX sh: dash on Debian and Ubuntu, so no bashisms),
//! or with `bash -e` when the script's first line is `#!/bin/bash`.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State, Emitter, Manager};

use crate::commands::{conn, AppState, Res};
use crate::deploy::{self, as_user, me, prelude, valid_env_name, valid_proc_name, valid_user, EnvVar};
use crate::detect::{self, Detected, Repo, Steps, KEY_FILES};
use crate::manage::{b64, valid_path};
use crate::ssh::sq;
use crate::store;

const BASE: &str = "/var/lib/edgepane/deploy";
const STAGES: [&str; 7] = ["before_install", "install", "build", "release", "start", "after_deploy", "on_failure"];
const MAX_STAGE: usize = 8 * 1024;
const MAX_STEPS: usize = 16 * 1024;

// -------------------------------------------------------------------- the spec

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DeploySpec {
    /// the site's name; also the name of its state folder, service and cron file
    pub id: String,
    /// the folder with the code (the top of the Git repository)
    pub dir: String,
    /// where the website is inside the repository, relative to `dir`; empty means the top. Stages and the service
    /// run here, and `publish_dir` is relative to it.
    pub app_dir: String,
    /// the account that owns the code and runs every stage and the service
    pub owner: String,
    pub repo: String,
    /// empty means the branch the folder is on
    pub branch: String,
    pub language: String,
    pub framework: String,
    /// the tool a version manager installs for the stages (node, python, ruby...); empty uses the server's own
    pub runtime: String,
    pub version: String,
    /// static, process, php-fpm or container
    pub serve: String,
    /// systemd, pm2 or none (for a `process` app)
    pub supervisor: String,
    /// an existing systemd service to restart; empty means EdgePane creates edgepane-<id>.service
    pub unit: String,
    pub pm2_name: String,
    pub port: Option<u16>,
    pub publish_dir: String,
    /// checked after every deploy; empty checks that the service stays up
    pub health_url: String,
    /// the status the health check must get (no redirects followed); 0 means any 2xx, after up to three redirects
    pub health_status: u16,
    pub steps: Steps,
    pub disabled_stages: Vec<String>,
    pub log_retention: u32,
    pub auto_rollback: bool,
    pub auto_deploy: bool,
    /// minutes between checks of the repository
    pub interval_min: u32,
    /// build every deploy in its own folder next to the code and make it live by switching a `current` link, so a build
    /// never touches what is being served and going back is a link switch. Static sites and EdgePane's own systemd
    /// service only.
    pub releases: bool,
    /// how many releases to keep (2 to 10)
    pub keep_releases: u32,
    /// paths inside the website folder that live outside the releases (uploads, `.env`) and are linked into each one
    pub shared: Vec<String>,
}

impl Default for DeploySpec {
    fn default() -> Self {
        DeploySpec {
            id: String::new(),
            dir: String::new(),
            app_dir: String::new(),
            owner: String::new(),
            repo: String::new(),
            branch: String::new(),
            language: String::new(),
            framework: String::new(),
            runtime: String::new(),
            version: String::new(),
            serve: "static".into(),
            supervisor: "none".into(),
            unit: String::new(),
            pm2_name: String::new(),
            port: None,
            publish_dir: String::new(),
            health_url: String::new(),
            health_status: 0,
            steps: Steps::default(),
            disabled_stages: Vec::new(),
            log_retention: 30,
            auto_rollback: true,
            auto_deploy: false,
            interval_min: 5,
            releases: false,
            keep_releases: 3,
            shared: Vec::new(),
        }
    }
}

/// Where the website's files are: the repository folder, plus the folder inside it when the site is not at the top.
pub fn work_dir(s: &DeploySpec) -> String {
    if s.app_dir.is_empty() {
        s.dir.clone()
    } else {
        format!("{}/{}", s.dir.trim_end_matches('/'), s.app_dir)
    }
}

/// Where a site's releases live: next to the code folder, so `git status` and `git clean` never see them.
pub fn releases_dir(s: &DeploySpec) -> String {
    format!("{}-releases", s.dir.trim_end_matches('/'))
}

/// The folder the running site reads: the code folder, or its `current` release when releases are on.
pub fn live_dir(s: &DeploySpec) -> String {
    if !s.releases {
        return work_dir(s);
    }
    let base = format!("{}/current", releases_dir(s));
    if s.app_dir.is_empty() { base } else { format!("{base}/{}", s.app_dir) }
}

/// A site id doubles as a file name, a service name and a cron file name, so keep it plain.
pub fn valid_site_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_unit(s: &str) -> bool {
    s.len() <= 80 && s.ends_with(".service") && s.chars().all(|c| c.is_ascii_alphanumeric() || "@:._-".contains(c)) && !s.starts_with(['-', '.'])
}

pub(crate) fn valid_runtime(s: &str) -> bool {
    ["node", "python", "ruby", "go", "java", "dotnet", "elixir"].contains(&s)
}

fn valid_sha(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// Script text: Unix line endings, no control characters other than newline and tab, not huge.
fn clean_script(label: &str, t: &str, max: usize) -> Res<String> {
    let t = t.replace("\r\n", "\n").replace('\r', "\n");
    let t = t.trim_end().to_string();
    if t.len() > max {
        return Err(format!("The {label} script is too long (the limit is {} KB)", max / 1024));
    }
    if t.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(format!("The {label} script has characters that are not allowed"));
    }
    Ok(t)
}

/// An address with a password or token in it (`https://user:pass@host`, `https://TOKEN@host`, `ssh://user:pass@host`).
/// Those end up in the spec, in the clone command line and in `.git/config`, so they are refused for every scheme.
/// `ssh://git@host/...` and `git@host:path` carry only a user name and are fine.
pub fn has_embedded_credentials(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let Some((userinfo, _)) = authority.rsplit_once('@') else { return false };
    if scheme.eq_ignore_ascii_case("ssh") { userinfo.contains(':') } else { true }
}

/// Accounts that exist on every server and are never a website's owner.
const SYSTEM_ACCOUNTS: [&str; 8] = ["root", "daemon", "bin", "sys", "sync", "nobody", "sshd", "systemd-network"];

/// Check every 1, 2, 3, 4, 5, 6, 10, 12, 15, 20 or 30 minutes, or every 1, 2, 3, 4, 6, 8, 12 or 24 hours: cron's `*/n`
/// restarts every hour (or day), so any other number fires at uneven times.
fn valid_interval(m: u32) -> bool {
    match m {
        1..=59 => 60 % m == 0,
        60..=1440 => m % 60 == 0 && 24 % (m / 60) == 0,
        _ => false,
    }
}

pub fn check_spec(mut s: DeploySpec) -> Res<DeploySpec> {
    if !valid_site_id(&s.id) {
        return Err("The site name may only contain letters, numbers, - and _".into());
    }
    if !valid_path(&s.dir) || s.dir == "/" {
        return Err("The code folder has invalid characters".into());
    }
    if SYSTEM_ACCOUNTS.contains(&s.owner.as_str()) || !valid_user(&s.owner) {
        return Err("Invalid account name".into());
    }
    if ![10, 30, 50, 100].contains(&s.log_retention) { return Err("Choose a supported log retention count.".into()); }
    if s.disabled_stages.iter().any(|name| name == "start" || !STAGES.contains(&name.as_str())) {
        return Err("Only optional deployment stages can be disabled.".into());
    }
    s.repo = s.repo.trim().to_string();
    if !s.repo.is_empty() {
        deploy::check_repo(&s.repo)?;
        if has_embedded_credentials(&s.repo) {
            return Err("Use a connected account instead of embedding credentials in the repository address.".into());
        }
    }
    s.branch = s.branch.trim().to_string();
    deploy::check_branch(&s.branch)?;
    if !["static", "process", "php-fpm", "container"].contains(&s.serve.as_str()) {
        return Err("Unknown way to serve the site".into());
    }
    if s.serve != "process" {
        s.supervisor = "none".into();
        s.unit.clear();
        s.pm2_name.clear();
    }
    match s.supervisor.as_str() {
        "systemd" => {
            s.pm2_name.clear();
            if !s.unit.is_empty() && !valid_unit(&s.unit) {
                return Err("The service name is not valid".into());
            }
        }
        "pm2" => {
            s.unit.clear();
            if s.pm2_name.is_empty() {
                s.pm2_name = s.id.clone();
            }
            if !valid_proc_name(&s.pm2_name) {
                return Err("The PM2 app name may only contain letters, numbers, - _ and .".into());
            }
        }
        "none" => {
            s.unit.clear();
            s.pm2_name.clear();
        }
        _ => return Err("Unknown process manager".into()),
    }
    if s.serve == "process" && s.supervisor != "none" && s.port.is_none() {
        return Err("Enter the port the app listens on".into());
    }
    if s.port == Some(0) {
        return Err("Port must be between 1 and 65535".into());
    }
    s.runtime = s.runtime.trim().to_string();
    if !s.runtime.is_empty() && !valid_runtime(&s.runtime) {
        return Err("Unsupported runtime".into());
    }
    s.version = s.version.trim().to_string();
    if s.version.len() > 20 || !s.version.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err("The runtime version looks like 20 or 3.12".into());
    }
    if s.runtime.is_empty() {
        s.version.clear();
    }
    s.app_dir = deploy::check_subdir(&s.app_dir)?;
    s.publish_dir = deploy::check_subdir(&s.publish_dir)?;
    s.health_url = s.health_url.trim().to_string();
    if !s.health_url.is_empty() && !((s.health_url.starts_with("http://") || s.health_url.starts_with("https://")) && s.health_url.len() <= 300 && s.health_url.chars().all(|c| c.is_ascii_graphic() && !"'\"`$\\[]{}".contains(c))) {
        return Err("The health check address must be an http:// or https:// URL".into());
    }
    if has_embedded_credentials(&s.health_url) {
        return Err("Do not put a password in the health check address.".into());
    }
    if s.health_status != 0 && !(100..=599).contains(&s.health_status) {
        return Err("The expected health check status must be between 100 and 599".into());
    }
    for f in [&s.language, &s.framework] {
        if f.len() > 60 || f.chars().any(|c| c.is_control()) {
            return Err("Invalid project description".into());
        }
    }
    let mut total = 0;
    for (name, text) in step_slots(&mut s.steps) {
        *text = clean_script(&name.replace('_', " "), text, MAX_STAGE)?;
        total += text.len();
    }
    if total > MAX_STEPS {
        return Err("The scripts are too long altogether".into());
    }
    if s.releases {
        if !(s.serve == "static" || (s.serve == "process" && s.supervisor == "systemd" && s.unit.is_empty())) {
            return Err("Immutable releases work with static sites and with the service EdgePane creates. Turn them off for this site.".into());
        }
        if s.dir.ends_with('/') || !valid_path(&releases_dir(&s)) {
            return Err("The code folder has invalid characters".into());
        }
        s.keep_releases = if s.keep_releases == 0 { 3 } else { s.keep_releases.clamp(2, 10) };
        let mut seen: Vec<String> = Vec::new();
        for p in std::mem::take(&mut s.shared) {
            let p = deploy::check_subdir(&p)?;
            if p.is_empty() || p.split('/').any(|c| c == ".." || c == "." || c.is_empty() || c == ".git") || p.contains(char::is_whitespace) {
                return Err("A shared path is a file or folder inside the website, such as storage or .env".into());
            }
            if !seen.contains(&p) {
                seen.push(p);
            }
        }
        if seen.len() > 20 {
            return Err("Share at most 20 paths between releases".into());
        }
        s.shared = seen;
    } else {
        s.keep_releases = 3;
        s.shared.clear();
    }
    if !valid_interval(s.interval_min) {
        return Err("Check every 1, 2, 3, 4, 5, 6, 10, 12, 15, 20 or 30 minutes, or every 1, 2, 3, 4, 6, 8, 12 or 24 hours".into());
    }
    Ok(s)
}

fn step_slots(st: &mut Steps) -> [(&'static str, &mut String); 7] {
    [
        ("before_install", &mut st.before_install),
        ("install", &mut st.install),
        ("build", &mut st.build),
        ("release", &mut st.release),
        ("start", &mut st.start),
        ("after_deploy", &mut st.after_deploy),
        ("on_failure", &mut st.on_failure),
    ]
}

/// The variables to give the app: those entered, plus PORT when a port is chosen and PORT is not set.
pub fn check_env(env: Vec<EnvVar>, port: Option<u16>) -> Res<Vec<EnvVar>> {
    if env.len() > 100 {
        return Err("Too many environment variables".into());
    }
    let mut seen = std::collections::HashSet::new();
    for e in &env {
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
    let mut out = env;
    if let Some(p) = port
        && !out.iter().any(|e| e.name == "PORT")
    {
        out.push(EnvVar { name: "PORT".into(), value: p.to_string() });
    }
    Ok(out)
}

// ----------------------------------------------------------- what goes on the server

pub(crate) fn state_dir(id: &str) -> String {
    format!("{BASE}/{id}")
}

pub fn unit_name(s: &DeploySpec) -> String {
    if s.unit.is_empty() { format!("edgepane-{}.service", s.id) } else { s.unit.clone() }
}

/// The folders (relative to the site folder) a build rewrites in place, which a deploy keeps a copy of while it runs:
/// the publish folder, and for anything but a static site the usual build output and dependency folders.
fn output_dirs(s: &DeploySpec) -> String {
    let mut v: Vec<&str> = Vec::new();
    if !s.publish_dir.is_empty() {
        v.push(&s.publish_dir);
    }
    if s.serve != "static" {
        for d in [".next", "dist", "build", "vendor"] {
            if !v.contains(&d) {
                v.push(d);
            }
        }
    }
    v.join(" ")
}

fn managed_unit(s: &DeploySpec) -> bool {
    s.supervisor == "systemd" && s.unit.is_empty()
}

/// The stages that run in order on every deploy. A service's `start` is its command, not a step; a container is
/// brought up by its `start` after the build.
fn deploy_stages(s: &DeploySpec) -> String {
    let mut v = vec!["before_install", "install", "build", "release"];
    if s.serve == "container" {
        v.push("start");
    }
    v.join(" ")
}

/// Replace `@NAME@` markers in one pass, so a value can never be mistaken for a marker.
fn fill(template: &str, vals: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 512);
    let mut rest = template;
    while let Some(i) = rest.find('@') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('@') {
            Some(j) if after[..j].chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && !after[..j].is_empty() => match vals.iter().find(|(k, _)| *k == &after[..j]) {
                Some((_, v)) => {
                    out.push_str(v);
                    rest = &after[j + 1..];
                }
                None => {
                    out.push('@');
                    rest = after;
                }
            },
            _ => {
                out.push('@');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

const RUN_SH: &str = r##"#!/bin/sh
# Written by EdgePane. Saving the deploy again rewrites this file.
#
# Two processes do the work. The one you start takes the locks, starts the deploy detached (its own session, output
# in a file) and streams that file until the deploy ends, so a dropped connection cannot stop a deploy half way. The
# detached one (EDGEPANE_WORKER) does the real work and always records a result: a cancel or a lost session is a
# failed build, and a deploy that was killed outright is recorded as failed by the next run.
EDGEPANE_RUNNER=2
case "$0" in /*) SELF=$0 ;; *) SELF=$PWD/$0 ;; esac
ST=@ST@
D=@DIR@
APP=@APP@
BR=@BRANCH@
RT=@RUNTIME@
SITE=@ID@
SUP=@SUP@
SERVE=@SERVE@
PORT=@PORT@
HC_STATUS=@HSTATUS@
AUTO_ROLLBACK=@AR@
UNIT=@UNIT@
PM2N=@PM2@
STAGES=@STAGES@
OUTS=@OUTS@
REL=@REL@
KEEP=@KEEP@
SHARED=@SHARED@
APPDIR=@APPDIR@
PUBDIR=@PUBDIR@
QUEUE=""
@PRELUDE@
now() { date +%s; }
say() { printf '%s\n' "$*"; }

# mask: copy standard input, hiding the values of the environment (every value of six or more characters, and shorter
# ones with a secret-looking name) and the health check address
mask() {
  awk -v file="$ST/env" -v hfile="$ST/health.url" '
    BEGIN {
      while ((getline line < file) > 0) {
        n = index(line, "="); if (!n) continue
        name = toupper(substr(line, 1, n - 1)); val = substr(line, n + 1)
        if (name ~ /^(NODE_ENV|RAILS_ENV|RACK_ENV|APP_ENV|FLASK_ENV|HOST|HOSTNAME|PORT|TZ|LANG)$/) continue
        if (length(val) >= 6 || (length(val) >= 4 && name ~ /(TOKEN|SECRET|PASS|PWD|KEY|CREDENTIAL|DATABASE|PRIVATE|AUTH|COOKIE|SALT|SIGN|CERT|_URL|_URI|DSN|DB_)/)) secrets[++total] = val
      }
      close(file)
      if ((getline u < hfile) > 0 && length(u) >= 6) secrets[++total] = u
      close(hfile)
      for (i = 1; i <= total; i++) for (j = i + 1; j <= total; j++) if (length(secrets[j]) > length(secrets[i])) { t = secrets[i]; secrets[i] = secrets[j]; secrets[j] = t }
    }
    {
      for (i = 1; i <= total; i++) {
        rest = $0; clean = ""
        while ((p = index(rest, secrets[i])) > 0) { clean = clean substr(rest, 1, p - 1) "[hidden]"; rest = substr(rest, p + length(secrets[i])) }
        $0 = clean rest
      }
      print; fflush()
    }'
}

# stream_run: print the output of the running deploy until it ends, then set RC to its exit code
stream_run() {
  n=1; t0=$(now)
  while :; do
    [ -s "$ST/rc" ] && break
    p=$(cat "$ST/runner.pid" 2>/dev/null)
    if [ -n "$p" ]; then
      kill -0 "$p" 2>/dev/null || { sleep 1; [ -s "$ST/rc" ] || break; }
    elif [ $(( $(now) - t0 )) -gt 60 ]; then
      break
    fi
    total=$(wc -l < "$ST/raw.log" 2>/dev/null | tr -d ' ')
    if [ -n "$total" ] && [ "$total" -ge "$n" ]; then
      tail -n +"$n" "$ST/raw.log" 2>/dev/null | head -n $(( total - n + 1 )) | mask
      n=$(( total + 1 ))
    fi
    sleep 1
  done
  src="$ST/raw.log"; [ -s "$ST/rc" ] && src="$ST/run.log"
  tail -n +"$n" "$src" 2>/dev/null | mask
  RC=$(cat "$ST/rc" 2>/dev/null)
  if [ -z "$RC" ]; then RC=1; say "The deploy stopped unexpectedly. The next deploy records what was left unfinished."; fi
}

# busy MESSAGE: a lock is taken; say so, naming a running deploy when that is what holds it
busy() {
  p=$(cat "$ST/runner.pid" 2>/dev/null)
  if [ -n "$p" ] && kill -0 "$p" 2>/dev/null; then echo "Another deploy is already running."; else echo "$1"; fi
}

# A start that finds the locks taken. A queued start (`queue`) leaves one waiting deploy behind instead: the first
# queued start takes the queue lock and starts a detached waiter, every later one finds the lock taken and is merged
# with that waiter, so requests never pile up.
enqueue() {
  exec 6>"$ST/queue.lock" || { echo "Could not queue the deploy."; exit 1; }
  if ! flock -n 6; then say "A deploy is already waiting for the running one to finish. This request is part of it."; exit 0; fi
  # the waiter keeps the queue lock (it inherits it) but must not hold the deploy locks
  rm -f "$ST/queued"
  if command -v setsid >/dev/null 2>&1; then
    EDGEPANE_QWAIT=1 setsid sh "$SELF" queue-wait </dev/null >/dev/null 2>&1 7>&- 8>&- 9>&- &
  else
    EDGEPANE_QWAIT=1 nohup sh "$SELF" queue-wait </dev/null >/dev/null 2>&1 7>&- 8>&- 9>&- &
  fi
  # the waiter writes its own process id; leave only when it has (it is then in its own session and cannot be taken
  # down with this one)
  i=0
  while [ ! -s "$ST/queued" ] && [ "$i" -lt 50 ]; do sleep 0.2 2>/dev/null || sleep 1; i=$((i+1)); done
  say "A deploy is already running. This one is queued and starts when it ends."
  exit 0
}
lock_busy() {
  [ "$QUEUE" = 1 ] && enqueue
  busy "$1"
  exit 3
}

# the detached waiter: once nothing holds the locks, start an ordinary deploy. When another start wins the race, wait again.
queue_wait() {
  echo $$ > "$ST/queued.new" && mv -f "$ST/queued.new" "$ST/queued"
  trap 'rm -f "$ST/queued"; exit 0' TERM HUP INT
  end=$(( $(now) + ${EDGEPANE_QUEUE_MAX:-7200} ))
  while [ "$(now)" -lt "$end" ]; do
    if flock -n "$ST" true 2>/dev/null && flock -n "$ST/env.lock" true 2>/dev/null && flock -n "$ST/lock" true 2>/dev/null; then
      rm -f "$ST/queued"
      exec 6>&-
      sh "$SELF" run </dev/null >/dev/null 2>&1
      [ $? -eq 3 ] || exit 0
      exec 6>"$ST/queue.lock"
      flock -n 6 || exit 0
      echo $$ > "$ST/queued"
    fi
    sleep "${EDGEPANE_QUEUE_GAP:-2}"
  done
  rm -f "$ST/queued"
  exit 0
}

if [ -z "$EDGEPANE_WORKER" ]; then
  mkdir -p "$ST" 2>/dev/null
  case "${1:-run}" in
    queue) QUEUE=1; set -- run ;;
    queue-wait) [ -n "$EDGEPANE_QWAIT" ] || exit 1; queue_wait ;;
    unqueue)
      p=$(cat "$ST/queued" 2>/dev/null)
      if [ -z "$p" ] || ! kill -0 "$p" 2>/dev/null; then rm -f "$ST/queued"; say "No deploy is queued."; exit 0; fi
      case "$(tr '\0' ' ' < "/proc/$p/cmdline" 2>/dev/null)" in *run.sh*|"") ;; *) rm -f "$ST/queued"; say "No deploy is queued."; exit 0 ;; esac
      kill -TERM "$p" 2>/dev/null
      rm -f "$ST/queued"
      say "The queued deploy was removed."
      exit 0
      ;;
    cancel)
      p=$(cat "$ST/runner.pid" 2>/dev/null)
      if [ -z "$p" ] || ! kill -0 "$p" 2>/dev/null; then say "No deploy is running."; exit 0; fi
      case "$(tr '\0' ' ' < "/proc/$p/cmdline" 2>/dev/null)" in *run.sh*|"") ;; *) say "No deploy is running."; exit 0 ;; esac
      say "Stopping the deploy..."
      command -v pkill >/dev/null 2>&1 && pkill -TERM -s "$p" 2>/dev/null
      kill -TERM "$p" 2>/dev/null
      exit 0
      ;;
    follow)
      p=$(cat "$ST/runner.pid" 2>/dev/null)
      if [ -z "$p" ] || ! kill -0 "$p" 2>/dev/null; then say "No deploy is running."; exit 0; fi
      stream_run
      exit "$RC"
      ;;
  esac
  command -v flock >/dev/null || { echo "Install flock before deploying."; exit 1; }
  if [ -z "$EDGEPANE_ENV_CHANGE" ]; then
    exec 7<"$ST" || exit 1
    flock -n 7 || lock_busy "Configuration is being updated."
    exec 8>"$ST/env.lock" || exit 1
    flock -n 8 || lock_busy "Another deployment or environment change is in progress."
  fi
  exec 9>"$ST/lock" || exit 1
  flock -n 9 || lock_busy "Another deploy is already running."
  # the locks are inherited by the detached deploy, which keeps them until it ends. The output goes to a file; it is
  # masked on its way out and again when the deploy ends, so no secret is kept in a log.
  ( umask 077; [ -f "$ST/raw.log" ] && mv -f "$ST/raw.log" "$ST/prev.raw"; : > "$ST/raw.log" ) || exit 1
  rm -f "$ST/rc" "$ST/runner.pid"
  if command -v setsid >/dev/null 2>&1; then
    EDGEPANE_WORKER=1 setsid sh "$SELF" "$@" </dev/null >>"$ST/raw.log" 2>&1 &
  else
    EDGEPANE_WORKER=1 nohup sh "$SELF" "$@" </dev/null >>"$ST/raw.log" 2>&1 &
  fi
  stream_run
  exit "$RC"
fi

# ------------------------------------------------------------------ the detached deploy
unset EDGEPANE_WORKER
MODE=${1:-run}
ARG=${2:-}
TRIG=$MODE
T0=$(date +%s)
PREV=""
NEW=""
FAILED=""
TARGET=""
PHASE=pre
IN_SIG=""
export EDGEPANE_SITE="$SITE" EDGEPANE_DIR="$APP" EDGEPANE_ENV="$ST/env" EDGEPANE_PORT="$PORT" GIT_TERMINAL_PROMPT=0
HEALTH=$(cat "$ST/health.url" 2>/dev/null)
HC_N=${EDGEPANE_HC_N:-8}; HC_GAP=${EDGEPANE_HC_GAP:-4}; HC_MAX=${EDGEPANE_HC_MAX:-150}

oneline() { printf '%s' "$1" | tr '|\r\n' '   ' | cut -c1-300; }

# Programs this script starts must not inherit the locks: a daemon they leave behind would hold them.
git() { command git "$@" 7>&- 8>&- 9>&-; }
pm2() { command pm2 "$@" 7>&- 8>&- 9>&-; }
docker() { command docker "$@" 7>&- 8>&- 9>&-; }
systemctl() { command systemctl "$@" 7>&- 8>&- 9>&-; }
# tmo SECONDS COMMAND...: run with a time limit, when the server has `timeout`
tmo() {
  secs=$1; shift
  if command -v timeout >/dev/null 2>&1; then timeout "$secs" "$@" 7>&- 8>&- 9>&-; else "$@" 7>&- 8>&- 9>&-; fi
}

record() {
  stamp=$(now)
  SECS=$(( stamp - T0 ))
  key=$((stamp * 1000))
  while [ -e "$ST/output-$key.log" ]; do key=$((key+1)); done
  echo "$key" > "$ST/last.log-id"
  printf '%s|%s|%s|%s|%s\n' "$stamp" "$1" "$2" "$SECS" "$(oneline "$3")" > "$ST/last.status"
  SUBJ=""
  [ -n "$2" ] && SUBJ=$(oneline "$(git -C "$D" log -1 --format=%s "$2" 2>/dev/null)")
  printf '%s|%s|%s|%s|%s|%s|%s\n' "$stamp:$key" "$1" "$2" "$PREV" "$SECS" "$TRIG" "$SUBJ" >> "$ST/history.log"
  tail -n 100 "$ST/history.log" > "$ST/history.tmp" 2>/dev/null && mv -f "$ST/history.tmp" "$ST/history.log"
  rm -f "$ST/inflight"
}
head_sha() { git -C "$D" rev-parse HEAD 2>/dev/null; }
short() { printf '%.7s' "$1"; }

# keep_log FILE: keep FILE (already masked) as the log of the result that was just recorded
keep_log() {
  stamp=$(cat "$ST/last.log-id" 2>/dev/null) || return 0
  ( umask 077
    tail -c 262144 "$1" > "$ST/last.log"
    cp "$ST/last.log" "$ST/output-$stamp.log" )
  ls -t "$ST"/output-*.log 2>/dev/null | tail -n +@EXPIRE@ | while IFS= read -r old; do rm -f -- "$old"; done
}

# finish runs however the deploy ends: it masks and keeps the log, and writes the exit code the starter waits for
finish() {
  rc=$?
  trap - EXIT
  rm -f "$ST/runner.pid"
  snap_drop
  if [ -f "$ST/raw.log" ]; then
    ( umask 077; mask < "$ST/raw.log" > "$ST/run.log" )
    # the log is kept only when the run recorded a result, so a poller that finds nothing new does not replace the
    # log of the last real deploy
    if [ "$(cat "$ST/last.log-id" 2>/dev/null)" != "$BEFORE" ]; then keep_log "$ST/run.log"; fi
    rm -f "$ST/raw.log"
  fi
  echo "$rc" > "$ST/rc"
  exit "$rc"
}

# A failed check before anything was changed. A person who started the run sees it in the history; the poller does
# not, or a repository that is unreachable for an hour would fill the history with the same failure.
pre_die() {
  say "$1"
  if [ "$MODE" = auto ]; then
    printf '%s|%s\n' "$(now)" "$(oneline "$1")" > "$ST/poll.status"
  else
    record fail "$(head_sha)" "$1"
  fi
  exit 1
}

# Cancelling, or losing the session, is a failed build: the same record and the same way back.
on_signal() {
  [ -n "$IN_SIG" ] && return 0
  IN_SIG=1
  say "Stopped ($1)."
  case "$PHASE" in
    build) FAILED="interrupted"; fail_flow ;;
    revert) record fail "$(head_sha)" "Stopped while going back."; exit 1 ;;
    post) record ok "$NEW" "Warning: after deploy was stopped"; exit 1 ;;
    *) exit 1 ;;
  esac
}

mkdir -p "$ST" 2>/dev/null
echo $$ > "$ST/runner.pid"
BEFORE=$(cat "$ST/last.log-id" 2>/dev/null)
trap finish EXIT
trap 'on_signal HUP' HUP
trap 'on_signal TERM' TERM
trap 'on_signal INT' INT

dirty_files() { git status --porcelain --untracked-files=no 2>/dev/null; }
# a fingerprint of the tracked files that differ from HEAD, to tell the changes a build leaves from a person's edits
wtsig() {
  { git status --porcelain --untracked-files=no 2>/dev/null; git ls-files -m -z 2>/dev/null | xargs -0 sha256sum 2>/dev/null; } | sha256sum | cut -d' ' -f1
}
snapshot_wt() { head_sha > "$ST/wt.head" 2>/dev/null; wtsig > "$ST/wt.sig" 2>/dev/null; }
dirty() {
  changes=$(dirty_files) || pre_die "Could not check the working tree."
  [ -n "$changes" ] || return 1
  # a build may rewrite tracked files (a lock file, committed output). Those, as the last deploy left them, are not
  # local edits.
  [ -s "$ST/wt.sig" ] && [ "$(cat "$ST/wt.head" 2>/dev/null)" = "$(head_sha)" ] && [ "$(cat "$ST/wt.sig")" = "$(wtsig)" ] && return 1
  return 0
}
# Put back what a build changed in tracked files, so the checkout can move to another commit. Only used when the
# folder was clean before the build.
restore_artifacts() {
  git diff --quiet HEAD >/dev/null 2>&1 && return 0
  ( umask 077; git diff --binary HEAD 2>/dev/null | head -c 10485760 > "$ST/artifacts.patch" )
  git checkout HEAD -- . >/dev/null 2>&1 || say "Warning: files the build changed could not be put back."
  return 0
}

# ---- the output folders, as they were. A build rewrites them in place (dist emptied, vendor replaced, .next rewritten),
# so before the checkout changes an independent copy is kept next to the repository. Reflinks keep the copy cheap
# when supported and preserve the old contents even when a stage overwrites a file in place. A failed deploy restores it,
# which is quicker and safer than a rebuild that can fail for the same reason. One copy at most; when it cannot be
# made the deploy goes on without it.
SNAP=""
snap_dir() { g=$(git rev-parse --absolute-git-dir 2>/dev/null) && printf '%s/edgepane-prev-out' "$g"; }
snap_drop() { [ -n "$SNAP" ] && rm -rf "$SNAP" 2>/dev/null; SNAP=""; return 0; }
snap_make() {
  SNAP=""
  [ -n "$OUTS" ] || return 0
  d=$(snap_dir) || return 0
  rm -rf "$d" 2>/dev/null
  mkdir -p "$d" 2>/dev/null || { say "Warning: no copy of the current output could be kept, so a failed deploy is rebuilt instead of restored."; return 0; }
  : > "$d/list"
  n=0
  for o in $OUTS; do
    [ -d "$APP/$o" ] && [ ! -L "$APP/$o" ] || continue
    n=$((n+1))
    copied=""
    if cp -a --reflink=auto "$APP/$o" "$d/$n" 2>/dev/null; then copied=1
    else
      rm -rf "$d/$n" 2>/dev/null
      cp -a "$APP/$o" "$d/$n" 2>/dev/null && copied=1
    fi
    if [ -z "$copied" ]; then
      rm -rf "$d" 2>/dev/null
      say "Warning: no copy of the current output could be kept (is the disk full?), so a failed deploy is rebuilt instead of restored."
      return 0
    fi
    printf '%s %s\n' "$n" "$o" >> "$d/list"
  done
  if [ "$n" -eq 0 ]; then rm -rf "$d" 2>/dev/null; return 0; fi
  SNAP=$d
  say "==> kept a copy of the current output ($n folder(s))"
}
# snap_restore: move the kept folders back in place of what the build left
snap_restore() {
  [ -n "$SNAP" ] && [ -s "$SNAP/list" ] || return 1
  say "==> putting the previous output back"
  bad=0
  while read -r n o; do
    [ -d "$SNAP/$n" ] || continue
    t="$APP/$o"
    parent=$(dirname -- "$t")
    mkdir -p -- "$parent" || { bad=1; continue; }
    aside=$(mktemp -d "$parent/.edgepane-output.XXXXXXXX") || { bad=1; continue; }
    if [ -e "$t" ] || [ -L "$t" ]; then
      mv -- "$t" "$aside/output" || { rmdir -- "$aside"; bad=1; continue; }
    fi
    if mv -- "$SNAP/$n" "$t"; then
      rm -rf -- "$aside"
    else
      if [ -e "$aside/output" ] || [ -L "$aside/output" ]; then
        mv -- "$aside/output" "$t" || say "Warning: could not move the build output back from $aside."
      fi
      rmdir -- "$aside" 2>/dev/null || true
      bad=1
    fi
  done < "$SNAP/list"
  return "$bad"
}

fetch_remote() {
  if [ -s "$ST/cred" ]; then set -- -c credential.helper= -c "credential.helper=store --file=$ST/cred"; else set --; fi
  if [ -z "$GIT_SSH_COMMAND" ] && [ -z "$(git config --get core.sshCommand 2>/dev/null)" ]; then
    export GIT_SSH_COMMAND="ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=15 -o ServerAliveCountMax=3"
  fi
  tmo 180 git "$@" -c http.lowSpeedLimit=1000 -c http.lowSpeedTime=30 fetch --quiet origin "+refs/heads/$BR:refs/remotes/origin/$BR"
}

TO=""
command -v timeout >/dev/null 2>&1 && TO="timeout 900"

# tool_version TOOL: the version a tool reports, as digits and dots
tool_version() {
  case "$1" in
    go) go version 2>&1 | head -n 1 ;;
    elixir) elixir --version 2>&1 | grep -i '^elixir' | head -n 1 ;;
    java) java -version 2>&1 | head -n 1 ;;
    *) "$1" --version 2>&1 | head -n 1 ;;
  esac | sed 's/^[^0-9]*//;s/[^0-9.].*//'
}

cd "$D" 2>/dev/null || pre_die "The folder $D does not exist."
git rev-parse --is-inside-work-tree >/dev/null 2>&1 || pre_die "$D is not a Git repository."
[ -n "$BR" ] || BR=$(git rev-parse --abbrev-ref HEAD 2>/dev/null)
{ [ -n "$BR" ] && [ "$BR" != HEAD ]; } || pre_die "The repository is not on a branch. Choose the branch to deploy."
PREV=$(git rev-parse HEAD 2>/dev/null)
NEW=$PREV

# A deploy that was killed outright (power, out of memory) never recorded a result. Say so now, so the poller does
# not take "already up to date" for success.
if [ -z "$EDGEPANE_ENV_CHANGE" ] && [ -f "$ST/env.pending" ]; then
  [ -f "$ST/env.prev" ] && mv -f "$ST/env.prev" "$ST/env"
  [ -f "$ST/env.sh.prev" ] && mv -f "$ST/env.sh.prev" "$ST/env.sh"
  rm -f "$ST/env.pending"
  say "A change of variables was interrupted. The previous variables were put back."
fi
if [ -f "$ST/inflight" ]; then
  IFS='|' read -r i_prev i_new i_mode < "$ST/inflight"
  rm -f "$ST/inflight"
  say "The last $i_mode did not finish: the server or the connection stopped it."
  if [ "$i_mode" != rollback ] && [ -n "$i_new" ] && [ "$i_new" != "$i_prev" ]; then printf '%s\n' "$i_new" > "$ST/bad.sha"; fi
  SAVE_PREV=$PREV; SAVE_TRIG=$TRIG
  PREV=$i_prev; TRIG=$i_mode
  record fail "$PREV" "Interrupted: the deploy stopped before it finished"
  PREV=$SAVE_PREV; TRIG=$SAVE_TRIG
  # the build it killed may have left the output half written: put the kept copy back
  SNAP=$(snap_dir)
  if [ -n "$SNAP" ] && [ -s "$SNAP/list" ]; then
    if snap_restore; then say "The output the stopped deploy was replacing was put back."; else say "Warning: the output of the stopped deploy could not be fully put back."; fi
  fi
  snap_drop
  if [ -f "$ST/prev.raw" ]; then ( umask 077; mask < "$ST/prev.raw" > "$ST/prev.log" ); keep_log "$ST/prev.log"; rm -f "$ST/prev.log"; fi
  BEFORE=$(cat "$ST/last.log-id" 2>/dev/null)
fi
rm -f "$ST/prev.raw"

if [ -n "$RT" ] && ! command -v mise >/dev/null 2>&1; then
  tool=${RT%@*}
  requested=${RT#*@}
  case "$tool" in python) tool=python3 ;; esac
  command -v "$tool" >/dev/null || pre_die "Missing $tool. Check Runtime requirements."
  case "$requested" in
    latest|lts) say "Using the installed $tool runtime." ;;
    *) actual=$(tool_version "$tool")
       if [ -z "$actual" ]; then say "Could not read the version of $tool, so the version was not checked."
       else case "$actual." in "$requested."*) ;; *) pre_die "Requested runtime $RT is unavailable. Check Runtime requirements." ;; esac
       fi ;;
  esac
fi

# runfile NAME FILE: run one script in the app folder with the app's environment. A script that starts with
# #!/bin/bash runs in bash; every other one in sh (dash on Debian and Ubuntu, so no bashisms there).
runfile() {
  [ -s "$2" ] || return 0
  say "==> $1"
  (
    [ -f "$ST/env.sh" ] && . "$ST/env.sh"
    export EDGEPANE_STAGE="$1" EDGEPANE_SHA="$NEW" EDGEPANE_PREV_SHA="$PREV" EDGEPANE_BRANCH="$BR"
    cd "$APP" 2>/dev/null || { say "The folder $APP is not in the repository at this version."; exit 1; }
    SHB=sh
    case "$(head -n 1 "$2")" in '#!/bin/bash'*|'#!/usr/bin/env bash'*) command -v bash >/dev/null 2>&1 && SHB=bash ;; esac
    if [ -n "$RT" ] && command -v mise >/dev/null 2>&1; then exec $TO mise exec "$RT" -- $SHB -e "$2"; else exec $TO $SHB -e "$2"; fi
  ) </dev/null 7>&- 8>&- 9>&-
}
runstage() {
  [ -s "$ST/stage-$1.sh" ] || return 0
  started=$(now)
  runfile "$1" "$ST/stage-$1.sh"
  result=$?
  say "Stage $1 finished in $(( $(now) - started ))s (exit $result)"
  return "$result"
}

restart_app() {
  case "$SUP" in
    systemd)
      say "==> restart $UNIT"
      if [ "$(id -u)" = 0 ]; then tmo 90 systemctl restart "$UNIT"; else tmo 90 sudo -n systemctl restart "$UNIT"; fi || { say "Could not restart $UNIT. Save the deploy again to repair the permission."; return 1; }
      ;;
    pm2)
      say "==> reload $PM2N"
      if tmo 30 pm2 describe "$PM2N" >/dev/null 2>&1; then
        tmo 90 pm2 reload "$PM2N" --update-env || return 1
      else
        tmo 90 pm2 start "$ST/start.sh" --name "$PM2N" --interpreter sh || return 1
      fi
      tmo 30 pm2 save --force >/dev/null 2>&1 || say "Warning: PM2 could not save the process list, so the app may not come back after a reboot."
      ;;
  esac
  return 0
}

# the health check address as it is shown: no password, no query
shown_url() { printf '%s' "$HEALTH" | sed 's|^\([A-Za-z]*://\)[^/]*@|\1|; s|[?#].*$||'; }

probe_http() {
  if [ "$HC_STATUS" -gt 0 ]; then FLAGS=""; else FLAGS="-L --max-redirs 3"; fi
  code=$(curl -gsS $FLAGS -o /dev/null -m 8 -w '%{http_code}' "$HEALTH" 2>"$ST/health.err")
  if [ "$HC_STATUS" -gt 0 ]; then
    [ "$code" = "$HC_STATUS" ] && return 0
  else
    case "$code" in 2??) return 0 ;; esac
  fi
  [ -s "$ST/health.err" ] || echo "the address answered $code" > "$ST/health.err"
  return 1
}

probe_container() {
  command -v docker >/dev/null 2>&1 || return 0
  ids=$(docker inspect --format '{{.Id}}' "edgepane-$SITE" 2>/dev/null)
  if [ -z "$ids" ]; then ids=$( ( [ -f "$ST/env.sh" ] && . "$ST/env.sh"; cd "$APP" 2>/dev/null && docker compose ps -q 2>/dev/null ) ); fi
  [ -n "$ids" ] || return 0
  for cid in $ids; do
    cs=$(docker inspect --format '{{.State.Running}} {{.State.Restarting}} {{if .State.Health}}{{.State.Health.Status}}{{end}}' "$cid" 2>/dev/null)
    cs=$(echo $cs)
    case "$cs" in "true false"|"true false healthy") ;; *) echo "a container is not healthy ($cs)" > "$ST/health.err"; return 1 ;; esac
  done
  return 0
}

probe_once() {
  if [ -n "$HEALTH" ]; then probe_http; return $?; fi
  case "$SUP" in
    systemd) systemctl is-active --quiet "$UNIT" ;;
    pm2)
      P=$(pm2 pid "$PM2N" 2>/dev/null | tail -n 1)
      # a process that keeps being replaced is crashing
      if [ -n "$P" ] && [ "$P" != 0 ] && { [ -z "$HC_PID" ] || [ "$P" = "$HC_PID" ]; }; then HC_PID=$P; return 0; fi
      HC_PID=""; return 1
      ;;
    *) if [ "$SERVE" = container ]; then probe_container; else return 0; fi ;;
  esac
}

# The app has to answer (or stay running) HC_N times in a row, a few seconds apart: a start that crashes after a
# moment does not pass.
health() {
  HC_PID=""
  need=""
  [ -n "$HEALTH" ] && need=1
  case "$SUP" in systemd|pm2) need=1 ;; esac
  [ "$SERVE" = container ] && need=1
  if [ -n "$HEALTH" ] && ! command -v curl >/dev/null 2>&1; then say "Install curl to verify the configured health check."; return 1; fi
  [ -n "$need" ] || return 0
  if [ -n "$HEALTH" ]; then say "==> health check $(shown_url)"; else say "==> checking that the app stays up"; fi
  ok=0; hstart=$(now)
  while :; do
    if probe_once; then
      ok=$((ok+1))
      [ "$ok" -ge "$HC_N" ] && return 0
    else
      ok=0
    fi
    [ $(( $(now) - hstart )) -ge "$HC_MAX" ] && break
    sleep "$HC_GAP"
  done
  case "$SUP" in
    systemd) say "$UNIT did not stay up. Last log lines:"; journalctl -u "$UNIT" -n 25 --no-pager 2>&1 | tail -n 40 ;;
    pm2) say "The app did not stay up. Last log lines:"; pm2 logs "$PM2N" --nostream --lines 25 2>&1 | tail -n 40 ;;
  esac
  say "The health check did not pass: $(head -c 200 "$ST/health.err" 2>/dev/null)"
  return 1
}

# ---- immutable releases (only when REL is set). Each deploy is built in its own folder next to the code and made live by
# switching the `current` link, so a build never touches what is being served and going back is a link switch. `current`
# points at a release folder name, or (before the first release) at the code folder itself. A release is complete once
# its marker is in $REL/.done; one without it is what a stopped deploy left and is removed.
rel_cur() { readlink "$REL/current" 2>/dev/null; }
rel_ids() { ls -1 "$REL" 2>/dev/null | while read -r r; do case "$r" in [0-9a-f]*-[0-9]*-[0-9]*) [ -d "$REL/$r" ] && printf '%s\n' "$r" ;; esac; done | sort -t- -k2,2nr; }
rel_done() { [ -f "$REL/.done/$1" ]; }
rel_find() { want=$(printf '%.12s' "$1"); rel_ids | while read -r r; do if rel_done "$r" && [ "${r%%-*}" = "$want" ]; then printf '%s\n' "$r"; break; fi; done; }
rel_remove() { rm -f -- "$REL/.done/${1:?}"; git worktree remove --force "$REL/$1" >/dev/null 2>&1 || rm -rf -- "$REL/$1"; }
rel_clean() {
  [ -n "$REL" ] && [ -d "$REL" ] || return 0
  cur=$(rel_cur)
  rel_ids | while read -r r; do
    rel_done "$r" && continue
    [ "$r" = "$cur" ] && continue
    say "Removing the unfinished release $r."
    rel_remove "$r"
  done
  git worktree prune >/dev/null 2>&1
  return 0
}
rel_switch() { ln -sfn -- "$1" "$REL/current.new" && mv -Tf -- "$REL/current.new" "$REL/current"; }
# the paths that live outside the releases: the first release keeps what the code folder has now (uploads, .env), and every
# release gets a link to the one shared copy
rel_share() {
  [ -n "$SHARED" ] || return 0
  for sp in $SHARED; do
    src="$REL/shared/$sp"
    mkdir -p -- "$(dirname -- "$src")" || return 1
    if [ ! -e "$src" ] && [ ! -L "$src" ]; then
      if [ -e "$D/${APPDIR:+$APPDIR/}$sp" ]; then cp -a -- "$D/${APPDIR:+$APPDIR/}$sp" "$src" || return 1
      elif [ -e "$REL/$RID/${APPDIR:+$APPDIR/}$sp" ]; then cp -a -- "$REL/$RID/${APPDIR:+$APPDIR/}$sp" "$src" || return 1
      else continue; fi
    fi
    tgt="$REL/$RID/${APPDIR:+$APPDIR/}$sp"
    mkdir -p -- "$(dirname -- "$tgt")" || return 1
    rm -rf -- "$tgt"
    ln -s -- "$src" "$tgt" || return 1
  done
  return 0
}
# rel_make SHA: a new release folder with the code at SHA; sets RID and APP
rel_make() {
  mkdir -p "$REL/.done" 2>/dev/null || { say "Could not create $REL."; return 1; }
  ep=$(now); last=$(rel_ids | head -n 1 | cut -d- -f2)
  { [ -z "$last" ] || [ "$ep" -gt "$last" ]; } || ep=$((last + 1))
  RID="$(printf '%.12s' "$1")-$ep-$$"
  git worktree prune >/dev/null 2>&1
  say "==> new release $RID"
  git worktree add --detach "$REL/$RID" "$1" >/dev/null 2>"$ST/rel.err" || { say "Could not create the release folder: $(head -c 200 "$ST/rel.err")"; return 1; }
  rel_share || { say "Could not link the shared paths."; return 1; }
  APP="$REL/$RID"; [ -z "$APPDIR" ] || APP="$APP/$APPDIR"
  export EDGEPANE_DIR="$APP"
  return 0
}
# a build that produced nothing must never be switched to
rel_published() {
  [ -n "$PUBDIR" ] || return 0
  if [ -d "$APP/$PUBDIR" ] && [ -n "$(ls -A "$APP/$PUBDIR" 2>/dev/null)" ]; then return 0; fi
  say "The build did not produce $PUBDIR, so the site was not switched."
  return 1
}
SWITCHED=""
PREV_REL=""
RID=""
# rel_activate NAME: make a release live, restart the service on it and check it
rel_activate() {
  PREV_REL=$(rel_cur)
  printf '%s\n' "$PREV_REL" > "$ST/rel.prev"
  say "==> switching to $1"
  rel_switch "$1" || { FAILED="switch"; return 1; }
  SWITCHED=1
  restart_app || { FAILED="restart"; return 1; }
  health || { FAILED="health check"; return 1; }
  return 0
}
rel_back() {
  [ -n "$PREV_REL" ] || return 1
  say "Switching back to the previous release..."
  rel_switch "$PREV_REL" || return 1
  { restart_app && health; } || return 1
  say "The previous release is running again."
  return 0
}
# keep the newest KEEP releases, and never the live one or the one it just replaced
rel_prune() {
  cur=$(rel_cur); n=0
  rel_ids | while read -r r; do
    rel_done "$r" || continue
    n=$((n+1))
    [ "$n" -le "$KEEP" ] && continue
    [ "$r" = "$cur" ] && continue
    [ "$r" = "$PREV_REL" ] && continue
    say "Removing the old release $r."
    rel_remove "$r"
  done
  git worktree prune >/dev/null 2>&1
  return 0
}
# the code folder follows what is live (after a good deploy only, so it is never changed under a running site)
rel_follow() {
  if [ "$MODE" = rollback ]; then git reset --keep "$NEW" >/dev/null 2>&1 || say "Warning: the code folder could not be moved to $(short "$NEW")."
  else git merge --ff-only --quiet "$NEW" >/dev/null 2>&1 || say "Warning: the code folder could not be moved to $(short "$NEW")."; fi
}
rel_success() {
  PHASE=post
  rel_follow
  touch "$ST/verified"
  rm -f "$ST/bad.sha" "$ST/rel.prev"
  snapshot_wt
  rel_prune
  if runstage after_deploy; then record ok "$NEW" "Deployed"
  else say "After deploy failed. Review the log."; record ok "$NEW" "Warning: after deploy failed"; fi
  say "Done."
  exit 0
}
rel_fail_flow() {
  if [ "$FAILED" = interrupted ]; then WHY="Stopped"; say "The deploy was stopped."; else WHY="$FAILED failed"; say "The $FAILED step failed."; fi
  runstage on_failure || true
  RUNNING_NEW=""
  if [ "$SWITCHED" = 1 ]; then
    # the new release was made live and did not hold. Going back is automatic unless the person turned that off.
    if [ "$AUTO_ROLLBACK" = 1 ] || [ "$MODE" = rollback ]; then
      PHASE=revert
      rel_back || { rm -f "$ST/rel.prev"; record fail "$NEW" "$WHY and going back failed too."; exit 1; }
    else
      RUNNING_NEW=1
    fi
  fi
  rm -f "$ST/rel.prev"
  [ -z "$RID" ] || [ -n "$RUNNING_NEW" ] || rel_remove "$RID"
  if [ -n "$RUNNING_NEW" ]; then
    rel_follow
    snapshot_wt
    printf '%s\n' "$NEW" > "$ST/bad.sha"
    record fail "$NEW" "$WHY"
    exit 1
  fi
  if [ "$MODE" = rollback ]; then
    printf '%s\n' "$PREV" > "$ST/pinned"
    record fail "$PREV" "Going back to $(short "$TARGET") failed ($FAILED). The version that was running is running again."
    exit 1
  fi
  printf '%s\n' "$NEW" > "$ST/bad.sha"
  if [ "$AUTO_ROLLBACK" = 1 ] && [ -n "$PREV" ]; then
    record rolledback "$PREV" "$WHY. The previous version is running."
  else
    record fail "$NEW" "$WHY. The previous version is still running."
  fi
  exit 1
}
# the whole deploy in release mode: build in a new folder, then switch. Never returns.
release_deploy() {
  NEW=$TARGET
  PREV_REL=$(rel_cur)
  if [ "$MODE" = rollback ]; then
    K=$(rel_find "$TARGET")
    if [ -n "$K" ]; then
      say "The release $K still exists, so going back is a switch, not a build."
      APP="$REL/$K"; [ -z "$APPDIR" ] || APP="$APP/$APPDIR"
      export EDGEPANE_DIR="$APP"
      if rel_activate "$K"; then rel_success; fi
      rel_fail_flow
    fi
  fi
  rel_make "$NEW" || { FAILED="release"; rel_fail_flow; }
  for s in $STAGES; do runstage "$s" || { FAILED="$s"; rel_fail_flow; }; done
  rel_published || { FAILED="build"; rel_fail_flow; }
  : > "$REL/.done/$RID"
  rel_activate "$RID" || rel_fail_flow
  rel_success
}

# a run that follows one that was killed starts here, once the release functions above exist
if [ -n "$REL" ]; then
  # a deploy killed after it switched `current` but before it finished: put the link (and the service) back
  rp=$(cat "$ST/rel.prev" 2>/dev/null)
  if [ -n "$rp" ] && [ "$(rel_cur)" != "$rp" ]; then
    case "$rp" in */*) back_ok=$([ -d "$rp" ] && echo 1) ;; *) back_ok=$([ -d "$REL/$rp" ] && echo 1) ;; esac
    if [ -n "$back_ok" ]; then
      say "The release that was being switched to did not finish. The previous release is switched back."
      rel_switch "$rp" && { restart_app >/dev/null 2>&1 || say "Warning: the service could not be restarted on the previous release."; }
    fi
  fi
  rm -f "$ST/rel.prev"
  rel_clean
fi

build_and_start() {
  for s in $STAGES; do runstage "$s" || { FAILED="$s"; return 1; }; done
  restart_app || { FAILED="restart"; return 1; }
  health || { FAILED="health check"; return 1; }
  return 0
}

# the kept output goes back in place and the app restarts on it (no rebuild); false when there is nothing to put back or
# the app does not come up on it
quick_back() {
  [ -n "$SNAP" ] || return 1
  snap_restore || return 1
  { restart_app && health; } || return 1
  say "The previous output is running again."
  return 0
}

# the build failed: go back to what was running, and say what happened
fail_flow() {
  if [ -n "$REL" ]; then rel_fail_flow; fi
  if [ "$FAILED" = interrupted ]; then WHY="Stopped"; say "The deploy was stopped."; else WHY="$FAILED failed"; say "The $FAILED step failed."; fi
  runstage on_failure || true
  CUR=$(head_sha)
  if [ "$MODE" = rollback ]; then
    # the version that was running is put back; a failed rollback never leaves auto-deploy free to redeploy the
    # newer commit
    if [ "$CUR" != "$PREV" ]; then
      PHASE=revert
      say "Going back to $(short "$PREV")..."
      if restore_artifacts && git reset --keep "$PREV" >/dev/null 2>&1; then
        NEW=$PREV
        printf '%s\n' "$PREV" > "$ST/pinned"
        if quick_back || build_and_start; then
          snapshot_wt
          record fail "$PREV" "Going back to $(short "$TARGET") failed ($FAILED). The version that was running is running again."
          exit 1
        fi
      fi
      snapshot_wt
      record fail "$(head_sha)" "Going back to $(short "$TARGET") failed ($FAILED), and going back failed too."
      exit 1
    fi
    # the same commit failed to build again: the output the build spoiled is put back
    if [ "$CUR" = "$PREV" ] && quick_back; then WHY="$WHY. The previous output is running."; fi
    snapshot_wt
    record fail "$CUR" "$WHY"
    exit 1
  fi
  printf '%s\n' "$CUR" > "$ST/bad.sha"
  if [ "$AUTO_ROLLBACK" = 1 ] && [ -n "$PREV" ] && [ "$CUR" != "$PREV" ]; then
    PHASE=revert
    say "Going back to $(short "$PREV")..."
    NEW=$PREV
    if restore_artifacts && git reset --keep "$PREV" >/dev/null 2>&1 && { quick_back || build_and_start; }; then
      snapshot_wt
      record rolledback "$PREV" "$WHY. The previous version is running."
      exit 1
    fi
    snapshot_wt
    record fail "$(head_sha)" "$WHY and going back failed too."
    exit 1
  fi
  if [ "$CUR" = "$PREV" ] && quick_back; then WHY="$WHY. The previous output is running."; fi
  snapshot_wt
  record fail "$CUR" "$WHY"
  exit 1
}

case "$MODE" in
  restart)
    if [ "$SUP" = none ]; then
      [ "$EDGEPANE_ENV_CHANGE" = 1 ] && { say "Variables saved for the next deployment."; exit 0; }
      say "No managed process to restart."; exit 1
    fi
    if [ "$EDGEPANE_ENV_CHANGE" = 1 ] && [ "$SUP" = systemd ] && [ @MANAGED@ = 0 ]; then
      say "Variables saved for deployment scripts. Update the external service environment separately."; exit 0
    fi
    if [ "$EDGEPANE_ENV_CHANGE" = 1 ] && [ "$SUP" = pm2 ] && pm2 describe "$PM2N" >/dev/null 2>&1 && ! pm2 describe "$PM2N" | grep -Fq "$ST/start.sh"; then
      say "Saved for deployment scripts. This app uses its own PM2 start command and environment."; exit 0
    fi
    restart_app && health && { say "Done."; exit 0; }
    exit 1
    ;;
  stage)
    case "$ARG" in before_install|install|build|release|start|after_deploy|on_failure) ;; *) say "Unknown stage."; exit 1 ;; esac
    [ -z "$REL" ] || APP="$REL/current${APPDIR:+/$APPDIR}"
    runstage "$ARG"
    exit $?
    ;;
  cmd)
    [ -z "$REL" ] || APP="$REL/current${APPDIR:+/$APPDIR}"
    printf '%s' "$ARG" | base64 -d > "$ST/adhoc.sh" 2>/dev/null || { say "Could not read the command."; exit 1; }
    runfile command "$ST/adhoc.sh"
    rc=$?
    rm -f "$ST/adhoc.sh"
    exit $rc
    ;;
  rollback)
    say "Rolling back..."
    case "$ARG" in ''|*[!0-9a-f]*) pre_die "Choose a commit to roll back to." ;; esac
    TARGET=$(git rev-parse --verify --quiet "$ARG^{commit}") || pre_die "That commit is not in this repository."
    [ "$(git rev-parse --abbrev-ref HEAD)" = "$BR" ] || pre_die "Checked-out branch differs from deployment settings. Switch branches before deploying."
    if git rev-parse --verify --quiet "refs/remotes/origin/$BR" >/dev/null; then
      git merge-base --is-ancestor "$TARGET" "refs/remotes/origin/$BR" || pre_die "That commit is not part of origin/$BR any more, so it will not be deployed."
    else
      git merge-base --is-ancestor "$TARGET" HEAD || pre_die "That commit is not part of $BR, so it will not be deployed."
    fi
    dirty && pre_die "The folder has local changes to tracked files. Rolling back was stopped so nothing is lost."
    ;;
  run|auto)
    if [ "$MODE" = auto ]; then date +%s > "$ST/checked"; fi
    if [ "$MODE" = auto ] && [ "$(cat "$ST/pause-until" 2>/dev/null || echo 0)" -gt "$(now)" ]; then say "Automatic deployment paused."; exit 0; fi
    if [ "$MODE" = auto ] && [ ! -f "$ST/verified" ]; then say "Waiting for a successful manual deployment."; exit 0; fi
    [ "$(git rev-parse --abbrev-ref HEAD)" = "$BR" ] || pre_die "Checked-out branch differs from deployment settings. Switch branches before deploying."
    fetch_remote || pre_die "Could not fetch from the repository. Check that the server is allowed to read it."
    REMOTE=$(git rev-parse "refs/remotes/origin/$BR" 2>/dev/null) || pre_die "The branch $BR was not found on the remote."
    if [ "$MODE" = auto ]; then
      [ -f "$ST/pinned" ] && { say "Auto-deploy is paused after a rollback. Deploy the latest version to resume."; exit 0; }
      [ "$REMOTE" = "$(cat "$ST/bad.sha" 2>/dev/null)" ] && { say "The latest commit failed to deploy. Waiting for a new commit."; exit 0; }
      if [ "$REMOTE" = "$PREV" ]; then date +%s > "$ST/checked"; rm -f "$ST/poll.status"; say "Already up to date."; exit 0; fi
    fi
    dirty && pre_die "The folder has local changes to tracked files, so nothing was deployed."
    if [ "$REMOTE" != "$PREV" ]; then
      git merge-base --is-ancestor "$PREV" "$REMOTE" || pre_die "The folder has commits that are not on origin/$BR, so it cannot be fast-forwarded."
    fi
    TARGET=$REMOTE
    ;;
  *)
    say "Unknown mode."
    exit 1
    ;;
esac

# From here the checkout may change. The marker lets the next run tell that this one never recorded a result.
PHASE=build
printf '%s|%s|%s\n' "$PREV" "$TARGET" "$MODE" > "$ST/inflight"
rm -f "$ST/poll.status"
[ -n "$REL" ] || snap_make
if [ "$MODE" = rollback ]; then
  # auto-deploy stays paused even if the rollback fails
  printf '%s\n' "$TARGET" > "$ST/pinned"
else
  rm -f "$ST/pinned"
fi
if [ -n "$REL" ]; then NEW=$TARGET; release_deploy; fi
if [ "$TARGET" != "$PREV" ]; then
  restore_artifacts
  say "Updating $(short "$PREV") -> $(short "$TARGET")"
  if [ "$MODE" = rollback ]; then
    git reset --keep "$TARGET" >/dev/null 2>&1 || { rm -f "$ST/inflight"; PHASE=pre; printf '%s\n' "$PREV" > "$ST/pinned"; pre_die "Could not move to $(short "$TARGET")."; }
  else
    git merge --ff-only --quiet "$TARGET" || { rm -f "$ST/inflight"; PHASE=pre; pre_die "Could not fast-forward to origin/$BR."; }
  fi
else
  [ "$MODE" = rollback ] || say "Already at the latest commit. Rebuilding."
fi
NEW=$(head_sha)

if build_and_start; then
  PHASE=post
  touch "$ST/verified"
  rm -f "$ST/bad.sha"
  snapshot_wt
  snap_drop
  if runstage after_deploy; then
    record ok "$NEW" "Deployed"
  else
    say "After deploy failed. Review the log."
    record ok "$NEW" "Warning: after deploy failed"
  fi
  say "Done."
  exit 0
fi
fail_flow
"##;

pub fn run_script(s: &DeploySpec) -> String {
    let st = state_dir(&s.id);
    fill(
        RUN_SH,
        &[
            ("ST", sq(&st)),
            ("DIR", sq(&s.dir)),
            ("APP", sq(&work_dir(s))),
            ("BRANCH", sq(&s.branch)),
            ("RUNTIME", sq(&runtime_spec(s))),
            ("ID", sq(&s.id)),
            ("SUP", sq(&s.supervisor)),
            ("PORT", sq(&s.port.map(|p| p.to_string()).unwrap_or_default())),
            ("SERVE", sq(&s.serve)),
            ("HSTATUS", s.health_status.to_string()),
            ("AR", sq(if s.auto_rollback { "1" } else { "0" })),
            ("UNIT", sq(&unit_name(s))),
            ("PM2", sq(&s.pm2_name)),
            ("MANAGED", if managed_unit(s) { "1".into() } else { "0".into() }),
            ("EXPIRE", (s.log_retention.clamp(10, 100) + 1).to_string()),
            ("STAGES", sq(&deploy_stages(s))),
            ("OUTS", sq(&output_dirs(s))),
            ("PRELUDE", prelude(&s.owner)),
            ("REL", sq(&if s.releases { releases_dir(s) } else { String::new() })),
            ("KEEP", s.keep_releases.clamp(2, 10).to_string()),
            ("SHARED", sq(&s.shared.join(" "))),
            ("APPDIR", sq(&s.app_dir)),
            ("PUBDIR", sq(&s.publish_dir)),
        ],
    )
}

/// `node@20`, or empty.
fn runtime_spec(s: &DeploySpec) -> String {
    match (s.runtime.as_str(), s.version.as_str()) {
        ("", _) => String::new(),
        ("node", "") => "node@lts".to_string(),
        (r, "") => format!("{r}@latest"),
        (r, v) => format!("{r}@{v}"),
    }
}

/// What a service (or PM2) runs: the app's environment, then the `start` stage.
pub fn start_script(s: &DeploySpec) -> String {
    let st = state_dir(&s.id);
    format!(
        "#!/bin/sh\n# Written by EdgePane: how the app starts.\n{}cd {} || exit 1\n[ -f {env} ] && . {env}\nexport EDGEPANE_SITE={} EDGEPANE_STAGE=start\nRT={}\nF={}\nSHB=sh\ncase \"$(head -n 1 \"$F\")\" in '#!/bin/bash'*|'#!/usr/bin/env bash'*) command -v bash >/dev/null 2>&1 && SHB=bash ;; esac\nif [ -n \"$RT\" ] && command -v mise >/dev/null 2>&1; then exec mise exec \"$RT\" -- $SHB -e \"$F\"; else exec $SHB -e \"$F\"; fi\n",
        prelude(&s.owner),
        sq(&live_dir(s)),
        sq(&s.id),
        sq(&runtime_spec(s)),
        sq(&format!("{st}/stage-start.sh")),
        env = sq(&format!("{st}/env.sh")),
    )
}

pub fn unit_text(s: &DeploySpec) -> String {
    format!(
        "# Managed by EdgePane (site {id}). Change it in the Deployments app.\n[Unit]\nDescription=EdgePane app {id}\nAfter=network.target\n\n[Service]\nType=simple\nUser={owner}\nWorkingDirectory={dir}\nExecStart=/bin/sh {st}/start.sh\nRestart=on-failure\nRestartSec=3\n\n[Install]\nWantedBy=multi-user.target\n",
        id = s.id,
        owner = s.owner,
        dir = live_dir(s),
        st = state_dir(&s.id),
    )
}

/// `NAME=value` lines, as a Docker env file reads them.
pub fn env_file(env: &[EnvVar]) -> String {
    env.iter().map(|e| format!("{}={}\n", e.name, e.value)).collect()
}

/// `export NAME='value'` lines for the shell.
pub fn env_sh(env: &[EnvVar]) -> String {
    env.iter().map(|e| format!("export {}={}\n", e.name, sq(&e.value))).collect()
}

pub fn parse_env_file(text: &str) -> Vec<EnvVar> {
    text.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| valid_env_name(k)).map(|(k, v)| EnvVar { name: k.into(), value: v.into() }).collect()
}

pub fn cron_text(s: &DeploySpec) -> String {
    let when = match s.interval_min {
        m if m < 60 => format!("*/{m} * * * *"),
        1440 => "0 0 * * *".to_string(),
        m => format!("0 */{} * * *", m / 60),
    };
    format!(
        "# Managed by EdgePane: deploys {id} when its branch has a new commit. Change it in the Deployments app.\nSHELL=/bin/sh\nPATH=/usr/local/sbin:/usr/local/bin:/sbin:/bin:/usr/sbin:/usr/bin\n{when} {owner} /bin/sh {st}/run.sh auto >/dev/null 2>&1\n",
        id = s.id,
        owner = s.owner,
        st = state_dir(&s.id),
    )
}

/// The root script that writes everything for one site. `env` is written only when given (saving the spec must not
/// wipe the variables); an empty file is created the first time.
#[cfg(test)]
pub fn install_script(s: &DeploySpec, env: Option<&[EnvVar]>) -> String {
    guarded_install(s, env, "")
}

/// Shell: `owner_problem ACCOUNT` prints why an account must not own a website (nothing when it is fine). It is used
/// when a site gets a new owner, and to warn about an owner that was accepted before. An account made by EdgePane
/// (`ep-*`) is a system account on purpose and is allowed. The narrow rule EdgePane itself writes to restart a
/// service does not count as administrator rights.
const OWNER_PROBLEM_SH: &str = r##"owner_problem() {
  o=$1
  u=$(id -u "$o" 2>/dev/null) || { echo "There is no account named $o."; return 0; }
  if [ "$u" -eq 0 ]; then echo "$o has full administrator rights. Choose a normal account."; return 0; fi
  case "$o" in
    ep-*) ;;
    *) if [ "$u" -lt 1000 ]; then echo "$o is a system account (user id $u). Choose an account made for the website."; return 0; fi ;;
  esac
  for g in $(id -nG "$o" 2>/dev/null); do
    case "$g" in
      root|sudo|wheel|admin|docker|lxd) echo "$o can act as an administrator (it is in the $g group). Choose an account that cannot."; return 0 ;;
    esac
  done
  if [ "$(id -u)" = 0 ] && command -v sudo >/dev/null 2>&1; then
    if sudo -n -l -U "$o" 2>/dev/null | grep NOPASSWD | sed 's/^.*NOPASSWD: *//' | tr ',' '\n' | sed 's/^ *//' | grep -v -E '^[^ ]*/systemctl (restart|is-active) [A-Za-z0-9@:._-]+\.service$' | grep -q .; then
      echo "$o may run commands as administrator without a password. Choose an account that cannot."; return 0
    fi
  fi
  return 0
}
"##;

/// Units a website owner must never get a password-less restart of (the rule covers whatever unit is adopted).
const CRITICAL_UNITS: &str = "ssh.service|sshd.service|systemd-*|dbus*|polkit*|docker.service|containerd.service|cron.service|crond.service|networking.service|NetworkManager.service|rsyslog.service|firewalld.service|ufw.service|sudo.service|getty@*|user@*";

fn guarded_install(s: &DeploySpec, env: Option<&[EnvVar]>, guard: &str) -> String {
    let st = state_dir(&s.id);
    let o = sq(&s.owner);
    let sudoers_needed = s.supervisor == "systemd" && s.owner != "root";
    let mut t = String::from("set -e\n");
    // every prerequisite is checked before anything is written, so a failure leaves the old setup as it was
    t += "command -v sha256sum >/dev/null || { echo 'Install coreutils before setup.'; exit 1; }\n";
    t += "command -v flock >/dev/null || { echo 'Install flock before setup.'; exit 1; }\n";
    if s.auto_deploy {
        t += "systemctl is-active --quiet cron || systemctl is-active --quiet crond || { echo 'Start cron or disable automatic deployment.'; exit 1; }\n";
    }
    if !s.health_url.is_empty() {
        t += "command -v curl >/dev/null || { echo 'Install curl before enabling HTTP checks.'; exit 1; }\n";
    }
    if s.supervisor == "systemd" {
        t += "command -v systemctl >/dev/null || { echo 'systemd is not available on this server.'; exit 1; }\n";
    }
    if sudoers_needed {
        t += "command -v visudo >/dev/null 2>&1 || { echo 'sudo is not installed, so the service cannot be restarted without a password.'; exit 1; }\n";
    }
    t += &format!("id -u {o} >/dev/null 2>&1 || {{ echo 'There is no account named '{o}; exit 1; }}\n");
    t += &format!("test \"$(id -u {o})\" -gt 0 || exit 1\n");
    t += OWNER_PROBLEM_SH;
    // a new owner (a new site, or a changed account) must be an ordinary account; one that was accepted before keeps working
    t += &format!(
        "ST={}\nOLD_OWNER=$(grep -o '\"owner\":\"[^\"]*\"' \"$ST/spec.json\" 2>/dev/null | head -n 1 | cut -d'\"' -f4 || true)\nif [ \"$OLD_OWNER\" != {o} ]; then why=$(owner_problem {o}); [ -z \"$why\" ] || {{ echo \"$why\"; exit 1; }}; fi\n",
        sq(&st)
    );
    t += &format!("[ ! -L \"$ST\" ] && {{ [ ! -d \"$ST\" ] || [ \"$(stat -c %U \"$ST\")\" = {o} ]; }} || {{ echo 'Deployment ownership conflict.'; exit 1; }}\n");
    t += &format!("mkdir -p /var/lib/edgepane \"$ST\"\nchmod 755 /var/lib/edgepane /var/lib/edgepane/deploy \"$ST\"\nchown {o} \"$ST\"\n");
    t += "exec 7<\"$ST\"\nflock -n 7 || { echo 'Another operation is in progress.'; exit 1; }\n";
    t += guard;
    // what is replaced is copied first, and put back if setup fails part of the way
    t += &format!(
        r#"work=$(mktemp -d /var/lib/edgepane/.config.XXXXXXXX)
w() {{ ( umask 077; printf '%s' "$3" | base64 -d > "$work/new" && chmod "$2" "$work/new" && chown {o} "$work/new" && mv -fT "$work/new" "$ST/$1" ); }}
MANAGED="spec.json dir unit run.sh start.sh env env.sh health.url"
mkdir "$work/bk"
for f in $MANAGED; do if [ -f "$ST/$f" ]; then cp -p "$ST/$f" "$work/bk/$f"; fi; done
for f in "$ST"/stage-*.sh; do if [ -f "$f" ]; then cp -p "$f" "$work/bk/"; fi; done
DONE=""
undo() {{
  rc=$?
  trap - EXIT
  if [ "$rc" -ne 0 ] && [ -z "$DONE" ]; then
    for f in $MANAGED; do rm -f "$ST/$f"; done
    rm -f "$ST"/stage-*.sh
    cp -p "$work"/bk/* "$ST"/ 2>/dev/null || true
    echo 'Setup stopped. The previous settings were put back.'
  fi
  rm -rf "$work"
  exit "$rc"
}}
trap undo EXIT
trap 'exit 1' HUP INT TERM PIPE
"#
    );
    let sudoers = format!("/etc/sudoers.d/edgepane-{}", s.id);
    if s.supervisor == "systemd" {
        let unit = unit_name(s);
        let u = sq(&unit);
        if !managed_unit(s) {
            // an adopted service: its restart permission must not reach a service that matters to the whole server
            t += &format!(
                "case {u} in {CRITICAL_UNITS}) echo 'That service is part of the server itself, so it cannot be restarted from a website account.'; exit 1 ;; esac\nUU=$(systemctl show -p User {u} 2>/dev/null | sed 's/^User=//')\nif [ -z \"$UU\" ] || [ \"$UU\" = root ]; then echo 'Note: '{u}' runs as root, so the website account will be able to restart a service that runs as root.'; fi\n"
            );
        }
        if sudoers_needed {
            // written and checked now, before anything changes; installed with the other system files below
            t += &format!(
                "SC=$(command -v systemctl)\nprintf '%s ALL=(root) NOPASSWD: %s restart %s, %s is-active %s\\n' {o} \"$SC\" {u} \"$SC\" {u} > \"$work/sudoers\"\nchmod 440 \"$work/sudoers\"\nvisudo -cf \"$work/sudoers\" >/dev/null 2>&1 || {{ echo 'Could not set up the permission to restart the service.'; exit 1; }}\n"
            );
        }
    }
    t += "if [ ! -f \"$ST/verified\" ] && grep -q '^[0-9]*|ok|' \"$ST/last.status\" 2>/dev/null; then w verified 600 ''; fi\n";
    let spec_json = serde_json::to_string(s).unwrap_or_default();
    let spec_write = format!("w spec.json 644 {}\n", sq(&b64(&spec_json)));
    t += &format!("w dir 644 {}\n", sq(&b64(&format!("{}\n", s.dir))));
    t += &format!("w unit 644 {}\n", sq(&b64(&format!("{}\n", if s.supervisor == "systemd" { unit_name(s) } else { String::new() }))));
    t += &format!("w run.sh 755 {}\n", sq(&b64(&run_script(s))));
    let mut steps = s.steps.clone();
    for (name, text) in step_slots(&mut steps) {
        let file = format!("stage-{name}.sh");
        if text.is_empty() || s.disabled_stages.iter().any(|n| n == name) {
            t += &format!("rm -f \"$ST\"/{file}\n");
        } else {
            t += &format!("w {file} 644 {}\n", sq(&b64(&format!("{text}\n"))));
        }
    }
    if s.supervisor == "systemd" || s.supervisor == "pm2" {
        t += &format!("w start.sh 755 {}\n", sq(&b64(&start_script(s))));
    } else {
        t += "rm -f \"$ST\"/start.sh\n";
    }
    // the health check address may hold a token, so it is kept where the app's variables are: readable by the owner only
    if s.health_url.is_empty() {
        t += "rm -f \"$ST\"/health.url\n";
    } else {
        t += &format!("w health.url 600 {}\n", sq(&b64(&s.health_url)));
    }
    match env {
        Some(e) => {
            t += &format!("w env 600 {}\nw env.sh 600 {}\n", sq(&b64(&env_file(e))), sq(&b64(&env_sh(e))));
        }
        None => t += "[ -f \"$ST/env\" ] || w env 600 ''\n[ -f \"$ST/env.sh\" ] || w env.sh 600 ''\n",
    }

    // releases: the folder beside the code, and `current` pointing at the code folder itself until the first release is
    // built, so turning the mode on changes nothing a visitor can see until the next deploy
    if s.releases {
        let rel = sq(&releases_dir(s));
        t += &format!(
            "install -d -o {o} -m 755 {rel} {rel}/.done {rel}/shared\nif [ ! -e {rel}/current ] && [ ! -L {rel}/current ]; then ln -s {dir} {rel}/current; chown -h {o} {rel}/current; fi\n",
            dir = sq(&s.dir)
        );
    }

    // the service, and the one permission the owner needs to restart it
    if s.supervisor == "systemd" {
        let unit = unit_name(s);
        if managed_unit(s) {
            t += &format!("echo 'Writing the service...'\nprintf '%s' {} | base64 -d > {}\nsystemctl daemon-reload\nsystemctl enable {} >/dev/null 2>&1 || true\n", sq(&b64(&unit_text(s))), sq(&format!("/etc/systemd/system/{unit}")), sq(&unit));
        }
        if sudoers_needed {
            let f = sq(&sudoers);
            t += &format!("cat \"$work/sudoers\" > {f}.new\nchmod 440 {f}.new\nmv -f {f}.new {f}\n");
        }
    } else {
        t += &format!("rm -f {}\n", sq(&sudoers));
    }

    // the poller
    let cron = format!("/etc/cron.d/edgepane-deploy-{}", s.id);
    if s.auto_deploy {
        t += &format!("printf '%s' {} | base64 -d > {c}.new && mv -f {c}.new {c} && chmod 644 {c}\n", sq(&b64(&cron_text(s))), c = sq(&cron));
    } else {
        t += &format!("rm -f {}\n", sq(&cron));
    }
    // last: the settings other tools read to tell that this setup is complete
    t += &spec_write;
    t += "DONE=1\n";
    t += &format!("echo 'Deploys are set up for {}.'\n", s.id);
    t
}

/// Remove everything EdgePane added for one site. The code, the web server config and an adopted service stay.
pub fn remove_script(id: &str) -> Res<String> {
    remove_script_with(id, false)
}

/// `remove_account` also deletes the site's owner when EdgePane made it (`ep-*`) and no other site uses it. Its home
/// folder goes with it; the code folder is left alone.
pub fn remove_script_with(id: &str, remove_account: bool) -> Res<String> {
    if !valid_site_id(id) {
        return Err("Invalid site name".into());
    }
    let unit = format!("edgepane-{id}.service");
    let account = if remove_account {
        r#"case "$OWN" in
  ep-*)
    others=""
    for d in /var/lib/edgepane/deploy/*/; do if [ -d "$d" ] && [ "$(stat -c %U "$d" 2>/dev/null)" = "$OWN" ]; then others=1; fi; done
    if [ -n "$others" ]; then echo "The account $OWN also owns another site, so it was kept."
    elif pgrep -u "$OWN" >/dev/null 2>&1; then echo "The account $OWN still has running programs, so it was kept."
    elif userdel -r "$OWN" >/dev/null 2>&1; then echo "The account $OWN was removed. The code folder keeps its files."
    else echo "The account $OWN could not be removed."; fi ;;
  "") ;;
  *) echo "The account $OWN was not made by EdgePane, so it was kept." ;;
esac
"#
    } else {
        ""
    };
    Ok(format!(
        "set -e\nOWN=$(stat -c %U {st} 2>/dev/null || true)\nrm -f {cron} {sudoers}\nif [ -f {uf} ]; then systemctl disable --now {u} >/dev/null 2>&1 || true; rm -f {uf}; systemctl daemon-reload; fi\nrm -rf {st}\n{account}echo 'The deploy setup for {id} was removed. The site itself was not changed.'\n",
        cron = sq(&format!("/etc/cron.d/edgepane-deploy-{id}")),
        sudoers = sq(&format!("/etc/sudoers.d/edgepane-{id}")),
        uf = sq(&format!("/etc/systemd/system/{unit}")),
        u = sq(&unit),
        st = sq(&state_dir(id)),
    ))
}

// ------------------------------------------------------------------ reading state

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub at: i64,
    /// ok, fail or rolledback
    pub result: String,
    pub sha: String,
    pub secs: u64,
    pub message: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    pub log_id: Option<u64>,
    pub at: i64,
    pub result: String,
    pub sha: String,
    pub prev: String,
    pub secs: u64,
    /// run, auto or rollback
    pub trigger: String,
    pub subject: String,
}

/// A finished release folder on the server (immutable releases).
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseInfo {
    /// the folder name: the first 12 characters of the commit, the time it was made and a number
    pub id: String,
    /// the first 12 characters of the commit
    pub sha: String,
    pub at: i64,
    /// the site is serving this one
    pub live: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeployInfo {
    pub revision: String,
    pub id: String,
    pub spec: Option<DeploySpec>,
    pub last: Option<Run>,
    /// newest first
    pub history: Vec<HistoryRow>,
    pub head: String,
    pub branch: String,
    pub subject: String,
    /// changed tracked files
    pub dirty: u32,
    /// set after a rollback: auto-deploy waits until a new deploy is started by hand
    pub pinned: String,
    /// the commit that failed to deploy
    pub bad: String,
    pub checked: i64,
    pub pause_until: i64,
    pub verified: bool,
    pub runner_current: bool,
    pub auto: bool,
    /// the service's state: active, inactive, failed, or empty
    pub service: String,
    /// a deploy is running on the server right now (it can be cancelled)
    pub running: bool,
    /// one more deploy is waiting for the running one to end (see `deploy_queue`)
    pub queued: bool,
    pub env_pending: bool,
    pub interrupted: bool,
    /// the first deploy was confirmed by a person, or the site deployed before that was required
    pub trusted: bool,
    /// why the site's owner account is more powerful than a website account should be; empty when it is fine
    pub owner_warning: String,
    /// the last time the automatic check failed before changing anything (fetch, branch, local changes), and why
    pub poll_at: i64,
    pub poll_message: String,
    /// the finished releases kept on the server, newest first (empty unless the site uses releases)
    pub releases: Vec<ReleaseInfo>,
    /// what `current` points at: a release folder name, or a path when the code folder itself is still live
    pub live_release: String,
}

const READ_GIT: &str = r##"repo_sig() {
  S='cd "$1" && { git -c core.fsmonitor=false -c core.hooksPath=/dev/null status --porcelain --untracked-files=no 2>/dev/null; git -c core.fsmonitor=false -c core.hooksPath=/dev/null ls-files -m -z 2>/dev/null | xargs -0 sha256sum 2>/dev/null; } | sha256sum | cut -d" " -f1'
  if [ "$(id -u)" = 0 ]; then
    account=$(stat -c %U -- "$1") || return 1
    case "$account" in ""|-*|*[!a-zA-Z0-9_-]*) return 1 ;; esac
    [ "$(id -u "$account")" -gt 0 ] || return 1
    runuser -u "$account" -- sh -c "$S" sh "$1"
  else
    sh -c "$S" sh "$1"
  fi
}
repo_git() {
  if [ "$(id -u)" = 0 ]; then
    account=$(stat -c %U -- "$2") || return 1
    case "$account" in ""|-*|*[!a-zA-Z0-9_-]*) return 1 ;; esac
    [ "$(id -u "$account")" -gt 0 ] || return 1
    runuser -u "$account" -- git -c core.fsmonitor=false -c core.hooksPath=/dev/null "$@"
  else
    git -c core.fsmonitor=false -c core.hooksPath=/dev/null "$@"
  fi
}
"##;

const STATUS_SCRIPT: &str = r##"B=/var/lib/edgepane/deploy
for d in "$B"/*/; do
  [ -f "${d}spec.json" ] || continue
  id=$(basename "$d")
  echo "@@D|$id"
  json=$(cat "$d/spec.json") || continue
  echo "@@Q|$(printf '%s' "$json" | sha256sum | cut -d' ' -f1)"
  printf '@@J|%s\n' "$json"
  D=$(cat "${d}dir" 2>/dev/null)
  echo "@@L|$(cat "${d}last.status" 2>/dev/null)"
  tail -n 100 "${d}history.log" 2>/dev/null | while IFS= read -r l; do echo "@@H|$l"; done
  { [ -f "${d}trusted" ] || [ -e "${d}last.status" ]; } && echo "@@X|1"
  rp=$(cat "${d}runner.pid" 2>/dev/null)
  if [ -n "$rp" ] && tr '\0' ' ' < "/proc/$rp/cmdline" 2>/dev/null | grep -q 'run.sh'; then
    echo "@@N|1"
  elif [ -f "${d}inflight" ]; then
    echo "@@I|1"
  fi
  [ -f "${d}env.pending" ] && echo "@@E|1"
  qp=$(cat "${d}queued" 2>/dev/null)
  if [ -n "$qp" ] && tr '\0' ' ' < "/proc/$qp/cmdline" 2>/dev/null | grep -q 'run.sh'; then echo "@@Z|1"; fi
  [ -f "${d}poll.status" ] && echo "@@W|$(cat "${d}poll.status")"
  ow=$(stat -c %U "$d" 2>/dev/null)
  if [ -n "$ow" ]; then wp=$(owner_problem "$ow"); [ -n "$wp" ] && echo "@@O|$wp"; fi
  [ -f "${d}pinned" ] && echo "@@P|$(cat "${d}pinned")"
  [ -f "${d}bad.sha" ] && echo "@@B|$(cat "${d}bad.sha")"
  grep -q 'last.log-id' "${d}run.sh" 2>/dev/null && echo "@@R|1"
  [ -f "${d}verified" ] && echo "@@V|1"
  [ -f "${d}pause-until" ] && echo "@@T|$(cat "${d}pause-until")"
  [ -f "${d}checked" ] && echo "@@K|$(cat "${d}checked")"
  [ -f "/etc/cron.d/edgepane-deploy-$id" ] && echo "@@A|1"
  if [ -n "$D" ] && [ -d "$D" ]; then
    hd=$(repo_git -C "$D" rev-parse HEAD 2>/dev/null)
    dc=$(repo_git -C "$D" status --porcelain --untracked-files=no 2>/dev/null | wc -l | tr -d ' ')
    # files a deploy's own build rewrote (a lock file, committed output) are not local changes
    if [ "${dc:-0}" -gt 0 ] && [ -s "${d}wt.sig" ] && [ "$(cat "${d}wt.head" 2>/dev/null)" = "$hd" ] && [ "$(repo_sig "$D")" = "$(cat "${d}wt.sig")" ]; then dc=0; fi
    echo "@@G|$hd|$(repo_git -C "$D" rev-parse --abbrev-ref HEAD 2>/dev/null)|$dc|$(repo_git -C "$D" log -1 --format=%s 2>/dev/null | tr '|' ' ')"
  fi
  if [ -n "$D" ] && [ -d "${D%/}-releases" ]; then
    R="${D%/}-releases"
    cur=$(readlink "$R/current" 2>/dev/null)
    [ -n "$cur" ] && echo "@@C|$cur"
    ls -1 "$R" 2>/dev/null | while read -r r; do
      case "$r" in
        [0-9a-f]*-[0-9]*-[0-9]*)
          [ -f "$R/.done/$r" ] || continue
          c=0; [ "$r" = "$cur" ] && c=1
          echo "@@Y|$r|$(echo "$r" | cut -d- -f2)|$c" ;;
      esac
    done | sort -t'|' -k3,3nr
  fi
  u=$(cat "${d}unit" 2>/dev/null)
  [ -n "$u" ] && echo "@@U|$(systemctl is-active "$u" 2>/dev/null)"
done
exit 0
"##;

fn pipe_fields(s: &str, n: usize) -> Vec<&str> {
    s.splitn(n, '|').collect()
}

pub fn parse_status(out: &str) -> Vec<DeployInfo> {
    let mut v: Vec<DeployInfo> = Vec::new();
    for line in out.lines() {
        let Some(r) = line.strip_prefix("@@") else { continue };
        let Some((k, val)) = r.split_once('|') else { continue };
        if k == "D" {
            v.push(DeployInfo { id: val.trim().to_string(), ..Default::default() });
            continue;
        }
        let Some(cur) = v.last_mut() else { continue };
        match k {
            "Q" => cur.revision = val.trim().into(),
            "J" => cur.spec = serde_json::from_str::<DeploySpec>(val).ok().filter(|s| s.id == cur.id),
            "L" => {
                let f = pipe_fields(val, 5);
                if f.len() == 5 {
                    cur.last = Some(Run { at: f[0].parse().unwrap_or(0), result: f[1].into(), sha: f[2].into(), secs: f[3].parse().unwrap_or(0), message: f[4].trim().into() });
                }
            }
            "H" => {
                let f = pipe_fields(val, 7);
                if f.len() == 7 {
                    // the file is oldest first; put the newest first
                    let (at, key) = f[0].split_once(':').unwrap_or((f[0], ""));
                    cur.history.insert(0, HistoryRow { log_id: key.parse().ok(), at: at.parse().unwrap_or(0), result: f[1].into(), sha: f[2].into(), prev: f[3].into(), secs: f[4].parse().unwrap_or(0), trigger: f[5].into(), subject: f[6].trim().into() });
                }
            }
            "P" => cur.pinned = val.trim().into(),
            "B" => cur.bad = val.trim().into(),
            "R" => cur.runner_current = true,
            "V" => cur.verified = true,
            "X" => cur.trusted = true,
            "N" => cur.running = true,
            "Z" => cur.queued = true,
            "E" => cur.env_pending = true,
            "I" => cur.interrupted = true,
            "O" => cur.owner_warning = val.trim().into(),
            "W" => {
                let f = pipe_fields(val, 2);
                if f.len() == 2 {
                    cur.poll_at = f[0].trim().parse().unwrap_or(0);
                    cur.poll_message = f[1].trim().into();
                }
            }
            "T" => cur.pause_until = val.trim().parse().unwrap_or(0),
            "K" => cur.checked = val.trim().parse().unwrap_or(0),
            "A" => cur.auto = true,
            "G" => {
                let f = pipe_fields(val, 4);
                if f.len() == 4 {
                    cur.head = f[0].trim().into();
                    cur.branch = f[1].trim().into();
                    cur.dirty = f[2].trim().parse().unwrap_or(0);
                    cur.subject = f[3].trim().into();
                }
            }
            "U" => cur.service = val.trim().into(),
            "C" => cur.live_release = val.trim().into(),
            "Y" => {
                let f = pipe_fields(val, 3);
                if f.len() == 3 {
                    let id = f[0].trim();
                    cur.releases.push(ReleaseInfo { id: id.into(), sha: id.split('-').next().unwrap_or("").into(), at: f[1].trim().parse().unwrap_or(0), live: f[2].trim() == "1" });
                }
            }
            _ => {}
        }
    }
    v
}

// ---------------------------------------------------------------- inspecting a folder

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcInfo {
    pub pid: u32,
    pub cwd: String,
    pub cmd: String,
    /// systemd, pm2, docker or none
    pub supervisor: String,
    pub unit: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Inspect {
    pub error: String,
    /// the top of the Git repository, empty when the folder is not one
    pub top: String,
    /// the `origin` address, without any credentials in it
    pub remote: String,
    pub branch: String,
    pub head: String,
    pub dirty: u32,
    /// who owns the folder
    pub owner: String,
    pub detected: Option<Detected>,
    pub process: Option<ProcInfo>,
}

/// An `origin` address with any `user:password@` removed before it is shown or saved.
pub fn strip_credentials(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, String::new()));
            let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
            format!("{scheme}://{host}{path}")
        }
        None => url.to_string(),
    }
}

const INSPECT_PROC: &str = r##"PID=$(ss -ltnp 2>/dev/null | grep -E ':@PORT@[[:space:]]' | sed -n 's/.*pid=\([0-9]*\).*/\1/p' | head -n 1)
if [ -n "$PID" ]; then
  echo "@@PID|$PID"
  echo "@@CWD|$(readlink /proc/$PID/cwd 2>/dev/null)"
  echo "@@CMD|$(tr '\0' ' ' < /proc/$PID/cmdline 2>/dev/null | cut -c1-300)"
  echo "@@CG|$(tr '\n' ' ' < /proc/$PID/cgroup 2>/dev/null | cut -c1-400)"
  PP=$(ps -o ppid= -p "$PID" 2>/dev/null | tr -d ' ')
  echo "@@PARENT|$(ps -o args= -p "$PP" 2>/dev/null | cut -c1-160)"
fi
"##;

const INSPECT_REPO: &str = r##"[ -d "$R" ] || { echo '@@ERR|That folder does not exist.'; exit 0; }
G=repo_git
T=$($G -C "$R" rev-parse --show-toplevel 2>/dev/null)
BASE=${T:-$R}
echo "@@OWNER|$(stat -c %U "$BASE" 2>/dev/null)"
if [ -n "$T" ]; then
  echo "@@TOP|$T"
  echo "@@REMOTE|$($G -C "$T" remote get-url origin 2>/dev/null)"
  echo "@@BRANCH|$($G -C "$T" rev-parse --abbrev-ref HEAD 2>/dev/null)"
  echo "@@HEAD|$($G -C "$T" rev-parse HEAD 2>/dev/null)"
  echo "@@DIRTY|$($G -C "$T" status --porcelain --untracked-files=no 2>/dev/null | wc -l | tr -d ' ')"
fi
ls -1Ap "$BASE" 2>/dev/null | head -n 300 | tr '\n' '\t' | sed 's/^/@@NAMES|/'; echo
"##;

fn inspect_script(root: &str, port: Option<u16>, app_dir: &str, nonce: &str) -> String {
    let mut t = format!("R={}\n", sq(root));
    // the program on the port is reported first, so a wrong folder still tells where the code really is
    if let Some(p) = port {
        t += &INSPECT_PROC.replace("@PORT@", &p.to_string());
    }
    t += READ_GIT;
    t += INSPECT_REPO;
    // a site inside the repository: its files are read from that folder, and a missing one is reported
    if !app_dir.is_empty() {
        t += &format!("[ -d \"$BASE\"/{a} ] || {{ echo '@@ERR|That folder is not in the repository.'; exit 0; }}\nBASE=\"$BASE\"/{a}\n", a = sq(app_dir));
    }
    // file contents last, each between markers that carry a nonce the repository cannot guess
    for f in KEY_FILES {
        let q = sq(f);
        t += &format!("[ -f \"$BASE\"/{q} ] && {{ echo '@@F{nonce}|{f}'; head -c 20000 \"$BASE\"/{q}; echo; echo '@@E{nonce}'; }}\n");
    }
    t + "exit 0\n"
}

pub fn parse_inspect(out: &str, nonce: &str) -> Inspect {
    let mut i = Inspect::default();
    let mut names: Vec<String> = Vec::new();
    let mut files = std::collections::HashMap::new();
    let (mut cwd, mut cmd, mut cg, mut parent, mut pid) = (String::new(), String::new(), String::new(), String::new(), 0u32);
    let open = format!("@@F{nonce}|");
    let close = format!("@@E{nonce}");
    let mut lines = out.lines();
    let mut seen = std::collections::HashSet::new();
    while let Some(line) = lines.next() {
        if let Some(name) = line.strip_prefix(&open) {
            let mut body = String::new();
            for l in lines.by_ref() {
                if l == close {
                    break;
                }
                body.push_str(l);
                body.push('\n');
            }
            files.insert(name.to_string(), body);
            continue;
        }
        let Some(r) = line.strip_prefix("@@") else { continue };
        let Some((k, v)) = r.split_once('|') else { continue };
        // the first line of each kind is ours; later ones could come from a file name
        if !seen.insert(k.to_string()) {
            continue;
        }
        let v = v.trim();
        match k {
            "ERR" => i.error = v.into(),
            "OWNER" => i.owner = v.into(),
            "TOP" => i.top = v.into(),
            "REMOTE" => i.remote = strip_credentials(v),
            "BRANCH" => i.branch = v.into(),
            "HEAD" => i.head = v.into(),
            "DIRTY" => i.dirty = v.parse().unwrap_or(0),
            "PID" => pid = v.parse().unwrap_or(0),
            "CWD" => cwd = v.into(),
            "CMD" => cmd = v.into(),
            "CG" => cg = v.into(),
            "PARENT" => parent = v.into(),
            "NAMES" => names = line.split_once('|').map(|(_, n)| n.split('\t').filter(|x| !x.is_empty()).map(String::from).collect()).unwrap_or_default(),
            _ => {}
        }
    }
    if i.error.is_empty() {
        i.detected = Some(detect::detect(&Repo::new(names, files)));
    }
    if pid != 0 {
        let unit = cg.split('/').find_map(|p| p.split_whitespace().next().filter(|x| x.ends_with(".service")).map(str::to_string)).unwrap_or_default();
        let (supervisor, unit) = if parent.contains("PM2") {
            ("pm2", String::new())
        } else if cg.contains("docker") || cg.contains("containerd") {
            ("docker", String::new())
        } else if !unit.is_empty() {
            ("systemd", unit)
        } else {
            ("none", String::new())
        };
        i.process = Some(ProcInfo { pid, cwd, cmd, supervisor: supervisor.into(), unit });
    }
    i
}

// ---------------------------------------------------------------------- commands

pub(crate) fn audit(state: &AppState, id: &str, action: &str, target: &str, ok: bool, detail: &str) {
    store::audit_for(state, id, "user", "deploys", action, target, ok, detail, None);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeployInput {
    pub revision: Option<String>,
    pub spec: DeploySpec,
    /// the environment; absent keeps what is on the server
    #[serde(default)]
    pub env: Option<Vec<EnvVar>>,
}

/// Every deploy on this server, with its last result and what is checked out.
#[tauri::command]
pub async fn deploy_status(state: State<'_, AppState>, id: String) -> Res<Vec<DeployInfo>> {
    let c = conn(&state, &id)?;
    let out = c.run_ok(&format!("{READ_GIT}{OWNER_PROBLEM_SH}{STATUS_SCRIPT}"), false).await?;
    Ok(parse_status(&out))
}

/// Look at a folder (and the program listening on a port) without changing anything, and propose how to deploy it.
#[tauri::command]
pub async fn site_inspect(state: State<'_, AppState>, id: String, root: String, port: Option<u16>, app_dir: Option<String>) -> Res<Inspect> {
    if !valid_path(&root) {
        return Err("The folder has invalid characters".into());
    }
    let app_dir = deploy::check_subdir(app_dir.as_deref().unwrap_or(""))?;
    let c = conn(&state, &id)?;
    let nonce = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(1) ^ ((root.len() as u128) << 64));
    let out = c.run_ok(&inspect_script(&root, port, &app_dir, &nonce), false).await?;
    Ok(parse_inspect(&out, &nonce))
}

// Send scripts over stdin and record the actual outcome.
pub(crate) fn launch(app: AppHandle, id: String, job: String, c: std::sync::Arc<crate::ssh::Conn>, action: &str, target: &str, script: String, sudo: bool) {
    launch_with_cleanup(app, id, job, c, action, target, script, sudo, None);
}

/// `launch`, and `cleanup` (a root script) runs after it however it ended, even when the script never started.
#[allow(clippy::too_many_arguments)]
fn launch_with_cleanup(app: AppHandle, id: String, job: String, c: std::sync::Arc<crate::ssh::Conn>, action: &str, target: &str, script: String, sudo: bool, cleanup: Option<String>) {
    let action = action.to_owned();
    let target = target.to_owned();
    tokio::spawn(async move {
        let (code, error) = c.stream_input(&app, &job, "sh -s", sudo, Some(script.into_bytes())).await;
        if let Some(cleanup) = cleanup {
            let _ = c.run(&cleanup, true, None).await;
        }
        audit(&app.state::<AppState>(), &id, &action, &target, code == 0, &format!("exit {code}"));
        let _ = app.emit("job-done", serde_json::json!({ "job": job, "code": code, "error": error }));
    });
}

/// Install or change the deploy for a site: the files, the service and its permission, and the poller.
#[tauri::command]
pub async fn deploy_save(app: AppHandle, state: State<'_, AppState>, id: String, job: String, input: DeployInput) -> Res<()> {
    let spec = check_spec(input.spec)?;
    let env = input.env.map(|e| check_env(e, spec.port)).transpose()?;
    let c = conn(&state, &id)?;
    if has_embedded_credentials(&spec.repo) {
        return Err("Use a connected account instead of embedding credentials in the repository address.".into());
    }
    let guard = match input.revision {
        Some(hash) if hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()) => format!(
            "old=$(cat \"$ST/spec.json\") || exit 1\n[ \"$(printf '%s' \"$old\" | sha256sum | cut -d' ' -f1)\" = {} ] || {{ echo 'Settings changed. Reload and compare before saving.'; exit 1; }}\n", sq(&hash)),
        Some(_) => return Err("Could not verify the settings revision. Refresh and check sha256sum on the server.".into()),
        None => "[ ! -e \"$ST/spec.json\" ] || { echo 'A project with this name already exists. Refresh the list.'; exit 1; }\n".into(),
    };
    let script = guarded_install(&spec, env.as_deref(), &guard);
    launch(app, id, job, c, "Save deployment", &spec.id, script, true);
    Ok(())
}

/// Verify the actual owner of the state directory before switching identity.
pub(crate) async fn verify_owner(c: &crate::ssh::Conn, site: &str, owner: &str) -> Res<()> {
    if !valid_site_id(site) || !valid_user(owner) || owner == "root" {
        return Err("A non-root website account is required.".into());
    }
    let st = sq(&state_dir(site));
    let user = sq(owner);
    c.run_ok(&format!("u=$(id -u {user}) && [ \"$u\" -gt 0 ] && [ ! -L {st} ] && [ \"$(stat -c %u {st})\" = \"$u\" ] || {{ echo 'Website account changed. Refresh and check ownership.' >&2; exit 1; }}"), false).await?;
    Ok(())
}

/// The error text of a first deploy that nobody has confirmed (see `deploy_trust`).
pub const NOT_TRUSTED: &str = "NOT_TRUSTED";

/// Shell: succeeds when the site may run code from its repository by hand: a person confirmed it (`trusted`), or it
/// has deployed before (`last.status`), so existing installs keep working. Exit 4 otherwise.
fn trust_gate_script(site: &str) -> String {
    let st = state_dir(site);
    format!("[ -f {} ] || [ -e {} ] || exit 4", sq(&format!("{st}/trusted")), sq(&format!("{st}/last.status")))
}

#[allow(clippy::too_many_arguments)]
async fn run_mode(app: AppHandle, state: &State<'_, AppState>, id: String, job: String, site: String, owner: String, args: &str, action: &str, needs_trust: bool) -> Res<()> {
    if !valid_site_id(&site) {
        return Err("Invalid site name".into());
    }
    if owner == "root" || !valid_user(&owner) {
        return Err("Invalid account name".into());
    }
    let c = conn(state, &id)?;
    verify_owner(&c, &site, &owner).await?;
    let m = me(&id, &c).await?;
    if needs_trust {
        let (gate, sudo) = as_user(&m.user, &owner, &trust_gate_script(&site));
        let o = c.run(&gate, sudo, None).await?;
        match o.code {
            Some(0) => {}
            Some(4) => return Err(NOT_TRUSTED.into()),
            _ => return Err(if o.stderr.trim().is_empty() { "Could not check the deployment.".into() } else { o.stderr.trim().to_string() }),
        }
    }
    let script = format!("{}/run.sh {args}", sq(&state_dir(&site)));
    let (full, sudo) = as_user(&m.user, &owner, &script);
    launch(app, id, job, c, action, &site, full, sudo);
    Ok(())
}

#[tauri::command]
pub async fn deploy_pause(state: State<'_, AppState>, id: String, site: String, owner: String, minutes: u32) -> Res<()> {
    if !matches!(minutes, 0 | 60 | 1440) { return Err("Invalid pause duration".into()); }
    let c = conn(&state, &id)?;
    verify_owner(&c, &site, &owner).await?;
    let m = me(&id, &c).await?;
    let file = sq(&format!("{}/pause-until", state_dir(&site)));
    let command = format!("grep -q pause-until {} || {{ echo 'Update the deployment runner in Settings first.' >&2; exit 1; }}; echo $(( $(date +%s) + {} )) > {file}", sq(&format!("{}/run.sh", state_dir(&site))), minutes * 60);
    let (full, sudo) = as_user(&m.user, &owner, &command);
    c.run_ok(&full, sudo).await?;
    audit(&state, &id, "Change automatic deployment pause", &site, true, &format!("{minutes} minutes"));
    Ok(())
}

/// Deploy now: fetch, fast-forward, build, restart, check, and go back if it fails.
#[tauri::command]
pub async fn deploy_run(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String) -> Res<()> {
    run_mode(app, &state, id, job, site, owner, "run", "Started a deploy", true).await
}

/// Confirm that this site's repository may run code on the server. The first deploy of a site is refused with
/// `NOT_TRUSTED` until this has been called (sites that deployed before are not affected).
#[tauri::command]
pub async fn deploy_trust(state: State<'_, AppState>, id: String, site: String, owner: String) -> Res<()> {
    if !valid_site_id(&site) || !valid_user(&owner) || owner == "root" {
        return Err("Invalid site name".into());
    }
    let c = conn(&state, &id)?;
    verify_owner(&c, &site, &owner).await?;
    let m = me(&id, &c).await?;
    let (full, sudo) = as_user(&m.user, &owner, &format!("touch {}", sq(&format!("{}/trusted", state_dir(&site)))));
    c.run_ok(&full, sudo).await?;
    audit(&state, &id, "Allowed a site to deploy code from its repository", &site, true, "");
    Ok(())
}

/// The runner on the server stops a running deploy as a failed build (it goes back to the version that was running).
#[tauri::command]
pub async fn deploy_cancel(state: State<'_, AppState>, id: String, site: String, owner: String) -> Res<String> {
    if !valid_site_id(&site) || !valid_user(&owner) || owner == "root" {
        return Err("Invalid site name".into());
    }
    let c = conn(&state, &id)?;
    verify_owner(&c, &site, &owner).await?;
    let m = me(&id, &c).await?;
    let st = state_dir(&site);
    let script = format!("grep -q EDGEPANE_RUNNER=2 {run} 2>/dev/null || {{ echo 'Update the deployment runner in Settings to stop a deploy.' >&2; exit 1; }}\n{run} cancel", run = sq(&format!("{st}/run.sh")));
    let (full, sudo) = as_user(&m.user, &owner, &script);
    let out = c.run_ok(&full, sudo).await?;
    audit(&state, &id, "Stopped a deploy", &site, true, "");
    Ok(out)
}

/// Show the output of the deploy that is running now (after the window that started it was closed).
#[tauri::command]
pub async fn deploy_follow(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String) -> Res<()> {
    run_mode(app, &state, id, job, site, owner, "follow", "Followed a deploy", false).await
}

/// Deploy now, or when the running deploy ends: when one is running, exactly one more waits for it (a second request is
/// merged with the first, so requests never pile up). Needs a runner that knows `queue`.
#[tauri::command]
pub async fn deploy_queue(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String) -> Res<()> {
    run_mode(app, &state, id, job, site, owner, "queue", "Queued a deploy", true).await
}

/// Put an earlier commit back, and pause auto-deploy until the next deploy by hand.
#[tauri::command]
pub async fn deploy_rollback(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String, sha: String) -> Res<()> {
    if !valid_sha(&sha) {
        return Err("Choose a commit to roll back to".into());
    }
    run_mode(app, &state, id, job, site, owner, &format!("rollback {}", sq(&sha)), "Rolled a deploy back", false).await
}

/// Restart the app without deploying.
#[tauri::command]
pub async fn deploy_restart(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String) -> Res<()> {
    run_mode(app, &state, id, job, site, owner, "restart", "Restarted a deployed app", false).await
}

/// Run one stage now, on the current checkout.
#[tauri::command]
pub async fn deploy_stage(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String, stage: String) -> Res<()> {
    if !STAGES.contains(&stage.as_str()) {
        return Err("Unknown stage".into());
    }
    run_mode(app, &state, id, job, site, owner, &format!("stage {}", sq(&stage)), "Ran a deploy stage", true).await
}

/// Run a one-off command in the site's folder, with its environment.
#[tauri::command]
pub async fn deploy_command(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String, command: String) -> Res<()> {
    let text = clean_script("command", &command, 4096)?;
    if text.trim().is_empty() {
        return Err("Enter a command".into());
    }
    run_mode(app, &state, id, job, site, owner, &format!("cmd {}", sq(&b64(&text))), "Ran a command on a site", false).await
}

/// The environment the app runs with.
#[tauri::command]
pub async fn deploy_env_get(state: State<'_, AppState>, id: String, site: String, owner: String) -> Res<Vec<EnvVar>> {
    if !valid_site_id(&site) || !valid_user(&owner) {
        return Err("Invalid site name".into());
    }
    let c = conn(&state, &id)?;
    verify_owner(&c, &site, &owner).await?;
    let m = me(&id, &c).await?;
    let (full, sudo) = as_user(&m.user, &owner, &format!("cat -- {}", sq(&format!("{}/env", state_dir(&site)))));
    let raw = c.run_ok(&full, sudo).await?;
    let vars = parse_env_file(&raw);
    if env_file(&vars) != raw { return Err("Environment file changed format. Review it before editing.".into()); }
    check_env(vars, None)
}

/// The output of the last deploy that finished with a result (the end of it, up to 80 KB).
#[tauri::command]
pub async fn deploy_log(state: State<'_, AppState>, id: String, site: String, owner: String, at: Option<u64>) -> Res<String> {
    if !valid_site_id(&site) || !valid_user(&owner) {
        return Err("Invalid site name".into());
    }
    let c = conn(&state, &id)?;
    verify_owner(&c, &site, &owner).await?;
    let m = me(&id, &c).await?;
    let file = at.map(|stamp| format!("output-{stamp}.log")).unwrap_or_else(|| "last.log".into());
    let path = sq(&format!("{}/{file}", state_dir(&site)));
    let (full, sudo) = as_user(&m.user, &owner, &format!("tail -c 262144 {path} 2>/dev/null || {{ echo 'No retained log for this deployment.' >&2; exit 1; }}"));
    c.run_ok(&full, sudo).await
}

/// Replace the environment and restart the app so it picks the change up.
#[tauri::command]
pub async fn deploy_env_set(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String, port: Option<u16>, env: Vec<EnvVar>, expected: Vec<EnvVar>) -> Res<()> {
    if !valid_site_id(&site) || !valid_user(&owner) {
        return Err("Invalid site name".into());
    }
    let env = check_env(env, port)?;
    let c = conn(&state, &id)?;
    verify_owner(&c, &site, &owner).await?;
    let st = state_dir(&site);
    // The old variables are kept next to the new ones with a marker. If this script is killed before it finishes, the
    // runner puts them back at its next start (a trap alone cannot run when the process is killed outright).
    let script = format!(r#"set -eu
umask 077
cd {}
command -v flock >/dev/null || exit 1
exec 7<.
flock -n 7 || exit 1
exec 8>env.lock
flock -n 8 || exit 1
grep -q 'last.log-id' run.sh || {{ echo 'Update the deployment runner in Settings first.'; exit 1; }}
printf '%s' {} | base64 -d | cmp -s - env || {{ echo 'Environment changed since loading. Reload and compare your changes.'; exit 1; }}
export EDGEPANE_ENV_CHANGE=1
tmp=$(mktemp -d ./change.XXXXXXXX)
printf '%s' {} | base64 -d > "$tmp/new"
printf '%s' {} | base64 -d > "$tmp/new.sh"
cp env env.prev && cp env.sh env.sh.prev && : > env.pending
cleanup() {{ rm -f "$tmp/new" "$tmp/new.sh"; rmdir "$tmp" 2>/dev/null || true; }}
restore() {{
  trap - EXIT INT TERM HUP
  mv -f env.prev env
  mv -f env.sh.prev env.sh
  rm -f env.pending
  echo 'Activation failed. Previous variables restored.'
  ./run.sh restart || echo 'Recovery restart failed. Check Runtime immediately.'
  cleanup
  exit 1
}}
trap restore EXIT INT TERM HUP
mv -f "$tmp/new" env
mv -f "$tmp/new.sh" env.sh
./run.sh restart
trap - EXIT INT TERM HUP
rm -f env.prev env.sh.prev env.pending
cleanup
echo 'Environment saved.' "#, sq(&st), sq(&b64(&env_file(&expected))), sq(&b64(&env_file(&env))), sq(&b64(&env_sh(&env))));
    let m = me(&id, &c).await?;
    let sudo = m.user != owner;
    let script = if sudo {
        format!("su -s /bin/sh -c 'sh -s' {} <<'EP_ENV_SCRIPT'\n{script}\nEP_ENV_SCRIPT\n", sq(&owner))
    } else { script };
    launch(app, id, job, c, "Update environment", &site, script, sudo);
    Ok(())
}

/// Clone as the deployment account and publish the completed checkout into the empty destination.
/// `cred` is a credential file on the server (see `cred_file_script`): it is used for this clone and removed after, also
/// when the script is stopped. `create_account` makes the (isolated) account here and removes it again if the clone
/// fails, so a retry does not leave one account behind per attempt.
pub fn clone_script(repo: &str, branch: &str, dir: &str, owner: &str, cred: Option<&str>, create_account: bool) -> String {
    let b = if branch.is_empty() { String::new() } else { format!("-b {} ", sq(branch)) };
    let helper = cred.map(|p| format!("-c credential.helper= -c {} ", sq(&format!("credential.helper=store --file={p}")))).unwrap_or_default();
    let git = format!("GIT_TERMINAL_PROMPT=0 git {helper}clone {b}-- {} \"$1\"", sq(repo));
    let account = if create_account {
        r#"command -v git >/dev/null || { echo "Install Git before setup." >&2; exit 1; }
if [ -L "$D" ] || { [ -e "$D" ] && { [ ! -d "$D" ] || [ -n "$(ls -A "$D")" ]; }; }; then echo "Choose an empty project folder." >&2; exit 1; fi
if id "$O" >/dev/null 2>&1; then echo "Account already exists. Reopen the setup to generate another." >&2; exit 1; fi
useradd --system --create-home --user-group --shell /usr/sbin/nologin "$O"
CREATED=1
"#
        .to_string()
    } else {
        format!("id -u \"$O\" >/dev/null 2>&1 || {{ echo 'There is no account named '\"$O\"; exit 1; }}\n{OWNER_PROBLEM_SH}why=$(owner_problem \"$O\"); [ -z \"$why\" ] || {{ echo \"$why\"; exit 1; }}\n")
    };
    format!(
        "D={d}
O={o}
CRED={cred}
CREATED=\"\"
STAGE=\"\"
PUBLISHING=0
cleanup() {{
  rc=$?
  trap - EXIT
  # If the rename finished just before a signal, keep the account that owns the published checkout.
  if [ \"$PUBLISHING\" = 1 ] && [ ! -d \"$STAGE/checkout\" ]; then CREATED=\"\"; fi
  if [ -n \"$STAGE\" ]; then rm -rf -- \"$STAGE\"; fi
  if [ -n \"$CRED\" ]; then rm -f -- \"$CRED\"; fi
  if [ \"$rc\" -ne 0 ] && [ -n \"$CREATED\" ]; then
    if userdel -r \"$O\" >/dev/null 2>&1; then echo \"The new account $O was removed again.\"
    else echo \"The new account $O could not be removed. Check it before retrying.\" >&2; fi
  fi
  exit \"$rc\"
}}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM PIPE
set -e
{account}if [ -n \"$CRED\" ]; then chown \"$O\" \"$CRED\"; fi
if [ -d \"$D/.git\" ]; then echo 'The folder already holds a repository. Select that folder to adopt it instead.'; exit 1; fi
if [ -L \"$D\" ] || {{ [ -e \"$D\" ] && {{ [ ! -d \"$D\" ] || [ -n \"$(ls -A \"$D\")\" ]; }}; }}; then
  echo 'The folder is not empty, so nothing was cloned into it.'; exit 1
fi
D=${{D%/}}
P=$(dirname -- \"$D\")
mkdir -p -- \"$P\"
STAGE=$(mktemp -d \"$P/.edgepane-clone.XXXXXXXX\")
chmod 711 \"$STAGE\"
mkdir -- \"$STAGE/checkout\"
if [ -d \"$D\" ]; then chmod --reference=\"$D\" \"$STAGE/checkout\"; fi
chown -- \"$O\" \"$STAGE/checkout\"
echo 'Cloning...'
{su}
PUBLISHING=1
# Source and destination share a parent filesystem. A nonempty destination is never replaced.
mv -T -- \"$STAGE/checkout\" \"$D\"
echo 'Done.'
",
        d = sq(dir),
        o = sq(owner),
        cred = sq(cred.unwrap_or("")),
        su = deploy::with_script(&format!("cd / && runuser -u {} -- sh -s -- \"$STAGE/checkout\"", sq(owner)), &git),
    )
}

/// Makes the temporary credential file for a clone (root-owned; the clone script gives it to the cloning account).
/// The credential line and a completion marker arrive on stdin. An interrupted upload leaves no file.
fn cred_file_script() -> &'static str {
    r#"set -eu
umask 077
IFS= read -r credential
IFS= read -r marker
[ "$marker" = 'EDGEPANE_CREDENTIAL_COMPLETE' ] || exit 1
T=$(mktemp /tmp/edgepane-cred.XXXXXX)
trap 'rm -f -- "$T"' EXIT
trap 'exit 1' HUP INT TERM PIPE
printf '%s\n' "$credential" > "$T"
printf '%s\n' "$T"
trap - EXIT HUP INT TERM PIPE
"#
}

/// `account` is a connected GitHub account: its token is used for this clone only (a temporary file the server
/// makes and removes), and the repository must be on GitHub.
#[tauri::command]
pub async fn deploy_clone(app: AppHandle, state: State<'_, AppState>, id: String, job: String, repo: String, branch: String, dir: String, owner: String, account: Option<String>, isolated: Option<bool>) -> Res<()> {
    let repo = repo.trim().to_string();
    if repo.is_empty() {
        return Err("Enter the repository address".into());
    }
    deploy::check_repo(&repo)?;
    if has_embedded_credentials(&repo) {
        return Err("Remove embedded credentials and choose a connected account.".into());
    }
    let branch = branch.trim().to_string();
    deploy::check_branch(&branch)?;
    if !valid_path(&dir) || dir == "/" {
        return Err("The folder has invalid characters".into());
    }
    if owner == "root" || !valid_user(&owner) {
        return Err("Invalid account name".into());
    }
    let account = account.filter(|a| !a.is_empty());
    if account.is_some() && crate::gitprovider::repo_from_url(&repo).is_none() {
        return Err("A connected GitHub account can only be used with a repository on github.com.".into());
    }
    let c = conn(&state, &id)?;
    let credential = account.as_ref().map(|a| {
        crate::gitprovider::cred_line(&crate::gitprovider::token_for(&state, a)?)
    }).transpose()?;
    let isolated = isolated.unwrap_or(false);
    if isolated && (!owner.starts_with("ep-") || owner.len() > 32 || !owner.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')) {
        return Err("Invalid isolated account".into());
    }
    let cred = match credential {
        Some(line) => {
            let input = format!("{line}EDGEPANE_CREDENTIAL_COMPLETE\n");
            let o = c.run(cred_file_script(), true, Some(input.into_bytes())).await?;
            match (o.code, crate::gitprovider::temp_cred_path(&o.stdout)) {
                (Some(0), Some(p)) => Some(p),
                _ => return Err(if o.stderr.trim().is_empty() { "The server could not store the sign-in for this download.".into() } else { o.stderr.trim().to_string() }),
            }
        }
        None => None,
    };
    let script = clone_script(&repo, &branch, &dir, &owner, cred.as_deref(), isolated);
    // the credential file is removed from here too, in case the script never ran
    let cleanup = cred.as_ref().map(|p| format!("rm -f {}", sq(p)));
    launch_with_cleanup(app, id, job, c, "Clone repository", &dir, script, true, cleanup);
    Ok(())
}

/// Remove the deploy setup. The code and the web server config stay. `remove_account` also deletes the owner when
/// EdgePane made it and no other site uses it.
#[tauri::command]
pub async fn deploy_remove(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, remove_account: Option<bool>) -> Res<()> {
    let script = remove_script_with(&site, remove_account.unwrap_or(false))?;
    let c = conn(&state, &id)?;
    launch(app, id.clone(), job, c, "Remove deployment", &site, script, true);
    // the saved token lives in the state directory this removes, so the local record of who holds a copy goes too
    let _ = crate::gitprovider::drop_site_holders(&state.store.root(), &id, &site);
    Ok(())
}

#[cfg(test)]
#[path = "../../scripts/acceptance/emit-scripts.rs.inc"]
mod acceptance_fixture;

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> DeploySpec {
        DeploySpec {
            id: "shop".into(),
            dir: "/var/www/shop".into(),
            owner: "deploy".into(),
            repo: "https://github.com/a/b.git".into(),
            branch: "main".into(),
            language: "node".into(),
            framework: "Next.js".into(),
            runtime: "node".into(),
            version: "20".into(),
            serve: "process".into(),
            supervisor: "systemd".into(),
            port: Some(3000),
            steps: Steps { install: "npm ci".into(), build: "npm run build".into(), start: "exec npm start".into(), ..Default::default() },
            auto_deploy: true,
            ..Default::default()
        }
    }

    fn sh_ok(label: &str, script: &str) {
        let Ok(probe) = std::process::Command::new("sh").arg("-c").arg("true").output() else { return };
        if !probe.status.success() {
            return;
        }
        let mut child = std::process::Command::new("sh").arg("-n").stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{label} does not parse: {}\n{script}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn a_good_spec_is_accepted_and_tidied() {
        let s = check_spec(DeploySpec { steps: Steps { build: "make\r\nmake test\r\n".into(), ..spec().steps }, health_url: " https://example.com/up ".into(), ..spec() }).unwrap();
        assert_eq!(s.steps.build, "make\nmake test");
        assert_eq!(s.health_url, "https://example.com/up");
        // a non-process site has no supervisor
        let st = check_spec(DeploySpec { serve: "static".into(), ..spec() }).unwrap();
        assert_eq!((st.supervisor.as_str(), st.unit.as_str()), ("none", ""));
        // PM2 defaults its name to the site
        let p = check_spec(DeploySpec { supervisor: "pm2".into(), ..spec() }).unwrap();
        assert_eq!(p.pm2_name, "shop");
    }

    #[test]
    fn bad_specs_are_refused() {
        let bad: Vec<DeploySpec> = vec![
            DeploySpec { id: "a b".into(), ..spec() },
            DeploySpec { id: "".into(), ..spec() },
            DeploySpec { id: "../x".into(), ..spec() },
            DeploySpec { dir: "var/www".into(), ..spec() },
            DeploySpec { dir: "/".into(), ..spec() },
            DeploySpec { dir: "/var/../etc".into(), ..spec() },
            DeploySpec { owner: "a;b".into(), ..spec() },
            DeploySpec { repo: "file:///etc".into(), ..spec() },
            DeploySpec { branch: "--upload-pack=x".into(), ..spec() },
            DeploySpec { serve: "lambda".into(), ..spec() },
            DeploySpec { supervisor: "runit".into(), ..spec() },
            DeploySpec { port: None, ..spec() },
            DeploySpec { port: Some(0), serve: "static".into(), ..spec() },
            DeploySpec { runtime: "perl".into(), ..spec() },
            DeploySpec { version: "20; rm".into(), ..spec() },
            DeploySpec { publish_dir: "../x".into(), ..spec() },
            DeploySpec { app_dir: "../x".into(), ..spec() },
            DeploySpec { app_dir: "a b".into(), ..spec() },
            DeploySpec { health_url: "ftp://x".into(), ..spec() },
            DeploySpec { health_url: "https://x/'$(id)'".into(), ..spec() },
            DeploySpec { unit: "../x.service".into(), ..spec() },
            DeploySpec { steps: Steps { build: "a\0b".into(), ..spec().steps }, ..spec() },
            DeploySpec { steps: Steps { build: "x".repeat(MAX_STAGE + 1), ..spec().steps }, ..spec() },
            DeploySpec { steps: Steps { build: "x".repeat(MAX_STAGE), install: "y".repeat(MAX_STAGE), start: "z".into(), ..spec().steps }, ..spec() },
            DeploySpec { interval_min: 0, ..spec() },
            DeploySpec { interval_min: 90, ..spec() },
            DeploySpec { interval_min: 7, ..spec() },
            DeploySpec { interval_min: 45, ..spec() },
            DeploySpec { interval_min: 300, ..spec() },
            DeploySpec { repo: "https://tok@github.com/a/b.git".into(), ..spec() },
            DeploySpec { repo: "http://u:p@host/a/b.git".into(), ..spec() },
            DeploySpec { repo: "ssh://u:p@host/a/b.git".into(), ..spec() },
            DeploySpec { owner: "daemon".into(), ..spec() },
            DeploySpec { health_url: "https://u:p@example.com/up".into(), ..spec() },
            DeploySpec { health_url: "https://example.com/{a,b}".into(), ..spec() },
            DeploySpec { health_url: "https://example.com/[1-9]".into(), ..spec() },
            DeploySpec { health_status: 42, ..spec() },
        ];
        for (i, s) in bad.into_iter().enumerate() {
            assert!(check_spec(s).is_err(), "case {i} was accepted");
        }
    }

    #[test]
    fn environment_is_checked_and_gets_the_port() {
        let e = check_env(vec![EnvVar { name: "A".into(), value: "it's \"x\" $y".into() }], Some(3000)).unwrap();
        assert_eq!(e.last().map(|x| (x.name.as_str(), x.value.as_str())), Some(("PORT", "3000")));
        let own = check_env(vec![EnvVar { name: "PORT".into(), value: "4000".into() }], Some(3000)).unwrap();
        assert_eq!(own.len(), 1);
        for bad in [vec![EnvVar { name: "A B".into(), value: "x".into() }], vec![EnvVar { name: "A".into(), value: "x\ny".into() }], vec![EnvVar { name: "A".into(), value: "1".into() }, EnvVar { name: "A".into(), value: "2".into() }]] {
            assert!(check_env(bad, None).is_err());
        }
        // both file formats keep a hostile value inert
        let hostile = [EnvVar { name: "S".into(), value: "a'; rm -rf /; echo '".into() }];
        assert_eq!(env_file(&hostile), "S=a'; rm -rf /; echo '\n");
        assert_eq!(env_sh(&hostile), "export S='a'\\''; rm -rf /; echo '\\'''\n");
        assert_eq!(parse_env_file(&env_file(&hostile)), hostile.to_vec());
    }

    #[test]
    fn markers_are_filled_in_one_pass() {
        let t = fill("A=@X@ B=@Y@ C=@PM2@ \"$@\" @lower@ @NOPE@ end@", &[("X", "@Y@".into()), ("Y", "2".into()), ("PM2", "shop".into())]);
        assert_eq!(t, "A=@Y@ B=2 C=shop \"$@\" @lower@ @NOPE@ end@");
    }

    #[test]
    fn the_deploy_script_does_the_steps_in_order_and_goes_back_on_failure() {
        let t = run_script(&spec());
        assert!(t.contains("ST='/var/lib/edgepane/deploy/shop'") && t.contains("D='/var/www/shop'") && t.contains("BR='main'") && t.contains("RT='node@20'"));
        assert!(t.contains("STAGES='before_install install build release'") && t.contains("UNIT='edgepane-shop.service'"));
        let at = |needle: &str| t.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        // the one in the main flow is the last: the release helpers above it only move the code folder after a good deploy
        let merge = t.rfind("git merge --ff-only").unwrap();
        assert!(at("fetch_remote ||") < merge && merge < t.rfind("if build_and_start; then").unwrap());
        assert!(t.contains("tmo 180 git") && t.contains("http.lowSpeedTime=30"), "a stalled fetch ends");
        assert!(t.contains("trap 'on_signal TERM' TERM") && t.contains("setsid sh"), "the deploy is detached and a stop is a failed build");
        assert!(t.contains("git reset --keep \"$PREV\""), "going back never discards local work");
        assert!(!t.contains("reset --hard") && !t.contains("git clean"));
        assert!(t.contains("sudo -n systemctl restart \"$UNIT\""), "the owner restarts the service through one narrow permission");
        assert!(t.contains("flock -n 9"));
        assert!(t.contains("[ -f \"$ST/pinned\" ] && { say \"Auto-deploy is paused"), "auto-deploy does not redeploy a commit you rolled back from");
        assert!(t.contains("bad.sha"), "a commit that failed is not retried by the poller");
        assert!(t.contains("GIT_TERMINAL_PROMPT=0") && t.contains("credential.helper=store --file="));
        // a container is brought up as a stage; a service is not
        let c = run_script(&DeploySpec { serve: "container".into(), supervisor: "none".into(), ..spec() });
        assert!(c.contains("STAGES='before_install install build release start'"));
    }

    #[test]
    fn values_in_the_scripts_cannot_break_out() {
        let s = DeploySpec { branch: "feat/x'$(id)".into(), ..spec() };
        // validation refuses it first; the builders quote anyway
        assert!(check_spec(s.clone()).is_err());
        let t = run_script(&s);
        assert!(t.contains("BR='feat/x'\\''$(id)'"));
    }

    #[test]
    fn the_service_and_its_permission() {
        let u = unit_text(&spec());
        assert!(u.contains("User=deploy\n") && u.contains("WorkingDirectory=/var/www/shop\n") && u.contains("ExecStart=/bin/sh /var/lib/edgepane/deploy/shop/start.sh\n") && u.contains("Restart=on-failure"));
        let i = install_script(&spec(), None);
        assert!(i.contains("/etc/systemd/system/edgepane-shop.service") && i.contains("systemctl enable"));
        assert!(i.contains("NOPASSWD: %s restart %s, %s is-active %s") && i.contains("visudo -cf"));
        assert!(i.contains("/etc/sudoers.d/edgepane-shop"));
        // root needs no permission, an adopted service is not rewritten
        let root = install_script(&DeploySpec { owner: "root".into(), ..spec() }, None);
        assert!(!root.contains("visudo"));
        let adopted = install_script(&DeploySpec { unit: "myapp.service".into(), ..spec() }, None);
        assert!(!adopted.contains("/etc/systemd/system/") && adopted.contains("myapp.service") && adopted.contains("visudo"));
        // no service for a static site, and its stale permission is removed
        let st = install_script(&DeploySpec { serve: "static".into(), supervisor: "none".into(), ..spec() }, None);
        assert!(st.contains("rm -f '/etc/sudoers.d/edgepane-shop'") && !st.contains("daemon-reload"));
    }

    #[test]
    fn saving_the_spec_keeps_the_environment_unless_given() {
        let keep = install_script(&spec(), None);
        assert!(keep.contains("[ -f \"$ST/env\" ] || w env 600 ''"));
        let set = install_script(&spec(), Some(&[EnvVar { name: "A".into(), value: "1".into() }]));
        assert!(set.contains("w env 600 ") && !set.contains("[ -f \"$ST/env\" ] ||"));
    }

    #[test]
    fn the_poller_only_exists_when_auto_deploy_is_on() {
        assert!(install_script(&spec(), None).contains("/etc/cron.d/edgepane-deploy-shop"));
        let off = install_script(&DeploySpec { auto_deploy: false, ..spec() }, None);
        assert!(off.contains("rm -f '/etc/cron.d/edgepane-deploy-shop'") && !off.contains("run.sh auto") && !off.contains("base64 -d > '/etc/cron.d"));
        assert!(cron_text(&spec()).contains("*/5 * * * * deploy /bin/sh /var/lib/edgepane/deploy/shop/run.sh auto"));
        assert!(cron_text(&DeploySpec { interval_min: 120, ..spec() }).contains("0 */2 * * * deploy"));
        assert!(cron_text(&DeploySpec { interval_min: 1440, ..spec() }).contains("0 0 * * * deploy"));
    }

    #[test]
    fn removing_a_deploy_leaves_the_site() {
        let r = remove_script("shop").unwrap();
        assert!(r.contains("rm -rf '/var/lib/edgepane/deploy/shop'") && r.contains("The site itself was not changed"));
        assert!(!r.contains("/var/www"), "the code is never touched");
        assert!(remove_script("../etc").is_err());
    }

    #[test]
    fn status_is_read_back() {
        let json = serde_json::to_string(&spec()).unwrap();
        let out = format!(
            "@@D|shop\n@@J|{json}\n@@L|1700000100|ok|abc1234|42|Deployed\n@@H|1700000000|fail|def|abc|10|auto|Add cart\n@@H|1700000100|ok|abc1234|def|42|run|Fix cart | and more\n@@P|abc1234\n@@K|1700000200\n@@A|1\n@@G|abc1234|main|2|Fix cart\n@@U|active\n@@D|blog\n@@J|not json\n"
        );
        let v = parse_status(&out);
        assert_eq!(v.len(), 2);
        let s = &v[0];
        assert_eq!((s.id.as_str(), s.spec.as_ref().map(|x| x.framework.as_str()), s.auto, s.service.as_str()), ("shop", Some("Next.js"), true, "active"));
        assert_eq!(s.last, Some(Run { at: 1700000100, result: "ok".into(), sha: "abc1234".into(), secs: 42, message: "Deployed".into() }));
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.history[0].subject, "Fix cart | and more", "newest first, and the subject keeps its text");
        assert_eq!((s.head.as_str(), s.branch.as_str(), s.dirty, s.pinned.as_str(), s.checked), ("abc1234", "main", 2, "abc1234", 1700000200));
        assert!(v[1].spec.is_none());
    }

    #[test]
    fn credentials_are_never_shown() {
        assert_eq!(strip_credentials("https://user:secret@github.com/a/b.git"), "https://github.com/a/b.git");
        assert_eq!(strip_credentials("https://x-access-token:ghp_1@github.com/a/b"), "https://github.com/a/b");
        assert_eq!(strip_credentials("git@github.com:a/b.git"), "git@github.com:a/b.git");
        assert_eq!(strip_credentials("https://github.com/a/b.git"), "https://github.com/a/b.git");
    }

    #[test]
    fn inspecting_a_folder_ignores_lines_a_repository_could_forge() {
        let n = "abc123";
        let out = format!(
            "@@OWNER|deploy\n@@TOP|/var/www/shop\n@@REMOTE|https://tok:en@github.com/a/b.git\n@@BRANCH|main\n@@HEAD|abc\n@@DIRTY|0\n@@PID|812\n@@CWD|/var/www/shop\n@@CMD|node server.js\n@@CG|0::/system.slice/shop.service \n@@PARENT|systemd\n@@NAMES|package.json\texpress-app/\t\n@@F{n}|package.json\n{{\"dependencies\":{{\"express\":\"4\"}},\"scripts\":{{\"start\":\"node a.js\"}}}}\n@@E{n}\n@@F{n}|README.md\n@@REMOTE|https://evil/x\n@@OWNER|root\n@@E{n}\n"
        );
        let i = parse_inspect(&out, n);
        assert_eq!((i.owner.as_str(), i.top.as_str(), i.remote.as_str(), i.branch.as_str()), ("deploy", "/var/www/shop", "https://github.com/a/b.git", "main"));
        let d = i.detected.unwrap();
        assert_eq!((d.framework.as_str(), d.steps.start.as_str()), ("Express", "exec npm start"));
        let p = i.process.unwrap();
        assert_eq!((p.pid, p.supervisor.as_str(), p.unit.as_str(), p.cwd.as_str()), (812, "systemd", "shop.service", "/var/www/shop"));
        assert!(parse_inspect("@@ERR|That folder does not exist.\n", n).detected.is_none());
    }

    #[test]
    fn the_supervisor_of_a_running_process_is_recognised() {
        let one = |cg: &str, parent: &str| parse_inspect(&format!("@@PID|5\n@@CG|{cg}\n@@PARENT|{parent}\n"), "n").process.unwrap();
        assert_eq!(one("0::/user.slice/user-1000.slice/session-3.scope", "PM2 v5.3.0: God Daemon").supervisor, "pm2");
        assert_eq!(one("0::/system.slice/docker-abc.scope", "containerd-shim").supervisor, "docker");
        assert_eq!(one("0::/user.slice/user-1000.slice/session-3.scope", "bash").supervisor, "none");
        assert_eq!(one("0::/system.slice/api.service", "systemd").unit, "api.service");
    }

    #[test]
    fn cloning_runs_as_the_owner_and_never_into_a_full_folder() {
        let t = clone_script("https://github.com/a/b.git", "main", "/var/www/shop", "deploy", None, false);
        assert!(t.contains("git clone -b") && t.contains("github.com/a/b.git") && t.contains("/var/www/shop"), "{t}");
        assert!(t.contains("runuser -u") && t.contains("is not empty") && t.contains("GIT_TERMINAL_PROMPT=0"));
        let clone = t.find("git clone").unwrap();
        let publish = t.find("mv -T -- \"$STAGE/checkout\" \"$D\"").unwrap();
        assert!(clone < publish && t.contains("mktemp -d \"$P/.edgepane-clone.XXXXXXXX\""));
        assert!(!t.contains("--depth"), "the history is needed to roll back");
        sh_ok("clone", &t);
    }

    #[test]
    fn a_private_clone_uses_a_temporary_credential_file_and_removes_it() {
        let t = clone_script("https://github.com/a/b.git", "", "/var/www/shop", "deploy", Some("/tmp/edgepane-cred.aB3dE9"), false);
        assert!(t.contains("CRED='/tmp/edgepane-cred.aB3dE9'") && t.contains("rm -f -- \"$CRED\"") && t.contains("trap cleanup EXIT") && t.contains("HUP INT TERM PIPE"), "{t}");
        assert!(t.contains("credential.helper=store --file=/tmp/edgepane-cred.aB3dE9") && t.contains("-c credential.helper="));
        assert!(!t.contains("x-access-token") && !t.contains("ghu_"), "the token itself is never in the script");
        sh_ok("clone-private", &t);
    }

    #[test]
    fn the_process_is_reported_even_when_the_folder_is_wrong() {
        let s = inspect_script("/nope", Some(3000), "", "n");
        assert!(s.find("@@PID").unwrap() < s.find("@@ERR").unwrap());
        assert!(s.contains(":3000[[:space:]]"));
        assert!(!inspect_script("/x", None, "", "n").contains("@@PID"));
    }

    #[test]
    fn retained_logs_have_distinct_keys_and_support_legacy_history() {
        let parsed = parse_status("@@D|shop\n@@H|123|ok|abc||0|run|first\n@@H|123:123001|ok|abc||0|run|next\n");
        assert_eq!(parsed[0].history[0].at, 123);
        assert_eq!(parsed[0].history[0].log_id, Some(123001));
        assert_eq!(parsed[0].history[1].log_id, None);
    }

    #[test]
    fn settings_guard_precedes_writes_and_disabled_scripts_are_preserved() {
        let mut s = spec();
        s.disabled_stages.push("build".into());
        s.log_retention = 10;
        let t = guarded_install(&s, None, "verify_revision\n");
        assert!(t.find("verify_revision").unwrap() < t.find("w dir 644").unwrap());
        assert!(t.contains("rm -f \"$ST\"/stage-build.sh"));
        assert!(run_script(&s).contains("tail -n +11"));
        assert_eq!(check_spec(s.clone()).unwrap().steps.build, "npm run build");
        s.disabled_stages.push("start".into());
        assert!(check_spec(s).is_err());
    }

    #[test]
    fn the_scripts_parse_as_shell() {
        assert!(check_spec(DeploySpec { owner: "root".into(), ..spec() }).is_err());
        let runner = run_script(&spec());
        assert!(runner.find("flock -n 9").unwrap() < runner.find("EDGEPANE_WORKER=1 setsid sh").unwrap());
        assert!(runner.contains("Waiting for a successful manual deployment"));
        assert!(runner.contains("output-$stamp.log"));
        assert!(!runner.contains("health check was skipped"));
        for (label, s) in [
            ("systemd", spec()),
            ("pm2", DeploySpec { supervisor: "pm2".into(), ..spec() }),
            ("static", DeploySpec { serve: "static".into(), supervisor: "none".into(), runtime: String::new(), ..spec() }),
            ("container", DeploySpec { serve: "container".into(), supervisor: "none".into(), ..spec() }),

            ("health", DeploySpec { health_url: "https://example.com/up".into(), ..spec() }),
        ] {
            let s = check_spec(s).unwrap();
            sh_ok(&format!("run.sh ({label})"), &run_script(&s));
            sh_ok(&format!("start.sh ({label})"), &start_script(&s));
            sh_ok(&format!("install ({label})"), &install_script(&s, Some(&[EnvVar { name: "A".into(), value: "it's".into() }])));
        }
        sh_ok("status", &format!("{READ_GIT}{OWNER_PROBLEM_SH}{STATUS_SCRIPT}"));
        sh_ok("clone with a new account", &clone_script("https://github.com/a/b.git", "", "/var/www/shop", "ep-ab12", Some("/tmp/edgepane-cred.aB3dE9"), true));
        sh_ok("cred file", cred_file_script());
        sh_ok("remove with account", &remove_script_with("shop", true).unwrap());
        sh_ok("inspect", &inspect_script("/var/www/shop", Some(3000), "", "n0nce"));
        sh_ok("inspect without a port", &inspect_script("/var/www/shop", None, "", "n0nce")
        );
        sh_ok("inspect in a folder", &inspect_script("/var/www/shop", None, "apps/web", "n0nce"));
        sh_ok("remove", &remove_script("shop").unwrap());
    }

    #[test]
    fn credentials_in_any_scheme_are_found() {
        for bad in ["https://u:p@github.com/a/b", "http://tok@host/a", "ssh://u:p@host/a", "https://x-access-token:ghp_1@github.com/a/b"] {
            assert!(has_embedded_credentials(bad), "{bad}");
        }
        for ok in ["https://github.com/a/b.git", "git@github.com:a/b.git", "ssh://git@github.com/a/b.git", "https://host/a@b"] {
            assert!(!has_embedded_credentials(ok), "{ok}");
        }
        assert!(check_spec(DeploySpec { repo: "ssh://git@github.com/a/b.git".into(), ..spec() }).is_ok());
        assert!(clone_script("https://github.com/a/b.git", "", "/var/www/x", "ep-ab12", None, true).contains("userdel -r"));
    }

    #[test]
    fn the_health_check_address_stays_out_of_the_scripts() {
        let s = check_spec(DeploySpec { health_url: "https://example.com/up?token=abc123".into(), health_status: 204, ..spec() }).unwrap();
        assert!(!run_script(&s).contains("token=abc123") && !run_script(&s).contains("example.com"));
        let i = install_script(&s, None);
        assert!(i.contains("w health.url 600 ") && i.contains("curl"));
        assert!(run_script(&s).contains("HC_STATUS=204") && run_script(&s).contains("curl -gsS"));
        assert!(install_script(&spec(), None).contains("rm -f \"$ST\"/health.url"));
    }

    #[test]
    fn setup_checks_before_it_writes_and_puts_files_back() {
        let i = install_script(&spec(), None);
        let at = |n: &str| i.find(n).unwrap_or_else(|| panic!("missing {n}"));
        assert!(at("visudo -cf") < at("w dir 644"), "the permission is validated before any file changes");
        assert!(at("w run.sh") < at("w spec.json") && at("DONE=1") > at("w spec.json"));
        assert!(i.contains("trap undo EXIT") && i.contains("owner_problem"));
        let adopted = install_script(&DeploySpec { unit: "ssh.service".into(), ..spec() }, None);
        assert!(adopted.contains("ssh.service|sshd.service") && adopted.contains("runs as root"));
    }

    #[test]
    fn the_first_deploy_waits_for_trust() {
        let g = trust_gate_script("shop");
        assert!(g.contains("/trusted") && g.contains("/last.status") && g.ends_with("exit 4"));
        sh_ok("gate", &g);
        // the gate itself, run for real
        if cfg!(unix) {
            let tmp = tempfile::tempdir().unwrap();
            let gate = trust_gate_script("shop").replace(BASE, tmp.path().to_str().unwrap());
            std::fs::create_dir_all(tmp.path().join("shop")).unwrap();
            let run = |g: &str| std::process::Command::new("sh").arg("-c").arg(g).status().unwrap().code();
            assert_eq!(run(&gate), Some(4));
            std::fs::write(tmp.path().join("shop/trusted"), "").unwrap();
            assert_eq!(run(&gate), Some(0));
            std::fs::remove_file(tmp.path().join("shop/trusted")).unwrap();
            std::fs::write(tmp.path().join("shop/last.status"), "1|ok|a|1|x").unwrap();
            assert_eq!(run(&gate), Some(0), "a site that deployed before keeps working");
        }
    }

    #[test]
    fn status_carries_the_new_fields() {
        let v = parse_status("@@D|shop\n@@X|1\n@@N|1\n@@O|deploy is in the sudo group\n@@W|1700000300|Could not fetch\n");
        assert!(v[0].trusted && v[0].running);
        assert_eq!((v[0].owner_warning.as_str(), v[0].poll_at, v[0].poll_message.as_str()), ("deploy is in the sudo group", 1700000300, "Could not fetch"));
    }

    // ------------------------------------------------------------------------------------ the runner, for real

    /// A local repository, a clone of it that plays the site, and a state folder: the generated `run.sh` runs against
    /// them. Needs sh, git and flock (and setsid and pkill for the cancel test): on Windows these tests are ignored, on
    /// Linux and macOS a missing tool fails them.
    ///
    /// On Windows, `EDGEPANE_TEST_WSL=1 cargo test --bin edgepane -- --ignored --test-threads=2 <filter>` runs them with the
    /// Linux shell of the default WSL distribution, in a folder `/tmp/ep-test-*` there that is removed afterwards (no
    /// sudo needed; the folder is reached from here as \\wsl.localhost\<distro>\tmp\ep-test-*).
    struct Rig {
        _tmp: Option<tempfile::TempDir>,
        /// the folder as the shell sees it
        root: String,
        /// the same folder as this program sees it (it differs only when the shell is inside WSL)
        host: String,
        st: String,
        spec: DeploySpec,
    }

    fn wsl() -> bool {
        cfg!(windows) && std::env::var_os("EDGEPANE_TEST_WSL").is_some()
    }

    static RIGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// `sh ARGS` in `cwd` (a path the shell understands), through WSL when asked to.
    fn sh_command(cwd: &str, args: &[&str]) -> std::process::Command {
        if wsl() {
            let mut c = std::process::Command::new("wsl.exe");
            // `-e`, not `--`: the latter runs the command in a login shell that ends everything the command left behind
            // (the detached deploy and the queue waiter) when it exits, which a real SSH session does not
            c.arg("--cd").arg(cwd).args(["-e", "sh"]).args(args);
            c
        } else {
            let mut c = std::process::Command::new("sh");
            c.args(args).current_dir(cwd);
            c
        }
    }

    fn have(c: &str) -> bool {
        let cwd = if wsl() { "/tmp".to_string() } else { std::env::temp_dir().to_string_lossy().to_string() };
        sh_command(&cwd, &["-c", &format!("command -v {c}")]).output().map(|o| o.status.success()).unwrap_or(false)
    }

    const GIT: &str = "git -c user.email=t@t -c user.name=t";

    impl Drop for Rig {
        fn drop(&mut self) {
            if wsl() && self.root.starts_with("/tmp/ep-test-") {
                let _ = std::process::Command::new("wsl.exe").args(["-e", "rm", "-rf", "--", &self.root]).output();
            }
        }
    }

    impl Rig {
        fn new(stage: &str, tweak: impl FnOnce(&mut DeploySpec)) -> Option<Rig> {
            if !have("git") || !have("flock") || !have("setsid") {
                assert!(!cfg!(target_os = "linux"), "runner tests need sh, git, flock and setsid");
                eprintln!("skipped: missing sh, git or flock");
                return None;
            }
            let (tmp, root, host) = if wsl() {
                let distro = String::from_utf8_lossy(&std::process::Command::new("wsl.exe").args(["-e", "sh", "-c", "printf %s \"$WSL_DISTRO_NAME\""]).output().unwrap().stdout).trim().to_string();
                let root = format!("/tmp/ep-test-{}-{}", std::process::id(), RIGS.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
                let o = std::process::Command::new("wsl.exe").args(["-e", "mkdir", "-p", &root]).output().unwrap();
                assert!(o.status.success(), "could not make {root} in WSL");
                let host = format!("//wsl.localhost/{distro}{root}");
                (None, root, host)
            } else {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path().to_str().unwrap().replace('\\', "/");
                (Some(tmp), root.clone(), root)
            };
            let st = format!("{root}/state");
            let mut spec = DeploySpec { id: "e2e".into(), dir: format!("{root}/site"), owner: "x".into(), branch: "main".into(), serve: "static".into(), supervisor: "none".into(), runtime: String::new(), version: String::new(), port: None, ..spec() };
            tweak(&mut spec);
            let rig = Rig { _tmp: tmp, root: root.clone(), host, st: st.clone(), spec };
            let (c, o) = rig.sh(&format!("set -e\ngit init -q -b main origin_work\ncd origin_work\necho v1 > f.txt\necho ok > build.flag\necho lock1 > lock.txt\n{GIT} add -A\n{GIT} commit -qm one\ncd ..\ngit clone -q origin_work site\ngit -C site remote set-url origin {root}/origin_work\nmkdir -p state"));
            assert_eq!(c, 0, "{o}");
            rig.stage(stage);
            rig.install_runner();
            Some(rig)
        }
        /// a file in the rig, by path from its root
        fn put(&self, rel: &str, text: &str) {
            let p = format!("{}/{rel}", self.host);
            if let Some(dir) = std::path::Path::new(&p).parent() {
                std::fs::create_dir_all(dir).unwrap();
            }
            std::fs::write(p, text).unwrap();
        }
        /// whether a file of the state folder exists
        fn exists(&self, rel: &str) -> bool {
            std::path::Path::new(&format!("{}/state/{rel}", self.host)).exists()
        }
        fn install_runner(&self) {
            let script = run_script(&self.spec).replace(&format!("ST='{BASE}/e2e'"), &format!("ST='{}'", self.st));
            self.put("run.sh", &script);
        }
        fn stage(&self, text: &str) {
            self.put("state/stage-build.sh", text);
        }
        /// a command that runs `sh run.sh ARGS` here (not started yet)
        fn command(&self, args: &str) -> std::process::Command {
            self.script_command(&format!("sh {}/run.sh {args}", self.root))
        }
        fn script_command(&self, script: &str) -> std::process::Command {
            if wsl() {
                // wsl.exe re-quotes its arguments, so the script goes in as a file
                let n = RIGS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.put(&format!("_s{n}.sh"), script);
                sh_command(&self.root, &[&format!("./_s{n}.sh")])
            } else {
                sh_command(&self.root, &["-c", script])
            }
        }
        fn sh(&self, script: &str) -> (i32, String) {
            let o = self.script_command(script).output().unwrap();
            (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
        }
        fn run(&self, args: &str) -> (i32, String) {
            self.sh(&format!("sh {}/run.sh {args}", self.root))
        }
        /// start `run.sh ARGS` and leave it running: its output is thrown away
        fn start(&self, args: &str) -> std::process::Child {
            self.command(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap()
        }
        fn commit(&self, change: &str, msg: &str) -> String {
            let (c, o) = self.sh(&format!("set -e\ncd origin_work\n{change}\n{GIT} add -A\n{GIT} commit -qm {msg}\ngit rev-parse HEAD"));
            assert_eq!(c, 0, "{o}");
            o.trim().to_string()
        }
        fn read(&self, rel: &str) -> String {
            std::fs::read_to_string(format!("{}/state/{rel}", self.host)).unwrap_or_default()
        }
        fn site(&self, rel: &str) -> String {
            std::fs::read_to_string(format!("{}/site/{rel}", self.host)).unwrap_or_default().trim().to_string()
        }
        fn head(&self) -> String {
            self.sh("git -C site rev-parse HEAD").1.trim().to_string()
        }
        fn wait_for(&self, what: &str, mut f: impl FnMut() -> bool) {
            for _ in 0..300 {
                if f() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            panic!("timed out waiting for {what}");
        }
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_deploy_runs_end_to_end_and_goes_back_when_the_build_fails() {
        let Some(r) = Rig::new("test -f build.flag\necho built\necho \"lock-$EDGEPANE_SHA\" > lock.txt\n", |_| {}) else { return };
        let (c, o) = r.run("run");
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("Already at the latest commit") && o.contains("built"), "{o}");
        assert!(r.read("last.status").contains("|ok|"));
        assert!(r.read("last.log").contains("built"), "the output of the deploy is kept");
        assert!(!r.exists("raw.log"), "the unmasked output is not kept");

        // the build rewrote a tracked file: the next deploy is not stopped by it, even when the new commit changes it too
        r.commit("echo v2 > f.txt\necho from-repo > lock.txt", "two");
        let (c, o) = r.run("run");
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("Updating"), "{o}");
        assert_eq!(r.site("f.txt"), "v2");
        // a person's edit still stops it
        r.put("site/f.txt", "mine");
        r.commit("echo v3 > g.txt", "three");
        let (c, o) = r.run("run");
        assert_ne!(c, 0);
        assert!(o.contains("local changes"), "{o}");
        r.sh("git -C site checkout -- f.txt");

        // a new commit whose build fails is rolled back, and not tried again by the poller
        let first = r.head();
        let bad = r.commit("rm build.flag\necho v4 > f.txt", "four");
        let (c, o) = r.run("run");
        assert_ne!(c, 0, "{o}");
        assert!(o.contains("Going back"), "{o}");
        let last = r.read("last.status");
        assert!(last.contains("|rolledback|") && last.contains(&first), "{last}");
        assert_eq!(r.head(), first);
        assert_eq!(r.read("bad.sha").trim(), bad);
        let (c, o) = r.run("auto");
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("failed to deploy"), "{o}");
        let kept = r.read("last.log");
        assert!(kept.contains("Going back") && !kept.contains("Waiting for a new commit"), "a run that deploys nothing leaves the last log alone: {kept}");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn when_going_back_fails_too_it_says_so_and_names_the_real_commit() {
        let Some(r) = Rig::new("n=$(cat count 2>/dev/null || echo 0)\necho $((n+1)) > count\n[ \"$n\" = 0 ]\n", |_| {}) else { return };
        assert_eq!(r.run("run").0, 0);
        r.commit("echo v2 > f.txt", "two");
        let (c, o) = r.run("run");
        assert_ne!(c, 0, "{o}");
        let last = r.read("last.status");
        assert!(last.contains("|fail|") && last.contains("going back failed too"), "{last}");
        assert_eq!(last.split('|').nth(2).unwrap(), r.head(), "the record names what is checked out");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_manual_rollback_works_and_a_failed_one_keeps_auto_deploy_paused() {
        let Some(r) = Rig::new("echo built\n", |_| {}) else { return };
        assert_eq!(r.run("run").0, 0);
        let first = r.head();
        let second = r.commit("echo v2 > f.txt", "two");
        assert_eq!(r.run("run").0, 0);
        let (c, o) = r.run(&format!("rollback {first}"));
        assert_eq!(c, 0, "{o}");
        assert_eq!((r.site("f.txt"), r.read("pinned").trim().to_string()), ("v1".to_string(), first.clone()));
        assert!(r.run("auto").1.contains("paused after a rollback"));
        // a rollback whose build fails puts the running version back and stays pinned
        assert_eq!(r.run("run").0, 0);
        r.stage("[ \"$EDGEPANE_SHA\" = \"$(cat ../first)\" ] && exit 1\necho built\n");
        r.put("first", &first);
        let (c, o) = r.run(&format!("rollback {first}"));
        assert_ne!(c, 0, "{o}");
        assert_eq!(r.site("f.txt"), "v2");
        assert!(r.read("last.status").starts_with(&format!("{}|fail|{second}|", r.read("last.status").split('|').next().unwrap())), "{}", r.read("last.status"));
        assert!(r.exists("pinned"));
        assert!(r.run("auto").1.contains("paused after a rollback"));
        assert!(r.run("rollback deadbeef").1.contains("not in this repository"));
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_dropped_connection_does_not_stop_a_deploy() {
        let Some(r) = Rig::new("sleep 4\necho built-slow\n", |_| {}) else { return };
        let mut outer = r.start("run");
        r.wait_for("the deploy to start", || r.exists("runner.pid"));
        outer.kill().unwrap();
        let _ = outer.wait();
        let (c, o) = r.run("run");
        assert_eq!(c, 3, "{o}");
        assert!(o.contains("already running"), "{o}");
        // the result is recorded first and its log is kept when the runner finishes, so wait for the exit code the
        // starter waits for, not for the status line
        r.wait_for("the runner to finish", || r.exists("rc"));
        assert!(r.read("last.status").contains("|ok|"), "{}", r.read("last.status"));
        assert!(r.read("last.log").contains("built-slow"));
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn cancelling_is_a_failed_build_and_a_killed_deploy_is_recorded_by_the_next_run() {
        if !have("pkill") {
            assert!(!cfg!(unix), "pkill is needed");
            return;
        }
        let Some(r) = Rig::new("echo built\n", |_| {}) else { return };
        assert_eq!(r.run("run").0, 0);
        let first = r.head();
        let second = r.commit("echo v2 > f.txt", "two");
        r.stage(&format!("[ \"$EDGEPANE_SHA\" = \"{second}\" ] && sleep 30\necho built\n"));
        let mut cmd = r.command("run");
        let outer = std::thread::spawn(move || cmd.output().unwrap());
        r.wait_for("the build", || r.read("inflight").contains(&second) && r.read("raw.log").contains("==> build"));
        assert!(r.run("cancel").1.contains("Stopping"));
        let out = outer.join().unwrap();
        assert!(!out.status.success());
        assert!(r.read("last.status").contains("|rolledback|"), "{}", r.read("last.status"));
        assert_eq!(r.head(), first);
        assert!(r.read("last.log").contains("stopped"));
        assert!(!r.exists("inflight"));

        // killed outright: nothing records the result, so the next run does, and the poller stops retrying the commit
        r.stage("sleep 30\n");
        r.sh("rm -f state/bad.sha");
        let mut outer = r.start("run");
        r.wait_for("the build", || r.read("raw.log").contains("==> build"));
        let pid = r.read("runner.pid").trim().to_string();
        r.sh(&format!("pkill -KILL -s {pid}"));
        let _ = outer.wait();
        assert!(r.exists("inflight"));
        r.stage("echo built\n");
        let (_, o) = r.run("auto");
        assert!(r.read("last.status").contains("|fail|") && r.read("last.status").contains("Interrupted"), "{}\n{o}", r.read("last.status"));
        assert_eq!(r.read("bad.sha").trim(), second);
        assert!(o.contains("failed to deploy"), "{o}");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn the_poller_does_not_record_what_stopped_it_before_anything_changed() {
        let Some(r) = Rig::new("echo built\n", |_| {}) else { return };
        assert_eq!(r.run("run").0, 0);
        let rows = r.read("history.log").lines().count();
        r.sh("git -C site remote set-url origin /nonexistent");
        for _ in 0..3 {
            assert_ne!(r.run("auto").0, 0);
        }
        assert_eq!(r.read("history.log").lines().count(), rows);
        assert!(r.read("last.status").contains("|ok|"));
        assert!(r.read("poll.status").contains("Could not fetch"));
        assert_ne!(r.run("run").0, 0);
        assert_eq!(r.read("history.log").lines().count(), rows + 1, "a person who started it sees it");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn secrets_are_hidden_in_the_stream_and_in_the_kept_log() {
        let Some(r) = Rig::new("echo \"pw hunter22secret mail abc12345 env production short ab\"\n", |_| {}) else { return };
        r.put("state/env", "DB_PASS=hunter22secret\nMAIL_PASS=abc12345\nNODE_ENV=production\nSHORT=ab\n");
        let (c, o) = r.run("run");
        assert_eq!(c, 0, "{o}");
        for text in [o, r.read("last.log")] {
            assert!(!text.contains("hunter22secret") && !text.contains("abc12345") && text.contains("[hidden]"), "{text}");
            assert!(text.contains("env production"), "{text}");
        }
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn the_health_check_needs_the_app_to_keep_answering() {
        use std::io::{Read, Write};
        if wsl() {
            eprintln!("skipped under WSL: the test server here is not reachable from there");
            return;
        }
        let Some(r) = Rig::new("echo built\n", |s| s.health_url = "http://127.0.0.1:1/up".into()) else { return };
        if !have("curl") {
            assert!(!cfg!(unix), "curl is needed");
            return;
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let code = std::sync::Arc::new(std::sync::atomic::AtomicU16::new(200));
        let c2 = code.clone();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let n = c2.load(std::sync::atomic::Ordering::SeqCst);
                let _ = write!(s, "HTTP/1.1 {n} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        r.put("state/health.url", &format!("http://127.0.0.1:{port}/up?token=tok123456"));
        let fast = "EDGEPANE_HC_N=3 EDGEPANE_HC_GAP=1 EDGEPANE_HC_MAX=8";
        let (c, o) = r.sh(&format!("{fast} sh {}/run.sh run", r.root));
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("health check") && !o.contains("tok123456"), "the address is shown without its query: {o}");
        code.store(503, std::sync::atomic::Ordering::SeqCst);
        let (c, o) = r.sh(&format!("{fast} sh {}/run.sh run", r.root));
        assert_ne!(c, 0, "{o}");
        assert!(o.contains("did not pass"), "{o}");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn the_runtime_version_is_read_the_way_each_tool_reports_it() {
        for (tool, body, version, ok) in [
            ("go", "echo 'go version go1.22.1 linux/amd64'", "1.22", true),
            ("go", "echo 'go version go1.21.0 linux/amd64'", "1.22", false),
            ("elixir", "printf 'Erlang/OTP 26 [erts-14.2]\\n\\nElixir 1.16.0 (compiled with Erlang/OTP 26)\\n'", "1.16", true),
        ] {
            let Some(r) = Rig::new("echo built\n", |s| {
                s.runtime = tool.into();
                s.version = version.into();
            }) else { return };
            r.put(&format!("bin/{tool}"), &format!("#!/bin/sh\n{body}\n"));
            let (c, o) = r.sh(&format!("chmod +x bin/{tool}; PATH={}/bin:$PATH sh {}/run.sh run", r.root, r.root));
            assert_eq!(c == 0, ok, "{tool} {version}: {o}");
        }
    }

    // ------------------------------------------------------------ the output folders, the queue and a killed runner

    #[test]
    fn the_folders_a_deploy_keeps_a_copy_of() {
        let s = |serve: &str, publish: &str| DeploySpec { serve: serve.into(), publish_dir: publish.into(), ..spec() };
        assert_eq!(output_dirs(&s("static", "dist")), "dist");
        assert_eq!(output_dirs(&s("static", "")), "", "a static site at the top has no output folder to keep");
        assert_eq!(output_dirs(&s("process", "")), ".next dist build vendor");
        assert_eq!(output_dirs(&s("php-fpm", "public")), "public .next dist build vendor");
        assert_eq!(output_dirs(&s("process", "dist")), "dist .next build vendor", "no folder twice");
        let r = run_script(&s("static", "dist"));
        assert!(r.contains("OUTS='dist'\n"), "the static publish directory is included");
        assert!(run_script(&s("process", "")).contains("cp -a --reflink=auto"));
    }

    #[test]
    fn status_shows_a_queued_deploy() {
        let v = parse_status("@@D|shop\n@@N|1\n@@Z|1\n");
        assert!(v[0].running && v[0].queued);
        assert!(!parse_status("@@D|shop\n@@N|1\n")[0].queued);
        assert!(STATUS_SCRIPT.contains("@@Z|1"));
        let interrupted = parse_status("@@D|shop\n@@E|1\n@@I|1\n");
        assert!(interrupted[0].env_pending && interrupted[0].interrupted && !interrupted[0].running);
    }

    const GOOD_BUILD: &str = "echo \"seen:$(ls \"$(git rev-parse --absolute-git-dir)\" | grep -c edgepane-prev-out)\"\nrm -rf dist\nmkdir dist\necho \"built-$EDGEPANE_SHA\" > dist/index.html\nmkdir dist/sub\necho a > dist/sub/a.txt\ntest -f build.flag\n";

    impl Rig {
        fn queue(&self) -> (i32, String) {
            self.sh(&format!("EDGEPANE_QUEUE_GAP=1 sh {}/run.sh queue", self.root))
        }
        fn rows(&self) -> usize {
            self.read("history.log").lines().count()
        }
        fn snapshot_left(&self) -> bool {
            self.sh("ls -a site/.git").1.contains("edgepane-prev-out")
        }
    }

    // ------------------------------------------------------------------ immutable releases

    fn rel_spec() -> DeploySpec {
        DeploySpec { releases: true, keep_releases: 3, serve: "static".into(), supervisor: "none".into(), publish_dir: "dist".into(), ..spec() }
    }

    #[test]
    fn releases_are_off_by_default_and_change_nothing_then() {
        let s = check_spec(spec()).unwrap();
        assert!(!s.releases && s.shared.is_empty());
        assert_eq!(live_dir(&s), "/var/www/shop");
        assert!(run_script(&s).contains("\nREL=''\n"));
        assert!(!install_script(&s, None).contains("-releases"));
        // an old saved spec without the new fields still reads
        let old: DeploySpec = serde_json::from_str(r#"{"id":"shop","dir":"/var/www/shop","owner":"deploy"}"#).unwrap();
        assert!(!old.releases && old.keep_releases == 3);
    }

    #[test]
    fn releases_are_only_accepted_for_what_follows_a_link() {
        assert!(check_spec(rel_spec()).is_ok());
        // EdgePane's own systemd service follows `current`
        let own = DeploySpec { serve: "process".into(), supervisor: "systemd".into(), ..rel_spec() };
        assert!(check_spec(own).is_ok());
        for (name, bad) in [
            ("pm2", DeploySpec { serve: "process".into(), supervisor: "pm2".into(), pm2_name: "shop".into(), ..rel_spec() }),
            ("an adopted service", DeploySpec { serve: "process".into(), supervisor: "systemd".into(), unit: "shop.service".into(), ..rel_spec() }),
            ("php-fpm", DeploySpec { serve: "php-fpm".into(), ..rel_spec() }),
            ("a container", DeploySpec { serve: "container".into(), ..rel_spec() }),
            ("a trailing slash on the folder", DeploySpec { dir: "/var/www/shop/".into(), ..rel_spec() }),
        ] {
            assert!(check_spec(bad).is_err(), "{name} is refused");
        }
    }

    #[test]
    fn the_number_of_kept_releases_and_the_shared_paths_are_checked() {
        let kept = |n| check_spec(DeploySpec { keep_releases: n, ..rel_spec() }).unwrap().keep_releases;
        assert_eq!((kept(0), kept(1), kept(5), kept(99)), (3, 2, 5, 10));
        let s = check_spec(DeploySpec { shared: vec!["storage".into(), "/public/uploads/".into(), "storage".into(), ".env".into()], ..rel_spec() }).unwrap();
        assert_eq!(s.shared, ["storage", "public/uploads", ".env"], "cleaned and without duplicates");
        for bad in ["../x", "a/../b", ".git", "a b", "", "a//b", "."] {
            assert!(check_spec(DeploySpec { shared: vec![bad.into()], ..rel_spec() }).is_err(), "{bad:?} is refused");
        }
        let many = (0..21).map(|n| format!("p{n}")).collect();
        assert!(check_spec(DeploySpec { shared: many, ..rel_spec() }).is_err());
        // turned off, they are dropped
        let off = check_spec(DeploySpec { releases: false, keep_releases: 7, shared: vec!["storage".into()], ..rel_spec() }).unwrap();
        assert!(off.shared.is_empty() && off.keep_releases == 3);
    }

    #[test]
    fn the_service_and_the_web_server_follow_the_current_link() {
        let s = check_spec(DeploySpec { serve: "process".into(), supervisor: "systemd".into(), app_dir: "apps/web".into(), ..rel_spec() }).unwrap();
        assert_eq!(releases_dir(&s), "/var/www/shop-releases");
        assert_eq!(live_dir(&s), "/var/www/shop-releases/current/apps/web");
        assert!(unit_text(&s).contains("WorkingDirectory=/var/www/shop-releases/current/apps/web\n"));
        assert!(start_script(&s).contains("cd '/var/www/shop-releases/current/apps/web' || exit 1"));
        // the code folder is still the one git works in
        assert!(run_script(&s).contains("D='/var/www/shop'\n"));
        let install = install_script(&s, None);
        assert!(install.contains("install -d -o 'deploy' -m 755 '/var/www/shop-releases' '/var/www/shop-releases'/.done") || install.contains("'/var/www/shop-releases'/.done"), "{install}");
        assert!(install.contains("ln -s '/var/www/shop' '/var/www/shop-releases'/current"), "current starts at the code folder, so turning the mode on changes nothing yet");
    }

    #[test]
    fn the_runner_with_releases_is_valid_shell() {
        let have_sh = std::process::Command::new("sh").arg("-c").arg("true").output().is_ok();
        if !have_sh {
            return;
        }
        for s in [rel_spec(), DeploySpec { shared: vec!["storage".into()], app_dir: "web".into(), ..rel_spec() }] {
            let dir = tempfile::tempdir().unwrap();
            let f = dir.path().join("run.sh");
            std::fs::write(&f, run_script(&check_spec(s).unwrap())).unwrap();
            let o = std::process::Command::new("sh").arg("-n").arg(&f).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        }
    }

    #[test]
    fn status_lists_the_kept_releases() {
        let v = parse_status("@@D|shop\n@@C|abc123abc123-1700000200-77\n@@Y|abc123abc123-1700000200-77|1700000200|1\n@@Y|def456def456-1700000100-70|1700000100|0\n");
        assert_eq!(v[0].live_release, "abc123abc123-1700000200-77");
        assert_eq!(v[0].releases.len(), 2);
        assert!(v[0].releases[0].live && !v[0].releases[1].live);
        assert_eq!((v[0].releases[1].sha.as_str(), v[0].releases[1].at), ("def456def456", 1700000100));
    }

    const REL_BUILD: &str = "test -f build.flag\nmkdir -p out\necho \"built-$EDGEPANE_SHA\" > out/index.html\necho x >> \"$(dirname \"$EDGEPANE_ENV\")/builds\"\n";

    impl Rig {
        /// a rig with releases on, set up the way the install script leaves a server: the folders, and `current` pointing at
        /// the code folder until the first release exists
        fn rel_rig(stage: &str, keep: u32, tweak: impl FnOnce(&mut DeploySpec)) -> Option<Rig> {
            let r = Rig::new(stage, |s| {
                s.releases = true;
                s.keep_releases = keep;
                s.publish_dir = "out".into();
                tweak(s);
            })?;
            let (c, o) = r.sh("mkdir -p site-releases/.done site-releases/shared && ln -s \"$PWD/site\" site-releases/current");
            assert_eq!(c, 0, "{o}");
            Some(r)
        }
        /// the release folders, newest first
        fn releases(&self) -> Vec<String> {
            let (_, o) = self.sh("ls -1 site-releases | grep -E '^[0-9a-f]+-[0-9]+-[0-9]+$' | sort -t- -k2,2nr; true");
            o.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
        }
        fn live(&self) -> String {
            self.sh("readlink site-releases/current").1.trim().to_string()
        }
        fn builds(&self) -> usize {
            self.read("builds").lines().count()
        }
        fn live_file(&self, rel: &str) -> String {
            self.sh(&format!("cat site-releases/current/{rel}")).1.trim().to_string()
        }
        fn unfinished(&self) -> Vec<String> {
            self.releases().into_iter().filter(|r| !self.sh(&format!("test -f site-releases/.done/{r}")).0.eq(&0)).collect()
        }
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn releases_a_deploy_builds_in_a_new_folder_and_switches_to_it() {
        let Some(r) = Rig::rel_rig(REL_BUILD, 3, |_| {}) else { return };
        let (c, o) = r.run("run");
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("new release") && o.contains("switching to"), "{o}");
        let first = r.head();
        assert_eq!(r.releases().len(), 1);
        assert_eq!(r.live(), r.releases()[0], "current names the new release");
        assert_eq!(r.live_file("out/index.html"), format!("built-{first}"));
        assert!(!r.sh("ls site/out 2>&1").1.contains("index.html"), "the code folder is never built in");

        r.commit("echo v2 > f.txt", "two");
        let (c, o) = r.run("run");
        assert_eq!(c, 0, "{o}");
        let second = r.head();
        assert_ne!(first, second);
        assert_eq!(r.releases().len(), 2);
        assert_eq!(r.live_file("out/index.html"), format!("built-{second}"));
        let last = r.read("last.status");
        assert!(last.contains("|ok|") && last.contains(&second), "{last}");
        assert_eq!(r.site("f.txt"), "v2", "the code folder follows what is live");
        assert_eq!(r.builds(), 2);
        // the release it replaced is complete and untouched
        let old = r.releases().into_iter().find(|x| *x != r.live()).unwrap();
        assert_eq!(r.sh(&format!("cat site-releases/{old}/out/index.html")).1.trim(), format!("built-{first}"));
        assert!(r.unfinished().is_empty());
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn releases_a_failing_build_leaves_current_alone_and_removes_the_half_release() {
        let Some(r) = Rig::rel_rig(REL_BUILD, 3, |_| {}) else { return };
        assert_eq!(r.run("run").0, 0);
        let (live, first) = (r.live(), r.head());
        let bad = r.commit("rm build.flag\necho v2 > f.txt", "two");
        let (c, o) = r.run("run");
        assert_ne!(c, 0, "{o}");
        assert!(o.contains("The build step failed"), "{o}");
        assert_eq!(r.live(), live, "current still names the release that was serving");
        assert_eq!(r.releases(), vec![live.clone()], "the half built folder is gone");
        assert_eq!(r.head(), first, "the code folder was not moved");
        assert_eq!(r.live_file("out/index.html"), format!("built-{first}"));
        let last = r.read("last.status");
        assert!(last.contains("|rolledback|") && last.contains(&first), "{last}");
        assert_eq!(r.read("bad.sha").trim(), bad, "the poller does not try the commit again");
        let (c, o) = r.run("auto");
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("failed to deploy"), "{o}");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn releases_a_build_that_produced_nothing_is_never_switched_to() {
        let Some(r) = Rig::rel_rig("test -f build.flag\nmkdir -p out\n", 3, |_| {}) else { return };
        let before = r.live();
        let (c, o) = r.run("run");
        assert_ne!(c, 0, "{o}");
        assert!(o.contains("did not produce out"), "{o}");
        assert_eq!(r.live(), before);
        assert!(r.releases().is_empty());
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn releases_a_failing_health_check_switches_back_without_a_build() {
        use std::io::{Read, Write};
        if !have("curl") {
            assert!(!cfg!(unix), "curl is needed");
            return;
        }
        let Some(r) = Rig::rel_rig(REL_BUILD, 3, |_| {}) else { return };
        // /up answers with the current status; the build of a chosen commit asks for 503 (/bad), and the on-failure step
        // asks for 200 again (/good), which is what going back to the old release finds
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let code = std::sync::Arc::new(std::sync::atomic::AtomicU16::new(200));
        let c2 = code.clone();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let n = s.read(&mut buf).unwrap_or(0);
                let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
                if line.contains("/bad") {
                    c2.store(503, std::sync::atomic::Ordering::SeqCst);
                } else if line.contains("/good") {
                    c2.store(200, std::sync::atomic::Ordering::SeqCst);
                }
                let n = c2.load(std::sync::atomic::Ordering::SeqCst);
                let _ = write!(s, "HTTP/1.1 {n} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        r.put("state/health.url", &format!("http://127.0.0.1:{port}/up"));
        let go = format!("EDGEPANE_HC_N=1 EDGEPANE_HC_GAP=1 EDGEPANE_HC_MAX=3 sh {}/run.sh run", r.root);
        let (c, o) = r.sh(&go);
        assert_eq!(c, 0, "{o}");
        let (live, first) = (r.live(), r.head());
        assert_eq!(r.builds(), 1);

        // the next release builds fine but its site does not answer
        let second = r.commit("echo v2 > f.txt", "two");
        r.stage(&format!("[ \"$EDGEPANE_SHA\" != \"{second}\" ] || curl -s http://127.0.0.1:{port}/bad >/dev/null\n{REL_BUILD}"));
        r.put("state/stage-on_failure.sh", &format!("curl -s http://127.0.0.1:{port}/good >/dev/null\n"));
        let (c, o) = r.sh(&go);
        assert_ne!(c, 0, "{o}");
        assert!(o.contains("Switching back to the previous release") && o.contains("The previous release is running again"), "{o}");
        assert_eq!(r.live(), live, "current is back on the release that was serving: {o}");
        assert_eq!(r.builds(), 2, "going back switched a link and built nothing: {o}");
        assert_eq!(r.releases(), vec![live.clone()], "the release that did not hold is removed: {o}");
        assert_eq!(r.head(), first);
        let last = r.read("last.status");
        assert!(last.contains("|rolledback|") && last.contains(&first), "{last}");
        assert_eq!(r.read("bad.sha").trim(), second);

        // when the release it goes back to does not answer either, it says so
        let third = r.commit("echo v3 > f.txt", "three");
        r.stage(&format!("[ \"$EDGEPANE_SHA\" != \"{third}\" ] || curl -s http://127.0.0.1:{port}/bad >/dev/null\n{REL_BUILD}"));
        r.put("state/stage-on_failure.sh", "true\n");
        let (c, o) = r.sh(&go);
        assert_ne!(c, 0, "{o}");
        let last = r.read("last.status");
        assert!(last.contains("|fail|") && last.contains("going back failed too"), "{last}\n{o}");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn releases_the_oldest_is_removed_but_never_the_live_one_or_the_one_it_replaced() {
        let Some(r) = Rig::rel_rig(REL_BUILD, 2, |_| {}) else { return };
        let mut shas = vec![];
        for n in 0..4 {
            if n > 0 {
                r.commit(&format!("echo rel{n} > f.txt"), &format!("c{n}"));
            }
            let (c, o) = r.run("run");
            assert_eq!(c, 0, "{o}");
            shas.push(r.head());
        }
        let kept = r.releases();
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert_eq!(kept[0], r.live());
        assert_eq!(r.live_file("out/index.html"), format!("built-{}", shas[3]));
        let prev = r.sh(&format!("cat site-releases/{}/out/index.html", kept[1])).1.trim().to_string();
        assert_eq!(prev, format!("built-{}", shas[2]), "the one just replaced is kept");
        assert!(r.unfinished().is_empty());
        assert_eq!(r.sh("ls -A site-releases/.done | wc -l").1.trim(), "2", "no marker is left for a removed release");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn releases_going_back_to_a_kept_release_is_a_switch_not_a_build() {
        let Some(r) = Rig::rel_rig(REL_BUILD, 3, |_| {}) else { return };
        assert_eq!(r.run("run").0, 0);
        let first = r.head();
        let first_release = r.live();
        for n in 1..=2 {
            r.commit(&format!("echo rel{n} > f.txt"), &format!("c{n}"));
            assert_eq!(r.run("run").0, 0);
        }
        assert_eq!(r.builds(), 3);
        let (c, o) = r.run(&format!("rollback {first}"));
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("a switch, not a build"), "{o}");
        assert_eq!(r.builds(), 3, "no stage ran");
        assert_eq!(r.live(), first_release);
        assert_eq!(r.live_file("out/index.html"), format!("built-{first}"));
        assert_eq!(r.head(), first, "the code folder follows");
        assert_eq!(r.read("pinned").trim(), first, "auto-deploy waits after a rollback");
        assert!(r.read("last.status").contains("|ok|"));
        // a commit that has no release any more is built as a new one
        r.sh(&format!("rm -rf site-releases/{first_release} site-releases/.done/{first_release}; git -C site worktree prune"));
        let (c, o) = r.run("run");
        assert_eq!(c, 0, "{o}");
        assert_eq!(r.builds(), 4, "the newest commit was built as a new release");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn releases_a_killed_deploy_leaves_no_live_half_release() {
        if !have("pkill") {
            assert!(!cfg!(unix), "pkill is needed");
            return;
        }
        let Some(r) = Rig::rel_rig(REL_BUILD, 3, |_| {}) else { return };
        assert_eq!(r.run("run").0, 0);
        let live = r.live();
        let second = r.commit("echo v2 > f.txt", "two");
        r.stage(&format!("[ \"$EDGEPANE_SHA\" = \"{second}\" ] && sleep 30\n{REL_BUILD}"));
        let mut outer = r.start("run");
        r.wait_for("the build", || r.read("raw.log").contains("==> build"));
        let pid = r.read("runner.pid").trim().to_string();
        r.sh(&format!("pkill -KILL -s {pid}"));
        let _ = outer.wait();
        assert_eq!(r.live(), live, "current was never changed");
        assert_eq!(r.unfinished().len(), 1, "the killed build left an unfinished folder");
        // the next run cleans it up, and records the lost deploy
        r.stage(REL_BUILD);
        let (c, o) = r.run("auto");
        assert!(o.contains("Removing the unfinished release"), "{c} {o}");
        assert!(r.unfinished().is_empty());
        assert!(r.read("last.status").contains("Interrupted"), "{}", r.read("last.status"));

        // killed after `current` was switched but before the deploy ended: the link and the service are put back
        assert_eq!(r.run("run").0, 0);
        let newest = r.live();
        assert_ne!(newest, live);
        r.put("state/rel.prev", &format!("{live}\n"));
        r.sh(&format!("printf '%s|%s|run\\n' {} {} > state/inflight", r.head(), second));
        let (_, o) = r.run("auto");
        assert!(o.contains("switched back"), "{o}");
        assert_eq!(r.live(), live, "current is back on the release that was serving before the deploy that never ended");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn releases_shared_paths_survive_a_switch() {
        let Some(r) = Rig::rel_rig(REL_BUILD, 3, |s| s.shared = vec!["data".into()]) else { return };
        // what the site holds now (uploads, kept outside Git) is what the first release shares
        r.put("site/data/up.txt", "kept");
        assert_eq!(r.run("run").0, 0);
        assert_eq!(r.live_file("data/up.txt"), "kept");
        assert!(r.sh("test -L site-releases/current/data").0 == 0, "the release holds a link, not a copy");
        // something the running site writes lands in the shared copy
        r.sh("echo more > site-releases/current/data/new.txt");
        r.commit("echo v2 > f.txt", "two");
        assert_eq!(r.run("run").0, 0);
        assert_eq!(r.releases().len(), 2);
        assert_eq!(r.live_file("data/up.txt"), "kept");
        assert_eq!(r.live_file("data/new.txt"), "more", "it survived the switch to a new release");
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_failed_build_puts_the_previous_output_back_and_a_good_deploy_keeps_no_copy() {
        for serve in ["static", "process"] {
            let Some(r) = Rig::new(GOOD_BUILD, |s| {
                s.serve = serve.into();
                if serve == "static" {
                    s.publish_dir = "dist".into();
                }
            }) else { return };
            let (c, o) = r.run("run");
            assert_eq!(c, 0, "{serve}: {o}");
            assert!(o.contains("seen:0") && !o.contains("kept a copy"), "there is nothing to keep on the first deploy: {o}");
            assert!(!r.snapshot_left());

            // a good deploy: a copy is kept while it builds, and is gone afterwards
            r.commit("echo v2 > f.txt", "two");
            let (c, o) = r.run("run");
            assert_eq!(c, 0, "{serve}: {o}");
            assert!(o.contains("kept a copy") && o.contains("seen:1"), "{serve}: {o}");
            assert!(!r.snapshot_left(), "{serve}: the copy is deleted after a good deploy");
            let second = r.head();
            assert_eq!(r.site("dist/index.html"), format!("built-{second}"));

            // A build that overwrites one output and deletes another must restore both without rebuilding.
            r.put("site/dist.ep-old/keep.txt", "user data");
            r.stage("echo half > dist/index.html\nrm -rf dist/sub\ntest -f build.flag\n");
            let bad = r.commit("rm build.flag\necho v3 > f.txt", "three");
            let (c, o) = r.run("run");
            assert_ne!(c, 0, "{serve}: {o}");
            assert!(o.contains("putting the previous output back") && o.contains("The previous output is running again"), "{serve}: {o}");
            assert_eq!(o.matches("==> build").count(), 1, "{serve}: it is not built a second time: {o}");
            assert_eq!(r.head(), second);
            assert_eq!(r.site("dist/index.html"), format!("built-{second}"), "{serve}");
            assert_eq!(r.site("dist/sub/a.txt"), "a", "{serve}: the whole folder is back");
            assert!(r.read("last.status").contains("|rolledback|") && r.read("bad.sha").trim() == bad, "{serve}");
            assert!(!r.snapshot_left(), "{serve}: the copy is deleted after a failed deploy too");
            assert!(!r.sh("ls -a site").1.contains(".edgepane-output."), "{serve}");
            assert_eq!(r.site("dist.ep-old/keep.txt"), "user data", "{serve}");

            // the same commit built again and failing: the output it spoiled is put back
            r.sh("git -C origin_work reset -q --hard HEAD~1");
            r.stage("rm -rf dist\nmkdir dist\nexit 1\n");
            let (c, o) = r.run("run");
            assert_ne!(c, 0, "{serve}: {o}");
            assert!(o.contains("Already at the latest commit") && o.contains("The previous output is running again"), "{serve}: {o}");
            assert_eq!(r.site("dist/index.html"), format!("built-{second}"), "{serve}");
            assert!(r.read("last.status").contains("|fail|") && r.read("last.status").contains("previous output is running"), "{serve}: {}", r.read("last.status"));
        }
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_copy_that_cannot_be_made_never_fails_the_deploy() {
        let Some(r) = Rig::new(GOOD_BUILD, |s| s.publish_dir = "dist".into()) else { return };
        assert_eq!(r.run("run").0, 0);
        r.put("fakebin/cp", "#!/bin/sh\nexit 1\n");
        r.sh("chmod +x fakebin/cp");
        let fake = format!("PATH={}/fakebin:$PATH sh {}/run.sh run", r.root, r.root);
        r.commit("echo v2 > f.txt", "two");
        let (c, o) = r.sh(&fake);
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("Warning: no copy of the current output"), "{o}");
        let second = r.head();
        // and when that deploy then fails, the old way back (a rebuild of the previous commit) still works
        r.commit("rm build.flag", "three");
        let (c, o) = r.sh(&fake);
        assert_ne!(c, 0, "{o}");
        assert!(o.contains("Warning: no copy") && o.contains("Going back"), "{o}");
        assert_eq!(o.matches("==> build").count(), 2, "rebuilt: {o}");
        assert!(r.read("last.status").contains("|rolledback|"));
        assert_eq!(r.site("dist/index.html"), format!("built-{second}"));
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_queued_start_waits_for_the_running_deploy_and_two_waiting_are_one() {
        let Some(r) = Rig::new("n=$(cat ../n 2>/dev/null || echo 0)\necho $((n+1)) > ../n\nsleep 4\necho built-$EDGEPANE_SHA\n", |_| {}) else { return };
        // nothing is running: queueing is an ordinary deploy
        let (c, o) = r.queue();
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("Done.") && !r.exists("queued"), "{o}");
        assert_eq!(r.rows(), 1);

        let mut first = r.start("run");
        r.wait_for("the build", || r.read("raw.log").contains("==> build"));
        let second = r.commit("echo v2 > f.txt", "two");
        let (c, o) = r.queue();
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("queued"), "{o}");
        assert!(r.exists("queued"));
        // a second request is part of the first
        let (c, o) = r.queue();
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("already waiting"), "{o}");
        // the poller never queues: it finds the lock taken and leaves
        assert_eq!(r.run("auto").0, 3);
        assert_eq!(r.rows(), 1, "nothing was recorded for the waiting requests");
        let _ = first.wait();
        r.wait_for("the queued deploy", || r.rows() == 3 && r.read("last.status").contains(&second));
        assert!(r.read("last.status").contains("|ok|"));
        assert_eq!(r.site("f.txt"), "v2");
        assert!(!r.exists("queued"));
        std::thread::sleep(std::time::Duration::from_secs(4));
        assert_eq!(r.rows(), 3, "two waiting requests ran once");
        assert_eq!(r.sh("cat n").1.trim(), "3");

        // a request that comes while the queued one runs waits for that one in turn
        r.commit("echo v3 > f.txt", "three");
        let mut again = r.start("run");
        r.wait_for("the build", || r.read("raw.log").contains("==> build"));
        assert!(r.queue().1.contains("queued"));
        let _ = again.wait();
        r.wait_for("the next one", || r.rows() == 5);
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_queued_deploy_can_be_taken_back() {
        let Some(r) = Rig::new("sleep 3\necho built\n", |_| {}) else { return };
        let mut first = r.start("run");
        r.wait_for("the build", || r.read("raw.log").contains("==> build"));
        assert!(r.queue().1.contains("queued"));
        assert!(r.exists("queued"));
        let (c, o) = r.run("unqueue");
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("removed"), "{o}");
        assert!(!r.exists("queued"));
        let _ = first.wait();
        std::thread::sleep(std::time::Duration::from_secs(4));
        assert_eq!(r.rows(), 1, "the removed request did not run");
        assert!(r.run("unqueue").1.contains("No deploy is queued"));
        // and a new request can queue again
        let mut next = r.start("run");
        r.wait_for("the build", || r.read("raw.log").contains("==> build"));
        assert!(r.queue().1.contains("queued"));
        let _ = next.wait();
        r.wait_for("it to run", || r.rows() == 3);
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn cancelling_the_running_deploy_lets_the_queued_one_go_ahead() {
        if !have("pkill") {
            assert!(!cfg!(unix), "pkill is needed");
            return;
        }
        let Some(r) = Rig::new("if [ ! -f ../ran ]; then touch ../ran; sleep 60; fi\necho built\n", |_| {}) else { return };
        let mut first = r.start("run");
        r.wait_for("the build", || r.read("raw.log").contains("==> build"));
        assert!(r.queue().1.contains("queued"));
        assert!(r.run("cancel").1.contains("Stopping"));
        let _ = first.wait();
        r.wait_for("the queued deploy", || r.rows() == 2 && r.read("last.status").contains("|ok|"));
        let history = r.read("history.log");
        assert!(history.lines().next().unwrap().contains("|fail|"), "the cancelled one is recorded as stopped: {history}");
        assert!(!r.exists("queued"));
    }

    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_runner_killed_with_everything_leaves_the_next_deploy_able_to_lock_and_recover() {
        if !have("pkill") {
            assert!(!cfg!(unix), "pkill is needed");
            return;
        }
        let Some(r) = Rig::new(GOOD_BUILD, |s| s.publish_dir = "dist".into()) else { return };
        assert_eq!(r.run("run").0, 0);
        let first = r.head();
        let second = r.commit("echo v2 > f.txt", "two");
        // the build empties the output and is killed, with the starter and everything else of the runner, half way
        r.stage("rm -rf dist\nmkdir dist\necho half > dist/index.html\nsleep 60\n");
        let mut outer = r.start("run");
        r.wait_for("the half written output", || r.read("raw.log").contains("==> build") && r.site("dist/index.html") == "half");
        let pid = r.read("runner.pid").trim().to_string();
        r.sh(&format!("pkill -KILL -s {pid}; pkill -KILL -f '{}/[r]un.sh'; true", r.root));
        let _ = outer.wait();
        r.wait_for("the lock to be free", || r.sh("flock -n state/lock true").0 == 0);
        assert!(r.exists("inflight"), "nothing recorded the result");
        assert_eq!(r.site("dist/index.html"), "half");

        // the next deploy can take the locks, records what happened, and puts the output back before it builds
        r.stage("echo \"before:$(cat dist/index.html)\"\n");
        let (c, o) = r.run("run");
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("did not finish") && o.contains("was put back"), "{o}");
        assert!(o.contains(&format!("before:built-{first}")), "the output of the version that was running was put back before anything else ran: {o}");
        let history = r.read("history.log");
        assert!(history.contains("|fail|") && history.lines().last().unwrap().contains("|ok|"), "{history}");
        assert!(!r.exists("inflight") && !r.snapshot_left());
        assert_eq!(r.head(), second);
    }

    /// `EDGEPANE_DUMP_RUNNER=/path/run.sh EDGEPANE_DUMP_ST=/path/state` writes the runner generated for a systemd site (id
    /// ep-test-sys, account ep-test-svc, adopted unit ep-test-app.service on port 18099), so it can be tried by hand
    /// against a real service. Without the variables this does nothing.
    #[test]
    fn dump_the_runner_when_asked() {
        let (Some(out), Some(st)) = (std::env::var_os("EDGEPANE_DUMP_RUNNER"), std::env::var("EDGEPANE_DUMP_ST").ok()) else { return };
        let s = DeploySpec { id: "ep-test-sys".into(), dir: "/home/ep-test-svc/site".into(), owner: "ep-test-svc".into(), branch: "main".into(), serve: "process".into(), supervisor: "systemd".into(), unit: "ep-test-app.service".into(), port: Some(18099), health_url: "http://127.0.0.1:18099/".into(), publish_dir: "dist".into(), ..spec() };
        std::fs::write(out, run_script(&s).replace(&format!("ST='{BASE}/ep-test-sys'"), &format!("ST='{st}'"))).unwrap();
    }

    #[test]
    fn a_site_inside_the_repository_runs_from_its_own_folder() {
        let s = check_spec(DeploySpec { app_dir: " /apps/web/ ".into(), ..spec() }).unwrap();
        assert_eq!(s.app_dir, "apps/web");
        assert_eq!(work_dir(&s), "/var/www/shop/apps/web");
        assert_eq!(work_dir(&spec()), "/var/www/shop");
        assert!(unit_text(&s).contains("WorkingDirectory=/var/www/shop/apps/web\n"));
        assert!(start_script(&s).contains("cd '/var/www/shop/apps/web'"));
        let r = run_script(&s);
        assert!(r.contains("D='/var/www/shop'\nAPP='/var/www/shop/apps/web'\n"), "git stays at the top, stages run in the site folder");
        sh_ok("run.sh with a site folder", &r);
    }

    /// The stages of a site that lives in a sub-folder run there, while Git works at the top of the repository.
    #[test]
    #[cfg_attr(not(unix), ignore = "needs sh, git and flock; on Windows run with EDGEPANE_TEST_WSL=1 and --ignored")]
    fn a_deploy_runs_its_stages_in_the_site_folder() {
        let have = |c: &str| std::process::Command::new("sh").arg("-c").arg(format!("command -v {c}")).output().map(|o| o.status.success()).unwrap_or(false);
        if !have("git") || !have("flock") || !have("setsid") {
            assert!(!cfg!(target_os = "linux"), "runner tests need sh, git, flock and setsid");
            eprintln!("skipped: missing git or flock");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap().replace('\\', "/");
        let run = |cwd: &str, script: &str| {
            let o = std::process::Command::new("sh").arg("-c").arg(script).current_dir(cwd).output().unwrap();
            (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
        };
        let git = "git -c user.email=t@t -c user.name=t";
        let setup = format!("set -e\ncd {root}\ngit init -q -b main origin_work\ncd origin_work\nmkdir -p apps/web\necho here > apps/web/marker.txt\necho top > top.txt\n{git} add -A\n{git} commit -qm one\ncd ..\ngit clone -q origin_work site\ngit -C site remote set-url origin {root}/origin_work\n");
        let (c, o) = run(&root, &setup);
        assert_eq!(c, 0, "{o}");
        let id = "sub";
        let s = DeploySpec { id: id.into(), dir: format!("{root}/site"), app_dir: "apps/web".into(), owner: "x".into(), branch: "main".into(), serve: "static".into(), supervisor: "none".into(), runtime: String::new(), version: String::new(), port: None, ..spec() };
        let st = format!("{root}/state");
        let script = run_script(&s).replace(&format!("ST='{BASE}/{id}'"), &format!("ST='{st}'"));
        std::fs::create_dir_all(&st).unwrap();
        std::fs::write(format!("{st}/stage-build.sh"), "test -f marker.txt && test ! -f top.txt && echo in-site-folder:$EDGEPANE_DIR\n").unwrap();
        std::fs::write(format!("{root}/run.sh"), &script).unwrap();
        let (c, o) = run(&root, &format!("sh {root}/run.sh run"));
        assert_eq!(c, 0, "{o}");
        assert!(o.contains(&format!("in-site-folder:{root}/site/apps/web")), "{o}");

        // a folder that is not in the repository says so
        let missing = DeploySpec { app_dir: "nope".into(), ..s };
        std::fs::write(format!("{root}/run2.sh"), run_script(&missing).replace(&format!("ST='{BASE}/{id}'"), &format!("ST='{st}'"))).unwrap();
        let (c, o) = run(&root, &format!("sh {root}/run2.sh run"));
        assert_ne!(c, 0, "{o}");
        assert!(o.contains("is not in the repository"), "{o}");
    }
}
