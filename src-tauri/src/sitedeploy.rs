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
//! | `last.status`, `history.log`, `pinned`, `bad.sha`, `checked` | results and bookkeeping |
//!
//! Values that end up in a shell script are validated and single-quoted with `sq`. User scripts are never put into a
//! command line: they are written to files and run with `sh -e`.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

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
    pub steps: Steps,
    pub auto_rollback: bool,
    pub auto_deploy: bool,
    /// minutes between checks of the repository
    pub interval_min: u32,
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
            steps: Steps::default(),
            auto_rollback: true,
            auto_deploy: false,
            interval_min: 5,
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

pub fn check_spec(mut s: DeploySpec) -> Res<DeploySpec> {
    if !valid_site_id(&s.id) {
        return Err("The site name may only contain letters, numbers, - and _".into());
    }
    if !valid_path(&s.dir) || s.dir == "/" {
        return Err("The code folder has invalid characters".into());
    }
    if !valid_user(&s.owner) {
        return Err("Invalid account name".into());
    }
    s.repo = s.repo.trim().to_string();
    if !s.repo.is_empty() {
        deploy::check_repo(&s.repo)?;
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
    if !s.health_url.is_empty() && !((s.health_url.starts_with("http://") || s.health_url.starts_with("https://")) && s.health_url.len() <= 300 && s.health_url.chars().all(|c| c.is_ascii_graphic() && !"'\"`$\\".contains(c))) {
        return Err("The health check address must be an http:// or https:// URL".into());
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
    if s.interval_min == 0 || s.interval_min > 1440 || (s.interval_min >= 60 && s.interval_min % 60 != 0) {
        return Err("Check every 1 to 59 minutes, or every whole number of hours".into());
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
            Some(j) if after[..j].chars().all(|c| c.is_ascii_uppercase() || c == '_') && !after[..j].is_empty() => match vals.iter().find(|(k, _)| *k == &after[..j]) {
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
ST=@ST@
D=@DIR@
APP=@APP@
BR=@BRANCH@
RT=@RUNTIME@
SITE=@ID@
SUP=@SUP@
PORT=@PORT@
HEALTH=@HEALTH@
AUTO_ROLLBACK=@AR@
UNIT=@UNIT@
PM2N=@PM2@
STAGES=@STAGES@
@PRELUDE@
# Run again with the output kept, so "last deploy log" can be read later. The log is saved only when the run
# recorded a result, so a poller that finds nothing new does not replace the log of the last real deploy.
if [ -z "$EDGEPANE_LOGGED" ]; then
  EDGEPANE_LOGGED=1; export EDGEPANE_LOGGED
  mkdir -p "$ST" 2>/dev/null
  BEFORE=$(cat "$ST/last.status" 2>/dev/null)
  ( umask 077; ( sh "$0" "$@"; echo $? > "$ST/rc" ) 2>&1 | tee "$ST/run.log" )
  RC=$(cat "$ST/rc" 2>/dev/null); [ -n "$RC" ] || RC=1
  [ "$(cat "$ST/last.status" 2>/dev/null)" = "$BEFORE" ] || { cp "$ST/run.log" "$ST/last.log" 2>/dev/null; chmod 600 "$ST/last.log" 2>/dev/null; }
  exit "$RC"
fi
MODE=${1:-run}
ARG=${2:-}
TRIG=$MODE
T0=$(date +%s)
PREV=""
NEW=""
FAILED=""
export EDGEPANE_SITE="$SITE" EDGEPANE_DIR="$APP" EDGEPANE_ENV="$ST/env" EDGEPANE_PORT="$PORT" GIT_TERMINAL_PROMPT=0

now() { date +%s; }
say() { printf '%s\n' "$*"; }
oneline() { printf '%s' "$1" | tr '|\r\n' '   ' | cut -c1-300; }
record() {
  SECS=$(( $(now) - T0 ))
  printf '%s|%s|%s|%s|%s\n' "$(now)" "$1" "$2" "$SECS" "$(oneline "$3")" > "$ST/last.status"
  SUBJ=""
  [ -n "$2" ] && SUBJ=$(oneline "$(git -C "$D" log -1 --format=%s "$2" 2>/dev/null)")
  printf '%s|%s|%s|%s|%s|%s|%s\n' "$(now)" "$1" "$2" "$PREV" "$SECS" "$TRIG" "$SUBJ" >> "$ST/history.log"
  tail -n 100 "$ST/history.log" > "$ST/history.tmp" 2>/dev/null && mv -f "$ST/history.tmp" "$ST/history.log"
}
die() { say "$1"; record fail "${NEW:-$PREV}" "$1"; exit 1; }

mkdir -p "$ST" 2>/dev/null
exec 9>"$ST/lock"
if command -v flock >/dev/null 2>&1; then flock -n 9 || { say "Another deploy is already running."; exit 3; }; fi

g() {
  if [ -s "$ST/cred" ]; then git -c credential.helper= -c "credential.helper=store --file=$ST/cred" "$@"; else git "$@"; fi
}
dirty() { [ -n "$(git status --porcelain --untracked-files=no 2>/dev/null)" ]; }

TO=""
command -v timeout >/dev/null 2>&1 && TO="timeout 900"
if [ -n "$RT" ] && ! command -v mise >/dev/null 2>&1; then
  say "Note: mise is not installed, so the server's own $RT is used."
fi

# runfile NAME FILE: run one script in the app folder with the app's environment
runfile() {
  [ -s "$2" ] || return 0
  say "==> $1"
  (
    [ -f "$ST/env.sh" ] && . "$ST/env.sh"
    export EDGEPANE_STAGE="$1" EDGEPANE_SHA="$NEW" EDGEPANE_PREV_SHA="$PREV" EDGEPANE_BRANCH="$BR"
    cd "$APP" 2>/dev/null || { say "The folder $APP is not in the repository at this version."; exit 1; }
    if [ -n "$RT" ] && command -v mise >/dev/null 2>&1; then exec $TO mise exec "$RT" -- sh -e "$2"; else exec $TO sh -e "$2"; fi
  )
}
runstage() { runfile "$1" "$ST/stage-$1.sh"; }

restart_app() {
  case "$SUP" in
    systemd)
      say "==> restart $UNIT"
      if [ "$(id -u)" = 0 ]; then systemctl restart "$UNIT"; else sudo -n systemctl restart "$UNIT"; fi || { say "Could not restart $UNIT. Save the deploy again to repair the permission."; return 1; }
      ;;
    pm2)
      say "==> reload $PM2N"
      if pm2 describe "$PM2N" >/dev/null 2>&1; then pm2 reload "$PM2N" --update-env; else pm2 start "$ST/start.sh" --name "$PM2N" --interpreter sh; fi || return 1
      pm2 save --force >/dev/null 2>&1
      ;;
  esac
  return 0
}

health() {
  if [ -n "$HEALTH" ]; then
    if ! command -v curl >/dev/null 2>&1; then say "curl is not installed, so the health check was skipped."; return 0; fi
    say "==> health check $HEALTH"
    i=0
    while [ "$i" -lt 10 ]; do
      curl -fsS -o /dev/null -m 8 "$HEALTH" 2>"$ST/health.err" && return 0
      i=$((i+1)); sleep 3
    done
    say "The health check did not pass: $(head -c 200 "$ST/health.err" 2>/dev/null)"
    return 1
  fi
  case "$SUP" in
    systemd)
      sleep 3
      for n in 1 2; do
        systemctl is-active --quiet "$UNIT" || { say "$UNIT is not running. Last log lines:"; journalctl -u "$UNIT" -n 25 --no-pager 2>&1 | tail -n 40; return 1; }
        sleep 3
      done
      ;;
    pm2)
      sleep 3
      P=$(pm2 pid "$PM2N" 2>/dev/null | tail -n 1)
      [ -n "$P" ] && [ "$P" != 0 ] || { say "The app is not running. Last log lines:"; pm2 logs "$PM2N" --nostream --lines 25 2>&1 | tail -n 40; return 1; }
      ;;
  esac
  return 0
}

build_and_start() {
  for s in $STAGES; do runstage "$s" || { FAILED="$s"; return 1; }; done
  restart_app || { FAILED="restart"; return 1; }
  health || { FAILED="health check"; return 1; }
  return 0
}

cd "$D" 2>/dev/null || die "The folder $D does not exist."
git rev-parse --is-inside-work-tree >/dev/null 2>&1 || die "$D is not a Git repository."
[ -n "$BR" ] || BR=$(git rev-parse --abbrev-ref HEAD 2>/dev/null)
{ [ -n "$BR" ] && [ "$BR" != HEAD ]; } || die "The repository is not on a branch. Choose the branch to deploy."
PREV=$(git rev-parse HEAD 2>/dev/null)
NEW=$PREV

case "$MODE" in
  restart)
    restart_app && health && { say "Done."; exit 0; }
    exit 1
    ;;
  stage)
    case "$ARG" in before_install|install|build|release|start|after_deploy|on_failure) ;; *) say "Unknown stage."; exit 1 ;; esac
    runstage "$ARG"
    exit $?
    ;;
  cmd)
    printf '%s' "$ARG" | base64 -d > "$ST/adhoc.sh" 2>/dev/null || { say "Could not read the command."; exit 1; }
    runfile command "$ST/adhoc.sh"
    rc=$?
    rm -f "$ST/adhoc.sh"
    exit $rc
    ;;
  rollback)
    say "Rolling back..."
    case "$ARG" in ''|*[!0-9a-f]*) die "Choose a commit to roll back to." ;; esac
    NEW=$(git rev-parse --verify --quiet "$ARG^{commit}") || die "That commit is not in this repository."
    dirty && die "The folder has local changes to tracked files. Rolling back was stopped so nothing is lost."
    git reset --keep "$NEW" >/dev/null 2>&1 || die "Could not move to $NEW."
    ;;
  run|auto)
    g fetch --quiet origin "+refs/heads/$BR:refs/remotes/origin/$BR" || die "Could not fetch from the repository. Check that the server is allowed to read it."
    REMOTE=$(git rev-parse "refs/remotes/origin/$BR" 2>/dev/null) || die "The branch $BR was not found on the remote."
    if [ "$MODE" = auto ]; then
      [ -f "$ST/pinned" ] && { say "Auto-deploy is paused after a rollback. Deploy the latest version to resume."; exit 0; }
      [ "$REMOTE" = "$(cat "$ST/bad.sha" 2>/dev/null)" ] && { say "The latest commit failed to deploy. Waiting for a new commit."; exit 0; }
      if [ "$REMOTE" = "$PREV" ]; then date +%s > "$ST/checked"; say "Already up to date."; exit 0; fi
    fi
    dirty && die "The folder has local changes to tracked files, so nothing was deployed."
    if [ "$REMOTE" != "$PREV" ]; then
      git merge-base --is-ancestor "$PREV" "$REMOTE" || die "The folder has commits that are not on origin/$BR, so it cannot be fast-forwarded."
      say "Updating $(printf '%.7s' "$PREV") -> $(printf '%.7s' "$REMOTE")"
      git merge --ff-only --quiet "$REMOTE" || die "Could not fast-forward to origin/$BR."
    else
      say "Already at the latest commit. Rebuilding."
    fi
    NEW=$(git rev-parse HEAD)
    rm -f "$ST/pinned"
    ;;
  *)
    say "Unknown mode."
    exit 1
    ;;
