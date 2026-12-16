#!/bin/bash
# Shared helpers for the wsl-row*.sh acceptance scripts. Source it; do not run it.
#
# Runs on a disposable Linux machine, as root, with systemd as PID 1 and cron running (a WSL2 Ubuntu works). Everything
# it creates is named ep-test* (accounts, folders under /srv/ep-test-wsl-wsl, units, sudoers and cron files, state folders under
# /var/lib/edgepane/deploy/ep-test-*) and is removed by ep_cleanup. It uses ports 18000 and up only.
#
# The scripts it runs were written by EdgePane's own code (see emit-scripts.sh), in $EP_GEN.

[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 2; }
command -v systemctl >/dev/null && [ "$(ps -p 1 -o comm= 2>/dev/null)" = systemd ] || { echo "systemd must be PID 1" >&2; exit 2; }

T=/tmp/ep-test-wsl
EP_GEN=${EP_GEN:-$T/gen}
OUT=$T/out
GIT_PORT=18443
TOKEN=ghu_EpTestSyntheticToken0123456789
SECRETS="$TOKEN EpTestSyntheticDbPass99 EpTestSecretValue123"
BASE=/var/lib/edgepane/deploy
PASS=0; FAIL=0; NOTES=""
umask 077
mkdir -p "$OUT"
(umask 077; printf '%s\n' "$TOKEN" > "$T/token.pattern"; printf '%s\n' $SECRETS > "$T/secret.patterns")

say() { printf '%s\n' "$*"; }
ok() { PASS=$((PASS+1)); printf '  PASS  %s\n' "$*"; }
bad() { FAIL=$((FAIL+1)); printf '  FAIL  %s\n' "$*"; }
note() { printf '  note  %s\n' "$*"; }
# check "what" cmd...: the command must succeed
check() { local w=$1; shift; if "$@" >/dev/null 2>&1; then ok "$w"; else bad "$w   [$*]"; fi; }
# nocheck "what" cmd...: the command must fail
nocheck() { local w=$1; shift; if "$@" >/dev/null 2>&1; then bad "$w   [$*]"; else ok "$w"; fi; }
eq() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 (got '$2', wanted '$3')"; fi; }
has() { if printf '%s' "$2" | grep -Fq -- "$3"; then ok "$1"; else bad "$1 (missing '$3')"; fi; }
hasnt() { if printf '%s' "$2" | grep -Fq -- "$3"; then bad "$1 (found '$3')"; else ok "$1"; fi; }
section() { printf '\n== %s\n' "$*"; }
finish() { printf '\n%s: %d passed, %d failed\n' "${ROW:-row}" "$PASS" "$FAIL"; [ "$FAIL" -eq 0 ]; }

ST() { echo "$BASE/$1"; }
stf() { cat "$BASE/$1/$2" 2>/dev/null; }
# the generated script NAME with placeholders filled: ep_prep NAME [sed-expression...]
ep_prep() {
  local n=$1; shift
  [ -f "$EP_GEN/$n.sh" ] || { echo "missing generated script $EP_GEN/$n.sh" >&2; return 1; }
  sed "s#localhost:$GIT_PORT#$GIT_HOST:$GIT_PORT#g" "$EP_GEN/$n.sh" > "$T/run-$n.sh"
  local e; for e in "$@"; do sed -i "$e" "$T/run-$n.sh"; done
}
# ep_remote NAME [sed...]: send the generated script the way EdgePane does, `sh -c 'sh -s'` with the script on stdin,
# without a terminal and with no way to answer a prompt. Output goes to $OUT/NAME.out and RC is its exit status.
ep_remote() {
  local n=$1; shift
  ep_prep "$n" "$@" || return 1
  timeout "${EP_TIMEOUT:-300}" setsid sh -c 'sh -s' < "$T/run-$n.sh" > "$OUT/$n.out" 2>&1
  RC=$?
  return 0
}
# ep_remote_cmd NAME INPUT [sed...]: the scripts EdgePane runs as a command with data on stdin (the credential file
# maker, the credential push): `sh -c SCRIPT` with INPUT (a file) on standard input.
ep_remote_cmd() {
  local n=$1 in=$2; shift 2
  ep_prep "$n" "$@" || return 1
  timeout "${EP_TIMEOUT:-120}" setsid sh -c "$(cat "$T/run-$n.sh")" < "$in" > "$OUT/$n.out" 2>&1
  RC=$?
  return 0
}
out() { cat "$OUT/$1.out" 2>/dev/null; }
# a fast health check for the runs: three answers two seconds apart, at most 20 seconds
fast_health() { export EDGEPANE_HC_N=2 EDGEPANE_HC_GAP=1 EDGEPANE_HC_MAX=25; }

