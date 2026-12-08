import { lazy } from "react";
const Files = lazy(() => import("../views/Files.jsx"));
const Terminal = lazy(() => import("../views/Terminal.jsx"));
const Services = lazy(() => import("../views/Services.jsx"));
const Apps = lazy(() => import("../views/Apps.jsx"));
const Monitor = lazy(() => import("../views/Monitor.jsx"));
const Editor = lazy(() => import("../views/Editor.jsx"));
const Sites = lazy(() => import("../views/Sites.jsx"));
const Settings = lazy(() => import("../views/Settings.jsx"));
const Cron = lazy(() => import("../views/Cron.jsx"));
const Updates = lazy(() => import("../views/Updates.jsx"));
const Shortcuts = lazy(() => import("../views/Shortcuts.jsx"));
const Firewall = lazy(() => import("../views/Firewall.jsx"));
const Users = lazy(() => import("../views/Users.jsx"));
const Overview = lazy(() => import("../views/Overview.jsx"));
const Activity = lazy(() => import("../views/Activity.jsx"));
const Logs = lazy(() => import("../views/Logs.jsx"));
const Security = lazy(() => import("../views/Security.jsx"));
const Preferences = lazy(() => import("../views/Preferences.jsx"));
const Agents = lazy(() => import("../views/Agents.jsx"));
import { UiIcon } from "../components/Icons.jsx";

// Every app the "OS" can launch. `single` apps reuse their one window.
export const APPS = {
  files: { title: "Files", icon: "files", color: ["#4aa3ff", "#2f6df0"], w: 860, h: 540, Component: Files, desktop: true },
  terminal: { title: "Terminal", icon: "terminal", color: ["#3b4252", "#12151c"], w: 780, h: 480, Component: Terminal, desktop: true },
  websites: { title: "Websites", icon: "websites", color: ["#2dd4bf", "#0e8f87"], w: 900, h: 580, Component: Sites, desktop: true, single: true },
  settings: { title: "Server Settings", icon: "settings", color: ["#94a3b8", "#4b5563"], w: 920, h: 600, Component: Settings, desktop: true, single: true },
  cron: { title: "Scheduled Tasks", icon: "clock", color: ["#fb923c", "#c2410c"], w: 860, h: 560, Component: Cron, desktop: true, single: true },
  updates: { title: "Software Update", icon: "update", color: ["#60a5fa", "#2563eb"], w: 860, h: 580, Component: Updates, desktop: true, single: true },
  services: { title: "Services", icon: "services", color: ["#a78bfa", "#6d4ae0"], w: 820, h: 540, Component: Services, desktop: true, single: true },
  firewall: { title: "Firewall", icon: "firewall", color: ["#fb7185", "#be123c"], w: 940, h: 620, Component: Firewall, desktop: true, single: true },
  users: { title: "Users & Groups", icon: "users", color: ["#22d3ee", "#0e7490"], w: 1000, h: 660, Component: Users, desktop: true, single: true },
  software: { title: "Software", icon: "software", color: ["#34d399", "#10a36f"], w: 920, h: 600, Component: Apps, desktop: true, single: true },
  monitor: { title: "System Monitor", icon: "monitor", color: ["#fbbf24", "#e07b10"], w: 1000, h: 640, Component: Monitor, desktop: true, single: true },
  overview: { title: "Overview", icon: "overview", color: ["#38bdf8", "#0369a1"], w: 1040, h: 680, Component: Overview, desktop: true, single: true },
  activity: { title: "Activity", icon: "history", color: ["#c084fc", "#7e22ce"], w: 980, h: 640, Component: Activity, desktop: true, single: true },
  logs: { title: "Logs", icon: "logs", color: ["#f59e0b", "#b45309"], w: 960, h: 600, Component: Logs, desktop: true, single: true },
  security: { title: "Security", icon: "shield", color: ["#f472b6", "#be185d"], w: 900, h: 620, Component: Security, desktop: true, single: true },
  preferences: { title: "Preferences", icon: "config", color: ["#94a3b8", "#334155"], w: 640, h: 640, Component: Preferences, desktop: true, single: true },
  agents: { title: "Agents", icon: "agent", color: ["#e879f9", "#a21caf"], w: 720, h: 660, Component: Agents, desktop: true, single: true },
  shortcuts: { title: "Keyboard Shortcuts", icon: "keyboard", color: ["#818cf8", "#4f46e5"], w: 640, h: 600, Component: Shortcuts, desktop: true, single: true },
  editor: { title: "Text Editor", icon: "editor", color: ["#f472b6", "#d02f87"], w: 760, h: 520, Component: Editor },
};

export const PINNED = ["files", "terminal", "overview", "websites", "services", "firewall", "users", "software", "updates", "cron", "monitor", "activity", "logs", "security", "agents", "settings", "preferences"];

export function AppIcon({ app, size = 52, glyph }) {
  const a = APPS[app];
  return (
    <div className="app-icon" style={{ width: size, height: size, background: `linear-gradient(145deg, ${a.color[0]}, ${a.color[1]})` }}>
      <UiIcon name={glyph || a.icon} size={size * 0.52} stroke={1.6} />
    </div>
  );
}
