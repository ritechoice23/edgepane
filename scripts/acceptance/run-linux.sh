#!/usr/bin/env bash
# Runs the automatable Websites acceptance rows against clean ubuntu:24.04 and rockylinux/rockylinux:10 containers.
# See README.md in this folder for what that does and does not prove.
#
#   scripts/acceptance/run-linux.sh                    both images
#   scripts/acceptance/run-linux.sh --image rockylinux/rockylinux:10
#   scripts/acceptance/run-linux.sh --fresh            discard the cached toolchain and build output first
#   scripts/acceptance/run-linux.sh --out some/dir     where the logs go (default: acceptance-logs/ in the repo)
#
# Needs Docker with network access. The repository is mounted read-only; nothing on the host is changed except the
# log folder and one Docker volume per image (edgepane-acceptance-<image>) that caches Rust and build output.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../.." && pwd)
images=()
out="$repo/acceptance-logs"
fresh=0

while [ $# -gt 0 ]; do
  case "$1" in
    --image) images+=("${2:?--image needs a value}"); shift 2 ;;
    --out) out=$(mkdir -p "${2:?--out needs a value}" && cd "$2" && pwd); shift 2 ;;
    --fresh) fresh=1; shift ;;
    -h|--help) sed -n '2,12p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
[ ${#images[@]} -gt 0 ] || images=(ubuntu:24.04 rockylinux/rockylinux:10)

command -v docker >/dev/null 2>&1 || { echo "docker is not installed or not on PATH; nothing was run" >&2; exit 2; }
docker info >/dev/null 2>&1 || { echo "the Docker daemon is not reachable; nothing was run" >&2; exit 2; }

# Git Bash on Windows rewrites /src-style paths and passes POSIX paths Docker cannot use.
case "$(uname -s)" in
  MINGW*|MSYS*) export MSYS_NO_PATHCONV=1; repo=$(cd "$repo" && pwd -W); out=$(cd "$out" 2>/dev/null && pwd -W || echo "$out") ;;
esac
mkdir -p "$out"

failed=0
for image in "${images[@]}"; do
  name=${image//[:\/]/-}
  volume="edgepane-acceptance-$name"
  [ "$fresh" = 1 ] && docker volume rm -f "$volume" >/dev/null
  mkdir -p "$out/$name"
  echo "############ $image"
  if docker run --rm --init \
      -v "$repo:/src:ro" -v "$out/$name:/out" -v "$volume:/cache" \
      "$image" bash /src/scripts/acceptance/container-run.sh; then
    echo "############ $image: all automated rows passed"
  else
    echo "############ $image: FAILED (logs in $out/$name)" >&2
    failed=1
  fi
done

echo
echo "Logs: $out"
echo "Passing here covers only the AUTOMATED rows. The MANUAL and NOT POSSIBLE IN CONTAINER rows are still open: see scripts/acceptance/README.md"
exit "$failed"
