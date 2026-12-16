# Contributing

## Set up

Prerequisites: Node `>=22.18` (the tests run TypeScript directly; CI uses 24), the stable Rust toolchain (verified with 1.95), and per platform:

- **Windows**: the [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/) and the MSVC build tools.
- **macOS**: the Xcode command line tools (`xcode-select --install`).
- **Linux** (Debian / Ubuntu): `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libdbus-1-dev pkg-config patchelf`.

Releases are built for all three by `.github/workflows/release.yml`; see [in-app updates](docs/in-app-updates.md).

```powershell
npm ci
npx tauri dev
```

## Check before opening a pull request

```powershell
npm run typecheck
npm test
npm run build
cd src-tauri; cargo test
```

CI runs the same commands.

## Layout

- `src-tauri/src/ssh.rs` SSH connection, sudo, host-key pinning, shells, streaming jobs, atomic writes
- `src-tauri/src/commands/` session and monitor, files, services, software catalog, saved profiles
- `src-tauri/src/manage/` websites (Nginx / Apache) and structured config editing
- `src-tauri/src/admin.rs` power, cron, updates, repositories
- `src-tauri/src/security/` firewall (UFW / firewalld, Fail2ban), users, groups, SSH keys, sign-in activity, file permissions (one file each)
- Larger backend modules are directories (`db/`, `dbrepl/`, `docker/`, `observe/`, `manage/`, `pm2/`); `mod.rs` holds the shared types and helpers and re-exports each part, so callers keep using `db::...` paths
- `src-tauri/src/vault.rs` encrypted credential vault; `agent.rs` local agent interface
- `src/os/` window manager, top bar, Spotlight, Mission Control
- `src/views/` the apps; `src/styles/tokens.css` is the dark/light design system

## Guidelines

- Keep a change focused; do not mix refactors with behaviour changes.
- Anything that changes a server (writes a file, runs `sudo`, edits users or the firewall) must show the person what will change first and fail safely. Quote every value interpolated into a remote shell command with `sq()`.
- Parsers and decision logic get unit tests (see the existing `*.test.ts` files and `#[cfg(test)]` modules in `src-tauri/src`).
- Never log or persist passwords, passphrases or keys outside the vault.
- Commit messages: one short imperative summary ("Add X", "Fix Y"), no "WIP" or "Checkpoint" commits on `main`.

## Reporting security issues

Use the private route in [SECURITY.md](SECURITY.md), not a public issue.
