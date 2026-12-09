import { useSyncExternalStore } from "react";
import { api, listen } from "./api.ts";

// One shared store behind the bell, the notification list and the Home page badge:
//  - active alerts from every connected server (disk, memory, load, failed services, offline)
//  - AI agent requests waiting for an answer
//  - alerts that cleared during this run, kept briefly so nothing vanishes unseen
let alerts = [];
let approvals = [];
let resolved = [];
let snapshot = { alerts, approvals, resolved };
const subs = new Set();
let started = false;
let primed = false;

const publish = () => {
  snapshot = { alerts, approvals, resolved };
  subs.forEach((f) => f());
};

const setAlerts = (next) => {
  next = Array.isArray(next) ? next : [];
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
    listen("alerts-changed", (e) => setAlerts(e.payload)).catch(() => {});
    listen("agent-approval", (e) => ((approvals = e.payload || []), publish())).catch(() => {});
  } catch {
    /* not running inside the desktop shell */
  }
}

const subscribe = (f) => {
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
const KINDS = {
  disk: { why: "When the disk fills up, writes fail and services can crash.", app: "overview", cta: "See storage" },
  memory: { why: "The server may slow down or start stopping programs to free memory.", app: "monitor", cta: "Open System Monitor" },
  load: { why: "The server is busier than its CPUs can handle, so everything is slow.", app: "monitor", cta: "Open System Monitor" },
  services: { why: "A service that should be running has stopped or failed.", app: "services", cta: "Open Services" },
  certs: { why: "Visitors get a security warning, or cannot connect, once a certificate expires.", app: "certificates", cta: "Open SSL Certificates" },
  offline: { why: "The server stopped answering. It may be restarting or unreachable.", page: "servers", cta: "Go to servers" },
};

export function describeAlert(a) {
  const k = KINDS[a.kind] || { why: "", app: "overview", cta: "Open" };
  return {
    id: a.id,
    kind: "alert",
    severity: a.severity === "crit" ? "crit" : "warn",
    title: a.message,
    body: k.why,
    server: a.label,
    ts: a.since,
    resolved: !!a.resolvedAt,
    action: k.page ? { label: k.cta, page: k.page } : { label: k.cta, conn: a.conn, app: k.app },
  };
}

export function describeApproval(p) {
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
export function useAlerts(connId) {
  const s = useSyncExternalStore(subscribe, get);
  return connId ? s.alerts.filter((a) => a.conn === connId) : s.alerts;
}
