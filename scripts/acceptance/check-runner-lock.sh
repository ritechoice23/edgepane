#!/bin/sh
# Premise check for "a runner killed mid-deploy". It does NOT run EdgePane's generated runner. It checks the one
# kernel behaviour the runner's single-writer guarantee depends on: an flock(1) lock is released when its
# holder is killed, so the next deploy is not locked out forever.
#
#   A. while a holder is alive, a second `flock -n` is refused            (overlapping deploys are refused)
#   B. after the holder is SIGKILLed, the lock can be taken again         (a killed runner does not wedge the site)
#   C. a stage process that inherited the lock keeps it after only the shell is killed (reported, not asserted)
#   D. killing the whole process group releases it                        (asserted)
#
# POSIX sh. Needs util-linux flock and setsid, so it is for Linux.
set -u

for tool in flock setsid mktemp sleep kill; do
  command -v "$tool" >/dev/null 2>&1 || { echo "FAIL: $tool is missing"; exit 1; }
done

d=$(mktemp -d) || exit 1
cleanup() {
  for f in "$d"/pid-*; do
    [ -f "$f" ] && kill -9 -- "-$(cat "$f")" 2>/dev/null
  done
  rm -rf "$d"
}
trap cleanup EXIT INT TERM

fail=0
ok() { echo "ok:   $*"; }
bad() { echo "FAIL: $*"; fail=1; }

# Wait up to ~5 s for a file to appear.
wait_for() {
  i=0
  while [ ! -f "$1" ] && [ "$i" -lt 50 ]; do sleep 0.1; i=$((i + 1)); done
  [ -f "$1" ]
}

free() { flock -n "$d/lock" true; }

# A and B: the holder is the process that took the lock (exec keeps the same pid and the same open file).
setsid sh -c 'echo $$ > "$1/pid-a"; exec 9>"$1/lock"; flock -n 9 || exit 3; : > "$1/held-a"; exec sleep 300' sh "$d" &
if wait_for "$d/held-a"; then
  if free; then bad "A: a second deploy could take the lock while the first held it"; else ok "A: a second deploy is refused while the first holds the lock"; fi
  kill -9 "$(cat "$d/pid-a")" 2>/dev/null
  sleep 0.3
  if free; then ok "B: the lock is free again after the holder was killed with SIGKILL"; else bad "B: the lock stayed held after its holder was killed"; fi
else
  bad "A: the first holder never took the lock"
fi

# C and D: the holder is a shell whose stage (sleep) inherited the open lock file.
rm -f "$d/lock"
setsid sh -c 'echo $$ > "$1/pid-c"; exec 9>"$1/lock"; flock -n 9 || exit 3; : > "$1/held-c"; sleep 300 & wait' sh "$d" &
if wait_for "$d/held-c"; then
  kill -9 "$(cat "$d/pid-c")" 2>/dev/null
  sleep 0.3
  if free; then
    echo "note: C: killing only the runner shell freed the lock (the stage did not inherit it)"
  else
    echo "note: C: killing only the runner shell left the lock held by its stage process; a deploy started now is refused until the stage exits"
  fi
  kill -9 -- "-$(cat "$d/pid-c")" 2>/dev/null
  sleep 0.3
  if free; then ok "D: killing the whole process group releases the lock"; else bad "D: the lock is still held after the process group was killed"; fi
else
  bad "C: the second holder never took the lock"
fi

[ "$fail" = 0 ] && echo "PASS: lock premise holds" || echo "FAIL: lock premise broken"
exit "$fail"
