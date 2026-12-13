import alpine from "../assets/wall0.jpg";
import forest from "../assets/wall1.jpg";
import dunes from "../assets/wall2.jpg";

export const walls = [alpine, forest, dunes];
export function machine(id: string) {
  const key = "edgepane.machine." + id;
  const defaults = { wall: [...id].reduce((a,c) => a + c.charCodeAt(0), 0) % walls.length, pinned: false, last: 0, display: "" };
  let prefs = defaults;
  try { prefs = { ...defaults, ...JSON.parse(localStorage.getItem(key) || "{}") }; } catch { /* use defaults */ }
  return {
    ...prefs, image: walls[prefs.wall] || alpine,
    update(change: Partial<typeof defaults>) {
      localStorage.setItem(key, JSON.stringify({ ...prefs, ...change }));
      window.dispatchEvent(new Event("edgepane:machine"));
    },
    remove() { localStorage.removeItem(key); }
  };
}
