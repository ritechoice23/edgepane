// Small display helpers shared by the observability apps.

/**
 * Divides `n` by 1024 until it fits the next unit, stopping at the last one. The apps format the result differently,
 * so this only does the scaling.
 */
export function scaleBytes(n: number, units: readonly string[]) {
  let value = n;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index++;
  }
  return { value, unit: units[index], index };
}

const BYTE_UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];

export function bytes(value: number | string | null | undefined, digits = 1) {
  const n = Number(value);
  if (!Number.isFinite(n) || n < 0) return "–";
  const s = scaleBytes(n, BYTE_UNITS);
  return `${s.index === 0 ? Math.round(s.value) : s.value.toFixed(digits)} ${s.unit}`;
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

/** 7 → "07" */
export const pad2 = (n: number | string) => String(n).padStart(2, "0");

export const pctClass = (p: number, warn = 80, bad = 92) => (p >= bad ? "bad" : p >= warn ? "warn" : "ok");
