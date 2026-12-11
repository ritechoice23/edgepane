import { useSyncExternalStore } from "react";
import { api, listen } from "./api.ts";
import type { PendingInfo } from "./types/core.ts";
import type { Alert, AlertSeverity } from "./types/security.ts";

/** An alert that cleared during this run. */
export interface ResolvedAlert extends Alert {
  resolvedAt: number;
}

interface Snapshot {
  /** alerts that need attention now (snoozed ones are in `snoozed`) */
  alerts: Alert[];
  snoozed: Alert[];
  approvals: PendingInfo[];
  resolved: ResolvedAlert[];
}

/** Hidden by a snooze that has not run out (-1 = until the problem clears). */
const isSnoozed = (a: Alert, nowSec = Date.now() / 1000) => a.snoozedUntil === -1 || a.snoozedUntil > nowSec;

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
  /** set while the alert is snoozed: when it comes back (-1 = when the problem clears) */
  snoozedUntil?: number;
  action: NotificationAction;
  approval?: PendingInfo;
}

// One shared store behind the bell, the notification list and the Home page badge:
//  - active alerts from every connected server (disk, memory, load, failed services, offline, ...)
//  - AI agent requests waiting for an answer
//  - alerts that cleared during this run, kept briefly so nothing vanishes unseen
//  - snoozed alerts, kept out of the counts but listed so they can be brought back
let alerts: Alert[] = [];
let snoozed: Alert[] = [];
let approvals: PendingInfo[] = [];
let resolved: ResolvedAlert[] = [];
let snapshot: Snapshot = { alerts, snoozed, approvals, resolved };
let all: Alert[] = [];
const subs = new Set<() => void>();
let started = false;
let primed = false;

const publish = () => {
  snapshot = { alerts, snoozed, approvals, resolved };
  subs.forEach((f) => f());
};

const setAlerts = (incoming: Alert[] | null | undefined) => {
  const next: Alert[] = Array.isArray(incoming) ? incoming : [];
  if (primed) {
    const live = new Set(next.map((a) => a.id));
    const gone = all.filter((a) => !live.has(a.id)).map((a) => ({ ...a, resolvedAt: Date.now() }));
    if (gone.length) resolved = [...gone, ...resolved].slice(0, 15);
  }
  primed = true;
  all = next;
  alerts = next.filter((a) => !isSnoozed(a));
  snoozed = next.filter((a) => isSnoozed(a));
  publish();
};

function start() {
  if (started) return;
  started = true;
  api.alertsActive().then(setAlerts).catch(() => setAlerts([]));
  try {
    listen<Alert[]>("alerts-changed", (e) => setAlerts(e.payload)).catch(() => {});
    let revision = 0;
    listen<PendingInfo[]>("agent-approval", (e) => {
      revision += 1;
      approvals = e.payload;
      publish();
    }).then(() => {
      const initialRevision = revision;
      return api.agentPending().then((pending) => {
        if (revision === initialRevision) {
          approvals = pending;
          publish();
        }
      });
    }).catch(() => {});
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
  forecast: { why: "At this pace the disk will run out of space. Clear space or add storage before it does.", app: "overview", cta: "See storage" },
  reboot: { why: "Updates are installed but not active until the server restarts.", app: "updates", cta: "Open Package Updates" },
  logins: { why: "Many failed sign-ins in a short time usually means someone is guessing passwords.", app: "security", cta: "Open Security" },
};

/** Alerts for a service the server's rules say must be running have the kind `unit:<name>`. */
const kindInfo = (kind: string): KindInfo =>
  KINDS[kind] || (kind.startsWith("docker:") ? { why: "A container keeps restarting or fails its health check, so the service it runs may be down.", app: "docker", cta: "Open Docker" } : kind.startsWith("kube:") ? { why: "A node is not ready, or a pod keeps crashing or cannot start, so something running in the cluster may be down.", app: "kubernetes", cta: "Open Kubernetes" } : kind.startsWith("pm2:") ? { why: "A Node app run by PM2 crashed or keeps crashing and restarting, so the site or service it runs may be down.", app: "pm2", cta: "Open Node (PM2)" } : kind.startsWith("backup:") ? { why: "A scheduled backup failed or stopped running, so recent changes may not be protected.", app: "backups", cta: "Open Backups" } : kind.startsWith("unit:") ? { why: "A service you asked to keep an eye on is not running.", app: "services", cta: "Open Services" } : { why: "", app: "overview", cta: "Open" });

export function describeAlert(a: Alert & { resolvedAt?: number }): AppNotification {
  const k = kindInfo(a.kind);
  return {
    id: a.id,
    kind: "alert",
    severity: a.severity === "crit" ? "crit" : "warn",
    title: a.message,
    body: k.why,
    server: a.label,
    ts: a.since,
    resolved: !!a.resolvedAt,
    snoozedUntil: a.snoozedUntil || undefined,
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
    server: p.server,
    ts: p.since,
    resolved: false,
    action: { label: "Review request", page: "agents" },
    approval: p,
  };
}

/** Everything that needs attention, newest first, then what recently cleared. */
export function useNotifications() {
  const s = useSyncExternalStore(subscribe, get);
  const active = [...s.approvals.map(describeApproval), ...s.alerts.map(describeAlert)].sort((a, b) => (a.kind === b.kind ? b.ts - a.ts : a.kind === "approval" ? -1 : 1));
  const done = s.resolved.map(describeAlert);
  return { active, resolved: done, snoozed: s.snoozed.map(describeAlert), count: active.length, crit: active.some((n) => n.severity === "crit") };
}

export function usePendingApprovals() {
  return useSyncExternalStore(subscribe, get).approvals;
}

/** Active alerts across every connected server. Pass a connection id to filter. */
export function useAlerts(connId?: string | null) {
  const s = useSyncExternalStore(subscribe, get);
  return connId ? s.alerts.filter((a) => a.conn === connId) : s.alerts;
}
