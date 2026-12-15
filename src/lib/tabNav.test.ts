import test from "node:test";
import assert from "node:assert/strict";
import { DWELL_MS, arrowDelay, tabForKey } from "./tabNav.ts";

const tabs = ["overview", "domains", "history", "scripts", "environment", "runtime"];

test("arrow keys wrap, Home and End jump, other keys do nothing", () => {
  assert.equal(tabForKey(tabs, 0, "ArrowRight"), "domains");
  assert.equal(tabForKey(tabs, 0, "ArrowLeft"), "runtime");
  assert.equal(tabForKey(tabs, 5, "ArrowRight"), "overview");
  assert.equal(tabForKey(tabs, 3, "Home"), "overview");
  assert.equal(tabForKey(tabs, 3, "End"), "runtime");
  assert.equal(tabForKey(tabs, 3, "Enter"), undefined);
});

test("arrowing onto the Environment tab waits; other tabs open at once", () => {
  assert.equal(arrowDelay("environment", ["environment"]), DWELL_MS);
  assert.equal(arrowDelay("scripts", ["environment"]), 0);
  assert.ok(DWELL_MS >= 300);
});
