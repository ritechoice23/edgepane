# Websites acceptance runs (Linux containers)

`run-linux.sh` runs the parts of the Websites acceptance table (`docs/websites-readiness.md`, "Acceptance runs") that
can be automated, against clean `ubuntu:24.04` (Debian family, `sh` is dash) and `rockylinux:9` (RHEL family, `sh` is
bash, `httpd` instead of `apache2`) containers.

It is a convenience for a developer with Docker. CI runs the same checks in the `deploy-tests` job of
`.github/workflows/ci.yml`. **Neither is a substitute for the manual rows below, and a pass here does not lift the
release hold by itself.**

## Run it

```sh
scripts/acceptance/run-linux.sh                       # both images
scripts/acceptance/run-linux.sh --image rockylinux:9  # one image
scripts/acceptance/run-linux.sh --fresh               # drop the cached toolchain and build output first
```

Needs Docker and network access (package mirrors, rustup, crates.io). The first run per image compiles Tauri and takes
a long time; later runs reuse the Docker volume `edgepane-acceptance-<image>`. The repository is mounted read-only.
Logs land in `acceptance-logs/<image>/` (one `.log` per step and a `results.tsv`). The exit status is non-zero if any
step failed. On Windows use Git Bash or WSL with Docker Desktop.

`container-run.sh` is what runs inside the container; do not run it on a workstation. It installs git, util-linux
(flock), nginx, Apache and the Tauri build libraries, creates a non-root account, builds as that account and runs:

| Step | Command (in `src-tauri`) | What a pass means |
| --- | --- | --- |
| `prereqs` | `command -v` for sh, git, flock, awk, sha256sum, cmp, nginx, apache2/httpd | The tests below cannot skip themselves for a missing tool. |
| `deploy-runner` | `cargo test --locked --bin edgepane sitedeploy -- --test-threads=1` | Generated clone, status, inspect, install and runner scripts parse as the image's `sh`. The runner really deploys from a local repository and goes back when the build fails (both end-to-end tests must report `ok`; any `skipped:` line fails the step). |
| `web-configs` | `... generated_website_routes_pass_server_validation -- --ignored` | The 24 generated nginx and Apache routes (static, PHP, proxy; add, promote and remove alias) pass the real `nginx -t` and `apache2 -t` / `httpd -t`. |
| `file-listing` | `... commands::files::list_tests` | A folder that cannot be opened says whether it is missing, a file, or not allowed. The "not allowed" case needs a non-root account, which is why the tests run as one. |
| `lock-premise` | `check-runner-lock.sh` | See "Runner killed mid-deploy" below. |

## Acceptance table, row by row

Labels: **AUTOMATED** (this script exercises it), **MANUAL** (a person has to do it on a real server or desktop),
**NOT POSSIBLE IN CONTAINER** (needs systemd, a real SSH session or drop, certificates or a real desktop). Most rows are
only partly covered; the "Not covered" column is the part that is still open.

| # | Fixture / action | Label | Covered here | Not covered |
| --- | --- | --- | --- | --- |
| 1 | Clean Ubuntu and RHEL-family hosts; public and private project from a root SSH session | AUTOMATED (partly), MANUAL for the rest | Generated clone/install/runner scripts are valid on dash and on bash-as-sh; the private clone script uses a temporary credential file and never contains the token (unit assertions); the runner executes as a non-root account on both families. | Root SSH session, creating the separate accounts, a real private-repository clone, the trust gate before the first deployment, and "no secrets in output" on a live host. |
| 2 | Existing systemd and PM2 services: adopt, update variables, force an activation failure | NOT POSSIBLE IN CONTAINER | Unit-file and supervisor detection are unit-tested in the Rust suite (not part of this script's claim). | systemd is not PID 1 in a plain container, so adoption, ownership, restore-on-failure and recovery-failure visibility need a real host or a systemd VM. |
| 3 | Nested directories, same names, shared and remote ports; reorder and refresh while editing | MANUAL | Nothing here. The frontend test suite (`npm test`) covers matching logic in isolation. | Live project matching and "no draft silently disappears" in the UI. |
| 4 | Active and disabled Nginx and Apache sites: aliases, DNS, HTTPS, config failure | AUTOMATED (syntax and alias editing only), MANUAL for the rest | Every generated route and every alias add/promote/remove result passes the real syntax checker on both families. | Restoring the previous configuration when a reload fails, a disabled site staying disabled, DNS verification, HTTPS and certificate renewal (NOT POSSIBLE IN CONTAINER: needs public DNS and a CA). |
| 5 | Scheduler and manual deploy: overlap, failed health check, rollback, pause/resume | AUTOMATED (partly), MANUAL for the rest | Rollback after a failed build with the previous version back in place; per-run log keys; a second holder of the lock is refused (kernel premise, `check-runner-lock.sh` A). | Overlapping two real runner invocations, a failed health verification, pause and resume, "previous version verified independently". |
| 6 | Archived site: delete routing, conflicting domain, restore, retry | MANUAL | Nothing here. | Needs the app against a live web server. |
| 7 | SSH interruption: disconnect during clone, deploy, output, activation | NOT POSSIBLE IN CONTAINER | Only the premise behind a runner killed mid-deploy (below). | A real SSH drop and reconnect, no false success in the app, visible recovery state and pending work. |
| 8 | Windows and macOS desktops: keyboard, themes, snapped and minimum windows | MANUAL | CI compiles and runs the Rust and frontend tests on Windows and macOS. That says nothing about the Linux deploy behaviour; see below. | Everything in the row. |

### Runner killed mid-deploy

There is currently **no automated test that kills the generated runner in the middle of a deploy**; that would be a
new test beside the two end-to-end tests in `src-tauri/src/sitedeploy.rs`. What `check-runner-lock.sh` checks is the
kernel behaviour the runner's single-writer guarantee relies on, with plain `flock` and `setsid`, not EdgePane's script:

- while a holder is alive a second `flock -n` is refused;
- once the holder is killed with SIGKILL the lock is free again;
- killing the whole process group frees it;
- it prints a `note:` (not a failure) saying whether killing only the runner shell leaves the lock held by a stage
  process that inherited it. If it does, a deploy started right after such a kill is refused until the stage exits.
  Read that line in `acceptance-logs/<image>/lock-premise.log`.

## Honest limits

- Passing needs network and several GB of disk; a clean first run takes a long time.
- The containers share the host kernel, so this does not cover other kernels, SELinux enforcing on a real RHEL host
  (the Rocky container does not enforce it) or package versions newer or older than these two images.
- The WebKitGTK 4.1 package names for Rocky 9 could not be checked off-line. If `packages` fails there, the log says
  whether `webkit2gtk-4.1` is the missing piece. The CI job for Rocky is marked experimental until it has been green once.
- `generated_website_routes_pass_server_validation` hardcodes the Debian Apache paths. On Rocky the script and CI
  point `/usr/sbin/apache2` and `/usr/lib/apache2/modules` at `httpd` and its modules. The test itself should look
  for either layout, so these links can be removed.
- The frontend is replaced by a one-line stub: the Rust tests do not use it.
