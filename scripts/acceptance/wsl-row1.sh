#!/bin/bash
# Acceptance row 1 on a real Linux host (a WSL2 Ubuntu with systemd): a public and a private project, set up from a root
# session. Needs the generated scripts in $EP_GEN (see wsl-all.sh). Run as root.
ROW=row1
. "$(dirname "$0")/wsl-lib.sh"
trap 'ep_cleanup' EXIT
ep_git_start
ep_repo pub; ep_repo priv private
CRED_LINE() { printf 'https://x-access-token:%s@%s:%s\n' "$1" "$GIT_HOST" "$GIT_PORT"; }

section "public project: clone and setup from a root session, no prompts"
ep_remote r1-clone-pub
eq "clone exits 0" "$RC" 0
has "clone output" "$(out r1-clone-pub)" "Cloning"
check "code was cloned" test -f /srv/ep-test-wsl-wsl/pub/index.html
eq "code owner is the new account" "$(stat -c %U /srv/ep-test-wsl-wsl/pub)" ep-test-pub
check "account is not root" test "$(id -u ep-test-pub)" -gt 0
eq "account has no login shell" "$(getent passwd ep-test-pub | cut -d: -f7)" /usr/sbin/nologin
nocheck "account is in no administrator group" sh -c "id -nG ep-test-pub | tr ' ' '\n' | grep -qxE 'root|sudo|wheel|admin|docker|lxd'"
ep_remote r1-install-pub
eq "setup exits 0" "$RC" 0
has "setup output" "$(out r1-install-pub)" "Deploys are set up for ep-test-pub"
eq "state folder owner" "$(stat -c %U "$(ST ep-test-pub)")" ep-test-pub
eq "env file mode" "$(stat -c %a "$(ST ep-test-pub)/env")" 600
check "runner installed" test -x "$(ST ep-test-pub)/run.sh"
nocheck "no cron entry when automatic deploys are off" test -e /etc/cron.d/edgepane-deploy-ep-test-pub
nocheck "no sudoers file for a static site" test -e /etc/sudoers.d/edgepane-ep-test-pub
SUM=$(sha256sum "$(ST ep-test-pub)/spec.json")
ep_remote r1-install-pub-again
nocheck "saving a new project over an existing name is refused" test "$RC" = 0
has "refusal says why" "$(out r1-install-pub-again)" "already exists"
eq "the refused save changed nothing" "$(sha256sum "$(ST ep-test-pub)/spec.json")" "$SUM"

section "owner that can administer the server is refused"
# the administrator group is called sudo on Debian and Ubuntu and wheel on RHEL-family systems
ADMIN_GROUP=sudo; getent group sudo >/dev/null || ADMIN_GROUP=wheel
ep_user ep-test-adm; usermod -aG "$ADMIN_GROUP" ep-test-adm
ep_remote r1-install-adm
nocheck "setup with an owner in the $ADMIN_GROUP group is refused" test "$RC" = 0
has "refusal says why" "$(out r1-install-adm)" "administrator"
nocheck "nothing was written for it" test -e "$(ST ep-test-adm)/spec.json"

section "public project: first deployment gated on trust"
ep_remote r1-gate-pub
eq "gate says NOT_TRUSTED (exit 4) before anything ran" "$RC" 4
nocheck "no deploy has run" test -e "$(ST ep-test-pub)/last.status"
ep_remote r1-trust-pub
eq "trust exits 0" "$RC" 0
check "trusted marker exists" test -f "$(ST ep-test-pub)/trusted"
ep_remote r1-gate-pub
eq "gate passes after trust" "$RC" 0
ep_remote r1-run-pub
eq "first deploy exits 0" "$RC" 0
has "deploy output" "$(out r1-run-pub)" "build-ok"
has "result recorded" "$(stf ep-test-pub last.status)" "|ok|"
check "build ran as the owner" test "$(stat -c %U /srv/ep-test-wsl-wsl/pub/built.txt)" = ep-test-pub
check "history has the row" grep -q '|ok|' "$(ST ep-test-pub)/history.log"
check "log kept" grep -q build-ok "$(ST ep-test-pub)/last.log"

