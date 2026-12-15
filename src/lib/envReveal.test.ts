import test from "node:test";
import assert from "node:assert/strict";
import { hideAll, isRevealed, removeReveal, renameReveal, toggleReveal } from "./envReveal.ts";

test("a revealed variable follows its name, not its position", () => {
  let shown = toggleReveal(hideAll, "DB_PASSWORD", 0);
  assert.equal(isRevealed(shown, "DB_PASSWORD", 0), true);
  // after a reload another variable is first: it must not inherit the reveal
  assert.equal(isRevealed(shown, "APP_KEY", 0), false);
  assert.equal(isRevealed(shown, "DB_PASSWORD", 3), true);
  shown = toggleReveal(shown, "DB_PASSWORD", 3);
  assert.deepEqual(shown, {});
});

test("rows without a name are told apart by position, and renaming keeps the choice", () => {
  let shown = toggleReveal(hideAll, "", 2);
  assert.equal(isRevealed(shown, "", 1), false);
  shown = renameReveal(shown, { name: "", index: 2 }, "T");
  assert.equal(isRevealed(shown, "T", 2), true);
  shown = renameReveal(shown, { name: "T", index: 2 }, "TOKEN");
  assert.equal(isRevealed(shown, "TOKEN", 2), true);
  assert.equal(isRevealed(shown, "T", 2), false);
});

test("removing a row drops its reveal and every positional one", () => {
  let shown = toggleReveal(toggleReveal(toggleReveal(hideAll, "A_SECRET", 0), "B_SECRET", 1), "", 2);
  shown = removeReveal(shown, "A_SECRET");
  assert.deepEqual(shown, { "n:B_SECRET": true });
});
