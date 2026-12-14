import { lazy } from "react";
import type { ComponentType, LazyExoticComponent } from "react";
import type { Session } from "../types/core.ts";
import type { LogQuery } from "../types/security.ts";
import type { UiIconName } from "../components/Icons.tsx";
import type { SnapSide } from "./windowLayout.ts";

/** Every app the desktop can launch. */
export type AppId =
  | "files" | "terminal" | "websites" | "settings" | "cron" | "updates" | "services" | "firewall" | "fail2ban"
  | "certificates" | "users" | "software" | "monitor" | "overview" | "activity" | "logs" | "security"
  | "database" | "editor" | "tunnels" | "backups" | "docker" | "kubernetes" | "pm2" | "deploys";

/** Extra props an app is opened with (a start folder, a log search...). `n` changes on every re-open so a running window notices. */
export interface AppLaunchProps {
  startPath?: string;
  revealName?: string;
  /** a file to open in the editor */
  path?: string;
  /** the folder a terminal starts in */
  cwd?: string;
  /** a command a new terminal types in once its shell is ready */
  cmd?: string;
  query?: Partial<LogQuery>;
  siteId?: string;
  /** a systemd unit to show in Services */
  unit?: string;
  /** a PM2 app to show in Node (PM2) */
  pm2Name?: string;
  /** a user account to show in Users */
  userName?: string;
  logSources?: { file: string; label: string }[];
  /** Config whose successful reload should refresh a paired Logs window. */
  configPath?: string;
  /** open Deployments on one deploy, or on a folder to set one up */
  deploy?: { id?: string; siteId?: string; root?: string; name?: string; port?: number; repo?: string };
  /** open Websites with a new site started: an existing app on this port, for a domain to point at it */
  newSite?: { name?: string; port?: number };
  n?: number;
}

/** A close guard: return false to veto closing the window. */
export type CloseGuard = () => boolean | void;

export type OpenApp = (app: AppId, props?: AppLaunchProps, side?: SnapSide) => void;

/** The props every view component (src/views/*.tsx) receives from its window. */
export interface AppViewProps extends AppLaunchProps {
  winId: string;
  session: Session;
  elevated: boolean;
  /** The explicit account choice. With sudo on, Files and the Editor otherwise use root. */
  runAs?: string | null;
  active: boolean;
  focused: boolean;
  openApp: OpenApp;
  setTitle: (title: string) => void;
  guard: (fn: CloseGuard) => void;
}

export interface AppDef {
  title: string;
  icon: UiIconName;
  color: [string, string];
  w: number;
  h: number;
  Component: LazyExoticComponent<ComponentType<AppViewProps>>;
  desktop?: boolean;
  /** Reuse the one window instead of opening another. */
  single?: boolean;
}

/** One open window on the desktop. */
export interface WinState {
  id: string;
  app: AppId;
  props: AppLaunchProps;
  title: string;
  x: number;
  y: number;
  w: number;
  h: number;
  z: number;
  min: boolean;
  max: boolean;
  snap?: SnapSide;
  closing?: boolean;
}

/** What a notification's button asks the app shell to do. */
export interface NotifAction {
  label?: string;
  page?: string;
  conn?: string;
  app?: string;
}

type ViewModule = { default: ComponentType<AppViewProps> };

// Every view is its own chunk. Keep the loaders so they can be warmed in the
// background right after the desktop appears, making windows open instantly.
const loaders: Record<string, () => Promise<ViewModule>> = {
  Files: () => import("../views/Files.tsx"),
  Terminal: () => import("../views/Terminal.tsx"),
  Services: () => import("../views/Services.tsx"),
  Apps: () => import("../views/Apps.tsx"),
  Monitor: () => import("../views/Monitor.tsx"),
  Editor: () => import("../views/Editor.tsx"),
  Sites: () => import("../views/Sites.tsx"),
  Settings: () => import("../views/Settings.tsx"),
  Cron: () => import("../views/Cron.tsx"),
  Updates: () => import("../views/Updates.tsx"),
  Firewall: () => import("../views/Firewall.tsx"),
  Fail2ban: () => import("../views/Fail2ban.tsx"),
  Certificates: () => import("../views/Certificates.tsx"),
  Users: () => import("../views/Users.tsx"),
  Overview: () => import("../views/Overview.tsx"),
  Activity: () => import("../views/Activity.tsx"),
  Logs: () => import("../views/Logs.tsx"),
  Security: () => import("../views/Security.tsx"),
  Database: () => import("../views/Database.tsx"),
  Tunnels: () => import("../views/Tunnels.tsx"),
  Backups: () => import("../views/Backups.tsx"),
  Docker: () => import("../views/Docker.tsx"),
  Kubernetes: () => import("../views/Kubernetes.tsx"),
  Pm2: () => import("../views/Pm2.tsx"),
  Deploys: () => import("../views/Deploys.tsx"),
};
const L = (k: string) => lazy<ComponentType<AppViewProps>>(loaders[k]);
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
const Fail2ban = L("Fail2ban");
const Certificates = L("Certificates");
const Users = L("Users");
const Overview = L("Overview");
const Activity = L("Activity");
const Logs = L("Logs");
const Security = L("Security");
const Database = L("Database");
const Tunnels = L("Tunnels");
const Backups = L("Backups");
const Docker = L("Docker");
const Kubernetes = L("Kubernetes");
const Pm2 = L("Pm2");
const Deploys = L("Deploys");

