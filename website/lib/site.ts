export const SITE_URL = (process.env.NEXT_PUBLIC_SITE_URL ?? "https://edgepane.zionstack.com").replace(/\/$/, "");
export const SITE_NAME = "EdgePane";
export const VERSION = "0.7.0";
export const REPO = "https://github.com/ritechoice23/edgepane";
export const RELEASE_URL = `${REPO}/releases/latest`;
// Version-free names, so these links always serve the newest release. The release workflow publishes them
// (scripts/release-assets.mjs, STABLE_INSTALLERS); only the VERSION above needs a manual bump.
const ASSET_URL = `${REPO}/releases/latest/download`;

export const DOWNLOADS = [
  {
    platform: "Windows",
    architecture: "Windows 10 and 11 · x64",
    files: [{ label: "Installer (.exe)", href: `${ASSET_URL}/EdgePane-windows-x64.exe` }],
  },
  {
    platform: "macOS",
    architecture: "Apple silicon and Intel",
    files: [{ label: "Disk image (.dmg)", href: `${ASSET_URL}/EdgePane-macos-universal.dmg` }],
  },
  {
    platform: "Linux",
    architecture: "x64",
    files: [
      { label: "AppImage", href: `${ASSET_URL}/EdgePane-linux-x64.AppImage` },
      { label: ".deb", href: `${ASSET_URL}/EdgePane-linux-x64.deb` },
      { label: ".rpm", href: `${ASSET_URL}/EdgePane-linux-x64.rpm` },
    ],
  },
];
export const AUTHOR = "RTI Ritechoice Technology and Innovation";
export const AUTHOR_URL = "https://edgepane.zionstack.com";

export const TITLE = "EdgePane: A desktop for your Linux servers";
export const DESCRIPTION =
  "Manage Linux servers from a desktop app over SSH. Files, logs, terminal, firewall, databases, Docker and Kubernetes, with nothing to install on the server.";

export const NAV = [
  { href: "#apps", label: "Apps" },
  { href: "#servers", label: "Servers" },
  { href: "#agents", label: "AI agents" },
  { href: "#security", label: "Security" },
  { href: "#faq", label: "FAQ" },
];

export const APPS: { name: string; blurb: string }[] = [
  { name: "Overview", blurb: "CPU, memory, load, network and storage" },
  { name: "Files", blurb: "Browse and edit files on the server" },
  { name: "Logs", blurb: "Read the server's logs" },
  { name: "Terminal", blurb: "A shell on the server" },
  { name: "Services", blurb: "Start, stop and restart services" },
  { name: "Packages", blurb: "Install and remove software" },
  { name: "Package Updates", blurb: "Update installed packages" },
  { name: "Websites", blurb: "Sites, configs and HTTPS" },
  { name: "Server Settings", blurb: "Settings validated before they apply" },
  { name: "Scheduled Tasks", blurb: "Manage cron jobs" },
  { name: "Firewall", blurb: "Rules, with lockout protection" },
  { name: "Security", blurb: "What is exposed, and who signed in" },
  { name: "Users & Groups", blurb: "Accounts and groups" },
  { name: "SSL Certificates", blurb: "Issue and manage Let's Encrypt certificates" },
  { name: "Databases", blurb: "MySQL, MariaDB and PostgreSQL" },
  { name: "Docker", blurb: "Containers, images, volumes and Compose" },
  { name: "Kubernetes", blurb: "Pods, deployments, services and more" },
  { name: "Backups", blurb: "Scheduled backups of sites and databases" },
  { name: "Tunnels", blurb: "Saved local port forwards" },
  { name: "System Monitor", blurb: "Per-core CPU, memory and processes" },
  { name: "Activity", blurb: "Live progress and what changed" },
];

export const FAQS: { q: string; a: string }[] = [
  { q: "Do I need to install anything on my server?", a: "No. EdgePane connects over SSH and runs ordinary commands. There is no agent or control panel to install on the server." },
  { q: "Is it free?", a: "Yes. EdgePane is open source under the MIT license, and there is no account to create." },
  { q: "Which desktop platforms does EdgePane run on?", a: "EdgePane is available for Windows 10 and 11 (x64), macOS (Apple silicon and Intel), and Linux (x64)." },
  { q: "Which servers can it manage?", a: "Linux servers with systemd and GNU userland, over SSH. The tested paths are Ubuntu and Debian (apt, UFW) and the Fedora and RHEL family (dnf, firewalld)." },
  { q: "Where are my passwords stored?", a: "Only if you tick \"Save the login\", and then in an encrypted vault protected by a master password you choose. Nothing is saved by default." },
  { q: "What can an AI agent do on my servers?", a: "Nothing until you turn agents on. They start at Look only, which cannot change anything. At every level, running a shell command asks first, private keys, /etc/shadow and .env files cannot be read, and every action is logged." },
  { q: "How do updates work?", a: "EdgePane finds new versions automatically and downloads them in the background. Every update is signed and verified, and installs when you quit or choose Restart now." },
  { q: "Is it ready for production servers?", a: "EdgePane is a public preview. Expect rough edges and test it on a non-production server first." },
];
