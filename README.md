# Edge Desktop

Connect to any Linux server over SSH and use it like a desktop: windows, a Files app, Terminal, Services, Software store, Websites, Server Settings, Scheduled Tasks, Software Update and a System Monitor. Built with Tauri 2 (Rust) and React.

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
cd src-tauri; cargo test          # config, site and repository parsers
```

## Layout

- `src-tauri/src/ssh.rs` SSH connection, sudo, host-key pinning, shells, streaming jobs
- `src-tauri/src/commands.rs` files, services, monitor, software catalog
- `src-tauri/src/manage.rs` websites (Nginx / Apache) and structured config editing
- `src-tauri/src/admin.rs` power, cron, updates, repositories
- `src/os/` window manager, top bar, Spotlight, Mission Control
- `src/views/` the apps; `src/styles/tokens.css` is the dark/light design system
