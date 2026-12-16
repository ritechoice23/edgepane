#!/bin/sh
# Runs the WSL acceptance rows against the CURRENT generated scripts. Run it from Git Bash on Windows (it uses wsl.exe),
# or on a Linux machine with systemd and cargo (it then runs the rows locally, as root, through sudo).
#
#   wsl-all.sh [--gen DIR] [--stage] [row1] [row2] [row45] [row7] [row9] [row10] [row11] ...   (no row names: all of them except row11, one after the other; row9 is not a row of the table: immutable releases; row10 is not either: the free address against real servers; row11: real certbot against Pebble)
#
# row11 (real certbot against Pebble) is never run by default: it needs public DNS and the Rust test build. It does not use
# the emitted scripts: `up` and `down` run in the distribution, the Rust test (certbot_live) runs on this machine and reaches the
# distribution through wsl.exe (or runs as root on a Linux machine).
#
# --stage only copies the scripts to /tmp/ep-test-wsl-run and stops, for running a row by hand (or debugging one):
#   wsl.exe -u root -e env EP_GEN=/tmp/ep-test-wsl-run/gen bash /tmp/ep-test-wsl-run/wsl-row1.sh
#
# 1. emit-scripts.sh asks EdgePane's Rust code for the scripts named in wsl-jobs.json (skipped with --gen DIR, which
#    uses scripts that were made earlier);
# 2. the scripts and the wsl-*.sh files are copied to /tmp/ep-test-wsl-run in the distribution;
# 3. each row runs as root there and removes everything it made (names ep-test*), also when it fails.
# Output files of each row are left in /tmp/ep-test-wsl-results/<row> inside the distribution, and the output of each row is
# in acceptance-logs/wsl/<row>.log here. The exit status is non-zero when a row failed.
set -eu
# Git Bash would rewrite /tmp/... in arguments to wsl.exe
MSYS_NO_PATHCONV=1; export MSYS_NO_PATHCONV
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
gen=""
tmp_gen=""
rows=""
stage=""
while [ $# -gt 0 ]; do
  case "$1" in
    --gen) gen=$2; shift 2 ;;
    --stage) stage=1; shift ;;
    row1|row2|row45|row7|row9|row10|row11) rows="$rows $1"; shift ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
done
[ -n "$rows" ] || rows="row1 row2 row45 row7 row9 row10"
logs="$repo/acceptance-logs/wsl"
mkdir -p "$logs"

if command -v wsl.exe >/dev/null 2>&1; then
  # EP_WSL_DISTRO=AlmaLinux-10 runs the rows in that distribution instead of the default one (see scripts/dev/distros.ps1)
  if [ -n "${EP_WSL_DISTRO:-}" ]; then RUN() { wsl.exe -d "$EP_WSL_DISTRO" -u root -e "$@"; }; else RUN() { wsl.exe -u root -e "$@"; }; fi
else
  RUN() { sudo "$@"; }
fi

if [ -z "$gen" ]; then
  tmp_gen=$(mktemp -d)
  gen=$tmp_gen
  trap 'rm -rf -- "$tmp_gen"' EXIT
  "$here/emit-scripts.sh" "$here/wsl-jobs.json" "$gen" || { echo "could not generate the scripts" >&2; exit 2; }
fi

RUN sh -c 'rm -rf /tmp/ep-test-wsl-run && mkdir -p /tmp/ep-test-wsl-run/gen'
( cd "$here" && tar -c wsl-lib.sh wsl-row1.sh wsl-row2.sh wsl-row45.sh wsl-row7.sh wsl-row9.sh wsl-row10.sh wsl-row11.sh ep-git-https.py ) | RUN tar -x -C /tmp/ep-test-wsl-run
( cd "$gen" && tar -c . ) | RUN tar -x -C /tmp/ep-test-wsl-run/gen
RUN sh -c 'sed -i "s/\r$//" /tmp/ep-test-wsl-run/*.sh /tmp/ep-test-wsl-run/*.py /tmp/ep-test-wsl-run/gen/*.sh /tmp/ep-test-wsl-run/gen/row10/*.sh /tmp/ep-test-wsl-run/gen/row10/*.cmd 2>/dev/null || true'

[ -z "$stage" ] || { echo "staged in /tmp/ep-test-wsl-run"; exit 0; }
status=0
for r in $rows; do
  echo "=== $r"
  if [ "$r" = row11 ]; then
    {
      RUN env EP_GEN=/tmp/ep-test-wsl-run/gen bash /tmp/ep-test-wsl-run/wsl-row11.sh up || { echo "row11: up failed"; exit 1; }
      rc=0
      ( cd "$repo/src-tauri" && EDGEPANE_TEST_CERTBOT_LIVE=1 RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable} cargo test --locked --bin edgepane certbot_live -- --ignored --test-threads=1 --nocapture ) 2>&1 | tr -d '\r' > "$logs/row11.cargo.log"; \
        grep -q '^test result: ok. 2 passed; 0 failed' "$logs/row11.cargo.log" || rc=1
      tail -n 4 "$logs/row11.cargo.log"
      [ $rc = 0 ] && echo "row11: 2 passed, 0 failed" || echo "row11: 0 passed, 1 failed"
      RUN env bash /tmp/ep-test-wsl-run/wsl-row11.sh down
    } 2>&1 | tr -d '\r' | tee "$logs/row11.log"
  else
  RUN env EP_GEN=/tmp/ep-test-wsl-run/gen bash /tmp/ep-test-wsl-run/wsl-$r.sh 2>&1 | tr -d '\r' | tee "$logs/$r.log"
  fi
  # the exit status of the pipeline is tee's; the verdict is the line the row prints before it cleans up
  if grep -q "^$r: [0-9]* passed, 0 failed" "$logs/$r.log" &&
    grep -qx 'accounts and state folders left over: 0' "$logs/$r.log"; then
    echo "$r: PASS"
    # row10: what the real sshd printed is read back by the app's own parser (the Rust half of the row)
    if [ "$r" = row10 ]; then
      vdir=$(mktemp -d)
      RUN tar -c -C /tmp/ep-test-wsl-results/row10 . | tar -x -C "$vdir"
      vpath=$vdir; command -v cygpath >/dev/null 2>&1 && vpath=$(cygpath -m "$vdir")
      if ( cd "$repo/src-tauri" && EP_ROW10_RESULTS="$vpath" RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable} cargo test --locked --bin edgepane free_address_live::verify_row10_results -- --ignored --nocapture ) 2>&1 | tee -a "$logs/$r.log" | grep -q 'test result: ok. 1 passed'; then
        echo "row10 (app parser on the real sshd output): PASS"
      else
        echo "row10 (app parser on the real sshd output): FAIL"
        status=1
      fi
      rm -rf "$vdir"
    fi
  else
    echo "$r: FAIL"
    status=1
  fi
done
RUN sh -c 'rm -rf /tmp/ep-test-wsl-run'
exit $status
