#!/usr/bin/env bash
# Runs INSIDE a throwaway ubuntu:24.04 or rockylinux:9 container. Start it with run-linux.sh; do not run it on a
# workstation: it installs packages, creates a user and writes under /work, /cache and /out.
#
# Expects: the repository mounted read-only at /src, a writable /out for logs, and (optionally) a /cache volume that
# keeps the Rust toolchain and build output between runs.
set -uo pipefail

SRC=${SRC:-/src}
OUT=${OUT:-/out}
CACHE=${CACHE:-/cache}
WORK=/work
ACC_USER=epacc

[ "$(id -u)" = 0 ] || { echo "run this as root inside a disposable container" >&2; exit 2; }
[ -f /.dockerenv ] || [ -f /run/.containerenv ] || { echo "refusing to run outside a container" >&2; exit 2; }
mkdir -p "$OUT" "$CACHE"
: > "$OUT/results.tsv"

# shellcheck disable=SC1091
. /etc/os-release
case " ${ID:-} ${ID_LIKE:-} " in
  *" debian "*|*" ubuntu "*) family=debian ;;
  *" rhel "*|*" fedora "*|*" centos "*|*" rocky "*) family=rhel ;;
  *) echo "unsupported distribution: ${PRETTY_NAME:-unknown}" >&2; exit 2 ;;
esac
echo "== ${PRETTY_NAME} (${family} family), sh -> $(readlink -f /bin/sh)"

any_failed() { awk -F'\t' '$2 == "FAIL" { f = 1 } END { exit !f }' "$OUT/results.tsv"; }
record() { printf '%s\t%s\t%s\n' "$1" "$2" "$3" >> "$OUT/results.tsv"; }

# step <name> <description> <command...>: run, keep the log, record PASS or FAIL, carry on.
step() {
  local name=$1 desc=$2; shift 2
  echo; echo "== [$name] $desc"
  if "$@" > "$OUT/$name.log" 2>&1; then
    record "$name" PASS "$desc"; echo "   PASS"
  else
    record "$name" FAIL "$desc"; echo "   FAIL (tail of $OUT/$name.log)"; tail -n 25 "$OUT/$name.log" | sed 's/^/   | /'
  fi
}

# ---- packages (the same set the deploy-tests job in .github/workflows/ci.yml installs) --------------------------------
install_debian() {
  export DEBIAN_FRONTEND=noninteractive
  # Installing nginx and apache2 must not start them: only their config checkers are used.
  printf '#!/bin/sh\nexit 101\n' > /usr/sbin/policy-rc.d; chmod +x /usr/sbin/policy-rc.d
  apt-get update || return 1
  apt-get install -y --no-install-recommends ca-certificates curl git util-linux nginx apache2 \
    build-essential pkg-config libssl-dev xz-utils tar gzip zstd \
    libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libdbus-1-dev
}
install_rhel() {
  dnf -y install dnf-plugins-core || return 1
  dnf config-manager --set-enabled crb || return 1
  dnf -y install git util-linux nginx httpd gcc gcc-c++ make pkgconf-pkg-config openssl-devel \
    diffutils gawk findutils which tar gzip xz zstd \
    gtk3-devel webkit2gtk3-devel librsvg2-devel dbus-devel || return 1
  dnf -y install epel-release && dnf -y install libappindicator-gtk3-devel || echo "appindicator not installed (best effort)"
  pkg-config --exists webkit2gtk-4.1 || { echo "webkit2gtk-4.1 is not provided by this image's packages"; return 1; }
  # generated_website_routes_pass_server_validation hardcodes the Debian paths of the Apache binary and modules.
  ln -sf /usr/sbin/httpd /usr/sbin/apache2 || return 1
  mkdir -p /usr/lib/apache2 || return 1
  ln -sfn /usr/lib64/httpd/modules /usr/lib/apache2/modules
}
step packages "install build and server packages" "install_$family"
if any_failed; then echo "cannot continue without packages"; cat "$OUT/results.tsv"; exit 1; fi

prereqs() {
  local missing=0 tool
  for tool in sh git flock awk sha256sum cmp nginx; do
    command -v "$tool" >/dev/null || { echo "missing: $tool"; missing=1; }
  done
  command -v apache2 >/dev/null || command -v httpd >/dev/null || { echo "missing: apache2/httpd"; missing=1; }
  [ "$missing" = 0 ] || return 1
  sh -c 'exec 7<. && flock -n 7' || return 1
  { git --version; flock --version | head -n 1; nginx -v 2>&1; { apache2 -v 2>/dev/null || httpd -v; } | head -n 1; ls -l "$(command -v sh)"; }
}
step prereqs "git, flock, sh, nginx and Apache are present (the deploy tests skip without them)" prereqs
if any_failed; then cat "$OUT/results.tsv"; exit 1; fi

