/** Alerts that are news each time they happen: a server going offline. Everything else is a condition that stays
 *  true for days (a failed service, background sign-in attempts), so it should not pop up on every login. */
const ALWAYS = new Set(["offline"]);

/** How long a pop-up for the same problem on the same server stays quiet. The bell still lists it. */
export const POPUP_QUIET_MS = 24 * 60 * 60 * 1000;

export interface PopupAlert {
  server: string;
  kind: string;
  severity: string;
}

export type PopupSeen = Record<string, number>;

const keyOf = (a: PopupAlert) => `${a.server}|${a.kind}|${a.severity}`;

/** Whether this alert should pop up now, and the updated record of what already has. A worse severity is news again. */
export function popupDecision(seen: PopupSeen, a: PopupAlert, now: number = Date.now()): { show: boolean; seen: PopupSeen } {
  if (ALWAYS.has(a.kind)) return { show: true, seen };
  const last = seen[keyOf(a)];
  if (last !== undefined && now - last < POPUP_QUIET_MS) return { show: false, seen };
  const next: PopupSeen = {};
  for (const [k, t] of Object.entries(seen)) if (now - t < POPUP_QUIET_MS) next[k] = t;
  next[keyOf(a)] = now;
  return { show: true, seen: next };
}

const STORE = "edgepane.alertPopups";

/** `popupDecision` against what this computer remembers, so reconnecting to a server does not repeat the same pop-up. */
export function popupOnce(a: PopupAlert): boolean {
  let seen: PopupSeen = {};
  try {
    seen = JSON.parse(localStorage.getItem(STORE) || "{}") as PopupSeen;
  } catch {
    seen = {};
  }
  const d = popupDecision(seen, a);
  if (d.seen !== seen) {
    try {
      localStorage.setItem(STORE, JSON.stringify(d.seen));
    } catch {
      /* storage unavailable: show it, and show it again next time */
    }
  }
  return d.show;
}
