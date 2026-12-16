# Websites acceptance runs (Linux containers)

`run-linux.sh` runs automated Websites acceptance checks against clean `ubuntu:24.04` (Debian family, `sh` is dash) and `rockylinux/rockylinux:10` (RHEL family, `sh` is
bash, `httpd` instead of `apache2`) containers.

It is a convenience for a developer with Docker. CI runs the same checks in the `deploy-tests` job of
`.github/workflows/ci.yml`. **Neither is a substitute for the manual rows below, and a pass here does not lift the
release hold by itself.**

## Run it

```sh
scripts/acceptance/run-linux.sh                       # both images
scripts/acceptance/run-linux.sh --image rockylinux/rockylinux:10  # one image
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
| `web-configs` | `... generated_website_routes_pass_server_validation -- --ignored` | The generated nginx and Apache routes (static, PHP, proxy; add, promote and remove alias) pass the real `nginx -t` and `apache2 -t` / `httpd -t`. |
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
| 3 | Nested directories, same names, shared and remote ports; reorder and refresh while editing | AUTOMATED (the logic), MANUAL for the screen | `npm test`, "acceptance: one busy server, every order of its lists, a refresh while editing": nested folders, a repository shared by two projects, two projects on one port, a remote port, two files for one site, a site on a releases link; 576 orderings of the lists, and a sequence of refreshes (reordered, ambiguous, empty, the website missing) while a draft is open. | Looking at the real window while it refreshes. |
| 4 | Active and disabled Nginx and Apache sites: aliases, DNS, HTTPS, config failure | AUTOMATED (syntax and alias editing only), MANUAL for the rest | Every generated route and every alias add/promote/remove result passes the real syntax checker on both families. | Restoring the previous configuration when a reload fails, a disabled site staying disabled, DNS verification, HTTPS and certificate renewal (NOT POSSIBLE IN CONTAINER: needs public DNS and a CA). |
| 5 | Scheduler and manual deploy: overlap, failed health check, rollback, pause/resume | AUTOMATED (partly), MANUAL for the rest | Rollback after a failed build with the previous version back in place; per-run log keys; a second holder of the lock is refused (kernel premise, `check-runner-lock.sh` A). | Overlapping two real runner invocations, a failed health verification, pause and resume, "previous version verified independently". |
| 6 | Archived site: delete routing, conflicting domain, restore, retry | AUTOMATED (real nginx and Apache, Ubuntu) | `real_an_archived_site_is_not_restored_over_a_conflicting_domain_and_comes_back_once_it_is_cleared` deletes a site, creates another one on its address, shows the restore refused with nothing changed and the archive kept, removes the conflict, and restores byte for byte with the application's data unchanged. | The same on a Red Hat family host; the confirmation dialogs of the screen. |
| 7 | SSH interruption: disconnect during clone, deploy, output, activation | NOT POSSIBLE IN CONTAINER | Only the premise behind a runner killed mid-deploy (below). | A real SSH drop and reconnect, no false success in the app, visible recovery state and pending work. |
| 8 | Windows and macOS desktops: keyboard, themes, snapped and minimum windows | MANUAL | CI compiles and runs the Rust and frontend tests on Windows and macOS. That says nothing about the Linux deploy behaviour; see below. | Everything in the row. |

### Runner killed mid-deploy

The Rust test `a_runner_killed_with_everything_leaves_the_next_deploy_able_to_lock_and_recover` kills a generated
runner and checks that the next deploy recovers. On Windows, run it from `src-tauri` with
`EDGEPANE_TEST_WSL=1` and pass `-- --ignored --test-threads=1` to Cargo. The separate `check-runner-lock.sh`
checks the underlying Linux behaviour:

- while a holder is alive a second `flock -n` is refused;
- once the holder is killed with SIGKILL the lock is free again;
- killing the whole process group frees it;
- it prints a `note:` (not a failure) saying whether killing only the runner shell leaves the lock held by a stage
  process that inherited it. If it does, a deploy started right after such a kill is refused until the stage exits.
  Read that line in `acceptance-logs/<image>/lock-premise.log`.

## Row 11: real certbot against Pebble (`wsl-row11.sh`, `wsl-all.sh row11`)

Runs EdgePane's own HTTPS text against **real certbot 2.9, real nginx and Apache and Pebble** (Let's Encrypt's own test CA) on a WSL2 Ubuntu 24.04. **It is not a test of Let's Encrypt production.** `wsl-row11.sh up` starts Pebble and moves the web servers to ports 38080/38443; the ignored Rust tests `certbot_live::real_certbot_{nginx,apache}_against_pebble` (src-tauri/src/manage/certbot_live.rs) then drive the generated site configuration, request, renew, delete, auto-renew and scan scripts and EdgePane's parsers on what certbot wrote; `down` removes everything. Needs public DNS for `*.127-0-0-1.sslip.io` (Pebble really resolves the names).

Proves, for nginx and Apache: issuance with the plugin (HTTPS 200 with the right certificate subject and both names); `parse_site`, `certbot_managed`, the alias refusal and a delete then restore of the certbot-edited site (all its files, byte for byte, HTTPS again); `certbot renew --force-renewal` as the app sends it replaces the certificate and the server serves the new serial, and without the reload the app appends the old one is still served; the `certbot.timer` branch of auto-renew and the cron branch's entry (it parses and its command and deploy hook really renew and reload); `certbot delete`; the scan output through the app's parser (name, domains, expiry, renewal type); a name that does not resolve fails with certbot's own text, no success line and the site untouched; the installer step installs the missing Apache plugin.

Does not prove: Let's Encrypt production, public reachability of port 80/443, rate limits, wildcard or DNS validation, a Red Hat family certbot package (snap or EPEL), SELinux, or an Apache on port 443 (certbot-apache ignores `--https-port`, and 443 belongs to Windows under mirrored WSL, so a stand-in `apache2ctl` moves certbot's `*:443` and `Listen 443` to 38443). Nothing is checked for `--redirect`: certbot only adds redirects for port 80. The only edits made to the generated scripts are the flags that point certbot at Pebble (`--server`, `--http-01-port`, `--https-port`, `--apache-ctl`), plus `--installer none --authenticator X` and `--force-renewal` where a control run needs certbot's own reload turned off.

## Honest limits

- Passing needs network and several GB of disk; a clean first run takes a long time.
- The containers share the host kernel, so this does not cover other kernels, SELinux enforcing on a real RHEL host
  (the Rocky container does not enforce it) or package versions newer or older than these two images.
- Rocky 9 cannot build the app: it offers WebKitGTK 4.0 only (CI showed this), and the app needs 4.1. The Rocky 10
  entry takes `webkit2gtk4.1-devel` from EPEL, and the CI job for it passes (the deployment runner and route tests
  on a real Rocky 10). If `packages` fails there, the log says whether `webkit2gtk-4.1` is the missing piece. The CI job for Rocky 10 gates merges, as the Ubuntu one does.
- The frontend is replaced by a one-line stub: the Rust tests do not use it.

## Real-host runs in WSL (rows 1, 2, 4/5 and 7, and `row9` for releases)

The Linux containers above cannot run systemd, cron, a real SSH session or account creation. The `wsl-*.sh` scripts do
those parts on a WSL2 Ubuntu with systemd as PID 1, as root, against the scripts EdgePane's own code generates. They are
the "real server" half of the acceptance table; **a pass is evidence for one Ubuntu-family host only** (no RHEL family,
no SELinux, public DNS or certificate issuance). The ignored Rust web-server tests run separately against nginx and Apache.

```sh
scripts/acceptance/wsl-all.sh                  # builds the scripts, runs all five (Git Bash on Windows)
scripts/acceptance/wsl-all.sh row9             # immutable releases on a real systemd service (not a row of the table)
scripts/acceptance/wsl-all.sh row1 row7        # some rows
scripts/acceptance/wsl-all.sh --gen DIR row2   # use scripts emitted earlier (no cargo build)
scripts/acceptance/wsl-all.sh --stage          # only copy to /tmp/ep-test-wsl-run, to run a row by hand
EP_WSL_DISTRO=AlmaLinux-10 scripts/acceptance/wsl-all.sh row1 row2 row45 row7 row9   # another installed distribution (scripts/dev/distros.ps1)
```

Needs `wsl.exe` with a distribution that has systemd as PID 1, `git`, `flock`, `curl`, `cron` (running), `sudo`, `node`,
`npm`, `pm2` (`npm i -g pm2`), `openssh-server` (installed, not necessarily running), `python3` and `openssl`, plus
`cargo` on the machine that runs `wsl-all.sh`. Everything the rows create is called `ep-test*` (accounts, folders
under `/srv/ep-test-wsl-wsl`, units, sudoers and cron files, state folders `/var/lib/edgepane/deploy/ep-test-*`) and is removed
when the row ends, also when it fails. Ports 18000 and up only (a local HTTPS Git server on 18443, sshd on 18222, apps
on 181xx); nothing uses 80 or 443. Per-row output is written to `acceptance-logs/wsl/<row>.log`.

The HTTPS fixture uses existing TLS files. On Ubuntu it defaults to the snakeoil certificate and key. Use EP_TLS_CERT and
EP_TLS_KEY when running a row directly with a different pair. The Git client resolves the certificate's DNS name to
loopback and verifies the certificate. Row 7 uses existing SSH key files and checks the test server's host key. It
defaults to the Ubuntu installation's Ed25519 host key on both ends of the isolated loopback connection. Set
EP_SSH_HOST_KEY and EP_SSH_CLIENT_KEY when running the row directly to use a different pair.

The emitter runs an ignored Rust test that calls the real functions (`guarded_install`,
`clone_script`, `run_script` inside the install script, `as_user`, the trust gate, the credential scripts, the status
script, `remove_script_with`) for the jobs in `wsl-jobs.json`, and reads the inline script of `deploy_env_set` from
the source text itself (and fails if the source moved).

| Script | Row | What it does |
| --- | --- | --- |
| `wsl-row1.sh` | 1 | Public and private project from a root session: separate `ep-*` accounts made by the clone script, the trust gate (exit 4 until `trusted`), a private repository served by `ep-git-https.py` (HTTPS, test certificate, Basic auth) cloned and fetched with a git credential file, wrong or missing credential removes the new account, owner in the `sudo` group refused, masking, file modes, status output, removal. |
| `wsl-row2.sh` | 2 | An existing systemd service and an existing PM2 app adopted; a systemd service and a PM2 app made by EdgePane; variables updated; activation failure forced (a commit that does not start; a variable that stops the app); previous variables restored; restore failing too. |
| `wsl-row45.sh` | 4, 5 | Scheduler against manual deploy (both orders), unhealthy release and automatic rollback, previous version checked with `curl` and `git`, manual rollback and pin, pause and resume, sudoers file with `visudo -c`, the real cron daemon running `/bin/sh run.sh auto`, edit with a stale revision. |
| `wsl-row7.sh` | 7 | A real `sshd` on port 18222 with a test key. The script goes in on stdin as `sh -c 'sh -s'`, as the app does it; the client or the server side of the session is killed during clone, credential upload, deploy, output, activation and a variable change; checks for a false success, status after reconnecting, and that a new deploy can lock. |
| `ep-git-https.py` | | The local Git server used by rows 1, 2, 4/5 and 7. |
| `wsl-lib.sh` | | Helpers (`check`, `eq`, `ep_remote`, repositories, cleanup). |

Limits of the local credential flow: `gitprovider::cred_line` always writes `github.com`, so the test writes the same
line for the loopback fixture on port 18443; `check_repo`/`check_spec` are applied to the specs (the emitter runs `check_spec`), but the
Tauri commands themselves (`deploy_save`, `run_mode`, ...) are not: their guards and the `su` wrappers are built by the
same functions, and the few inline lines of those commands (the `deploy_save` revision guard, the `deploy_pause` write)
are repeated in the scripts or checked against the source by the emitter.

### Other distributions

`EP_WSL_DISTRO=<name>` runs the rows in another WSL distribution. Rows 1, 2, 4/5, 7 and 9 were run on AlmaLinux 10 (a
RHEL-family system: `dnf`, `crond`, group `wheel`, no Debian `ssl-cert` package) and pass there: 76, 96, 84, 56 and 57
checks. Row 10 (the free address) and row 11 (certbot against Pebble) expect Debian's Apache layout and were not run.
What the distribution needs before the rows will run: git, node, npm, pm2 (`npm install -g pm2`), cronie, sudo, openssh-server
(run `ssh-keygen -A` once), bind-utils, openssl and a test certificate with a DNS name at
`/etc/ssl/certs/ssl-cert-snakeoil.pem` and `/etc/ssl/private/ssl-cert-snakeoil.key` (or set `EP_TLS_CERT` and `EP_TLS_KEY`).
All of these share one kernel with every other WSL distribution, so none of this checks SELinux.

## Row 10: the free address against real web servers, DNS and sshd

`scripts/acceptance/wsl-all.sh row10` (not a row of the table). A website with no domain gets `<site>.<a-b-c-d>.sslip.io`,
plain HTTP, private by default (`allow <ip>; deny all;` for nginx, `Require ip <ip>` for Apache, plus `X-Robots-Tag`).
The nginx and Apache files, the save scripts (checked and rolled back by the server's own test) and the address probe are
written by the app's own Rust functions (`free_address_live::emit_row10_fixtures`), never retyped. `wsl-row10.sh` then
starts PRIVATE instances (nginx `-p/-c`, Apache `-f/-d`, ports 39000+, a recording upstream on 39080, three sshd on
39022-39024; the system services are not touched) and makes real requests with `curl --interface`, using every
127.0.0.0/8 address as a distinct source address. Afterwards `verify_row10_results` runs the app's own `parse_probe`,
`client_ip`, `pick_address` and `client_to_show` over what the real sshd printed.

It proves, on one Ubuntu machine:

- the free names resolve through the real public resolver (`getent`, `dig`, and `dig @8.8.8.8` when reachable);
- private default: the allowed source gets 200 with `X-Robots-Tag`, another source gets 403 with the same header and no
  site content, also for missing paths and dotfiles; "anyone" removes the block; "allow my IP" moves it; a file the
  server refuses is rolled back byte for byte; an unknown `Host` does not reach the site when another site is the
  default (and is still refused by IP when the site is the only one);
- IPv6: `::1` allowed and refused, and a second IPv6 source refused (an extra `fd00::2` on `lo`);
- reverse proxy: a refused source never reaches the upstream (its hit log stays unchanged);
- `$SSH_CLIENT` in a non-interactive `sh -c` over a real sshd names the real source address (loopback, private,
  public-looking, IPv6), without a `::ffff:` form; through `ssh -J` it names the bastion, the parser alone would take that
  for the user, and `site_address` discards it because the connection goes through a jump host;
- the server-address script on this machine's real `ip -4 -o addr show scope global` output, and the private-address result.

It does NOT prove:

- a real second network: every "different" client is another address of the same machine, with no router, NAT or
  firewall between it and the server, so "refused from another network" is shown only as "refused from another source
  address";
- a public IP: this machine has only private addresses (WSL NAT), so a public sslip.io name that reaches a real server
  over the internet, and the "public address found" branch against a live machine, are not exercised (the branch is
  unit-tested with made-up addresses);
- a cloud or host firewall (port 80 open or closed from outside);
- sslip.io availability or its behaviour for a given name, and that other sites on a shared name can set cookies;
- a client behind NAT or a proxy: the web server sees the address that arrives, which can be a carrier-grade NAT or load
  balancer address rather than the one `$SSH_CLIENT` printed (SSH and HTTP can leave by different routes, or by different
  address families);
- port 80 itself, the system nginx/Apache services, or Red Hat family layouts (private instances on high ports).
