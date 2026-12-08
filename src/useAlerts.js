import { useSyncExternalStore } from "react";
import { api, listen } from "./api.js";

// One shared subscription to the backend's alert list (disk, memory, load, failed services, offline).
let alerts = [];
const subs = new Set();
let started = false;

const set = (a) => {
  alerts = Array.isArray(a) ? a : [];
  subs.forEach((f) => f());
};

function start() {
  if (started) return;
  started = true;
  api.alertsActive().then(set).catch(() => {});
  try {
    listen("alerts-changed", (e) => set(e.payload)).catch(() => {});
  } catch {
    /* not running inside the desktop shell */
  }
}

const subscribe = (f) => {
  start();
  subs.add(f);
  return () => subs.delete(f);
};

/** Active alerts across every connected server. Pass a connection id to filter. */
export function useAlerts(connId) {
  const all = useSyncExternalStore(subscribe, () => alerts);
  return connId ? all.filter((a) => a.conn === connId) : all;
}
