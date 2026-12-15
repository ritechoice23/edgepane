import assert from "node:assert/strict";
import test from "node:test";
import { renewal, renewalLabel } from "./gitExpiry.ts";

const NOW = 1_800_000_000;
const DAY = 86400;

test("a sign-in GitHub never expires has no renewal at all", () => {
  assert.deepEqual(renewal({ expiresAt: null, refreshExpiresAt: null }, NOW), { state: "never" });
  assert.equal(renewalLabel(renewal({ expiresAt: null, refreshExpiresAt: null }, NOW)), "");
});

test("the renewal token's deadline wins over the eight-hour token's", () => {
  const r = renewal({ expiresAt: NOW + 3600, refreshExpiresAt: NOW + 100 * DAY }, NOW);
  assert.deepEqual(r, { state: "ok", at: NOW + 100 * DAY, days: 100 });
  assert.equal(renewalLabel(r), "");
});

test("the warning starts two weeks before and says how long is left", () => {
  assert.equal(renewal({ expiresAt: null, refreshExpiresAt: NOW + 15 * DAY }, NOW).state, "ok");
  const soon = renewal({ expiresAt: null, refreshExpiresAt: NOW + 14 * DAY - 10 }, NOW);
  assert.equal(soon.state, "soon");
  assert.equal(renewalLabel(soon, () => "5 Jan 2027"), "Sign in again by 5 Jan 2027 (14 days left)");
  assert.equal(renewalLabel(renewal({ expiresAt: null, refreshExpiresAt: NOW + 3600 }, NOW), () => "d"), "Sign in again by d (1 day left)");
});

test("a token without a renewal token lapses with itself, and a lapsed one says so", () => {
  assert.equal(renewal({ expiresAt: NOW + 3 * DAY, refreshExpiresAt: null }, NOW).state, "soon");
  const past = renewal({ expiresAt: NOW - 1, refreshExpiresAt: null }, NOW);
  assert.equal(past.state, "past");
  assert.equal(renewalLabel(past, () => "d"), "Sign-in expired on d");
});
