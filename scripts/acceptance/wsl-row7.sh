#!/bin/bash
# Acceptance row 7: the SSH connection is dropped while EdgePane's generated scripts run, over a real sshd (own config,
# high port, test key) and the same wire form the app uses: `sh -c 'sh -s'` with the script on stdin. Needs the generated
# scripts in $EP_GEN, node, openssh-server. Run as root on a host with systemd and cron (a WSL2 Ubuntu).
ROW=row7
. "$(dirname "$0")/wsl-lib.sh"
trap 'ep_cleanup' EXIT
command -v sshd >/dev/null || { echo "openssh-server is not installed"; exit 2; }
ep_git_start
ep_repo app; ep_repo priv private
fast_health
SSH_PORT=18222
S=ep-test-r7; PORT=18120; DIR=/srv/ep-test-wsl-wsl/r7
vers() { http_get "http://127.0.0.1:$PORT/" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p'; }
head_of() { git -c safe.directory='*' -C "$DIR" rev-parse HEAD; }
nhist() { wc -l < "$(ST $S)/history.log" 2>/dev/null || echo 0; }
slow() { echo "$1" > /tmp/ep-test-wsl-slow-$S; chmod 644 /tmp/ep-test-wsl-slow-$S; }
running() { [ -s "$(ST $S)/runner.pid" ] && kill -0 "$(cat "$(ST $S)/runner.pid")" 2>/dev/null; }
sq() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# ---- a real sshd on a high port
mkdir -p $T/ssh /run/sshd
SSH_HOST_KEY=${EP_SSH_HOST_KEY:-/etc/ssh/ssh_host_ed25519_key}
SSH_CLIENT_KEY=${EP_SSH_CLIENT_KEY:-$SSH_HOST_KEY}
[ -r "$SSH_HOST_KEY" ] && [ -r "$SSH_HOST_KEY.pub" ] && [ -r "$SSH_CLIENT_KEY" ] && [ -r "$SSH_CLIENT_KEY.pub" ] || { echo "Set EP_SSH_HOST_KEY and EP_SSH_CLIENT_KEY to existing test SSH files"; exit 2; }
cp "$SSH_CLIENT_KEY.pub" "$T/ssh/authorized_keys"
printf '[127.0.0.1]:%s %s\n' "$SSH_PORT" "$(cut -d' ' -f1,2 "$SSH_HOST_KEY.pub")" > "$T/ssh/known"
cat > $T/ssh/sshd_config <<CFG
Port $SSH_PORT
ListenAddress 127.0.0.1
HostKey $SSH_HOST_KEY
PidFile $T/sshd.pid
AuthorizedKeysFile $T/ssh/authorized_keys
PermitRootLogin prohibit-password
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM yes
StrictModes no
CFG
/usr/sbin/sshd -f "$T/ssh/sshd_config" || exit 2
check "sshd listens on $SSH_PORT" wait_for 10 sh -c "ss -ltn | grep -q ':$SSH_PORT '"
EPSSH() { # EPSSH [ENV=VALUE ] : the script is on stdin
  exec ssh -p $SSH_PORT -i "$SSH_CLIENT_KEY" -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$T/ssh/known -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=2 -o ServerAliveCountMax=2 -o LogLevel=ERROR root@127.0.0.1 \
    "EDGEPANE_HC_N=$EDGEPANE_HC_N EDGEPANE_HC_GAP=$EDGEPANE_HC_GAP EDGEPANE_HC_MAX=$EDGEPANE_HC_MAX ${1}sh -c 'sh -s'"
}
# ssh_bg NAME [ENV=VALUE ]: run the generated script NAME over ssh in the background; the client's pid is $CP
ssh_bg() {
  ep_prep "$1" || return 1
  ( EPSSH "$2" < "$T/run-$1.sh" > "$OUT/$1.out" 2>&1 ) &
  CP=$!
  sleep 0.5
}
ssh_run() { ep_prep "$1" || return 1; ( EPSSH "$2" < "$T/run-$1.sh" > "$OUT/$1.out" 2>&1 ); RC=$?; }
kill_client() { kill -KILL "$CP" 2>/dev/null; }
# the sessions of THIS sshd only: the children of the daemon whose pid is in $T/sshd.pid, and what they started
sessions() { pgrep -P "$(cat $T/sshd.pid)" 2>/dev/null | wc -l; }
kill_server_session() { local p; for p in $(pgrep -P "$(cat $T/sshd.pid)" 2>/dev/null); do pkill -KILL -P "$p" 2>/dev/null; kill -KILL "$p" 2>/dev/null; done; }

section "setup: a site to deploy (over ssh)"
ep_user $S; ep_checkout app $DIR $S
ssh_run r7-install; eq "setup over ssh exits 0" "$RC" 0
[ "$RC" = 0 ] || { out r7-install; finish; exit 1; }
ssh_run r7-trust; ssh_run r7-run
eq "first deploy over ssh exits 0" "$RC" 0
eq "serves v1" "$(vers)" v1

section "1. connection dropped during a clone (client killed)"
echo 8 > $T/git/slow
ssh_bg r7-clone "GIT_CONFIG_GLOBAL=$T/gitconfig "
check "clone started on the server" wait_for 20 pgrep -u ep-test-r7c -x git
kill_client; sleep 1
check "the client is gone" sh -c "! kill -0 $CP"
check "no ssh session remains" wait_for 20 sh -c "[ \$(pgrep -P \$(cat $T/sshd.pid) | wc -l) = 0 ]"
# Git may still have several HTTPS requests to finish after its SSH session closes.
echo 0 > "$T/git/slow"
CLONE_DIR=/srv/ep-test-wsl-wsl/r7clone
clone_finished() {
  ! id ep-test-r7c >/dev/null 2>&1 ||
    { git -c safe.directory="$CLONE_DIR" -C "$CLONE_DIR" rev-parse --verify HEAD >/dev/null 2>&1 &&
      [ -n "$(git -c safe.directory="$CLONE_DIR" -C "$CLONE_DIR" ls-files 2>/dev/null | head -1)" ] &&
      [ -z "$(git -c safe.directory="$CLONE_DIR" -C "$CLONE_DIR" status --porcelain 2>/dev/null)" ]; }
}
wait_for 60 clone_finished
if id ep-test-r7c >/dev/null 2>&1; then
  note "the account survived the drop; folder: $(ls -A /srv/ep-test-wsl-wsl/r7clone 2>/dev/null | wc -l) entries, .git present: $([ -d /srv/ep-test-wsl-wsl/r7clone/.git ] && echo yes || echo no)"
  if clone_finished; then
    ok "the clone finished completely after the drop (no half clone)"
  else
    bad "account left behind with an incomplete or empty clone (a retry says the account exists)"
    note "folder: $(ls -la "$CLONE_DIR" 2>&1 | tr '\n' '|' | cut -c1-400)"
    note "head: $(git -c safe.directory="$CLONE_DIR" -C "$CLONE_DIR" rev-parse --verify HEAD 2>&1 | head -2 | tr '\n' ' ')"
    note "still running as the account: $(pgrep -u ep-test-r7c -a 2>&1 | head -3 | tr '\n' '|')"
    note "clone output: $(tr '\n' '|' < "$OUT/r7-clone.out" 2>/dev/null | cut -c1-300)"
  fi
else
  ok "the drop ended the clone and the new account was removed again (nothing left to clean)"
  check "no half-cloned content left in the folder" sh -c "[ \$(ls -A /srv/ep-test-wsl-wsl/r7clone 2>/dev/null | wc -l) = 0 ]"
  cp "$OUT/r7-clone.out" "$OUT/r7-clone-disconnected.out"
  ssh_run r7-clone "GIT_CONFIG_GLOBAL=$T/gitconfig "
  mv "$OUT/r7-clone-disconnected.out" "$OUT/r7-clone.out"
  eq "a retry of the same setup works" "$RC" 0
fi
nocheck "client did not see a success" grep -q '^Done\.' "$OUT/r7-clone.out"

section "2. connection dropped while a credential is being sent (the temporary credential file)"
ep_clean_creds
ep_prep r7-cred
( { printf 'https://x-access-token:%s@%s:%s\n' "$TOKEN" "$GIT_HOST" "$GIT_PORT"; sleep 20; } | ssh -p $SSH_PORT -i "$SSH_CLIENT_KEY" -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$T/ssh/known -o BatchMode=yes -o LogLevel=ERROR root@127.0.0.1 "sh -c $(sq "$(cat "$T/run-r7-cred.sh")")" > "$OUT/r7-cred.out" 2>&1 ) &
CP=$!
sleep 3
pkill -KILL -P "$CP" ssh
sleep 3
LEFT=$(ep_test_creds | wc -l)
if [ "$LEFT" = 0 ]; then ok "no credential file left behind after the drop"
else bad "a credential file with the token is left in /tmp after the drop ($LEFT file; nobody removes it)"; ep_test_creds | sed 's/^/        /'; fi
ep_clean_creds

section "3. connection dropped during a deploy (client killed), then reconnect"
slow 12
V2=$(ep_commit app 'echo v2 > version.txt' two)
H0=$(nhist)
PREV_STATUS=$(stf $S last.status)
ssh_bg r7-run
check "the deploy started" wait_for 20 sh -c "[ -s $(ST $S)/runner.pid ]"
sleep 3; kill_client
RUNNER=$(stf $S runner.pid)
check "the deploy keeps running without the connection" running
nocheck "the client saw no 'Done.' (no false success)" grep -q '^Done\.' "$OUT/r7-run.out"
eq "nothing is recorded as a result while it runs" "$(stf $S last.status)" "$PREV_STATUS"
ssh_run status
has "the status the app polls says a deploy is running (@@N|1)" "$(out status | awk '/@@D\|ep-test-r7/{f=1;next}/@@D\|/{f=0}f')" "@@N|1"
ssh_run r7-run
eq "a new deploy cannot take the lock (exit 3)" "$RC" 3
has "and says another deploy is running" "$(out r7-run)" "Another deploy is already running"
ssh_run r7-follow
eq "after reconnecting, follow shows the end of the deploy: exit 0" "$RC" 0
has "the output from before the drop is there again" "$(out r7-follow)" "==> build"
has "and the end" "$(out r7-follow)" "Done."
has "result recorded ok after the drop" "$(stf $S last.status)" "|ok|"
eq "recorded commit is the new one" "$(stf $S last.status | cut -d'|' -f3)" "$V2"
eq "one history row for it" "$(nhist)" "$((H0+1))"
check "serving v2" wait_for 15 sh -c "curl -s -m 3 http://127.0.0.1:$PORT/ | grep -q v2"
ssh_run status
hasnt "status no longer says running" "$(out status | awk '/@@D\|ep-test-r7/{f=1;next}/@@D\|/{f=0}f')" "@@N|1"
slow 0
V3=$(ep_commit app 'echo v3 > version.txt' three)
ssh_run r7-run
eq "a new deploy locks and runs after the recovery" "$RC" 0
eq "serves v3" "$(vers)" v3

section "4. connection dropped while the output streams (the server side of the session killed)"
slow 10
V4=$(ep_commit app 'echo v4 > version.txt' four)
ssh_bg r7-run
check "the deploy started" wait_for 20 sh -c "[ -s $(ST $S)/runner.pid ]"
sleep 3; kill_server_session
sleep 1
check "the client ended" wait_for 20 sh -c '! kill -0 "$1" 2>/dev/null' sh "$CP"
wait "$CP" 2>/dev/null
nocheck "SSH reported the lost connection" test "$?" = 0
check "the deploy keeps running" running
nocheck "the client saw no 'Done.'" grep -q '^Done\.' "$OUT/r7-run.out"
wait_for 60 sh -c "! kill -0 $(stf $S runner.pid) 2>/dev/null"
has "the result is recorded once it ends" "$(stf $S last.status)" "|ok|"
eq "for the right commit" "$(stf $S last.status | cut -d'|' -f3)" "$V4"
check "the retained log has the whole output" grep -q "Done." "$(ST $S)/last.log"
slow 0

section "5. connection dropped during activation of a deploy (the app is slow to answer)"
V5=$(ep_commit app 'echo v5 > version.txt' five)
printf 'APP_MODE=one\nPORT=%s\nSTART_DELAY=9\n' $PORT > "$(ST $S)/env"
printf "export APP_MODE='one'\nexport PORT='%s'\nexport START_DELAY='9'\n" $PORT > "$(ST $S)/env.sh"
chown $S "$(ST $S)/env" "$(ST $S)/env.sh"
EDGEPANE_HC_N=2 EDGEPANE_HC_GAP=1 EDGEPANE_HC_MAX=40; export EDGEPANE_HC_N EDGEPANE_HC_GAP EDGEPANE_HC_MAX
ssh_bg r7-run
check "the activation started (health check running)" wait_for 40 sh -c "grep -q 'health check' $(ST $S)/raw.log 2>/dev/null"
kill_client
nocheck "the client saw no 'Done.'" grep -q '^Done\.' "$OUT/r7-run.out"
check "the deploy finishes by itself" wait_for 90 sh -c "! kill -0 $(stf $S runner.pid) 2>/dev/null"
has "result recorded" "$(stf $S last.status)" "|ok|"
eq "recorded commit" "$(stf $S last.status | cut -d'|' -f3)" "$V5"
check "the app is up and serves v5" wait_for 30 sh -c "curl -s -m 3 http://127.0.0.1:$PORT/ | grep -q v5"
printf 'APP_MODE=one\nPORT=%s\n' $PORT > "$(ST $S)/env"; printf "export APP_MODE='one'\nexport PORT='%s'\n" $PORT > "$(ST $S)/env.sh"

section "6. connection dropped during a variable change (activation of the new variables)"
EXPECT="$(cat "$(ST $S)/env")"
ssh_bg r7-envset-slow
check "the restart began" wait_for 20 sh -c "[ -e $(ST $S)/env.pending ]"
sleep 4; kill_client
sleep 2
ENVNOW=$(cat "$(ST $S)/env")
note "after the drop: env.pending $([ -e "$(ST $S)/env.pending" ] && echo present || echo absent); env file has START_DELAY: $(grep -c START_DELAY "$(ST $S)/env")"
nocheck "the client saw no 'Environment saved'" grep -q 'Environment saved' "$OUT/r7-envset-slow.out"
sleep 40
if [ -e "$(ST $S)/env.pending" ]; then
  note "a change marker is left on the server (env.pending) after the drop"
  ssh_run status
  if out status | awk '/@@D\|ep-test-r7/{f=1;next}/@@D\|/{f=0}f' | grep -q 'pending\|@@E'; then ok "the status the app polls exposes the unfinished change"
  else bad "an interrupted variable change leaves env.pending but the status script the app polls says nothing about it"; fi
  ssh_run r7-run
  has "the next run puts the previous variables back and says so" "$(out r7-run)" "A change of variables was interrupted"
  nocheck "the marker is gone after that run" test -e "$(ST $S)/env.pending"
  eq "variables are the previous ones again" "$(cat "$(ST $S)/env")" "$EXPECT"
else
  if [ "$(cat "$(ST $S)/env")" = "$EXPECT" ]; then ok "the change was rolled back by the drop (previous variables in place)"
  else ok "the change completed on the server despite the drop (new variables in place)"; fi
fi
check "the app answers" wait_for 40 sh -c "curl -fs -m 3 http://127.0.0.1:$PORT/health >/dev/null"
ssh_run r7-run; eq "a new deploy can lock afterwards" "$RC" 0

section "7. the server itself loses the deploy (killed outright) after the connection dropped"
slow 20
V6=$(ep_commit app 'echo v6 > version.txt' six)
ssh_bg r7-run
check "the deploy started" wait_for 20 sh -c "[ -s $(ST $S)/runner.pid ] && grep -q '==> build' $(ST $S)/raw.log"
kill_client
RP=$(stf $S runner.pid)
pkill -KILL -s "$RP"
sleep 2
nocheck "no runner remains" running
check "a marker of the unfinished deploy is left" test -f "$(ST $S)/inflight"
slow 0
ssh_run status
note "status rc=$RC, $(out status | wc -l) lines; this site: $(out status | awk '/@@D\|ep-test-r7/{f=1;next}/@@D\|/{f=0}f' | tr '\n' '|' | cut -c1-500)"
# The site's own scheduler (cron, once a minute) may have noticed the lost deploy between the kill and this read. That is
# correct behaviour, so either state is accepted. What must never happen is a success shown for the lost deploy.
SITE_STATUS="$(out status | awk '/@@D\|ep-test-r7/{f=1;next}/@@D\|/{f=0}f')"
if grep -q Interrupted "$(ST $S)/last.status" 2>/dev/null; then
  note "the scheduler had already recorded the lost deploy as failed before the status was read"
  has "the status does not show the lost deploy as a success" "$(printf '%s\n' "$SITE_STATUS" | grep '@@L')" "|fail|"
else
  has "the status shows the earlier result, not a success for the lost deploy" "$(printf '%s\n' "$SITE_STATUS" | grep '@@L')" "|ok|"
  has "status reports the interrupted deployment" "$SITE_STATUS" "@@I|1"
fi
ssh_run r7-auto
has "the next run records the lost deploy as failed" "$(stf $S last.status)" "Interrupted"
eq "the lost commit is not retried by the poller" "$(tr -d '\n' < "$(ST $S)/bad.sha")" "$V6"
has "history says fail" "$(tail -n 1 "$(ST $S)/history.log")" "|fail|"
ssh_run r7-run
eq "a manual deploy can lock and succeeds afterwards" "$RC" 0

section "all output"
ep_scan_secrets
finish
