#!/bin/bash
# Immutable releases on a real host (a WSL2 Ubuntu with systemd): EdgePane's own systemd service follows the `current` link of a
# site that builds each deploy in its own folder. Not a row of the acceptance table; it checks what the table cannot: a switch
# moves the real process, a failed start goes back without a build, an old release can be switched to, and the oldest is removed.
# Needs the generated scripts in $EP_GEN and node. Run as root.
ROW=row9
. "$(dirname "$0")/wsl-lib.sh"
trap 'ep_cleanup' EXIT
command -v node >/dev/null || { echo "node is not installed"; exit 2; }
ep_git_start
ep_repo app
fast_health
S=ep-test-r9; PORT=18119; DIR=/srv/ep-test-wsl-wsl/r9; REL=$DIR-releases
vers() { http_get "http://127.0.0.1:$PORT/" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p'; }
pid_of() { http_get "http://127.0.0.1:$PORT/" | sed -n 's/.*"pid":\([0-9]*\).*/\1/p'; }
head_of() { git -c safe.directory='*' -C "$DIR" rev-parse HEAD; }
live() { readlink "$REL/current"; }
nrel() { ls -1 "$REL" | grep -cE '^[0-9a-f]+-[0-9]+-[0-9]+$'; }
unfinished() { for r in $(ls -1 "$REL" | grep -E '^[0-9a-f]+-[0-9]+-[0-9]+$'); do [ -f "$REL/.done/$r" ] || echo "$r"; done; }
cwd_of() { readlink "/proc/$(systemctl show -p MainPID --value edgepane-$S.service)/cwd"; }
unit=/etc/systemd/system/edgepane-$S.service
ep_user $S
ep_checkout app $DIR $S

section "setup: the folders, the link and the service"
ep_remote r9-install
eq "setup exits 0" "$RC" 0
check "the releases folder exists next to the code" test -d "$REL"
eq "and belongs to the account" "$(stat -c %U "$REL")" $S
eq "current names the code folder until the first release exists" "$(live)" "$DIR"
has "the service starts in the current link" "$(cat $unit)" "WorkingDirectory=$REL/current"
# starting at boot is what `enabled` means; a real reboot (wsl --shutdown) is not run by this script
eq "the service is enabled to start at boot" "$(systemctl is-enabled edgepane-$S.service 2>&1)" enabled
check "and is wanted by multi-user.target" test -L /etc/systemd/system/multi-user.target.wants/edgepane-$S.service
ep_remote r9-trust

section "first deploy: a release is built and the service moves to it"
ep_remote r9-run
eq "first deploy exits 0" "$RC" 0
has "it built a release" "$(out r9-run)" "==> new release"
check "the app answers" wait_for 20 sh -c "curl -fs -m 3 http://127.0.0.1:$PORT/health >/dev/null"
eq "serves v1" "$(vers)" v1
eq "one release" "$(nrel)" 1
R1=$(live)
check "current names a release folder" test -d "$REL/$R1"
check "the release is marked complete" test -f "$REL/.done/$R1"
eq "the process runs in that release" "$(cwd_of)" "$REL/$R1"
eq "the process belongs to the account" "$(ps -o user= -p "$(pid_of)" | tr -d ' ')" $S
check "the release belongs to the account" sh -c "[ -z \"\$(find '$REL' ! -user $S -not -path '*/.git/*' 2>/dev/null | head -n 1)\" ]"
V1=$(head_of)
eq "the release is on the commit that was deployed" "$(git -c safe.directory='*' -C "$REL/$R1" rev-parse HEAD)" "$V1"
P1=$(pid_of)

section "second and third deploy: each is a new release, and only two are kept"
V2=$(ep_commit app 'echo v2 > version.txt' two)
ep_remote r9-run
eq "second deploy exits 0" "$RC" 0
eq "serves v2" "$(vers)" v2
check "the process was restarted" test "$(pid_of)" != "$P1"
R2=$(live)
check "a different release is live" test "$R2" != "$R1"
eq "the process runs in the new release" "$(cwd_of)" "$REL/$R2"
eq "two releases" "$(nrel)" 2
eq "the first release is untouched" "$(cat "$REL/$R1/version.txt")" v1
V3=$(ep_commit app 'echo v3 > version.txt' three)
ep_remote r9-run
eq "third deploy exits 0" "$RC" 0
eq "serves v3" "$(vers)" v3
R3=$(live)
eq "still two releases: the oldest was removed" "$(nrel)" 2
nocheck "the oldest release folder is gone" test -e "$REL/$R1"
nocheck "and its marker" test -e "$REL/.done/$R1"
check "the one it replaced is kept" test -d "$REL/$R2"
eq "nothing unfinished is left" "$(unfinished)" ""
eq "the code folder follows what is live" "$(head_of)" "$V3"

section "a release that does not start: the service goes back, with no build"
BAD=$(ep_commit app 'touch broken' "does not start")
ep_remote r9-run
nocheck "the deploy exits non-zero" test "$RC" = 0
has "it switches back" "$(out r9-run)" "Switching back to the previous release"
has "and says the previous release is running again" "$(out r9-run)" "The previous release is running again"
eq "current is back on the release that was serving" "$(live)" "$R3"
check "the app runs again" wait_for 25 sh -c "curl -fs -m 3 http://127.0.0.1:$PORT/health >/dev/null"
eq "serving v3" "$(vers)" v3
eq "the process runs in that release" "$(cwd_of)" "$REL/$R3"
eq "the release that did not start is removed" "$(nrel)" 2
eq "the code folder was not moved" "$(head_of)" "$V3"
has "the failure is recorded as rolledback" "$(stf $S last.status)" "|rolledback|"
eq "the bad commit is remembered" "$(stf $S bad.sha | tr -d '\n')" "$BAD"
eq "the going back ran no build: the build stage ran once for this deploy" "$(out r9-run | grep -c '^==> build')" 1
ep_commit app 'rm -f broken; echo v4 > version.txt' "fixed" >/dev/null

section "going back to a kept release is a switch"
ep_remote r9-rollback "s#{{SHA}}#$V2#g"
eq "rollback exits 0" "$RC" 0
has "it says so" "$(out r9-rollback)" "a switch, not a build"
hasnt "no build stage ran" "$(out r9-rollback)" "==> build"
eq "current names the release of that commit" "$(live)" "$R2"
check "the app answers" wait_for 20 sh -c "curl -fs -m 3 http://127.0.0.1:$PORT/health >/dev/null"
eq "serving v2" "$(vers)" v2
eq "the process runs in it" "$(cwd_of)" "$REL/$R2"
eq "the code folder follows" "$(head_of)" "$V2"
eq "auto-deploy waits after a rollback" "$(stf $S pinned | tr -d '\n')" "$V2"
eq "both releases are still there" "$(nrel)" 2

section "the account owns everything it made, and no secret leaked"
check "nothing under the releases folder belongs to anybody else" sh -c "[ -z \"\$(find '$REL' ! -user $S -not -path '*/.git/*' 2>/dev/null | head -n 1)\" ]"
ep_scan_secrets
finish
