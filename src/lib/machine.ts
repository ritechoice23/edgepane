// Keep the order stable because machine preferences store the palette index.
export const walls = [
  "Alpine", "Forest", "Dunes", "Lagoon", "Iris", "Rosewood",
  "Slate", "Aurora", "Twilight", "Cypress", "Ember", "Midnight",
];
export function machine(id: string) {
  const key = "edgepane.machine." + id;
  const defaults = { wall: [...id].reduce((a,c) => a + c.charCodeAt(0), 0) % walls.length, pinned: false, last: 0, display: "" };
  let prefs = defaults;
  try { prefs = { ...defaults, ...JSON.parse(localStorage.getItem(key) || "{}") }; } catch { /* use defaults */ }
  return {
    ...prefs, wall: Number.isInteger(prefs.wall) && walls[prefs.wall] ? prefs.wall : defaults.wall,
    update(change: Partial<typeof defaults>) {
      localStorage.setItem(key, JSON.stringify({ ...prefs, ...change }));
      window.dispatchEvent(new Event("edgepane:machine"));
    },
    remove() { localStorage.removeItem(key); }
  };
}
