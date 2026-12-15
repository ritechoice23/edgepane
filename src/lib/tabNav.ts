// Keyboard movement along a row of tabs, and which tabs wait before they open.

/** The tab an arrow, Home or End key moves to from tab number `index`, wrapping round; undefined for any other key. */
export function tabForKey<T>(tabs: readonly T[], index: number, key: string): T | undefined {
  const next = { ArrowRight: index + 1, ArrowLeft: index - 1, Home: 0, End: tabs.length - 1 }[key];
  return next === undefined ? undefined : tabs[(next + tabs.length) % tabs.length];
}

/** How long an arrow key has to rest on a tab that fetches secrets when it opens. Enter, Space and a click open it at once. */
export const DWELL_MS = 450;

/** What an arrow key should do on arriving at `tab`: open it now, or wait DWELL_MS first (and open nothing if the key moves on). */
export const arrowDelay = <T>(tab: T, costly: readonly T[]): number => (costly.includes(tab) ? DWELL_MS : 0);