esac

if build_and_start; then
  rm -f "$ST/bad.sha"
  [ "$MODE" = rollback ] && printf '%s\n' "$NEW" > "$ST/pinned"
  runstage after_deploy || say "after_deploy failed, but the deploy itself succeeded."
  record ok "$NEW" "Deployed"
  say "Done."
  exit 0
fi

WHY=$FAILED
say "The $WHY step failed."
runstage on_failure || true
if [ "$MODE" != rollback ]; then
  printf '%s\n' "$NEW" > "$ST/bad.sha"
  if [ "$AUTO_ROLLBACK" = 1 ] && [ -n "$PREV" ] && [ "$NEW" != "$PREV" ]; then
    say "Going back to $(printf '%.7s' "$PREV")..."
    if git reset --keep "$PREV" >/dev/null 2>&1 && build_and_start; then
      record rolledback "$PREV" "$WHY failed. The previous version is running."
      exit 1
    fi
    record fail "$PREV" "$WHY failed and going back failed too."
    exit 1
  fi
fi
record fail "$NEW" "$WHY failed"
exit 1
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
            ("HEALTH", sq(&s.health_url)),
            ("AR", sq(if s.auto_rollback { "1" } else { "0" })),
            ("UNIT", sq(&unit_name(s))),
            ("PM2", sq(&s.pm2_name)),
            ("STAGES", sq(&deploy_stages(s))),
            ("PRELUDE", prelude(&s.owner)),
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
        "#!/bin/sh\n# Written by EdgePane: how the app starts.\n{}cd {} || exit 1\n[ -f {env} ] && . {env}\nexport EDGEPANE_SITE={} EDGEPANE_STAGE=start\nRT={}\nF={}\nif [ -n \"$RT\" ] && command -v mise >/dev/null 2>&1; then exec mise exec \"$RT\" -- sh -e \"$F\"; else exec sh -e \"$F\"; fi\n",
        prelude(&s.owner),
        sq(&work_dir(s)),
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
        dir = work_dir(s),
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
        "# Managed by EdgePane: deploys {id} when its branch has a new commit. Change it in the Deployments app.\nSHELL=/bin/sh\nPATH=/usr/local/sbin:/usr/local/bin:/sbin:/bin:/usr/sbin:/usr/bin\n{when} {owner} {st}/run.sh auto >/dev/null 2>&1\n",
        id = s.id,
        owner = s.owner,
        st = state_dir(&s.id),
    )
}