as_user() { local u=$1; shift; runuser -u "$u" -- sh -c "$*"; }
http_get() { curl -fsS -m 5 "$1" 2>/dev/null; }
# a background run of a generated script: bg_remote NAME [sed...]; then bg_wait NAME. Output in $OUT/NAME.out, status in RC.
bg_remote() {
  local n=$1; shift
  ep_prep "$n" "$@" || return 1
  rm -f "$OUT/$n.rc"
  ( timeout "${EP_TIMEOUT:-300}" setsid sh -c 'sh -s' < "$T/run-$n.sh" > "$OUT/$n.out" 2>&1; echo $? > "$OUT/$n.rc" ) &
}
bg_wait() { local i=0; while [ ! -s "$OUT/$1.rc" ] && [ $i -lt 300 ]; do sleep 1; i=$((i+1)); done; RC=$(cat "$OUT/$1.rc" 2>/dev/null); }
wait_for() { # wait_for SECONDS cmd...
  local n=$1; shift
  while [ "$n" -gt 0 ]; do "$@" >/dev/null 2>&1 && return 0; sleep 1; n=$((n-1)); done
  return 1
}

# ----------------------------------------------------------------------------------------------- environment
ep_git_start() {
  local cert="${EP_TLS_CERT:-/etc/ssl/certs/ssl-cert-snakeoil.pem}"
  local key="${EP_TLS_KEY:-/etc/ssl/private/ssl-cert-snakeoil.key}"
  [ -r "$cert" ] && [ -r "$key" ] || { echo "Set EP_TLS_CERT and EP_TLS_KEY to existing test TLS files"; exit 2; }
  GIT_HOST=$(openssl x509 -in "$cert" -noout -ext subjectAltName | sed -n 's/.*DNS:\([A-Za-z0-9.-]*\).*/\1/p')
  [ -n "$GIT_HOST" ] || { echo "The test TLS certificate needs a DNS subject alternative name"; exit 2; }
  if ss -ltn | grep -q ":$GIT_PORT "; then echo "Test Git port $GIT_PORT is already in use"; exit 2; fi
  [ -d /srv ] || install -d -m 755 /srv
  mkdir -p "$T/git" "$T/work" /srv/ep-test-wsl-wsl
  chmod 755 "$T" "$T/git" /srv/ep-test-wsl-wsl
  cp "$cert" "$T/cert.pem" || exit 2
  chmod 644 "$T/cert.pem"
  cat > "$T/gitconfig" <<CFG
[http "https://$GIT_HOST:$GIT_PORT"]
    sslCAInfo = $T/cert.pem
    curloptResolve = $GIT_HOST:$GIT_PORT:127.0.0.1
    proxy =
CFG
  chmod 644 "$T/gitconfig"
  export GIT_CONFIG_GLOBAL="$T/gitconfig"
  GIT_CONFIG_GLOBAL=/dev/null setsid python3 "$HERE/ep-git-https.py" "$T/git" "$GIT_PORT" "$T/cert.pem" "$key" x-access-token >"$T/git-server.log" 2>&1 <<< "$TOKEN" &
  echo $! > "$T/git-server.pid"
  wait_for 15 curl -s --noproxy '*' --resolve "$GIT_HOST:$GIT_PORT:127.0.0.1" --cacert "$T/cert.pem" -o /dev/null "https://$GIT_HOST:$GIT_PORT/" || { echo "git server did not start"; cat "$T/git-server.log"; exit 2; }
}
ep_git_stop() { [ -f $T/git-server.pid ] && kill "$(cat $T/git-server.pid)" 2>/dev/null; rm -f $T/git-server.pid; }

G() { git -c user.email=t@t -c user.name=t -c init.defaultBranch=main "$@"; }
# ep_repo NAME [private]: a bare repository NAME.git on the test server with one commit
ep_repo() {
  local n=$1 b=$T/git/$1.git w=$T/work/$1
  [ -d "$b" ] && return 0
  git init -q --bare -b main "$b"
  git -C "$b" config http.uploadpack true
  rm -rf "$w"; mkdir -p "$w"; git -C "$w" init -q -b main
  case $n in
    app) cat > "$w/app.js" <<'JS'
