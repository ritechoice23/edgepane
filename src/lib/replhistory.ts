import type { DbReplication, DbReplRole } from "../types/db.ts";

/** What EdgePane noticed between two looks at a server's replication. */
export interface ReplEvent {
  t: number;
  level: "info" | "ok" | "warn" | "error";
  text: string;
}

export interface ReplSample {
  t: number;
  /** seconds behind, or null when unknown */
  lag: number | null;
  /** bytes received but not yet applied (or the furthest replica behind) */
  backlog: number | null;
}

export interface ReplStore {
  samples: ReplSample[];
  events: ReplEvent[];
  last: DbReplication | null;
  lastError: string;
}

const MAX_SAMPLES = 720; // an hour at one look every 5 seconds
const MAX_EVENTS = 200;
/** a longer silence than this means the tab was closed: the chart shows a gap, not a straight line */
const GAP_MS = 30_000;

const ROLE: Record<DbReplRole, string> = { standalone: "standalone", primary: "a primary", replica: "a replica", both: "a replica and a primary" };

const key = (d: { name: string; host: string }) => `${d.name}|${d.host}`;
const who = (d: { name: string; host: string }) => (d.host ? `${d.name} (${d.host})` : d.name);

/** The changes between two looks. The first look (prev = null) only says what was found. */
export function diffEvents(prev: DbReplication | null, next: DbReplication, t: number): ReplEvent[] {
  const out: ReplEvent[] = [];
  const add = (level: ReplEvent["level"], text: string) => out.push({ t, level, text });

  if (!prev) {
    add("info", next.configured ? `Watching: this server is ${ROLE[next.role]}` : "Watching: replication is not set up on this server");
    for (const i of next.issues) add(i.level, i.text);
    return out;
  }

  if (prev.role !== next.role) add("info", `Role changed: ${ROLE[prev.role]} → ${ROLE[next.role]}`);
  if (prev.configured !== next.configured) add(next.configured ? "ok" : "warn", next.configured ? "Replication is now set up" : "Replication is no longer set up");

  const pu = prev.upstream;
  const nu = next.upstream;
  if (pu && nu && (pu.host !== nu.host || pu.port !== nu.port)) add("info", `Now follows ${nu.host}${nu.port ? `:${nu.port}` : ""} (was ${pu.host}${pu.port ? `:${pu.port}` : ""})`);

  const before = new Map(prev.downstream.map((d) => [key(d), d]));
  const after = new Map(next.downstream.map((d) => [key(d), d]));
  for (const [k, d] of after) {
    const old = before.get(k);
    if (!old) add("ok", `Replica connected: ${who(d)}`);
    else if (old.state !== d.state) add(d.state === "streaming" ? "ok" : "info", `Replica ${who(d)}: ${old.state || "unknown"} → ${d.state || "unknown"}`);
  }
  for (const [k, d] of before) if (!after.has(k)) add("warn", `Replica disconnected: ${who(d)}`);

  const slotsBefore = new Set(prev.slots.map((s) => s.name));
  const slotsAfter = new Set(next.slots.map((s) => s.name));
  for (const n of slotsAfter) if (!slotsBefore.has(n)) add("info", `Replication slot created: ${n}`);
  for (const n of slotsBefore) if (!slotsAfter.has(n)) add("info", `Replication slot removed: ${n}`);

  const was = new Map(prev.issues.map((i) => [i.code, i]));
  const now = new Map(next.issues.map((i) => [i.code, i]));
  for (const [c, i] of now) {
    const old = was.get(c);
    if (!old) add(i.level, i.text);
    else if (old.level !== i.level) add(i.level, `${i.level === "error" ? "Worse" : "Better"}: ${i.text}`);
  }
  for (const [c, i] of was) if (!now.has(c)) add("ok", `Resolved: ${i.text}`);
  return out;
}

export function sampleOf(info: DbReplication, t: number): ReplSample {
  const lags = info.downstream.map((d) => d.lagSecs).filter((x): x is number => x != null);
  return { t, lag: info.upstream ? info.upstream.lagSecs : lags.length ? Math.max(...lags) : null, backlog: info.activity.backlogBytes };
}

// Kept for as long as the app is open, so switching tabs does not lose what was seen.
const stores = new Map<string, ReplStore>();

export function storeFor(k: string): ReplStore {
  let s = stores.get(k);
  if (!s) {
    s = { samples: [], events: [], last: null, lastError: "" };
    stores.set(k, s);
  }
  return s;
}

/** Record a fresh look. Returns the store (same object each time). */
export function observe(k: string, info: DbReplication, t = Date.now()): ReplStore {
  const s = storeFor(k);
  const ev = diffEvents(s.last, info, t);
  if (s.lastError) {
    ev.unshift({ t, level: "ok", text: "Replication state can be read again" });
    s.lastError = "";
  }
  s.events.push(...ev);
  if (s.events.length > MAX_EVENTS) s.events.splice(0, s.events.length - MAX_EVENTS);
  s.samples.push(sampleOf(info, t));
  if (s.samples.length > MAX_SAMPLES) s.samples.splice(0, s.samples.length - MAX_SAMPLES);
  s.last = info;
  return s;
}

/** Note a failed look once per distinct message. */
export function observeError(k: string, message: string, t = Date.now()): ReplStore {
  const s = storeFor(k);
  if (s.lastError !== message) {
    s.events.push({ t, level: "error", text: `Could not read replication state: ${message.split("\n")[0].slice(0, 200)}` });
    s.lastError = message;
  }
  return s;
}

export function clearStore(k: string) {
  stores.delete(k);
}

/** SVG path for one series: x by time, y from 0 to the largest value, with a gap where the tab was closed. */
export function chartPath(samples: ReplSample[], pick: "lag" | "backlog", w: number, h: number): { d: string; max: number; points: number } {
  const pts = samples.filter((s) => s[pick] != null) as (ReplSample & Record<typeof pick, number>)[];
  if (pts.length === 0) return { d: "", max: 0, points: 0 };
  const t0 = pts[0].t;
  const span = Math.max(pts[pts.length - 1].t - t0, 1);
  const max = Math.max(...pts.map((p) => p[pick]), 1);
  let d = "";
  let prevT = -Infinity;
  for (const p of pts) {
    const x = pts.length === 1 ? w / 2 : ((p.t - t0) / span) * w;
    const y = h - (p[pick] / max) * h;
    d += `${p.t - prevT > GAP_MS ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)} `;
    prevT = p.t;
  }
  return { d: d.trim(), max, points: pts.length };
}
