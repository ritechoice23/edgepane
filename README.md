# EdgePane

**Manage Linux servers over SSH in a desktop workspace.**

Connect to a server and use it like a desktop: windows for Files, Terminal, Services, a Software store, Websites, Server Settings, Scheduled Tasks, Software Update, Firewall, Users & Groups, Certificates, Database and a System Monitor. Built with Tauri 2 (Rust) and React.

> **Status: v0.1 public preview.** Expect rough edges and test on a non-production server first.

## Where it runs

| | Supported |
|---|---|
| **Computer running EdgePane** | Windows 10/11 x64 (the tested target). macOS and Linux builds are not yet tested or published. |
| **Servers it manages** | Linux over SSH with `systemd` and GNU userland. Tested paths: Ubuntu/Debian (`apt`, UFW) and Fedora/RHEL family (`dnf`, firewalld). |

## Quick start

1. Install EdgePane (installer from the Releases page, once published) or build it yourself (below).
2. **Add a server:** host, port, user, and a password or SSH key.
3. **Verify the fingerprint.** The first time you connect, EdgePane shows the server's host-key fingerprint. Compare it with the one on the server (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub`) before choosing *Trust and connect*. It is pinned from then on, and a changed key is refused.
4. Open an app: tail logs in **Logs**, edit a config in **Files** or **Server Settings** (validated before it is applied), manage the **Firewall**.

Apps that change the server show what will change first. Without root or a sudo password the apps open read-only.

## Security and privacy

- **Host keys** are pinned on first use (`known_hosts.json` in the data folder). A changed key blocks the connection and explains why.
- **Saved logins are opt-in.** The "Save the login" box is off by default. If you tick it, the password, key passphrase, sudo password or private key is stored in an encrypted vault (`vault.edgevault` in the data folder): Argon2id key derivation from a master password you choose, XChaCha20-Poly1305 encryption, a recovery key shown once. Nothing is stored unless you opt in. "Remember on this computer" (also off by default) additionally keeps the vault key in the Windows Credential Manager so the app can unlock itself on that PC; "Forget this computer" removes it. The vault locks after the idle time set in Preferences.
- **Commands** run over plain SSH exec (no SFTP). Every value placed in a remote shell command is single-quoted, passwords are sent on stdin and never on a command line, and file edits are written atomically (temporary file then move) so a dropped connection cannot leave a half-written config.
- **Data folder** (default `%USERPROFILE%\EdgePane`, changeable in Preferences): saved servers (no secrets), the vault, host keys, an audit log of every action taken through EdgePane, previous versions of config files you edited, and metric history. Passwords are only ever written inside the vault.
- **Agents (optional, off by default).** A local MCP endpoint on `127.0.0.1` for AI assistants. It needs a bearer token, refuses browser requests, and in the default `read` level can only inspect. Higher levels require approval in the app for changes. Every call is logged.
- **Firewall safeguards.** Turning UFW or firewalld on, or setting incoming to deny/reject, first allows the SSH port you are connected on. Removing, editing or blocking a rule that covers your SSH port asks for confirmation, and you can still choose to proceed. Rules are cross-checked against listening ports, and UFW rules are re-verified by number before deletion so a stale list cannot remove the wrong rule.
- **Users & Groups.** Password changes use stdin; sudoers edits are validated with `visudo`; the signed-in account cannot be disabled, deleted or stripped of admin from here.

Report vulnerabilities privately; see [SECURITY.md](SECURITY.md).

## Build from source

Prerequisites: Node `^20.19 || >=22.12`, the stable Rust toolchain (verified with 1.95), and on Windows the WebView2 runtime and MSVC build tools.

```powershell
npm ci
npx tauri dev      # desktop app with hot reload
npm run build      # frontend only
npx tauri build    # installer
```

## Test

```powershell
npm run typecheck
npm test                   # all frontend unit tests
cd src-tauri; cargo test   # parsers, config, firewall, users, vault, agent, SSH helpers
```

See [CONTRIBUTING.md](CONTRIBUTING.md).

## Layout

- `src-tauri/src/ssh.rs` SSH connection, sudo, host-key pinning, shells, streaming jobs, atomic writes
- `src-tauri/src/commands.rs` files, services, monitor, software catalog
- `src-tauri/src/manage.rs` websites (Nginx / Apache) and structured config editing
- `src-tauri/src/admin.rs` power, cron, updates, repositories
- `src-tauri/src/security.rs` firewall (UFW / firewalld, Fail2ban), users, groups, SSH keys, sign-in activity, file permissions
- `src-tauri/src/vault.rs` encrypted credential vault; `agent.rs` local agent interface
- `src/os/` window manager, top bar, Spotlight, Mission Control
- `src/views/` the apps; `src/styles/tokens.css` is the dark/light design system

## License

[MIT](LICENSE)
