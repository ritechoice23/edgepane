// Small display helpers shared by the observability apps.

export function bytes(value: number | string | null | undefined, digits = 1) {
  let n = Number(value);
  if (!Number.isFinite(n) || n < 0) return "–";
  const u = ["B", "KB", "MB", "GB", "TB", "PB"];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) {
    n /= 1024;
    i++;
  }
  return `${i === 0 ? Math.round(n) : n.toFixed(digits)} ${u[i]}`;
}

export const rate = (n: number | string | null | undefined) => `${bytes(n)}/s`;

/** 3d 4h / 5h 12m / 8m / 40s */
export function duration(secs: number | string | null | undefined) {
  const s = Math.max(0, Math.floor(Number(secs)));
  if (!Number.isFinite(s)) return "–";
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  if (d) return `${d}d ${h}h`;
  if (h) return `${h}h ${m}m`;
  if (m) return `${m}m`;
  return `${s}s`;
}

/** "just now", "5 min ago", "3 h ago", "2 d ago", else a date. `ts` is unix seconds. */
export function ago(ts: number, nowMs = Date.now()) {
  const s = Math.floor(nowMs / 1000 - ts);
  if (s < 45) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  if (s < 86400 * 14) return `${Math.round(s / 86400)} d ago`;
  return new Date(ts * 1000).toLocaleDateString();
}

export const clock = (ts: number) => new Date(ts * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
export const dateTime = (ts: number) => new Date(ts * 1000).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
export const dayLabel = (ts: number, nowMs = Date.now()) => {
  const d = new Date(ts * 1000), n = new Date(nowMs);
  const same = (a: Date, b: Date) => a.toDateString() === b.toDateString();
  if (same(d, n)) return "Today";
  if (same(d, new Date(nowMs - 86400000))) return "Yesterday";
  return d.toLocaleDateString([], { weekday: "long", month: "short", day: "numeric" });
};

export const pctClass = (p: number, warn = 80, bad = 92) => (p >= bad ? "bad" : p >= warn ? "warn" : "ok");
