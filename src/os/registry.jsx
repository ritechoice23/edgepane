import { lazy } from "react";

// Every view is its own chunk. Keep the loaders so they can be warmed in the
// background right after the desktop appears, making windows open instantly.
const loaders = {
  Files: () => import("../views/Files.jsx"),
  Terminal: () => import("../views/Terminal.jsx"),
  Services: () => import("../views/Services.jsx"),
  Apps: () => import("../views/Apps.jsx"),
  Monitor: () => import("../views/Monitor.jsx"),
  Editor: () => import("../views/Editor.jsx"),
  Sites: () => import("../views/Sites.jsx"),
  Settings: () => import("../views/Settings.jsx"),
  Cron: () => import("../views/Cron.jsx"),
  Updates: () => import("../views/Updates.jsx"),
  Firewall: () => import("../views/Firewall.jsx"),
  Certificates: () => import("../views/Certificates.jsx"),
  Users: () => import("../views/Users.jsx"),
  Overview: () => import("../views/Overview.jsx"),
  Activity: () => import("../views/Activity.jsx"),
  Logs: () => import("../views/Logs.jsx"),
  Security: () => import("../views/Security.jsx"),
  Database: () => import("../views/Database.jsx"),
};
const L = (k) => lazy(loaders[k]);
const Files = L("Files");
const Terminal = L("Terminal");
const Services = L("Services");
const Apps = L("Apps");
const Monitor = L("Monitor");
const Editor = L("Editor");
const Sites = L("Sites");
const Settings = L("Settings");
const Cron = L("Cron");
const Updates = L("Updates");
const Firewall = L("Firewall");
const Certificates = L("Certificates");
const Users = L("Users");
const Overview = L("Overview");
const Activity = L("Activity");
const Logs = L("Logs");
const Security = L("Security");
const Database = L("Database");

export function preloadApps() {
  const queue = Object.values(loaders);
  const idle = window.requestIdleCallback || ((f) => setTimeout(f, 50));
  const next = () => {
    const load = queue.shift();
    if (!load) return;
    load().catch(() => {}).finally(() => idle(next));
  };
  idle(next);
}
import { UiIcon } from "../components/Icons.jsx";

// Every app the "OS" can launch. `single` apps reuse their one window.
export const APPS = {
  files: { title: "Files", icon: "files", color: ["#4aa3ff", "#2f6df0"], w: 860, h: 540, Component: Files, desktop: true },
  terminal: { title: "Terminal", icon: "terminal", color: ["#3b4252", "#12151c"], w: 780, h: 480, Component: Terminal, desktop: true },
  websites: { title: "Websites", icon: "websites", color: ["#2dd4bf", "#0e8f87"], w: 900, h: 580, Component: Sites, desktop: true, single: true },
  settings: { title: "Server Settings", icon: "settings", color: ["#94a3b8", "#4b5563"], w: 920, h: 600, Component: Settings, desktop: true, single: true },
  cron: { title: "Scheduled Tasks", icon: "clock", color: ["#fb923c", "#c2410c"], w: 860, h: 560, Component: Cron, desktop: true, single: true },
  updates: { title: "Package Updates", icon: "update", color: ["#818cf8", "#4f46e5"], w: 860, h: 580, Component: Updates, desktop: true, single: true },
  services: { title: "Services", icon: "services", color: ["#a78bfa", "#6d4ae0"], w: 820, h: 540, Component: Services, desktop: true, single: true },
  firewall: { title: "Firewall", icon: "firewall", color: ["#fb7185", "#be123c"], w: 940, h: 620, Component: Firewall, desktop: true, single: true },
  certificates: { title: "SSL Certificates", icon: "lock", color: ["#4ade80", "#15803d"], w: 940, h: 620, Component: Certificates, desktop: true, single: true },
  users: { title: "Users & Groups", icon: "users", color: ["#22d3ee", "#0e7490"], w: 1000, h: 660, Component: Users, desktop: true, single: true },
  software: { title: "Packages", icon: "software", color: ["#34d399", "#10a36f"], w: 920, h: 600, Component: Apps, desktop: true, single: true },
  monitor: { title: "System Monitor", icon: "monitor", color: ["#fbbf24", "#e07b10"], w: 1000, h: 640, Component: Monitor, desktop: true, single: true },
  overview: { title: "Overview", icon: "overview", color: ["#38bdf8", "#0369a1"], w: 1040, h: 680, Component: Overview, desktop: true, single: true },
  activity: { title: "Activity", icon: "history", color: ["#c084fc", "#7e22ce"], w: 980, h: 640, Component: Activity, desktop: true, single: true },
  logs: { title: "Logs", icon: "logs", color: ["#a8a29e", "#57534e"], w: 960, h: 600, Component: Logs, desktop: true, single: true },
  security: { title: "Security", icon: "shield", color: ["#f472b6", "#be185d"], w: 900, h: 620, Component: Security, desktop: true, single: true },
  database: { title: "Databases", icon: "db", color: ["#e879f9", "#a21caf"], w: 1120, h: 700, Component: Database, desktop: true, single: true },
  editor: { title: "Text Editor", icon: "editor", color: ["#84cc16", "#4d7c0f"], w: 760, h: 520, Component: Editor },
};

export const PINNED = ["files", "terminal", "overview", "websites", "services", "firewall", "certificates", "users", "software", "database", "updates", "cron", "monitor", "activity", "logs", "security", "settings"];

export function AppIcon({ app, size = 52, glyph }) {
  const a = APPS[app];
  return (
    <div className="app-icon" style={{ width: size, height: size, background: `linear-gradient(145deg, ${a.color[0]}, ${a.color[1]})` }}>
      <UiIcon name={glyph || a.icon} size={size * 0.52} stroke={1.6} />
    </div>
  );
}