section "private project: credential flow with a local HTTPS server and a git credential file"
ep_remote r1-clone-neg-nocred
nocheck "clone of a private repository without a credential fails" test "$RC" = 0
nocheck "no prompt hung: it ended well inside the timeout" test "$RC" = 124
nocheck "the account made for the failed clone is gone" id ep-test-neg2
has "output says so" "$(out r1-clone-neg-nocred)" "was removed again"
CRED_LINE WRONGtoken0123456789abcdefg > "$T/cred.bad"
{ cat "$T/cred.bad"; printf '%s\n' EDGEPANE_CREDENTIAL_COMPLETE; } > "$T/cred.upload"
ep_remote_cmd r1-cred-priv "$T/cred.upload"
P=$(tr -d '\r\n' < "$OUT/r1-cred-priv.out"); eq "temp credential path shape" "$(printf '%s' "$P" | grep -cE '^/tmp/edgepane-cred\.[A-Za-z0-9]{6}$')" 1
eq "temp credential file mode" "$(stat -c %a "$P")" 600
ep_remote r1-clone-neg "s#/tmp/edgepane-cred.XXXXXX#$P#g"
nocheck "clone with a wrong token fails" test "$RC" = 0
nocheck "the account made for it is gone" id ep-test-neg
nocheck "the temporary credential file is removed" test -e "$P"
CRED_LINE "$TOKEN" > $T/cred.good
{ cat "$T/cred.good"; printf '%s\n' EDGEPANE_CREDENTIAL_COMPLETE; } > "$T/cred.upload"
ep_remote_cmd r1-cred-priv "$T/cred.upload"
rm -f "$T/cred.upload"
P=$(tr -d '\r\n' < "$OUT/r1-cred-priv.out")
ep_remote r1-clone-priv "s#/tmp/edgepane-cred.XXXXXX#$P#g"
eq "clone with the right token exits 0" "$RC" 0
check "private code cloned" test -f /srv/ep-test-wsl-wsl/priv/index.html
eq "private code owner" "$(stat -c %U /srv/ep-test-wsl-wsl/priv)" ep-test-priv
nocheck "the temporary credential file is removed after the clone" test -e "$P"
eq "the remote address in the clone holds no token" "$(git -c safe.directory='*' -C /srv/ep-test-wsl-wsl/priv config remote.origin.url | grep -cFf "$T/token.pattern")" 0
nocheck "no token anywhere in the cloned folder" grep -rqFf "$T/token.pattern" /srv/ep-test-wsl-wsl/priv
CE=$(id -u ep-test-priv); [ "$CE" != "$(id -u ep-test-pub)" ] && ok "separate accounts (uids differ)" || bad "same uid"
ep_remote r1-install-priv
eq "private setup exits 0" "$RC" 0
CRED_LINE "$TOKEN" > $T/cred.good
ep_remote_cmd r1-push-priv $T/cred.good
eq "credential push exits 0" "$RC" 0
eq "saved credential mode" "$(stat -c %a "$(ST ep-test-priv)/cred")" 600
eq "saved credential owner" "$(stat -c %U "$(ST ep-test-priv)/cred")" ep-test-priv
nocheck "the other site's account cannot read this site's state" as_user ep-test-pub "cat $(ST ep-test-priv)/env"
nocheck "no private-site file with a secret is readable by others" sh -c "find '$(ST ep-test-priv)' -type f -perm /o+r | xargs -r grep -lF -e EpTestSyntheticDbPass99 -f $T/token.pattern"
ep_remote r1-gate-priv
eq "private gate says NOT_TRUSTED" "$RC" 4
ep_remote r1-trust-priv; ep_remote r1-run-priv
eq "private first deploy exits 0" "$RC" 0
has "secret value masked in the stream" "$(out r1-run-priv)" "db is [hidden]"
has "result recorded" "$(stf ep-test-priv last.status)" "|ok|"
nocheck "kept log has no secret" grep -qF EpTestSyntheticDbPass99 "$(ST ep-test-priv)/last.log"
SHA2=$(ep_commit priv 'echo two > index.html' second)
ep_remote r1-run-priv
eq "deploy after a new commit in the private repository exits 0 (fetch used the saved credential)" "$RC" 0
has "it updated" "$(out r1-run-priv)" "Updating"
eq "checked out the new commit" "$(git -c safe.directory='*' -C /srv/ep-test-wsl-wsl/priv rev-parse HEAD)" "$SHA2"
rm -f "$(ST ep-test-priv)/cred"
ep_commit priv 'echo three > index.html' third >/dev/null
ep_remote r1-run-priv
nocheck "without the credential the fetch fails (access really was the credential)" test "$RC" = 0
has "and says what is wrong" "$(out r1-run-priv)" "Could not fetch"
has "recorded as failed for the person who started it" "$(stf ep-test-priv history.log)" "|fail|"

section "status of both projects (what the app reads)"
ep_remote status
S=$(out status)
has "public site listed" "$S" "@@D|ep-test-pub"
has "private site listed" "$S" "@@D|ep-test-priv"
has "trust visible" "$S" "@@X|1"
has "verified visible" "$S" "@@V|1"
hasnt "no owner warning for the made accounts" "$S" "@@O|"
hasnt "no token in the status" "$S" "$TOKEN"

section "removal"
wait_for 20 sh -c '! pgrep -u ep-test-pub >/dev/null'
ep_remote r1-remove-pub
eq "remove exits 0" "$RC" 0
nocheck "state folder gone" test -e "$(ST ep-test-pub)"
nocheck "the account made by EdgePane is removed" id ep-test-pub
check "the code folder stays" test -f /srv/ep-test-wsl-wsl/pub/index.html
wait_for 20 sh -c '! pgrep -u ep-test-priv >/dev/null'
ep_remote r1-remove-priv
nocheck "private account removed" id ep-test-priv

section "all output"
ep_scan_secrets
finish
