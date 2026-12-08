# EdgePane

**A workspace for the machines you run.**

Connect to any Linux server over SSH and use it like a desktop: windows, a Files app, Terminal, Services, Software store, Websites, Server Settings, Scheduled Tasks, Software Update, a Firewall, Users & Groups and a System Monitor. Built with Tauri 2 (Rust) and React.

Everything runs through plain SSH commands (no SFTP), so any action can use `sudo`. Passwords are never stored; host keys are pinned on first use.

## Run

```powershell
npm install
npx tauri dev      # desktop app with hot reload
npm run build      # frontend only
```

Requires Node 20+ and the Rust toolchain (plus WebView2 on Windows).

## Test

```powershell
node src/views/cron.test.mjs      # crontab parsing and schedule descriptions
node src/views/firewall.test.mjs  # port matching, rule exposure, validation
node src/views/perms.test.mjs     # chmod bits and plain-language descriptions
node src/lib/dbutil.test.mjs      # database explorer: quoting, exporters, error codes
cd src-tauri; cargo test          # config, site, repository, firewall and user parsers
```

## Layout

- `src-tauri/src/ssh.rs` SSH connection, sudo, host-key pinning, shells, streaming jobs
- `src-tauri/src/commands.rs` files, services, monitor, software catalog
- `src-tauri/src/manage.rs` websites (Nginx / Apache) and structured config editing
- `src-tauri/src/admin.rs` power, cron, updates, repositories
- `src-tauri/src/security.rs` firewall (UFW / firewalld, Fail2ban), users, groups, SSH keys, sign-in activity, file permissions
- `src/os/` window manager, top bar, Spotlight, Mission Control
- `src/views/` the apps; `src/styles/tokens.css` is the dark/light design system

## Firewall and users

- **Firewall** manages UFW or firewalld (whichever the server runs; it can install one). Rules are plain-language, ports are cross-checked against what is actually listening, and turning the firewall on or setting incoming to deny always allows the server's SSH port first so the connection is never cut. UFW rules are deleted by re-verifying the numbered line first, so a stale list cannot remove the wrong rule.
- **Users & Groups** creates, disables and deletes accounts, sets passwords (sent over stdin, never on a command line), toggles administrator and passwordless sudo (validated with `visudo`), edits groups and `authorized_keys`, and shows sign-ins and failed attempts with a one-click block. The signed-in account cannot be disabled, deleted or stripped of admin rights from here.
- **Files → Permissions…** edits owner, group and read/write/run per class, with plain-language summaries.

These need root or a sudo password; without sudo the apps open read-only.