# ---- a non-root account owns the build and runs every test -----------------------------------------------------------
id "$ACC_USER" >/dev/null 2>&1 || useradd -m -s /bin/bash "$ACC_USER"
rm -rf "$WORK"; mkdir -p "$WORK"
( cd "$SRC" && tar --exclude=./node_modules --exclude=./dist --exclude=./.git --exclude=./target \
    --exclude=./src-tauri/target --exclude=./acceptance-logs -cf - . ) | tar -xf - -C "$WORK"
# The Rust tests do not need the real frontend; the Tauri context macro only needs the folder to exist.
mkdir -p "$WORK/dist"; echo '<!doctype html><title>acceptance stub</title>' > "$WORK/dist/index.html"
chown -R "$ACC_USER" "$WORK"
# The cache can hold gigabytes; only walk it when it was created by root.
[ "$(stat -c %U "$CACHE")" = "$ACC_USER" ] || chown -R "$ACC_USER" "$CACHE"

export CARGO_HOME="$CACHE/cargo" RUSTUP_HOME="$CACHE/rustup" CARGO_TARGET_DIR="$CACHE/target"
as_user() {
  runuser -u "$ACC_USER" -- env HOME="/home/$ACC_USER" CARGO_HOME="$CARGO_HOME" RUSTUP_HOME="$RUSTUP_HOME" \
    CARGO_TARGET_DIR="$CARGO_TARGET_DIR" PATH="$CARGO_HOME/bin:/usr/local/bin:/usr/bin:/bin" \
    bash -c "set -euo pipefail; $1"
}

toolchain=$(tr -d '\r' < "$WORK/src-tauri/rust-toolchain.toml" 2>/dev/null | sed -n 's/^channel *= *"\(.*\)"/\1/p')
toolchain=${toolchain:-stable}
step rustup "install Rust $toolchain" as_user \
  "command -v cargo >/dev/null && cargo --version || { curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain '$toolchain' --no-modify-path; cargo --version; }"
step build "compile the tests (first run is slow: this builds Tauri)" as_user "cd $WORK/src-tauri && cargo test --locked --bin edgepane --no-run"
if any_failed; then echo "cannot run tests without a build"; cat "$OUT/results.tsv"; exit 1; fi

# ---- the automatable acceptance rows -----------------------------------------------------------------------------------
# Row 1 and 5: the generated runner, run for real against a local repository, including rollback when a build fails.
deploy_runner() {
  as_user "cd $WORK/src-tauri && cargo test --locked --bin edgepane sitedeploy -- --test-threads=1 --nocapture" | tee "$OUT/sitedeploy.raw" || return 1
  grep -E 'test result: ok\. [0-9]+ passed; 0 failed' "$OUT/sitedeploy.raw" || return 1
  grep -F 'a_deploy_runs_end_to_end_and_goes_back_when_the_build_fails ... ok' "$OUT/sitedeploy.raw" || return 1
  grep -F 'a_deploy_runs_its_stages_in_the_site_folder ... ok' "$OUT/sitedeploy.raw" || return 1
  # A test that skipped itself for a missing tool still passes. That is not evidence, so it fails here.
  ! grep -F 'skipped:' "$OUT/sitedeploy.raw"
}
step deploy-runner "generated runner: clone/status/inspect scripts parse as sh; real deploy and rollback as a non-root account" deploy_runner

# Row 4: every generated nginx and Apache route is validated by the real nginx -t and apache2/httpd -t.
web_configs() {
  as_user "cd $WORK/src-tauri && cargo test --locked --bin edgepane generated_website_routes_pass_server_validation -- --ignored --nocapture" | tee "$OUT/routes.raw" || return 1
  grep -F '1 passed; 0 failed' "$OUT/routes.raw"
}
step web-configs "generated nginx and Apache routes pass the real syntax checkers" web_configs

# File listing: including "this account is not allowed to open it", which needs a non-root account.
file_listing() {
  as_user "cd $WORK/src-tauri && cargo test --locked --bin edgepane commands::files::list_tests -- --include-ignored --nocapture" | tee "$OUT/listing.raw" || return 1
  grep -F '2 passed; 0 failed' "$OUT/listing.raw" || return 1
  ! grep -F 'skipped' "$OUT/listing.raw"
}
step file-listing "why a folder will not open is told apart (missing, a file, not allowed)" file_listing

# Row 5 and 7 (fragment): the lock premise behind a runner killed mid-deploy.
step lock-premise "a killed runner does not leave the deploy lock held" as_user "sh $WORK/scripts/acceptance/check-runner-lock.sh"

# ---- summary ------------------------------------------------------------------------------------------------------------
echo; echo "== Summary for ${PRETTY_NAME}"
column -t -s "$(printf '\t')" "$OUT/results.tsv" 2>/dev/null || cat "$OUT/results.tsv"
any_failed && exit 1
exit 0
