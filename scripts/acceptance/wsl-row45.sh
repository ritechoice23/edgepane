#!/bin/bash
# Acceptance rows 4 and 5, the parts that do not need nginx or Apache: scheduler against manual deploys, a failed health
# check and the rollback, pause and resume, the sudoers rule and the cron entry, on a real host (WSL2 Ubuntu with
# systemd and cron). Needs the generated scripts in $EP_GEN and node. Run as root.
ROW=row45
. "$(dirname "$0")/wsl-lib.sh"
trap 'ep_cleanup' EXIT
command -v node >/dev/null || { echo "node is not installed"; exit 2; }
# the cron service is called cron on Debian and Ubuntu, crond on RHEL-family systems
CRON_UNIT=cron; systemctl cat crond.service >/dev/null 2>&1 && CRON_UNIT=crond
systemctl is-active --quiet "$CRON_UNIT" || { echo "cron ($CRON_UNIT) is not running"; exit 2; }
ep_git_start
ep_repo app
fast_health
S=ep-test-r5; PORT=18110; DIR=/srv/ep-test-wsl-wsl/r5
vers() { http_get "http://127.0.0.1:$PORT/" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p'; }
pid_of() { http_get "http://127.0.0.1:$PORT/" | sed -n 's/.*"pid":\([0-9]*\).*/\1/p'; }
head_of() { git -c safe.directory='*' -C "$DIR" rev-parse HEAD; }
nfiles() { ls "$(ST $S)"/output-*.log 2>/dev/null | wc -l; }
nhist() { wc -l < "$(ST $S)/history.log" 2>/dev/null || echo 0; }
slow() { echo "$1" > /tmp/ep-test-wsl-slow-$S; chmod 644 /tmp/ep-test-wsl-slow-$S; }
ep_user $S
ep_checkout app $DIR $S

section "setup: sudoers rule and cron entry"
ep_remote r5-install
eq "setup exits 0" "$RC" 0
SF=/etc/sudoers.d/edgepane-$S
eq "sudoers file is root-owned and 440" "$(stat -c '%U %a' $SF)" "root 440"
check "visudo -c on the file" visudo -cf $SF
check "visudo -c on the whole configuration" visudo -c
nocheck "no leftover temporary sudoers file" test -e $SF.new
eq "the rule: restart and is-active of one unit only" "$(wc -l < $SF)" 1
has "rule text" "$(cat $SF)" "$S ALL=(root) NOPASSWD:"
check "owner may restart the unit" as_user $S "sudo -n systemctl restart edgepane-$S.service"
nocheck "owner may not restart another unit" as_user $S "sudo -n systemctl restart $CRON_UNIT.service"
nocheck "owner may not stop the unit (only restart and is-active)" as_user $S "sudo -n systemctl stop edgepane-$S.service"
CF=/etc/cron.d/edgepane-deploy-$S
eq "cron file is root-owned and 644" "$(stat -c '%U %a' $CF)" "root 644"
has "cron line runs the runner with auto, as the owner" "$(cat $CF)" "*/1 * * * * $S /bin/sh $(ST $S)/run.sh auto"
# Schedule overlap deterministically below, then return the cron file for the live daemon check.
cp -p "$CF" "$T/cron-r5"
rm -f "$CF"
ep_remote r5-trust
ep_remote r5-run
eq "first deploy exits 0" "$RC" 0
check "app is healthy" wait_for 15 sh -c "curl -fs -m 3 http://127.0.0.1:$PORT/health >/dev/null"
eq "serves v1" "$(vers)" v1
check "the first manual success unlocks the poller (verified marker)" test -f "$(ST $S)/verified"

section "scheduler and manual deploy overlap"
slow 8
V2=$(ep_commit app 'echo v2 > version.txt' two)
F0=$(nfiles); H0=$(nhist)
bg_remote r5-run
check "manual deploy started" wait_for 20 sh -c "[ -s $(ST $S)/runner.pid ]"
PIDM=$(stf $S runner.pid)
ep_remote r5-auto
eq "the poller started during a manual deploy is refused (exit 3)" "$RC" 3
has "and says why" "$(out r5-auto)" "Another deploy is already running"
ep_remote r5-run
eq "a second manual deploy is refused (exit 3)" "$RC" 3
eq "still one runner" "$(stf $S runner.pid)" "$PIDM"
bg_wait r5-run
eq "the manual deploy finished OK" "$RC" 0
eq "exactly one new history row" "$(nhist)" "$((H0+1))"
eq "exactly one new retained log" "$(nfiles)" "$((F0+1))"
eq "served version is the deployed one" "$(vers)" v2
eq "recorded as a manual run" "$(tail -n 1 "$(ST $S)/history.log" | cut -d'|' -f6)" run
slow 8
V3=$(ep_commit app 'echo v3 > version.txt' three)
F1=$(nfiles); H1=$(nhist)
bg_remote r5-auto
check "poller deploy started" wait_for 20 sh -c "[ -s $(ST $S)/runner.pid ]"
ep_remote r5-run
eq "a manual deploy started during the poller's deploy is refused (exit 3)" "$RC" 3
has "and says why" "$(out r5-run)" "Another deploy is already running"
bg_wait r5-auto
eq "the poller's deploy finished OK" "$RC" 0
eq "one new history row, trigger auto" "$(nhist):$(tail -n 1 "$(ST $S)/history.log" | cut -d'|' -f6)" "$((H1+1)):auto"
eq "one more retained log" "$(nfiles)" "$((F1+1))"
LOGS=$(ls -t "$(ST $S)"/output-*.log | head -n 2)
eq "the two retained logs differ" "$(echo "$LOGS" | xargs sha256sum | cut -d' ' -f1 | sort -u | wc -l)" 2
has "last.log is the poller's run (Updating to v3)" "$(stf $S last.log)" "$(printf '%.7s' "$V3")"
eq "served version" "$(vers)" v3
slow 0

section "failed health check, automatic rollback, previous version verified independently"
PREV=$(head_of); P_BEFORE=$(pid_of)
BAD=$(ep_commit app 'touch unhealthy; echo v4 > version.txt' "unhealthy")
ep_remote r5-run
nocheck "the deploy exits non-zero" test "$RC" = 0
has "health check is named and the endpoint masked" "$(out r5-run)" "health check [hidden]"
has "says it did not pass" "$(out r5-run)" "The health check did not pass"
has "says it went back" "$(out r5-run)" "Going back"
has "recorded as rolledback" "$(stf $S last.status)" "|rolledback|"
eq "the recorded commit is the previous one" "$(stf $S last.status | cut -d'|' -f3)" "$PREV"
eq "checkout is the previous commit (git)" "$(head_of)" "$PREV"
eq "the bad commit is remembered" "$(tr -d '\n' < "$(ST $S)/bad.sha")" "$BAD"
check "the service answers health again" wait_for 20 sh -c "curl -fs -m 3 http://127.0.0.1:$PORT/health >/dev/null"
eq "served version equals version.txt at the previous commit (independent of EdgePane)" "$(vers)" "$(git -c safe.directory='*' -C $DIR show $PREV:version.txt)"
check "the process was restarted" test "$(pid_of)" != "$P_BEFORE"
eq "unit active" "$(systemctl is-active edgepane-$S.service)" active
eq "no local changes left" "$(git -c safe.directory='*' -C $DIR status --porcelain --untracked-files=no | wc -l)" 0
ep_remote r5-auto
has "the poller does not retry the failed commit" "$(out r5-auto)" "failed to deploy"

section "manual rollback, pause and resume"
ep_commit app 'rm -f unhealthy; echo v5 > version.txt' "fixed" >/dev/null
ep_remote r5-run
eq "deploying the fixed commit exits 0" "$RC" 0
eq "serves v5" "$(vers)" v5
ep_remote r5-rollback "s#{{SHA}}#$V2#g"
eq "manual rollback exits 0" "$RC" 0
eq "serves v2" "$(vers)" v2
eq "rollback pins the version" "$(tr -d '\n' < "$(ST $S)/pinned")" "$V2"
ep_remote r5-auto
has "the poller stays paused after a rollback" "$(out r5-auto)" "paused after a rollback"
ep_remote r5-run
eq "a manual deploy resumes (latest good commit)" "$RC" 0
nocheck "pin cleared" test -e "$(ST $S)/pinned"
eq "serves v5 again" "$(vers)" v5
# pause and resume write the same file the app's Pause command writes (deploy_pause)
pause() { as_user $S "grep -q pause-until $(ST $S)/run.sh && echo \$(( \$(date +%s) + $1 )) > $(ST $S)/pause-until"; }
V6=$(ep_commit app 'echo v6 > version.txt' six)
pause 3600
ep_remote r5-auto
has "paused: the poller deploys nothing" "$(out r5-auto)" "Automatic deployment paused"
eq "version unchanged while paused" "$(vers)" v5
pause 0
ep_remote r5-auto
eq "resumed: the poller deploys" "$RC" 0
eq "serves v6" "$(vers)" v6
eq "recorded as an automatic run" "$(tail -n 1 "$(ST $S)/history.log" | cut -d'|' -f6)" auto

section "the cron entry really runs '/bin/sh run.sh auto'"
V7=$(ep_commit app 'echo v7 > version.txt' seven)
CK0=$(stf $S checked)
MARK=$(date '+%Y-%m-%d %H:%M:%S')
install -o root -g root -m 644 "$T/cron-r5" "$CF"
check "cron deployed the new commit by itself within 130 seconds" wait_for 130 sh -c "grep -q '$(printf '%.7s' "$V7")\|$V7' $(ST $S)/last.status"
eq "served v7" "$(vers)" v7
check "the poller's check time moved (cron ran auto)" test "$(stf $S checked)" != "$CK0"
has "cron's own log shows the command" "$(journalctl -t CRON -t CROND --since "$MARK" --no-pager 2>/dev/null)" "CMD (/bin/sh $(ST $S)/run.sh auto >/dev/null 2>&1)"
eq "recorded as an automatic run" "$(tail -n 1 "$(ST $S)/history.log" | cut -d'|' -f6)" auto
rm -f "$CF"
# last.status is written before the detached deploy lets go of its locks; a manual deploy started in that gap is refused
# ("Configuration is being updated."). Wait until the project's locks are free and say how long that took.
LK0=$(date +%s)
check "the cron run has let go of the project's locks" wait_for 90 flock -n "$(ST $S)" true
note "the locks were free $(( $(date +%s) - LK0 )) s after the deploy was recorded"

section "cancel while the systemd deploy is building"
slow 14
ep_commit app 'echo v8 > version.txt' eight >/dev/null
bg_remote r5-run
check "the deployment reached the build" wait_for 20 sh -c "[ -s $(ST $S)/runner.pid ] && grep -q '==> build' $(ST $S)/raw.log"
[ -s "$(ST $S)/runner.pid" ] && grep -q "==> build" "$(ST $S)/raw.log" 2>/dev/null || note "build not reached; the runner said: $(out r5-run | head -3 | tr "\n" " ") | locks: $(lslocks -n 2>/dev/null | grep -E "ep-test|deploy" | tr -s " " | cut -c1-140 | tr "\n" ";") | processes: $(ps -eo pid,user,args | grep -E "ep-test|run\.sh" | grep -v grep | cut -c1-110 | tr "\n" ";")"
ep_remote r5-cancel
eq "cancel requested" "$RC" 0
bg_wait r5-run
nocheck "cancelled deploy exits non-zero" test "$RC" = 0
has "cancelled deploy recorded as rolled back" "$(stf $S last.status)" "|rolledback|"
eq "previous commit restored" "$(head_of)" "$V7"
eq "the previous version is served after cancelling" "$(vers)" v7
slow 0

section "edit with a stale revision is refused"
REV=$(sha256sum "$(ST $S)/spec.json" | cut -d' ' -f1)
ep_remote r5-install-edit "s/0\{64\}/0000000000000000000000000000000000000000000000000000000000000000/"
nocheck "a save made against a revision that is not the current one is refused" test "$RC" = 0
has "says to reload" "$(out r5-install-edit)" "Settings changed"
ep_remote r5-install-edit "s/0\{64\}/$REV/"
eq "a save with the current revision exits 0" "$RC" 0

section "removal"
ep_remote r5-remove
eq "remove exits 0" "$RC" 0
nocheck "sudoers file removed" test -e $SF
nocheck "cron file removed" test -e $CF
nocheck "unit removed" test -e /etc/systemd/system/edgepane-$S.service
check "the code stays" test -f $DIR/app.js
ep_scan_secrets
finish
