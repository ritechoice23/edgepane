export const SITE_URL = (process.env.NEXT_PUBLIC_SITE_URL ?? "https://edgepane.zionstack.com").replace(/\/$/, "");
export const SITE_NAME = "EdgePane";
export const VERSION = "0.10.0";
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

export const TITLE = "EdgePane: Remote computing, simplified";
export const DESCRIPTION =
  "A desktop for your Linux servers. Manage files, logs, websites, databases, Docker and Kubernetes over SSH, with changes validated first and every edit recoverable.";

export const NAV = [
  { href: "/#task", label: "How it works" },
  { href: "/#apps", label: "Apps" },
  { href: "/#servers", label: "Servers" },
  { href: "/#agents", label: "AI agents" },
  { href: "/#yours", label: "Yours to keep" },
  { href: "/#faq", label: "FAQ" },
  { href: "/blog", label: "Blog" },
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
  { q: "Who is it for?", a: "Anyone responsible for a Linux server who would rather not live in a terminal: developers, agencies, small teams and people who run a site for a client or a school. It is a public preview, so start with a non-production server." },
  { q: "Do I need to know Linux?", a: "Not to look around. Files, logs, services, sites and backups each have an app with plain actions, and changes are validated and recoverable. Knowing what you want done helps; remembering the commands does not." },
  { q: "What does EdgePane put on my server?", a: "Nothing, for everyday management. EdgePane connects over SSH and runs ordinary commands, with no agent or control panel. If you turn on automatic deployments for a site, it adds a small folder in /var/lib/edgepane/deploy/, a service and a cron job for that site. Remove deploy setup deletes them and leaves your code and website alone." },
  { q: "Is it free?", a: "Yes. EdgePane is open source under the MIT license, and there is no account to create." },
  { q: "Which desktop platforms does EdgePane run on?", a: "EdgePane is available for Windows 10 and 11 (x64), macOS (Apple silicon and Intel), and Linux (x64)." },
  { q: "Which servers can it manage?", a: "Linux servers with systemd and GNU userland, over SSH. The tested paths are Ubuntu and Debian (apt, UFW) and the Fedora and RHEL family (dnf, firewalld)." },
  { q: "Where are my passwords stored?", a: "Only if you tick \"Save the login\", and then in an encrypted vault protected by a master password you choose. Nothing is saved by default." },
  { q: "What can an AI agent do on my servers?", a: "Nothing until you turn agents on. They start at Look only, which cannot change anything. At every level, running a shell command asks first, private keys, /etc/shadow and .env files cannot be read, and every action is logged." },
  { q: "How do updates work?", a: "EdgePane finds new versions automatically and downloads them in the background. Every update is signed and verified, and installs when you quit or choose Restart now." },
  { q: "Is it ready for production servers?", a: "EdgePane is a public preview. Expect rough edges and test it on a non-production server first." },
];

export const PAINS: { h: string; p: string }[] = [
  { h: "Five tools for one server", p: "A terminal, the provider dashboard, an FTP client, a database tool and a pile of notes. EdgePane puts files, logs, services, sites and databases in one window, one server at a time or all of them together." },
  { h: "One bad edit from a bad day", p: "Config changes are validated before they apply. Every edit keeps the previous version, and firewall changes that could lock you out ask first." },
  { h: "The connection dropped mid-save", p: "Files are written atomically, so a lost connection cannot leave a half-written config. Dropped connections reconnect by themselves." },
];

export const TASK: { h: string; p: string }[] = [
  { h: "Open the site", p: "Pick it from the Websites list. Its type, ports and HTTPS status are on one card." },
  { h: "Read the logs", p: "Open the site's logs and the service journal without opening a terminal." },
  { h: "Edit the config", p: "Change it in the editor. The previous version is kept automatically." },
  { h: "Validate and reload", p: "The config is checked before it is applied, so a typo is caught instead of taking the site down." },
  { h: "Go back if needed", p: "Restore the previous version. The current one is saved first, so even a restore can be undone." },
];

export const APP_GROUPS: { h: string; apps: string[] }[] = [
  { h: "Look", apps: ["Overview", "System Monitor", "Logs", "Activity", "Security"] },
  { h: "Change", apps: ["Files", "Terminal", "Services", "Packages", "Package Updates", "Server Settings", "Scheduled Tasks", "Users & Groups"] },
  { h: "Publish", apps: ["Websites", "SSL Certificates", "Databases", "Docker", "Kubernetes", "Tunnels"] },
  { h: "Protect", apps: ["Firewall", "Backups"] },
];

export const OWNERSHIP: [string, string][] = [
  ["Open source, no account", "MIT licensed. Nothing to sign up for, and you can read every line."],
  ["Your data stays on your PC", "Saved servers, the vault, host keys, the audit log and metric history live in a folder on your computer, ~/EdgePane by default."],
  ["Leave any time", "Your servers stay yours and keep running without EdgePane. Remove deploy setup deletes what automatic deployments added, and leaves your code and website alone."],
];

/** Absolute URL for a site path such as "/blog". */
export const abs = (path: string) => `${SITE_URL}${path}`;
