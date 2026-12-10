# EdgePane

**Server management for you and your AI agent, with you in control.**

Manage your Linux servers from a desktop app. No terminal needed, whether the server is brand new or has been running for years. No agent or control panel to install on the server.

Connect over SSH and use the server like a desktop: Files, Logs, Terminal, Services, Software, Websites, Firewall, Certificates, Database, Docker, Kubernetes, Backups and more, with actions on several servers at once.

![EdgePane showing a server's overview with CPU, memory, load, network and storage, next to the app icons for Files, Firewall, Terminal, Websites and more](docs/assets/02-server-overview.png)

> **Status: v0.3 public preview, Windows only for now.** Expect rough edges and test on a non-production server first.

## Documentation

- [Getting started](docs/getting-started.md): supported systems, first connection, apps
- [AI agents](docs/ai-agents.md): setup, access levels, protections
- [Security and privacy](docs/security.md): what is stored, where, and how it is protected
- [Contributing](CONTRIBUTING.md) and [security reports](SECURITY.md)

## Build from source

EdgePane is built with Tauri 2 (Rust) and React. Prerequisites: Node `^20.19 || >=22.12`, the stable Rust toolchain (verified with 1.95), and on Windows the WebView2 runtime and MSVC build tools.

```powershell
npm ci
npx tauri dev      # desktop app with hot reload
npm run build      # frontend only
npx tauri build    # installer
```

## License

[MIT](LICENSE)
