export const SITE_URL = (process.env.NEXT_PUBLIC_SITE_URL ?? "https://edgepane.zionstack.com").replace(/\/$/, "");
export const SITE_NAME = "EdgePane";
export const VERSION = "0.3.0";
export const REPO = "https://github.com/ritechoice23/edgepane";
export const DOWNLOAD_URL = `${REPO}/releases/download/v${VERSION}/EdgePane_${VERSION}_x64-setup.exe`;
export const AUTHOR = "RTI Ritechoice Technology and Innovation";
export const AUTHOR_URL = "https://x.com/riteChoice23";

export const TITLE = "EdgePane: Server management for you and your AI agent";
export const DESCRIPTION =
  "Manage Linux servers from a Windows desktop app over SSH. Files, logs, terminal, services, firewall, databases, Docker and Kubernetes, with nothing installed on the server and AI agents only when you allow them.";

export const NAV = [
  { href: "#apps", label: "Apps" },
  { href: "#fleet", label: "Fleet" },
  { href: "#agents", label: "AI agents" },
  { href: "#security", label: "Security" },
  { href: "#faq", label: "FAQ" },
];

export const APPS: { name: string; blurb: string; color: string }[] = [
  { name: "Files", blurb: "Browse and edit, with history", color: "#3b8bff" },
  { name: "Logs", blurb: "Tail and search live", color: "#34c78a" },
  { name: "Terminal", blurb: "Full shell when you want one", color: "#8f8f9a" },
  { name: "Services", blurb: "Start, stop, keep running", color: "#a672ff" },
  { name: "Software", blurb: "Packages and updates", color: "#3ec9a7" },
  { name: "Websites", blurb: "Sites, HTTPS, configs", color: "#2fbf8a" },
  { name: "Server Settings", blurb: "Validated before applied", color: "#7e7e8a" },
  { name: "Scheduled Tasks", blurb: "Cron without the syntax", color: "#ff8a3d" },
  { name: "Firewall", blurb: "Lockout protection built in", color: "#ff5b6e" },
  { name: "Users & Groups", blurb: "Accounts and sudo", color: "#37b6d9" },
  { name: "Certificates", blurb: "Issue and renew SSL", color: "#3ec97a" },
  { name: "Database", blurb: "MySQL, MariaDB, PostgreSQL", color: "#c76bff" },
  { name: "Docker", blurb: "Containers and images", color: "#3b8bff" },
  { name: "Kubernetes", blurb: "Clusters at a glance", color: "#5b7cff" },
  { name: "Backups", blurb: "Scheduled, with retention", color: "#2fbf8a" },
  { name: "Tunnels", blurb: "Saved port forwards", color: "#4d9bff" },
  { name: "System Monitor", blurb: "Every core, live", color: "#ffb020" },
];

export const FAQS: { q: string; a: string }[] = [
  { q: "Do I need to install anything on my server?", a: "No. EdgePane connects over standard SSH and runs ordinary commands. There is no agent or control panel, and nothing stays behind." },
  { q: "Is it free?", a: "Yes. EdgePane is open source under the MIT license, with no account and no telemetry." },
  { q: "Does it work on macOS or Linux?", a: "Not yet. Windows 10 and 11 on x64 is the tested target; other platforms are not published." },
  { q: "Which servers does it manage?", a: "Linux servers with systemd and GNU userland. Ubuntu and Debian (apt, UFW) and the Fedora and RHEL family (dnf, firewalld) are the tested paths." },
  { q: "Where are my passwords stored?", a: "Only if you tick \"Save the login\", and then inside an encrypted vault protected by a master password you choose. Nothing is saved by default." },
  { q: "Can an AI agent break my server?", a: "Agents are off by default and start at Look only. Even at the most trusting level, shell commands ask first, secrets are unreadable, and every action is logged." },
  { q: "How do updates work?", a: "New versions download in the background, are signed and verified, and install when you quit or choose Restart now." },
];
