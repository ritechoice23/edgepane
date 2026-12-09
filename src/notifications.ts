import { useSyncExternalStore } from "react";
import { api, listen } from "./api.ts";
import type { PendingInfo } from "./types/core.ts";
import type { Alert, AlertSeverity } from "./types/security.ts";

/** An alert that cleared during this run. */
export interface ResolvedAlert extends Alert {
  resolvedAt: number;
}

interface Snapshot {
  alerts: Alert[];
  approvals: PendingInfo[];
  resolved: ResolvedAlert[];
}

/** Where a notification's button leads: a page of the app shell, or an app on one server's desktop. */
export type NotificationAction = { label: string; page: string } | { label: string; conn: string; app: string };

/** One row of the notification list. */
export interface AppNotification {
  id: string;
  kind: "alert" | "approval";
  severity: AlertSeverity;
  title: string;
  body: string;
  server: string;
  /** unix seconds */
  ts: number;
  resolved: boolean;
  action: NotificationAction;
}

// One shared store behind the bell, the notification list and the Home page badge:
//  - active alerts from every connected server (disk, memory, load, failed services, offline)
//  - AI agent requests waiting for an answer
//  - alerts that cleared during this run, kept briefly so nothing vanishes unseen
let alerts: Alert[] = [];
let approvals: PendingInfo[] = [];
let resolved: ResolvedAlert[] = [];
let snapshot: Snapshot = { alerts, approvals, resolved };
const subs = new Set<() => void>();
let started = false;
let primed = false;

const publish = () => {
  snapshot = { alerts, approvals, resolved };
  subs.forEach((f) => f());
};

const setAlerts = (incoming: Alert[] | null | undefined) => {
  const next: Alert[] = Array.isArray(incoming) ? incoming : [];
  if (primed) {
    const live = new Set(next.map((a) => a.id));
    const gone = alerts.filter((a) => !live.has(a.id)).map((a) => ({ ...a, resolvedAt: Date.now() }));
    if (gone.length) resolved = [...gone, ...resolved].slice(0, 15);
  }
  primed = true;
  alerts = next;
  publish();
};

function start() {
  if (started) return;
  started = true;
  api.alertsActive().then(setAlerts).catch(() => setAlerts([]));
  api.agentPending().then((p) => ((approvals = p || []), publish())).catch(() => {});
  try {
    listen<Alert[]>("alerts-changed", (e) => setAlerts(e.payload)).catch(() => {});
    listen<PendingInfo[] | null>("agent-approval", (e) => ((approvals = e.payload || []), publish())).catch(() => {});
  } catch {
    /* not running inside the desktop shell */
  }
}

const subscribe = (f: () => void) => {
  start();
  subs.add(f);
  return () => subs.delete(f);
};
const get = () => snapshot;

export const clearResolved = () => {
  resolved = [];
  publish();
};

/** What each alert kind means, and where the "fix it" button should lead. */
interface KindInfo {
  why: string;
  cta: string;
  app?: string;
  page?: string;
}
const KINDS: Record<string, KindInfo> = {
  disk: { why: "When the disk fills up, writes fail and services can crash.", app: "overview", cta: "See storage" },
  memory: { why: "The server may slow down or start stopping programs to free memory.", app: "monitor", cta: "Open System Monitor" },
  load: { why: "The server is busier than its CPUs can handle, so everything is slow.", app: "monitor", cta: "Open System Monitor" },
  services: { why: "A service that should be running has stopped or failed.", app: "services", cta: "Open Services" },
  certs: { why: "Visitors get a security warning, or cannot connect, once a certificate expires.", app: "certificates", cta: "Open SSL Certificates" },
  offline: { why: "The server stopped answering. It may be restarting or unreachable.", page: "servers", cta: "Go to servers" },
};

export function describeAlert(a: Alert & { resolvedAt?: number }): AppNotification {
  const k: KindInfo = KINDS[a.kind] || { why: "", app: "overview", cta: "Open" };
  return {
    id: a.id,
    kind: "alert",
    severity: a.severity === "crit" ? "crit" : "warn",
    title: a.message,
    body: k.why,
    server: a.label,
    ts: a.since,
    resolved: !!a.resolvedAt,
    action: k.page ? { label: k.cta, page: k.page } : { label: k.cta, conn: a.conn, app: k.app ?? "overview" },
  };
}

export function describeApproval(p: PendingInfo): AppNotification {
  return {
    id: `ap:${p.id}`,
    kind: "approval",
    severity: "crit",
    title: `An AI agent wants to ${p.summary}`,
    body: p.detail || "It is waiting for you to approve or decline.",
    server: "",
    ts: p.since,
    resolved: false,
    action: { label: "Review request", page: "agents" },
  };
}

/** Everything that needs attention, newest first, then what recently cleared. */
export function useNotifications() {
  const s = useSyncExternalStore(subscribe, get);
  const active = [...s.approvals.map(describeApproval), ...s.alerts.map(describeAlert)].sort((a, b) => (a.kind === b.kind ? b.ts - a.ts : a.kind === "approval" ? -1 : 1));
  const done = s.resolved.map(describeAlert);
  return { active, resolved: done, count: active.length, crit: active.some((n) => n.severity === "crit") };
}

/** Active alerts across every connected server. Pass a connection id to filter. */
export function useAlerts(connId?: string | null) {
  const s = useSyncExternalStore(subscribe, get);
  return connId ? s.alerts.filter((a) => a.conn === connId) : s.alerts;
}