const http = require('http'), fs = require('fs');
const dir = __dirname;
const port = +process.env.PORT || +process.argv[2];
const version = (() => { try { return fs.readFileSync(dir + '/version.txt', 'utf8').trim(); } catch (e) { return '?'; } })();
if (process.env.BREAK === '1' || fs.existsSync(dir + '/broken')) { console.error('app: refusing to start'); process.exit(1); }
const listen = () => http.createServer((q, r) => {
  if (q.url === '/health') { r.statusCode = fs.existsSync(dir + '/unhealthy') ? 500 : 200; return r.end('ok'); }
  r.end(JSON.stringify({ version, mode: process.env.APP_MODE || '', pid: process.pid, delay: process.env.START_DELAY || '' }));
}).listen(port, '127.0.0.1');
setTimeout(listen, 1000 * (+process.env.START_DELAY || 0));
JS
       echo v1 > "$w/version.txt" ;;
    *) echo "site $n" > "$w/index.html" ;;
  esac
  G -C "$w" add -A; G -C "$w" commit -qm "first $n"
  git -C "$w" push -q "$b" main
  [ "$2" = private ] && touch "$b/private"
  return 0
}
# ep_commit REPO "shell to change files" MESSAGE: a new commit on main of the test server; prints its sha
ep_commit() {
  local w=$T/work/$1
  git -C "$w" pull -q "$T/git/$1.git" main 2>/dev/null
  ( cd "$w" && eval "$2" ) || return 1
  G -C "$w" add -A; G -C "$w" commit -qm "$3"
  git -C "$w" push -q "$T/git/$1.git" main
  git -C "$w" rev-parse HEAD
}
# an account that already exists (the "existing deployment" fixtures)
ep_user() { id "$1" >/dev/null 2>&1 || useradd --create-home --user-group --shell /bin/sh "$1"; }
# a checkout of REPO in DIR owned by USER
ep_checkout() { # ep_checkout REPO DIR USER
  # Cron and SSH sessions also need the test endpoint's certificate and loopback mapping.
  install -m 644 -o "$3" "$T/gitconfig" "$(getent passwd "$3" | cut -d: -f6)/.gitconfig" || exit 2
  rm -rf "$2"; mkdir -p "$2"; chown "$3" "$2"
  as_user "$3" "git clone -q https://$GIT_HOST:$GIT_PORT/$1.git $2" || { echo "ep_checkout: clone of $1 failed" >&2; exit 2; }
}

# What this suite makes, by exact name (other people may use ep-test* names on the same machine: nothing here globs them)
MY_SITES="ep-test-pub ep-test-priv ep-test-adm ep-test-legacy ep-test-pm2a ep-test-sysd ep-test-pm2m ep-test-r5 ep-test-r7 ep-test-r9"
MY_USERS="$MY_SITES ep-test-neg ep-test-neg2 ep-test-r7c ep-test-r7d"
MY_UNITS="ep-test-legacy.service edgepane-ep-test-sysd.service edgepane-ep-test-r5.service edgepane-ep-test-r7.service edgepane-ep-test-r9.service edgepane-ep-test-pub.service edgepane-ep-test-priv.service"

ep_test_creds() {
  local f
  for f in /tmp/edgepane-cred.*; do
    [ -f "$f" ] && grep -qFf "$T/token.pattern" "$f" 2>/dev/null && printf '%s\n' "$f"
  done
}
ep_clean_creds() { ep_test_creds | while IFS= read -r f; do rm -f -- "$f"; done; }

ep_cleanup() {
  section "cleanup"
  local u s f
  for u in $MY_USERS; do id "$u" >/dev/null 2>&1 && pkill -u "$u" 2>/dev/null; done
  for f in $MY_UNITS; do
    if [ -f "/etc/systemd/system/$f" ]; then systemctl disable --now "$f" >/dev/null 2>&1; rm -f "/etc/systemd/system/$f"; fi
    systemctl reset-failed "$f" >/dev/null 2>&1
  done
  systemctl daemon-reload
  for s in $MY_SITES; do
    rm -f "/etc/sudoers.d/edgepane-$s" "/etc/sudoers.d/edgepane-$s.new" "/etc/cron.d/edgepane-deploy-$s" "/etc/cron.d/edgepane-deploy-$s.new"
    rm -rf "$BASE/$s" /tmp/ep-test-wsl-block-$s /tmp/ep-test-wsl-slow-$s
  done
  # credential files of this suite only (they hold the synthetic token)
  ep_clean_creds
  rm -rf /srv/ep-test-wsl-wsl
  if [ -f $T/sshd.pid ]; then kill "$(cat $T/sshd.pid)" 2>/dev/null; fi
  ep_git_stop
  for u in $MY_USERS; do
    id "$u" >/dev/null 2>&1 || continue
    # a user manager that su started can outlive the command for a few seconds
    for i in 1 2 3 4 5 6 7 8 9 10 11 12; do userdel -r "$u" >/dev/null 2>&1 && break; sleep 1; done
    id "$u" >/dev/null 2>&1 && userdel -f -r "$u" >/dev/null 2>&1
    getent group "$u" >/dev/null 2>&1 && groupdel "$u" >/dev/null 2>&1
  done
  rm -rf /tmp/ep-test-wsl-results/${ROW:-row}; mkdir -p /tmp/ep-test-wsl-results; cp -r $OUT /tmp/ep-test-wsl-results/${ROW:-row}
  rm -rf $T
  local left=0
  for u in $MY_USERS; do id "$u" >/dev/null 2>&1 && left=$((left+1)); done
  for s in $MY_SITES; do [ -e "$BASE/$s" ] && left=$((left+1)); done
  say "accounts and state folders left over: $left"
}

# no secret may appear in any output of the run
ep_scan_secrets() {
  local f n=0
  for f in "$OUT"/*.out; do [ -f "$f" ] && grep -Fqf "$T/secret.patterns" "$f" && { bad "secret value found in output $(basename "$f")"; n=1; }; done
  [ "$n" = 0 ] && ok "no secret value appears in any captured output"
}

here_dir() { cd "$(dirname "$0")" && pwd; }
HERE=${HERE:-$(here_dir)}
