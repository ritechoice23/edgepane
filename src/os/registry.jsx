import Files from "../views/Files.jsx";
import Terminal from "../views/Terminal.jsx";
import Services from "../views/Services.jsx";
import Apps from "../views/Apps.jsx";
import Monitor from "../views/Monitor.jsx";
import Editor from "../views/Editor.jsx";
import Sites from "../views/Sites.jsx";
import Settings from "../views/Settings.jsx";
import Cron from "../views/Cron.jsx";
import Updates from "../views/Updates.jsx";
import Shortcuts from "../views/Shortcuts.jsx";
import Firewall from "../views/Firewall.jsx";
import Users from "../views/Users.jsx";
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
  shortcuts: { title: "Keyboard Shortcuts", icon: "keyboard", color: ["#818cf8", "#4f46e5"], w: 640, h: 600, Component: Shortcuts, desktop: true, single: true },
  editor: { title: "Text Editor", icon: "editor", color: ["#f472b6", "#d02f87"], w: 760, h: 520, Component: Editor },
};

export const PINNED = ["files", "terminal", "websites", "services", "firewall", "users", "software", "updates", "cron", "monitor", "settings"];

export function AppIcon({ app, size = 52, glyph }) {
  const a = APPS[app];
  return (
    <div className="app-icon" style={{ width: size, height: size, background: `linear-gradient(145deg, ${a.color[0]}, ${a.color[1]})` }}>
      <UiIcon name={glyph || a.icon} size={size * 0.52} stroke={1.6} />
    </div>
  );
}