/// The root script that writes everything for one site. `env` is written only when given (saving the spec must not
/// wipe the variables); an empty file is created the first time.
pub fn install_script(s: &DeploySpec, env: Option<&[EnvVar]>) -> String {
    let st = state_dir(&s.id);
    let mut t = String::from("set -e\n");
    t += &format!("id -u {o} >/dev/null 2>&1 || {{ echo 'There is no account named '{o}; exit 1; }}\n", o = sq(&s.owner));
    t += &format!("ST={}\nmkdir -p /var/lib/edgepane \"$ST\"\nchmod 755 /var/lib/edgepane /var/lib/edgepane/deploy \"$ST\"\nchown {} \"$ST\"\n", sq(&st), sq(&s.owner));
    t += &format!("w() {{ ( umask 077; printf '%s' \"$3\" | base64 -d > \"$ST/$1.new\" && chmod \"$2\" \"$ST/$1.new\" && chown {} \"$ST/$1.new\" && mv -f \"$ST/$1.new\" \"$ST/$1\" ); }}\n", sq(&s.owner));
    let spec_json = serde_json::to_string(s).unwrap_or_default();
    t += &format!("w spec.json 644 {}\n", sq(&b64(&spec_json)));
    t += &format!("w dir 644 {}\n", sq(&b64(&format!("{}\n", s.dir))));
    t += &format!("w unit 644 {}\n", sq(&b64(&format!("{}\n", if s.supervisor == "systemd" { unit_name(s) } else { String::new() }))));
    t += &format!("w run.sh 755 {}\n", sq(&b64(&run_script(s))));
    let mut steps = s.steps.clone();
    for (name, text) in step_slots(&mut steps) {
        let file = format!("stage-{name}.sh");
        if text.is_empty() {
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
    match env {
        Some(e) => {
            t += &format!("w env 600 {}\nw env.sh 600 {}\n", sq(&b64(&env_file(e))), sq(&b64(&env_sh(e))));
        }
        None => t += "[ -f \"$ST/env\" ] || w env 600 ''\n[ -f \"$ST/env.sh\" ] || w env.sh 600 ''\n",
    }

    // the service, and the one permission the owner needs to restart it
    let sudoers = format!("/etc/sudoers.d/edgepane-{}", s.id);
    if s.supervisor == "systemd" {
        let unit = unit_name(s);
        if managed_unit(s) {
            t += &format!("echo 'Writing the service...'\nprintf '%s' {} | base64 -d > {}\nsystemctl daemon-reload\nsystemctl enable {} >/dev/null 2>&1 || true\n", sq(&b64(&unit_text(s))), sq(&format!("/etc/systemd/system/{unit}")), sq(&unit));
        }
        if s.owner != "root" {
            t += &format!(
                "SC=$(command -v systemctl)\ncommand -v visudo >/dev/null 2>&1 || {{ echo 'sudo is not installed, so the service cannot be restarted without a password.'; exit 1; }}\nprintf '%s ALL=(root) NOPASSWD: %s restart %s, %s is-active %s\\n' {o} \"$SC\" {u} \"$SC\" {u} > {f}.new\nchmod 440 {f}.new\nif visudo -cf {f}.new >/dev/null 2>&1; then mv -f {f}.new {f}; else rm -f {f}.new; echo 'Could not set up the permission to restart the service.'; exit 1; fi\n",
                o = sq(&s.owner),
                u = sq(&unit),
                f = sq(&sudoers),
            );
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
    t += &format!("echo 'Deploys are set up for {}.'\n", s.id);
    t
}

/// Remove everything EdgePane added for one site. The code, the web server config and an adopted service stay.
pub fn remove_script(id: &str) -> Res<String> {
    if !valid_site_id(id) {
        return Err("Invalid site name".into());
    }
    let unit = format!("edgepane-{id}.service");
    Ok(format!(
        "set -e\nrm -f {cron} {sudoers}\nif [ -f {uf} ]; then systemctl disable --now {u} >/dev/null 2>&1 || true; rm -f {uf}; systemctl daemon-reload; fi\nrm -rf {st}\necho 'The deploy setup for {id} was removed. The site itself was not changed.'\n",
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
    pub at: i64,
    pub result: String,
    pub sha: String,
    pub prev: String,
    pub secs: u64,
    /// run, auto or rollback
    pub trigger: String,
    pub subject: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeployInfo {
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
    pub auto: bool,
    /// the service's state: active, inactive, failed, or empty
    pub service: String,
}

const STATUS_SCRIPT: &str = r##"B=/var/lib/edgepane/deploy
for d in "$B"/*/; do
  [ -f "${d}spec.json" ] || continue
  id=$(basename "$d")
  echo "@@D|$id"
  echo "@@J|$(tr -d '\n' < "${d}spec.json")"
  D=$(cat "${d}dir" 2>/dev/null)
  echo "@@L|$(cat "${d}last.status" 2>/dev/null)"
  tail -n 30 "${d}history.log" 2>/dev/null | while IFS= read -r l; do echo "@@H|$l"; done
  [ -f "${d}pinned" ] && echo "@@P|$(cat "${d}pinned")"
  [ -f "${d}bad.sha" ] && echo "@@B|$(cat "${d}bad.sha")"
  [ -f "${d}checked" ] && echo "@@K|$(cat "${d}checked")"
  [ -f "/etc/cron.d/edgepane-deploy-$id" ] && echo "@@A|1"
  if [ -n "$D" ] && [ -d "$D" ]; then
    echo "@@G|$(git -c safe.directory='*' -C "$D" rev-parse HEAD 2>/dev/null)|$(git -c safe.directory='*' -C "$D" rev-parse --abbrev-ref HEAD 2>/dev/null)|$(git -c safe.directory='*' -C "$D" status --porcelain --untracked-files=no 2>/dev/null | wc -l | tr -d ' ')|$(git -c safe.directory='*' -C "$D" log -1 --format=%s 2>/dev/null | tr '|' ' ')"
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
            "J" => cur.spec = serde_json::from_str(val).ok(),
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
                    cur.history.insert(0, HistoryRow { at: f[0].parse().unwrap_or(0), result: f[1].into(), sha: f[2].into(), prev: f[3].into(), secs: f[4].parse().unwrap_or(0), trigger: f[5].into(), subject: f[6].trim().into() });
                }
            }
            "P" => cur.pinned = val.trim().into(),
            "B" => cur.bad = val.trim().into(),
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
G="git -c safe.directory=*"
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
    pub spec: DeploySpec,
    /// the environment; absent keeps what is on the server
    #[serde(default)]
    pub env: Option<Vec<EnvVar>>,
}

/// Every deploy on this server, with its last result and what is checked out.
#[tauri::command]
pub async fn deploy_status(state: State<'_, AppState>, id: String) -> Res<Vec<DeployInfo>> {
    let c = conn(&state, &id)?;
    let out = c.run_ok(STATUS_SCRIPT, false).await.unwrap_or_default();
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

/// Install or change the deploy for a site: the files, the service and its permission, and the poller.
#[tauri::command]
pub async fn deploy_save(app: AppHandle, state: State<'_, AppState>, id: String, job: String, input: DeployInput) -> Res<()> {
    let spec = check_spec(input.spec)?;
    let env = input.env.map(|e| check_env(e, spec.port)).transpose()?;
    let c = conn(&state, &id)?;
    let script = install_script(&spec, env.as_deref());
    audit(&state, &id, "Saved a deploy", &format!("{} ({}, {})", spec.id, spec.framework, spec.serve), true, "");
    tokio::spawn(async move { c.run_job(&app, &job, &script, true).await });
    Ok(())
}

async fn run_mode(app: AppHandle, state: &State<'_, AppState>, id: String, job: String, site: String, owner: String, args: &str, action: &str) -> Res<()> {
    if !valid_site_id(&site) {
        return Err("Invalid site name".into());
    }
    if !valid_user(&owner) {
        return Err("Invalid account name".into());
    }
    let c = conn(state, &id)?;
    let m = me(&id, &c).await?;
    let script = format!("{}/run.sh {args}", sq(&state_dir(&site)));
    audit(state, &id, action, &site, true, "");
    let (full, sudo) = as_user(&m.user, &owner, &script);
    tokio::spawn(async move { c.run_job(&app, &job, &full, sudo).await });
    Ok(())
}

/// Deploy now: fetch, fast-forward, build, restart, check, and go back if it fails.
#[tauri::command]
pub async fn deploy_run(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String) -> Res<()> {
    run_mode(app, &state, id, job, site, owner, "run", "Started a deploy").await
}

/// Put an earlier commit back, and pause auto-deploy until the next deploy by hand.
#[tauri::command]
pub async fn deploy_rollback(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String, sha: String) -> Res<()> {
    if !valid_sha(&sha) {
        return Err("Choose a commit to roll back to".into());
    }
    run_mode(app, &state, id, job, site, owner, &format!("rollback {}", sq(&sha)), "Rolled a deploy back").await
}

/// Restart the app without deploying.
#[tauri::command]
pub async fn deploy_restart(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String) -> Res<()> {
    run_mode(app, &state, id, job, site, owner, "restart", "Restarted a deployed app").await
}

/// Run one stage now, on the current checkout.
#[tauri::command]
pub async fn deploy_stage(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String, stage: String) -> Res<()> {
    if !STAGES.contains(&stage.as_str()) {
        return Err("Unknown stage".into());
    }
    run_mode(app, &state, id, job, site, owner, &format!("stage {}", sq(&stage)), "Ran a deploy stage").await
}

/// Run a one-off command in the site's folder, with its environment.
#[tauri::command]
pub async fn deploy_command(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String, command: String) -> Res<()> {
    let text = clean_script("command", &command, 4096)?;
    if text.trim().is_empty() {
        return Err("Enter a command".into());
    }
    run_mode(app, &state, id, job, site, owner, &format!("cmd {}", sq(&b64(&text))), "Ran a command on a site").await
}

/// The environment the app runs with.
#[tauri::command]
pub async fn deploy_env_get(state: State<'_, AppState>, id: String, site: String, owner: String) -> Res<Vec<EnvVar>> {
    if !valid_site_id(&site) || !valid_user(&owner) {
        return Err("Invalid site name".into());
    }
    let c = conn(&state, &id)?;
    let m = me(&id, &c).await?;
    let (full, sudo) = as_user(&m.user, &owner, &format!("cat {} 2>/dev/null || true", sq(&format!("{}/env", state_dir(&site)))));
    Ok(parse_env_file(&c.run_ok(&full, sudo).await?))
}

/// The output of the last deploy that finished with a result (the end of it, up to 80 KB).
#[tauri::command]
pub async fn deploy_log(state: State<'_, AppState>, id: String, site: String, owner: String) -> Res<String> {
    if !valid_site_id(&site) || !valid_user(&owner) {
        return Err("Invalid site name".into());
    }
    let c = conn(&state, &id)?;
    let m = me(&id, &c).await?;
    let (full, sudo) = as_user(&m.user, &owner, &format!("tail -c 80000 {} 2>/dev/null || true", sq(&format!("{}/last.log", state_dir(&site)))));
    c.run_ok(&full, sudo).await
}

/// Replace the environment and restart the app so it picks the change up.
#[tauri::command]
pub async fn deploy_env_set(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String, owner: String, port: Option<u16>, env: Vec<EnvVar>) -> Res<()> {
    if !valid_site_id(&site) || !valid_user(&owner) {
        return Err("Invalid site name".into());
    }
    let env = check_env(env, port)?;
    let c = conn(&state, &id)?;
    let st = state_dir(&site);
    let o = sq(&owner);
    let script = format!(
        "set -e\nST={st}\n[ -d \"$ST\" ] || {{ echo 'This site has no deploy set up.'; exit 1; }}\nw() {{ ( umask 077; printf '%s' \"$2\" | base64 -d > \"$ST/$1.new\" && chmod 600 \"$ST/$1.new\" && chown {o} \"$ST/$1.new\" && mv -f \"$ST/$1.new\" \"$ST/$1\" ); }}\nw env {a}\nw env.sh {b}\necho 'Environment saved.'\n(cd / && su -s /bin/sh -c {run} {o}) || true\n",
        st = sq(&st),
        a = sq(&b64(&env_file(&env))),
        b = sq(&b64(&env_sh(&env))),
        run = sq(&format!("{}/run.sh restart", sq(&st))),
    );
    audit(&state, &id, "Changed the environment of a deployed app", &site, true, &format!("{} variables", env.len()));
    tokio::spawn(async move { c.run_job(&app, &job, &script, true).await });
    Ok(())
}

/// Clone a repository into an empty folder, as the account that will own it.
/// `cred` is a credential file on the server (see `gitprovider::temp_cred_script`): it is used for this clone and removed after.
pub fn clone_script(repo: &str, branch: &str, dir: &str, owner: &str, cred: Option<&str>) -> String {
    let b = if branch.is_empty() { String::new() } else { format!("-b {} ", sq(branch)) };
    let helper = cred.map(|p| format!("-c credential.helper= -c {} ", sq(&format!("credential.helper=store --file={p}")))).unwrap_or_default();
    let git = format!("GIT_TERMINAL_PROMPT=0 git {helper}clone {b}-- {} {}", sq(repo), sq(dir));
    let trap = cred.map(|p| format!("trap \"rm -f {p}\" EXIT\n")).unwrap_or_default();
    format!(
        "{trap}set -e
D={d}
id -u {o} >/dev/null 2>&1 || {{ echo 'There is no account named '{o}; exit 1; }}
if [ -d \"$D/.git\" ]; then echo 'The folder already holds a repository, so it is used as it is.'; exit 0; fi
if [ -e \"$D\" ] && [ -n \"$(ls -A \"$D\" 2>/dev/null)\" ]; then echo 'The folder is not empty, so nothing was cloned into it.'; exit 1; fi
mkdir -p \"$D\"
chown {o} \"$D\"
echo 'Cloning...'
{su}
echo 'Done.'
",
        d = sq(dir),
        o = sq(owner),
        su = deploy::su(owner, &git),
    )
}

/// `account` is a connected GitHub account: its token is used for this clone only (a temporary file the server
/// makes and removes), and the repository must be on GitHub.
#[tauri::command]
pub async fn deploy_clone(app: AppHandle, state: State<'_, AppState>, id: String, job: String, repo: String, branch: String, dir: String, owner: String, account: Option<String>) -> Res<()> {
    let repo = repo.trim().to_string();
    if repo.is_empty() {
        return Err("Enter the repository address".into());
    }
    deploy::check_repo(&repo)?;
    let branch = branch.trim().to_string();
    deploy::check_branch(&branch)?;
    if !valid_path(&dir) || dir == "/" {
        return Err("The folder has invalid characters".into());
    }
    if !valid_user(&owner) {
        return Err("Invalid account name".into());
    }
    let account = account.filter(|a| !a.is_empty());
    if account.is_some() && crate::gitprovider::repo_from_url(&repo).is_none() {
        return Err("A connected GitHub account can only be used with a repository on github.com.".into());
    }
    let c = conn(&state, &id)?;
    let cred = match &account {
        Some(a) => {
            let line = crate::gitprovider::cred_line(&crate::gitprovider::token_for(&state, a)?)?;
            let o = c.run(&crate::gitprovider::temp_cred_script(&owner)?, true, Some(line.into_bytes())).await?;
            match (o.code, crate::gitprovider::temp_cred_path(&o.stdout)) {
                (Some(0), Some(p)) => Some(p),
                _ => return Err(if o.stderr.trim().is_empty() { "The server could not store the sign-in for this download.".into() } else { o.stderr.trim().to_string() }),
            }
        }
        None => None,
    };
    let script = clone_script(&repo, &branch, &dir, &owner, cred.as_deref());
    audit(&state, &id, "Cloned a repository", &format!("{} into {dir}", strip_credentials(&repo)), true, if account.is_some() { "with a connected account" } else { "" });
    tokio::spawn(async move { c.run_job(&app, &job, &script, true).await });
    Ok(())
}

/// Remove the deploy setup. The code and the web server config stay.
#[tauri::command]
pub async fn deploy_remove(app: AppHandle, state: State<'_, AppState>, id: String, job: String, site: String) -> Res<()> {
    let script = remove_script(&site)?;
    let c = conn(&state, &id)?;
    audit(&state, &id, "Removed a deploy setup", &site, true, "");
    tokio::spawn(async move { c.run_job(&app, &job, &script, true).await });
    Ok(())
}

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
        let t = fill("A=@X@ B=@Y@ \"$@\" @lower@ @NOPE@ end@", &[("X", "@Y@".into()), ("Y", "2".into())]);
        assert_eq!(t, "A=@Y@ B=2 \"$@\" @lower@ @NOPE@ end@");
    }

    #[test]
    fn the_deploy_script_does_the_steps_in_order_and_goes_back_on_failure() {
        let t = run_script(&spec());
        assert!(t.contains("ST='/var/lib/edgepane/deploy/shop'") && t.contains("D='/var/www/shop'") && t.contains("BR='main'") && t.contains("RT='node@20'"));
        assert!(t.contains("STAGES='before_install install build release'") && t.contains("UNIT='edgepane-shop.service'"));
        let at = |needle: &str| t.find(needle).unwrap_or_else(|| panic!("missing {needle}"));
        assert!(at("g fetch") < at("--ff-only") && at("--ff-only") < at("build_and_start; then") || at("g fetch") < at("git merge --ff-only"));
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
        assert!(cron_text(&spec()).contains("*/5 * * * * deploy /var/lib/edgepane/deploy/shop/run.sh auto"));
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
        let t = clone_script("https://github.com/a/b.git", "main", "/var/www/shop", "deploy", None);
        assert!(t.contains("git clone -b") && t.contains("github.com/a/b.git") && t.contains("/var/www/shop"), "{t}");
        assert!(t.contains("su -s /bin/sh -c") && t.contains("is not empty") && t.contains("GIT_TERMINAL_PROMPT=0"));
        assert!(!t.contains("--depth"), "the history is needed to roll back");
        sh_ok("clone", &t);
    }

    #[test]
    fn a_private_clone_uses_a_temporary_credential_file_and_removes_it() {
        let t = clone_script("https://github.com/a/b.git", "", "/var/www/shop", "deploy", Some("/tmp/edgepane-cred.aB3dE9"));
        assert!(t.starts_with("trap \"rm -f /tmp/edgepane-cred.aB3dE9\" EXIT\n"), "{t}");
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
    fn the_scripts_parse_as_shell() {
        for (label, s) in [
            ("systemd", spec()),
            ("pm2", DeploySpec { supervisor: "pm2".into(), ..spec() }),
            ("static", DeploySpec { serve: "static".into(), supervisor: "none".into(), runtime: String::new(), ..spec() }),
            ("container", DeploySpec { serve: "container".into(), supervisor: "none".into(), ..spec() }),
            ("root", DeploySpec { owner: "root".into(), ..spec() }),
            ("health", DeploySpec { health_url: "https://example.com/up".into(), ..spec() }),
        ] {
            let s = check_spec(s).unwrap();
            sh_ok(&format!("run.sh ({label})"), &run_script(&s));
            sh_ok(&format!("start.sh ({label})"), &start_script(&s));
            sh_ok(&format!("install ({label})"), &install_script(&s, Some(&[EnvVar { name: "A".into(), value: "it's".into() }])));
        }
        sh_ok("status", STATUS_SCRIPT);
        sh_ok("inspect", &inspect_script("/var/www/shop", Some(3000), "", "n0nce"));
        sh_ok("inspect without a port", &inspect_script("/var/www/shop", None, "", "n0nce")
        );
        sh_ok("inspect in a folder", &inspect_script("/var/www/shop", None, "apps/web", "n0nce"));
        sh_ok("remove", &remove_script("shop").unwrap());
    }

    /// Runs the generated deploy script for real against a local repository, where there is a `sh` with Git.
    #[test]
    fn a_deploy_runs_end_to_end_and_goes_back_when_the_build_fails() {
        let have = |c: &str| std::process::Command::new("sh").arg("-c").arg(format!("command -v {c}")).output().map(|o| o.status.success()).unwrap_or(false);
        if !have("git") {
            eprintln!("skipped: git is not available here");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_str().unwrap().replace('\\', "/");
        let run = |cwd: &str, script: &str| {
            let o = std::process::Command::new("sh").arg("-c").arg(script).current_dir(cwd).output().unwrap();
            (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
        };
        let git = "git -c user.email=t@t -c user.name=t";
        let setup = format!("set -e\ncd {root}\ngit init -q -b main origin_work\ncd origin_work\necho v1 > f.txt\necho ok > build.flag\n{git} add -A\n{git} commit -qm one\ncd ..\ngit clone -q origin_work site\ngit -C site remote set-url origin {root}/origin_work\n");
        let (c, o) = run(&root, &setup);
        assert_eq!(c, 0, "{o}");
        let id = "e2e";
        let mut s = DeploySpec { id: id.into(), dir: format!("{root}/site"), owner: "x".into(), branch: "main".into(), serve: "static".into(), supervisor: "none".into(), runtime: String::new(), version: String::new(), port: None, ..spec() };
        s.steps = Steps { build: "test -f build.flag\necho built".into(), ..Default::default() };
        // run it from a temporary state folder instead of /var/lib
        let st = format!("{root}/state");
        let script = run_script(&s).replace(&format!("ST='{BASE}/{id}'"), &format!("ST='{st}'")).replace("exec 9>\"$ST/lock\"", "exec 9>\"$ST/lock\"");
        std::fs::create_dir_all(&st).unwrap();
        std::fs::write(format!("{st}/stage-build.sh"), "test -f build.flag\necho built\n").unwrap();
        std::fs::write(format!("{root}/run.sh"), &script).unwrap();
        let (c, o) = run(&root, &format!("{git} -C {root}/origin_work log -1 --format=%h >/dev/null; sh {root}/run.sh run"));
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("Already at the latest commit") && o.contains("built"), "{o}");
        assert!(std::fs::read_to_string(format!("{st}/last.status")).unwrap().contains("|ok|"));
        assert!(std::fs::read_to_string(format!("{st}/last.log")).unwrap().contains("built"), "the output of the deploy is kept");

        // a new commit whose build fails is rolled back, and not tried again by the poller
        let (c, o) = run(&root, &format!("set -e\ncd origin_work\nrm build.flag\necho v2 > f.txt\n{git} add -A\n{git} commit -qm two\n"));
        assert_eq!(c, 0, "{o}");
        let (c, o) = run(&root, &format!("sh {root}/run.sh run"));
        assert_ne!(c, 0, "{o}");
        assert!(o.contains("Going back"), "{o}");
        let last = std::fs::read_to_string(format!("{st}/last.status")).unwrap();
        assert!(last.contains("|rolledback|"), "{last}");
        assert_eq!(std::fs::read_to_string(format!("{root}/site/f.txt")).unwrap().trim(), "v1", "the old version is back");
        let (c, o) = run(&root, &format!("sh {root}/run.sh auto"));
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("failed to deploy"), "{o}");
        let kept = std::fs::read_to_string(format!("{st}/last.log")).unwrap();
        assert!(kept.contains("Going back") && !kept.contains("Waiting for a new commit"), "a run that deploys nothing leaves the last log alone: {kept}");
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
    fn a_deploy_runs_its_stages_in_the_site_folder() {
        let have = |c: &str| std::process::Command::new("sh").arg("-c").arg(format!("command -v {c}")).output().map(|o| o.status.success()).unwrap_or(false);
        if !have("git") {
            eprintln!("skipped: git is not available here");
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
