import assert from "node:assert/strict";
import test from "node:test";
import { POPUP_QUIET_MS, popupDecision } from "./popups.ts";

const down = { server: "root@a", kind: "failed", severity: "crit" };

test("the first time shows, the same problem on the same server stays quiet for a day", () => {
  const first = popupDecision({}, down, 1000);
  assert.equal(first.show, true);
  assert.equal(popupDecision(first.seen, down, 1000 + 60_000).show, false);
  assert.equal(popupDecision(first.seen, down, 1000 + POPUP_QUIET_MS + 1).show, true);
});

test("a different server, kind or worse severity is news", () => {
  const { seen } = popupDecision({}, down, 1000);
  assert.equal(popupDecision(seen, { ...down, server: "root@b" }, 2000).show, true);
  assert.equal(popupDecision(seen, { ...down, kind: "logins" }, 2000).show, true);
  assert.equal(popupDecision(seen, { ...down, severity: "warn" }, 2000).show, true);
});

test("a server going offline always shows", () => {
  const off = { server: "root@a", kind: "offline", severity: "crit" };
  const a = popupDecision({}, off, 1000);
  assert.equal(popupDecision(a.seen, off, 2000).show, true);
});

test("old entries are dropped", () => {
  const { seen } = popupDecision({}, down, 1000);
  const later = popupDecision(seen, { ...down, kind: "disk" }, 1000 + POPUP_QUIET_MS + 5);
  assert.deepEqual(Object.keys(later.seen), ["root@a|disk|crit"]);
});
