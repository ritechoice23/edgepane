#!/bin/bash
# Acceptance row 2 on a real Linux host (a WSL2 Ubuntu with systemd): an existing systemd service and an existing PM2
# app are adopted, and EdgePane-made ones are created, then variables are updated and an activation failure is forced.
# Needs the generated scripts in $EP_GEN, node, npm and pm2 (npm install -g pm2). Run as root.
ROW=row2
. "$(dirname "$0")/wsl-lib.sh"
trap 'ep_cleanup' EXIT
command -v pm2 >/dev/null || { echo "pm2 is not installed (npm install -g pm2)"; exit 2; }
command -v node >/dev/null || { echo "node is not installed"; exit 2; }
ep_git_start
ep_repo app
fast_health
export PATH="$PATH:$(dirname "$(command -v pm2)")"
mode() { http_get "http://127.0.0.1:$1/" | sed -n 's/.*"mode":"\([^"]*\)".*/\1/p'; }
vers() { http_get "http://127.0.0.1:$1/" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p'; }
pid_of() { http_get "http://127.0.0.1:$1/" | sed -n 's/.*"pid":\([0-9]*\).*/\1/p'; }
head_of() { git -c safe.directory='*' -C "$1" rev-parse HEAD; }
owned_ok() { # nothing under DIR or the state folder belongs to anybody but OWNER
  [ -z "$(find "$1" ! -user "$2" -not -path '*/.git/*' 2>/dev/null | head -n 1)" ]
}
for u in legacy pm2a sysd pm2m; do ep_user ep-test-$u; done
pm2_marker() {
  nocheck "the runner's PM2 app name is filled in" grep -qx 'PM2N=@PM2@' "$(ST ep-test-$1)/run.sh"
}

section "A. adopt an existing systemd service"
ep_checkout app /srv/ep-test-wsl-wsl/legacy ep-test-legacy
cat > /etc/systemd/system/ep-test-legacy.service <<UNIT
[Unit]
Description=ep-test existing service
[Service]
User=ep-test-legacy
WorkingDirectory=/srv/ep-test-wsl-wsl/legacy
Environment=PORT=18101
Environment=APP_MODE=legacy
ExecStart=/usr/bin/node app.js
Restart=on-failure
RestartSec=1
[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload; systemctl start ep-test-legacy.service
check "the existing service answers" wait_for 15 sh -c "curl -fs -m 3 http://127.0.0.1:18101/ >/dev/null"
UNIT_SUM=$(sha256sum /etc/systemd/system/ep-test-legacy.service)
ep_remote r2-install-legacy
eq "adopt exits 0" "$RC" 0
hasnt "no 'runs as root' note: the unit runs as its own account" "$(out r2-install-legacy)" "runs as root"
eq "the adopted unit file was not touched" "$(sha256sum /etc/systemd/system/ep-test-legacy.service)" "$UNIT_SUM"
nocheck "no second unit was made" test -e /etc/systemd/system/edgepane-ep-test-legacy.service
eq "state folder belongs to the service account" "$(stat -c %U "$(ST ep-test-legacy)")" ep-test-legacy
check "state files all belong to the service account" owned_ok "$(ST ep-test-legacy)" ep-test-legacy
SF=/etc/sudoers.d/edgepane-ep-test-legacy
check "sudoers rule exists, root-owned, 440" sh -c "[ \"\$(stat -c '%U %a' $SF)\" = 'root 440' ]"
check "visudo accepts the rule" visudo -cf $SF
check "visudo accepts the whole configuration" visudo -c
eq "the rule names exactly the two commands for that unit" "$(grep -c 'restart ep-test-legacy.service, .* is-active ep-test-legacy.service' $SF)" 1
check "the account can restart its own unit without a password" as_user ep-test-legacy "sudo -n systemctl restart ep-test-legacy.service"
nocheck "the account cannot restart ssh" as_user ep-test-legacy "sudo -n systemctl restart ssh.service"
nocheck "the account cannot run anything else as root" as_user ep-test-legacy "sudo -n id"
check "the adopted service is up again" wait_for 15 sh -c "curl -fs -m 3 http://127.0.0.1:18101/ >/dev/null"
ep_remote r2-trust-legacy
P0=$(pid_of 18101)
ep_remote r2-run-legacy
eq "deploy of the adopted service exits 0" "$RC" 0
has "result recorded" "$(stf ep-test-legacy last.status)" "|ok|"
check "it was restarted (new process)" test "$(pid_of 18101)" != "$P0"
ep_remote r2-envset-legacy-ok
eq "variables update exits 0" "$RC" 0
has "tells the person the service itself is not changed" "$(out r2-envset-legacy-ok)" "Update the external service environment separately"
has "the saved variables" "$(stf ep-test-legacy env)" "APP_MODE=two"
eq "the adopted service still has its own variables (EdgePane does not touch them)" "$(mode 18101)" legacy
note "for an adopted service the variables only reach the stage scripts; the service environment is not changed"
section "A2. activation failure on the adopted service: a commit that does not start"
OLD=$(head_of /srv/ep-test-wsl-wsl/legacy)
BAD=$(ep_commit app 'touch broken' "does not start")
ep_remote r2-run-legacy
nocheck "the deploy exits non-zero" test "$RC" = 0
has "says it went back" "$(out r2-run-legacy)" "Going back"
has "the failure is recorded as rolledback" "$(stf ep-test-legacy last.status)" "|rolledback|"
has "recorded commit is the previous one" "$(stf ep-test-legacy last.status)" "$OLD"
eq "checkout is back on the previous commit" "$(head_of /srv/ep-test-wsl-wsl/legacy)" "$OLD"
eq "the bad commit is remembered" "$(stf ep-test-legacy bad.sha | tr -d '\n')" "$BAD"
check "the service runs again" wait_for 20 sh -c "curl -fs -m 3 http://127.0.0.1:18101/ >/dev/null"
eq "the service reports the previous version" "$(vers 18101)" v1
check "ownership still correct" owned_ok /srv/ep-test-wsl-wsl/legacy ep-test-legacy
check "history has a rolledback row" grep -q '|rolledback|' "$(ST ep-test-legacy)/history.log"
section "A3. the way back fails too: the failure must say so"
touch /tmp/ep-test-wsl-block-ep-test-legacy
NEXT=$(ep_commit app 'echo v3 > version.txt' "third")
ep_remote r2-run-legacy
nocheck "the deploy exits non-zero" test "$RC" = 0
has "recovery failure is recorded" "$(stf ep-test-legacy last.status)" "going back failed too"
has "recorded as a failure" "$(stf ep-test-legacy last.status)" "|fail|"
rm -f /tmp/ep-test-wsl-block-ep-test-legacy
ep_commit app 'rm -f broken; echo v1 > version.txt' "fixed" >/dev/null
ep_remote status
has "status shows the service state" "$(out status)" "@@U|"

section "B. adopt an existing PM2 app"
ep_checkout app /srv/ep-test-wsl-wsl/pm2a ep-test-pm2a
as_user ep-test-pm2a "cd /srv/ep-test-wsl-wsl/pm2a && PORT=18102 APP_MODE=pm2a pm2 start app.js --name ep-test-pm2a >/dev/null 2>&1"
check "the existing PM2 app answers" wait_for 15 sh -c "curl -fs -m 3 http://127.0.0.1:18102/ >/dev/null"
ep_remote r2-install-pm2a
eq "adopt exits 0" "$RC" 0
pm2_marker pm2a
eq "state folder belongs to the PM2 account" "$(stat -c %U "$(ST ep-test-pm2a)")" ep-test-pm2a
nocheck "no sudoers file for PM2" test -e /etc/sudoers.d/edgepane-ep-test-pm2a
ep_remote r2-trust-pm2a
ep_remote r2-run-pm2a
eq "deploy of the adopted PM2 app exits 0" "$RC" 0
has "result recorded" "$(stf ep-test-pm2a last.status)" "|ok|"
eq "the process belongs to the PM2 account" "$(ps -o user= -p "$(pid_of 18102)" | tr -d ' ')" ep-test-pm2a
ep_remote r2-envset-pm2a-ok
eq "variables update exits 0" "$RC" 0
has "tells the person the app keeps its own environment" "$(out r2-envset-pm2a-ok)" "uses its own PM2 start command and environment"
eq "the adopted PM2 app keeps its own variables" "$(mode 18102)" pm2a
section "B2. activation failure on the adopted PM2 app"
OLD=$(head_of /srv/ep-test-wsl-wsl/pm2a)
BAD=$(ep_commit app 'touch broken' "does not start")
ep_remote r2-run-pm2a
nocheck "the deploy exits non-zero" test "$RC" = 0
has "the failure is recorded as rolledback" "$(stf ep-test-pm2a last.status)" "|rolledback|"
eq "checkout is back on the previous commit" "$(head_of /srv/ep-test-wsl-wsl/pm2a)" "$OLD"
check "the app runs again" wait_for 20 sh -c "curl -fs -m 3 http://127.0.0.1:18102/ >/dev/null"
eq "the app reports the previous version" "$(vers 18102)" v1
check "ownership still correct" owned_ok /srv/ep-test-wsl-wsl/pm2a ep-test-pm2a
ep_commit app 'rm -f broken; echo v1 > version.txt' "fixed" >/dev/null

section "C. systemd service made by EdgePane: variables, failure, restore"
ep_checkout app /srv/ep-test-wsl-wsl/sysd ep-test-sysd
ep_remote r2-install-sysd
eq "setup exits 0" "$RC" 0
check "unit file written" test -f /etc/systemd/system/edgepane-ep-test-sysd.service
check "unit runs as the owner" grep -q '^User=ep-test-sysd$' /etc/systemd/system/edgepane-ep-test-sysd.service
ep_remote r2-trust-sysd
ep_remote r2-run-sysd
eq "first deploy exits 0" "$RC" 0
check "service is active" systemctl is-active --quiet edgepane-ep-test-sysd.service
check "service answers" wait_for 15 sh -c "curl -fs -m 3 http://127.0.0.1:18103/ >/dev/null"
eq "the process belongs to the owner" "$(ps -o user= -p "$(systemctl show -p MainPID --value edgepane-ep-test-sysd.service)" | tr -d ' ')" ep-test-sysd
eq "variable at start" "$(mode 18103)" one
ep_remote r2-envset-sysd-ok
eq "variables update exits 0" "$RC" 0
has "saved" "$(out r2-envset-sysd-ok)" "Environment saved"
eq "the service picked the new value up" "$(mode 18103)" two
eq "env file holds it" "$(grep -c APP_MODE=two "$(ST ep-test-sysd)/env")" 1
nocheck "no change marker left" test -e "$(ST ep-test-sysd)/env.pending"
P1=$(pid_of 18103)
ep_remote r2-envset-sysd-break
nocheck "update that cannot start exits non-zero" test "$RC" = 0
has "output says the previous variables were restored" "$(out r2-envset-sysd-break)" "Previous variables restored"
hasnt "recovery did not fail" "$(out r2-envset-sysd-break)" "Recovery restart failed"
eq "prior variables are back in the env file" "$(grep -c APP_MODE=two "$(ST ep-test-sysd)/env")" 1
eq "BREAK is gone" "$(grep -c BREAK "$(ST ep-test-sysd)/env" "$(ST ep-test-sysd)/env.sh" | grep -vc ':0$')" 0
nocheck "no change marker left" test -e "$(ST ep-test-sysd)/env.pending"
check "the service is running again" wait_for 20 sh -c "curl -fs -m 3 http://127.0.0.1:18103/ >/dev/null"
eq "with the prior value" "$(mode 18103)" two
eq "env file mode kept" "$(stat -c %a "$(ST ep-test-sysd)/env")" 600
eq "env file owner kept" "$(stat -c %U "$(ST ep-test-sysd)/env")" ep-test-sysd
LS=$(stf ep-test-sysd last.status)
note "the failed variable change is not written to last.status or the history (only the job output and the app's own audit log record it): last.status = ${LS:-none}"
section "C2. the restore itself fails"
printf 'APP_MODE=two\nPORT=18103\nBREAK=1\n' > "$(ST ep-test-sysd)/env"
printf "export APP_MODE='two'\nexport PORT='18103'\nexport BREAK='1'\n" > "$(ST ep-test-sysd)/env.sh"
chown ep-test-sysd "$(ST ep-test-sysd)/env" "$(ST ep-test-sysd)/env.sh"
ep_remote r2-envset-sysd-recoverfail
nocheck "exits non-zero" test "$RC" = 0
has "output says the restore happened" "$(out r2-envset-sysd-recoverfail)" "Previous variables restored"
has "output says recovery failed, loudly" "$(out r2-envset-sysd-recoverfail)" "Recovery restart failed. Check Runtime immediately."
ep_remote status
has "the status the app polls shows the service as not running" "$(out status)" "@@U|"
note "service state in the status: $(out status | grep -A40 'ep-test-sysd' | grep -m1 '@@U')"
printf 'APP_MODE=two\nPORT=18103\n' > "$(ST ep-test-sysd)/env"; printf "export APP_MODE='two'\nexport PORT='18103'\n" > "$(ST ep-test-sysd)/env.sh"
systemctl reset-failed edgepane-ep-test-sysd.service 2>/dev/null; systemctl restart edgepane-ep-test-sysd.service

section "D. PM2 app made by EdgePane: variables, failure, restore"
ep_checkout app /srv/ep-test-wsl-wsl/pm2m ep-test-pm2m
ep_remote r2-install-pm2m
eq "setup exits 0" "$RC" 0
pm2_marker pm2m
ep_remote r2-trust-pm2m
ep_remote r2-run-pm2m
eq "first deploy exits 0" "$RC" 0
check "app answers" wait_for 15 sh -c "curl -fs -m 3 http://127.0.0.1:18104/ >/dev/null"
eq "the process belongs to the owner" "$(ps -o user= -p "$(pid_of 18104)" | tr -d ' ')" ep-test-pm2m
eq "variable at start" "$(mode 18104)" one
ep_remote r2-envset-pm2m-ok
eq "variables update exits 0" "$RC" 0
check "app answers" wait_for 15 sh -c "curl -fs -m 3 http://127.0.0.1:18104/ >/dev/null"
eq "the app picked the new value up" "$(mode 18104)" two
ep_remote r2-envset-pm2m-break
nocheck "update that cannot start exits non-zero" test "$RC" = 0
has "output says the previous variables were restored" "$(out r2-envset-pm2m-break)" "Previous variables restored"
eq "prior variables are back in the env file" "$(grep -c APP_MODE=two "$(ST ep-test-pm2m)/env")" 1
check "the app runs again" wait_for 25 sh -c "curl -fs -m 3 http://127.0.0.1:18104/ >/dev/null"
eq "with the prior value" "$(mode 18104)" two
check "ownership correct" owned_ok "$(ST ep-test-pm2m)" ep-test-pm2m

section "all output"
ep_scan_secrets
finish
