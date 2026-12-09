// The server's clock as the top bar shows it. Pure helpers, so they can be tested without a window.

/** Minutes east of UTC for an offset like "+0100" or "-0530"; 0 when it cannot be read. */
export function offsetMinutes(offset: string): number {
  const m = /^([+-])(\d{2}):?(\d{2})$/.exec(offset.trim());
  if (!m) return 0;
  return (m[1] === "-" ? -1 : 1) * (Number(m[2]) * 60 + Number(m[3]));
}

/** "UTC+01:00" for display. */
export function fmtOffset(offset: string): string {
  const mins = offsetMinutes(offset);
  const a = Math.abs(mins);
  return `UTC${mins < 0 ? "-" : "+"}${String(Math.floor(a / 60)).padStart(2, "0")}:${String(a % 60).padStart(2, "0")}`;
}

/**
 * A Date whose local fields (getHours, getDate, …) show the server's wall-clock time.
 * `skew` is how far the server clock is ahead of this computer (ms), measured when it was read.
 */
export function serverWall(now: Date, skew: number, offset: string): Date {
  const w = new Date(now.getTime() + skew + offsetMinutes(offset) * 60000);
  return new Date(w.getUTCFullYear(), w.getUTCMonth(), w.getUTCDate(), w.getUTCHours(), w.getUTCMinutes(), w.getUTCSeconds());
}

const p2 = (n: number) => String(n).padStart(2, "0");

/** "2026-12-09 14:30:05", the form the backend accepts. */
export function toServerStamp(wall: Date): string {
  return `${wall.getFullYear()}-${p2(wall.getMonth() + 1)}-${p2(wall.getDate())} ${p2(wall.getHours())}:${p2(wall.getMinutes())}:${p2(wall.getSeconds())}`;
}

/** Value for an <input type="datetime-local" step="1">. */
export function toInputValue(wall: Date): string {
  return toServerStamp(wall).replace(" ", "T");
}

/** From a datetime-local value back to the backend form, or null if it is incomplete. */
export function fromInputValue(v: string): string | null {
  const m = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(?::(\d{2}))?$/.exec(v);
  return m ? `${m[1]} ${m[2]}:${m[3] ?? "00"}` : null;
}
