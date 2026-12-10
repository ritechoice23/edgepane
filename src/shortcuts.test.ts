// Run: node src/shortcuts.test.ts
import assert from "node:assert/strict";
const store: Record<string, string> = {};
Object.assign(globalThis, {
  localStorage: { getItem: (k: string) => store[k] ?? null, setItem: (k: string, v: string) => (store[k] = v), removeItem: (k: string) => delete store[k] },
  window: { dispatchEvent() {}, addEventListener() {}, removeEventListener() {} },
  Event: class {},
});
const m = await import("./shortcuts.ts");
const ev = (code: string, mods: { ctrl?: boolean; alt?: boolean; shift?: boolean; meta?: boolean } = {}) => ({ code, key: code, ctrlKey: !!mods.ctrl, altKey: !!mods.alt, shiftKey: !!mods.shift, metaKey: !!mods.meta });

assert.equal(m.comboFromEvent(ev("KeyF", { ctrl: true, alt: true })), "Ctrl+Alt+F");
assert.equal(m.comboFromEvent(ev("ControlLeft", { ctrl: true })), null); // modifier alone
assert.equal(m.actionForEvent(ev("KeyT", { ctrl: true, alt: true })), "open:terminal");
assert.equal(m.actionForEvent(ev("Digit2", { alt: true })), "server:2");
assert.equal(m.actionForEvent(ev("KeyY", { ctrl: true, alt: true })), "open:pm2");
const combos = Object.values(m.bindings()).filter(Boolean);
assert.equal(new Set(combos).size, combos.length); // no two actions share a default key
for (const onMac of [false, true]) {
  const defaults = m.ACTIONS.map((a) => m.platformDefault(a, onMac));
  assert.equal(new Set(defaults).size, defaults.length); // no clash on either platform
}
const spotlight = { id: "spotlight", group: "General", label: "Search", def: "Ctrl+Space" };
assert.equal(m.platformDefault(spotlight, true), "Meta+K"); // Ctrl+Space belongs to macOS
assert.equal(m.platformDefault(spotlight, false), "Ctrl+Space");
assert.ok(m.checkCombo("KeyA")); // bare letter rejected
assert.ok(m.checkCombo("Ctrl+C")); // reserved
assert.equal(m.checkCombo("Ctrl+Alt+K"), null);
assert.equal(m.conflictFor("Ctrl+Alt+T", "open:files")!.id, "open:terminal");

m.setBinding("open:files", "Ctrl+Alt+K");
assert.equal(m.bindings()["open:files"], "Ctrl+Alt+K");
assert.equal(m.actionForEvent(ev("KeyK", { ctrl: true, alt: true })), "open:files");
assert.equal(m.actionForEvent(ev("KeyF", { ctrl: true, alt: true })), null); // old key freed
m.resetBinding("open:files");
assert.equal(m.actionForEvent(ev("KeyF", { ctrl: true, alt: true })), "open:files");
m.setBinding("open:files", "");
assert.equal(m.bindings()["open:files"], "");
console.log("shortcuts ok");
