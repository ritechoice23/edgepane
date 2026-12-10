// Run: node src/lib/hoverFocus.test.ts
import assert from "node:assert/strict";
import { isDragging, overlayIsOpen, shouldHoverFocus, typingInOtherWindow } from "./hoverFocus.ts";
import type { HoverContext } from "./hoverFocus.ts";

const base: HoverContext = { enabled: true, alreadyActive: false, dragging: false, overlayOpen: false, typingElsewhere: false };

// the plain case: resting on a different window activates it
assert.equal(shouldHoverFocus(base), true);

// each reason to hold off, on its own
assert.equal(shouldHoverFocus({ ...base, enabled: false }), false, "the setting is off");
assert.equal(shouldHoverFocus({ ...base, alreadyActive: true }), false, "already the active window");
assert.equal(shouldHoverFocus({ ...base, dragging: true }), false, "a window is being dragged or resized");
assert.equal(shouldHoverFocus({ ...base, overlayOpen: true }), false, "a menu or dialog is open");
assert.equal(shouldHoverFocus({ ...base, typingElsewhere: true }), false, "typing in another window's field");

// holding off never turns on by accident
for (const k of ["alreadyActive", "dragging", "overlayOpen", "typingElsewhere"] as const) {
  assert.equal(shouldHoverFocus({ ...base, enabled: false, [k]: true }), false);
}

// ---- the helpers that read the page, against stand-in documents ----
const body = { classList: { contains: (c: string) => c === "dragging" } };
type Stub = { matches: (s: string) => boolean; closest: (s: string) => unknown };
const field = (opts: { text?: boolean; inTerminal?: boolean; win?: string | null }): Stub => ({
  matches: () => opts.text !== false,
  closest: (sel: string) => (sel === ".xterm" ? (opts.inTerminal ? {} : null) : opts.win ? { getAttribute: () => opts.win } : null),
});
const doc = (activeElement: unknown, selectors: string[] = []) => ({ activeElement, body, querySelector: (s: string) => (selectors.some((x) => s.includes(x)) ? {} : null) }) as unknown as Document;

// typing in a field of ANOTHER window blocks the switch; your own window's field does not
assert.equal(typingInOtherWindow("w2", doc(field({ win: "w1" }))), true);
assert.equal(typingInOtherWindow("w1", doc(field({ win: "w1" }))), false);
// a terminal's hidden input is not "typing in a field": leaving a terminal by hover is the point
assert.equal(typingInOtherWindow("w2", doc(field({ win: "w1", inTerminal: true }))), false);
// buttons, the page body, and nothing focused never block
assert.equal(typingInOtherWindow("w2", doc(field({ win: "w1", text: false }))), false);
assert.equal(typingInOtherWindow("w2", doc(body)), false);
assert.equal(typingInOtherWindow("w2", doc(null)), false);
// a field outside any window (top bar search, a dialog) is not another window's
assert.equal(typingInOtherWindow("w2", doc(field({ win: null }))), false);

assert.equal(overlayIsOpen(doc(null, [".menu-pop"])), true);
assert.equal(overlayIsOpen(doc(null)), false);
assert.equal(isDragging(doc(null)), true);

console.log("hoverFocus ok");
