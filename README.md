# EdgePane

**A desktop for your Linux servers.**

[![Downloads](https://img.shields.io/github/downloads/ritechoice23/edgepane/total?style=for-the-badge&logo=github&label=downloads&color=0a66d8)](https://github.com/ritechoice23/edgepane/releases)
[![Latest release](https://img.shields.io/github/v/release/ritechoice23/edgepane?style=for-the-badge&label=release&color=0f766e)](https://github.com/ritechoice23/edgepane/releases/latest)

Manage your Linux servers from a desktop app. No terminal needed, whether the server is brand new or has been running for years. Everyday management needs no agent or control panel on the server. Only automatic deployments add a small, removable runner.

![EdgePane's System Monitor showing per-core CPU, memory and a live process list for a server, next to the app icons for Files, Firewall, Terminal, Websites and more](docs/assets/05-system-monitor.png)

Connect over SSH and use the server like a desktop: Files, Logs, Terminal, Services, Software, Websites, Firewall, Certificates, Database, Docker, Kubernetes, Node apps (PM2), Backups and more, with actions on several servers at once.

## Download

EdgePane is a public preview for Windows, macOS, and Linux. Test on a non-production server first.

| Platform | Download |
|---|---|
| Windows 10 and 11 (x64) | [↗](https://github.com/ritechoice23/edgepane/releases/latest/download/EdgePane-windows-x64.exe) **Installer (.exe)** |
| macOS (Apple silicon and Intel) | [↗](https://github.com/ritechoice23/edgepane/releases/latest/download/EdgePane-macos-universal.dmg) **Disk image (.dmg)** |
| Linux (x64) | [↗](https://github.com/ritechoice23/edgepane/releases/latest/download/EdgePane-linux-x64.AppImage) **AppImage** · [↗](https://github.com/ritechoice23/edgepane/releases/latest/download/EdgePane-linux-x64.deb) **.deb** · [↗](https://github.com/ritechoice23/edgepane/releases/latest/download/EdgePane-linux-x64.rpm) **.rpm** |

[↗](https://github.com/ritechoice23/edgepane/releases/latest) **Latest release and notes**

## Documentation

- [Getting started](docs/getting-started.md): supported systems, first connection, apps
- [AI agents](docs/ai-agents.md): setup, access levels, protections
- [Security and privacy](docs/security.md): what is stored, where, and how it is protected
- [Contributing](CONTRIBUTING.md) and [security reports](SECURITY.md)

## Build from source

EdgePane is built with Tauri 2 (Rust) and React. Prerequisites: Node `>=22.18` (the tests run TypeScript directly), the stable Rust toolchain (verified with 1.95), and on Windows the WebView2 runtime and MSVC build tools.

```powershell
npm ci
npx tauri dev      # desktop app with hot reload
npm run build      # frontend only
npx tauri build    # local test installer (official releases are built by GitHub Actions)
```

## License

[MIT](LICENSE)
