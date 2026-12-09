/** Whether `hour` (0-23) falls in the quiet window from `from` up to, not including, `to`. A window that
 *  crosses midnight (22 → 7) is handled; from === to means no quiet hours. */
export function inQuietHours(hour: number, from: number, to: number): boolean {
  if (from === to) return false;
  return from < to ? hour >= from && hour < to : hour >= from || hour < to;
}

/** Should a pop-up for this alert be held back right now? Only warnings are: a critical alert always shows. */
export function holdPopup(prefs: { quiet: boolean; quietFrom: number; quietTo: number }, severity: string, now: Date = new Date()): boolean {
  return prefs.quiet && severity !== "crit" && inQuietHours(now.getHours(), prefs.quietFrom, prefs.quietTo);
}