export function preloadApps(): void {
  const queue = Object.values(loaders);
  const idle: (f: () => void) => void = window.requestIdleCallback || ((f) => setTimeout(f, 50));
  const next = () => {
    const load = queue.shift();
    if (!load) return;
    load().catch(() => {}).finally(() => idle(next));
  };
  idle(next);
}
import { UiIcon } from "../components/Icons.tsx";

// Every app the "OS" can launch. `single` apps reuse their one window.
export const APPS: Record<AppId, AppDef> = {
  files: { title: "Files", icon: "files", color: ["#4aa3ff", "#2f6df0"], w: 760, h: 480, Component: Files, desktop: true },
  terminal: { title: "Terminal", icon: "terminal", color: ["#3b4252", "#12151c"], w: 780, h: 410, Component: Terminal, desktop: true },
  websites: { title: "Websites", icon: "websites", color: ["#2dd4bf", "#0e8f87"], w: 900, h: 580, Component: Sites, desktop: true, single: true },
  settings: { title: "Server Settings", icon: "settings", color: ["#94a3b8", "#4b5563"], w: 920, h: 600, Component: Settings, desktop: true, single: true },
  cron: { title: "Scheduled Tasks", icon: "clock", color: ["#fb923c", "#c2410c"], w: 860, h: 560, Component: Cron, desktop: true, single: true },
  updates: { title: "Package Updates", icon: "update", color: ["#818cf8", "#4f46e5"], w: 860, h: 580, Component: Updates, desktop: true, single: true },
  services: { title: "Services", icon: "services", color: ["#a78bfa", "#6d4ae0"], w: 820, h: 540, Component: Services, desktop: true, single: true },
  firewall: { title: "Firewall", icon: "firewall", color: ["#fb7185", "#be123c"], w: 940, h: 620, Component: Firewall, desktop: true, single: true },
  fail2ban: { title: "Fail2ban", icon: "shield", color: ["#f87171", "#b91c1c"], w: 940, h: 620, Component: Fail2ban, desktop: true, single: true },
  certificates: { title: "SSL Certificates", icon: "lock", color: ["#4ade80", "#15803d"], w: 940, h: 620, Component: Certificates, desktop: true, single: true },
  users: { title: "Users & Groups", icon: "users", color: ["#22d3ee", "#0e7490"], w: 1000, h: 660, Component: Users, desktop: true, single: true },
  software: { title: "Packages", icon: "software", color: ["#34d399", "#10a36f"], w: 920, h: 600, Component: Apps, desktop: true, single: true },
  monitor: { title: "System Monitor", icon: "monitor", color: ["#fbbf24", "#e07b10"], w: 1000, h: 640, Component: Monitor, desktop: true, single: true },
  overview: { title: "Overview", icon: "overview", color: ["#38bdf8", "#0369a1"], w: 1040, h: 680, Component: Overview, desktop: true, single: true },
  activity: { title: "Activity", icon: "history", color: ["#c084fc", "#7e22ce"], w: 980, h: 640, Component: Activity, desktop: true, single: true },
  logs: { title: "Logs", icon: "logs", color: ["#a8a29e", "#57534e"], w: 960, h: 600, Component: Logs, desktop: true, single: true },
  security: { title: "Security", icon: "shield", color: ["#f472b6", "#be185d"], w: 900, h: 620, Component: Security, desktop: true, single: true },
  database: { title: "Databases", icon: "db", color: ["#e879f9", "#a21caf"], w: 1120, h: 700, Component: Database, desktop: true, single: true },
  kubernetes: { title: "Kubernetes", icon: "services", color: ["#60a5fa", "#1d4ed8"], w: 1020, h: 640, Component: Kubernetes, desktop: true, single: true },
  pm2: { title: "Node (PM2)", icon: "services", color: ["#4ade80", "#15803d"], w: 1000, h: 640, Component: Pm2, desktop: true, single: true },
  deploys: { title: "Deployments", icon: "git", color: ["#a78bfa", "#6d28d9"], w: 1040, h: 660, Component: Deploys, desktop: true, single: true },
  docker: { title: "Docker", icon: "services", color: ["#38bdf8", "#0369a1"], w: 980, h: 620, Component: Docker, desktop: true, single: true },
  backups: { title: "Backups", icon: "history", color: ["#34d399", "#047857"], w: 900, h: 600, Component: Backups, desktop: true, single: true },
  tunnels: { title: "Tunnels", icon: "external", color: ["#60a5fa", "#1d4ed8"], w: 820, h: 540, Component: Tunnels, desktop: true, single: true },
  editor: { title: "Text Editor", icon: "editor", color: ["#84cc16", "#4d7c0f"], w: 760, h: 520, Component: Editor },
};

export const APP_LIST = Object.entries(APPS) as [AppId, AppDef][];

export const isAppId = (s: string): s is AppId => Object.hasOwn(APPS, s);

export const PINNED: AppId[] = ["files", "terminal", "overview", "websites", "services", "firewall", "fail2ban", "certificates", "users", "software", "database", "docker", "kubernetes", "pm2", "deploys", "backups", "tunnels", "updates", "cron", "monitor", "activity", "logs", "security", "settings"];

export interface AppIconProps {
  app: AppId;
  size?: number;
  glyph?: UiIconName;
}

export function AppIcon({ app, size = 52, glyph }: AppIconProps) {
  const a = APPS[app];
  return (
    <span className="app-icon" aria-hidden="true" style={{ width: size, height: size, background: `linear-gradient(145deg, ${a.color[0]}, ${a.color[1]})` }}>
      <UiIcon name={glyph || a.icon} size={size * 0.52} stroke={1.6} />
    </span>
  );
}
