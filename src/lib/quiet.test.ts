import assert from "node:assert/strict";
import test from "node:test";
import { holdPopup, inQuietHours } from "./quiet.ts";

test("a window inside one day", () => {
  assert.equal(inQuietHours(13, 12, 14), true);
  assert.equal(inQuietHours(14, 12, 14), false); // the end hour is not quiet
  assert.equal(inQuietHours(11, 12, 14), false);
});

test("a window that crosses midnight", () => {
  assert.equal(inQuietHours(23, 22, 7), true);
  assert.equal(inQuietHours(3, 22, 7), true);
  assert.equal(inQuietHours(7, 22, 7), false);
  assert.equal(inQuietHours(12, 22, 7), false);
});

test("equal start and end means never quiet", () => {
  assert.equal(inQuietHours(5, 9, 9), false);
});

test("critical alerts are never held back", () => {
  const prefs = { quiet: true, quietFrom: 22, quietTo: 7 };
  const night = new Date(2026, 0, 1, 2, 0);
  assert.equal(holdPopup(prefs, "warn", night), true);
  assert.equal(holdPopup(prefs, "crit", night), false);
  assert.equal(holdPopup({ ...prefs, quiet: false }, "warn", night), false);
  assert.equal(holdPopup(prefs, "warn", new Date(2026, 0, 1, 12, 0)), false);
});
