// Run: node src/shortcuts.test.mjs
import assert from "node:assert/strict";
const store = {};
globalThis.localStorage = { getItem: (k) => store[k] ?? null, setItem: (k, v) => (store[k] = v), removeItem: (k) => delete store[k] };
globalThis.window = { dispatchEvent() {}, addEventListener() {}, removeEventListener() {} };
globalThis.Event = class {};
const m = await import("./shortcuts.js");
const ev = (code, mods = {}) => ({ code, key: code, ctrlKey: !!mods.ctrl, altKey: !!mods.alt, shiftKey: !!mods.shift, metaKey: !!mods.meta });

assert.equal(m.comboFromEvent(ev("KeyF", { ctrl: true, alt: true })), "Ctrl+Alt+F");
assert.equal(m.comboFromEvent(ev("ControlLeft", { ctrl: true })), null); // modifier alone
assert.equal(m.actionForEvent(ev("KeyT", { ctrl: true, alt: true })), "open:terminal");
assert.equal(m.actionForEvent(ev("Digit2", { alt: true })), "server:2");
assert.ok(m.checkCombo("KeyA")); // bare letter rejected
assert.ok(m.checkCombo("Ctrl+C")); // reserved
assert.equal(m.checkCombo("Ctrl+Alt+K"), null);
assert.equal(m.conflictFor("Ctrl+Alt+T", "open:files").id, "open:terminal");

m.setBinding("open:files", "Ctrl+Alt+K");
assert.equal(m.bindings()["open:files"], "Ctrl+Alt+K");
assert.equal(m.actionForEvent(ev("KeyK", { ctrl: true, alt: true })), "open:files");
assert.equal(m.actionForEvent(ev("KeyF", { ctrl: true, alt: true })), null); // old key freed
m.resetBinding("open:files");
assert.equal(m.actionForEvent(ev("KeyF", { ctrl: true, alt: true })), "open:files");
m.setBinding("open:files", "");
assert.equal(m.bindings()["open:files"], "");
console.log("shortcuts ok");
