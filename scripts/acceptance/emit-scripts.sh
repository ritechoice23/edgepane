#!/bin/sh
# Writes the scripts EdgePane generates (setup, clone, runner, trust, environment change, status, removal) to files,
# by calling the real Rust functions, so the WSL acceptance scripts run the exact text and not a copy of it.
#
#   emit-scripts.sh JOBS.json OUTDIR
#
# JOBS.json is a list of jobs (see emit-scripts.rs.inc). The helper is a test-only Rust module.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
[ $# -eq 2 ] || { echo "usage: $0 JOBS.json OUTDIR" >&2; exit 2; }
jobs=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
mkdir -p "$2"
out=$(cd "$2" && pwd)
if command -v cygpath >/dev/null 2>&1; then jobs=$(cygpath -m "$jobs"); out=$(cygpath -m "$out"); fi
cd "$repo/src-tauri"
EP_EMIT_IN="$jobs" EP_EMIT_OUT="$out" RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable} \
  cargo test --locked --bin edgepane acceptance_fixture::emit_acceptance_scripts -- --ignored --nocapture
# the free-address row (wsl-row10.sh) reads the nginx/Apache files, save scripts and address probe the same code writes
EP_EMIT_OUT="$out" RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable} \
  cargo test --locked --bin edgepane free_address_live::emit_row10_fixtures -- --ignored --nocapture
