# EdgePane

**A desktop for your Linux servers.**

Manage your Linux servers from a desktop app. No terminal needed, whether the server is brand new or has been running for years. No agent or control panel to install on the server.

![EdgePane's System Monitor showing per-core CPU, memory and a live process list for a server, next to the app icons for Files, Firewall, Terminal, Websites and more](docs/assets/05-system-monitor.png)

Connect over SSH and use the server like a desktop: Files, Logs, Terminal, Services, Software, Websites, Firewall, Certificates, Database, Docker, Kubernetes, Node apps (PM2), Backups and more, with actions on several servers at once.

> **Status: v0.4 public preview.** Windows x64 is the tested desktop platform. macOS and Linux installers are available for preview. Test on a non-production server first.

[↗](https://github.com/ritechoice23/edgepane/releases/latest) **Download EdgePane**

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
