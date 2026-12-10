// Helpers for the Fail2ban app: durations, address checks and the allow list.
import type { F2bJail } from "../types/security.ts";

/** Seconds as a short phrase: 600 -> "10 minutes", 86400 -> "1 day", -1 -> "forever". */
export function fmtDuration(secs: number): string {
  if (secs < 0) return "forever";
  const unit = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
  if (secs % 604800 === 0 && secs >= 604800) return unit(secs / 604800, "week");
  if (secs % 86400 === 0 && secs >= 86400) return unit(secs / 86400, "day");
  if (secs % 3600 === 0 && secs >= 3600) return unit(secs / 3600, "hour");
  if (secs % 60 === 0 && secs >= 60) return unit(secs / 60, "minute");
  return unit(secs, "second");
}

/** Seconds as the short form people type: 600 -> "10m", -1 -> "forever". */
export function shortDuration(secs: number): string {
  if (secs < 0) return "forever";
  for (const [n, u] of [[604800, "w"], [86400, "d"], [3600, "h"], [60, "m"]] as const) if (secs >= n && secs % n === 0) return `${secs / n}${u}`;
  return `${secs}s`;
}

/** "10m", "1h", "2d", "1w", "90" (seconds), "forever" or "-1" -> seconds; null when it is not a duration. */
export function parseDuration(text: string): number | null {
  const t = text.trim().toLowerCase();
  if (t === "forever" || t === "permanent" || t === "-1") return -1;
  const m = /^(\d+)\s*(s|sec|secs|m|min|mins|h|hr|hrs|d|day|days|w|wk|week|weeks)?$/.exec(t);
  if (!m) return null;
  const n = Number(m[1]);
  const mult = !m[2] ? 1 : m[2][0] === "s" ? 1 : m[2][0] === "m" ? 60 : m[2][0] === "h" ? 3600 : m[2][0] === "d" ? 86400 : 604800;
  const secs = n * mult;
  return secs >= 1 && Number.isSafeInteger(secs) ? secs : null;
}

const V4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/;

/** A single IPv4 or IPv6 address (no network). */
export function validIp(s: string): boolean {
  const t = s.trim();
  const m = V4.exec(t);
  if (m) return m.slice(1).every((p) => Number(p) <= 255);
  return t.includes(":") && /^[0-9a-fA-F:.]+$/.test(t) && !t.includes(":::") && (t.match(/::/g) || []).length <= 1 && t.split(":").length <= 8 && t.length >= 2;
}

/** An address or a network like 10.0.0.0/24. */
export function validIpOrNet(s: string): boolean {
  const t = s.trim();
  const [ip, bits, ...rest] = t.split("/");
  if (rest.length || !validIp(ip)) return false;
  if (bits === undefined) return true;
  return /^\d{1,3}$/.test(bits) && Number(bits) <= (ip.includes(":") ? 128 : 32);
}

export const isLoopback = (ip: string) => ip === "::1" || ip.startsWith("127.");

/** Every banned address across jails, with the jail it is banned in. */
export function allBanned(jails: F2bJail[]): { ip: string; jail: string }[] {
  return jails.flatMap((j) => j.banned.map((ip) => ({ ip, jail: j.name })));
}

export interface AllowEntry {
  ip: string;
  /** how many of the running jails list it */
  inJails: number;
}

/** The allow list across every running jail (loopback left out; it is always allowed). */
export function allowUnion(jails: F2bJail[]): AllowEntry[] {
  const map = new Map<string, number>();
  for (const j of jails) for (const ip of new Set(j.ignore)) if (!isLoopback(ip)) map.set(ip, (map.get(ip) || 0) + 1);
  return [...map].map(([ip, inJails]) => ({ ip, inJails })).sort((a, b) => a.ip.localeCompare(b.ip, undefined, { numeric: true }));
}

/** One sentence that says what a jail's numbers mean. */
export function jailSentence(banTime: number, findTime: number, maxRetry: number): string {
  return `Ban an address ${banTime < 0 ? "forever" : `for ${fmtDuration(banTime)}`} after ${maxRetry} failed ${maxRetry === 1 ? "attempt" : "attempts"} within ${fmtDuration(findTime)}.`;
}

/** What a new jail starts with. */
export const JAIL_DEFAULTS = { banTime: 3600, findTime: 600, maxRetry: 5 } as const;
