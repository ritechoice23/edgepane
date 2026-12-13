import { test } from "node:test";
import assert from "node:assert/strict";
import { matchesMachine, visibleSelection } from "./machineSearch.ts";

test("machine search combines tags, account and host without case sensitivity", () => {
  const match = (q: string) => matchesMachine(q, "Studio", "work.example.com", "deploy", ["Production"]);
  assert.ok(match("  prod  Studio DEPLOY@work "));
  assert.ok(match(""));
  assert.equal(match("studio sandbox"), false);
});

test("bulk selection only includes visible targets and clears on uncheck", () => {
  const ids = ["session1", "p:2"];
  const selected = visibleSelection(ids, true);
  ids.push("hidden");
  assert.deepEqual([...selected], ["session1", "p:2"]);
  assert.equal(visibleSelection(ids, false).size, 0);
});
