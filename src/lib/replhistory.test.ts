import { test } from "node:test";
import assert from "node:assert/strict";
import type { DbReplication } from "../types/db.ts";
import { chartPath, clearStore, diffEvents, observe, observeError, sampleOf, storeFor } from "./replhistory.ts";

const base = (over: Partial<DbReplication> = {}): DbReplication => ({
  engine: "mysql",
  configured: true,
  role: "replica",
  health: "ok",
  upstream: { host: "db1", port: 3306, state: "IO Yes · SQL Yes", io: true, sql: true, lagSecs: 0, position: "", paused: false },
  downstream: [],
  slots: [],
  publications: [],
  subscriptions: [],
  config: [],
  issues: [],
  hints: [],
  activity: { items: [], backlogBytes: 0 },
  ...over,
});

const texts = (e: { text: string }[]) => e.map((x) => x.text);

test("the first look only reports what it found", () => {
  const ev = diffEvents(null, base(), 1);
  assert.equal(ev.length, 1);
  assert.match(ev[0].text, /a replica/);
  assert.match(diffEvents(null, base({ configured: false, role: "standalone", upstream: null }), 1)[0].text, /not set up/);
});

test("nothing changed, nothing reported", () => {
  assert.deepEqual(diffEvents(base(), base(), 2), []);
});

test("a new problem and its resolution are reported once, by code", () => {
  const bad = base({ health: "error", issues: [{ level: "error", code: "io_stopped", text: "The IO thread is not running" }] });
  const a = diffEvents(base(), bad, 2);
  assert.deepEqual(a.map((e) => e.level), ["error"]);
  const same = diffEvents(bad, { ...bad, issues: [{ level: "error", code: "io_stopped", text: "The IO thread is not running (reworded)" }] }, 3);
  assert.equal(same.length, 0);
  const b = diffEvents(bad, base(), 4);
  assert.equal(b[0].level, "ok");
  assert.match(b[0].text, /^Resolved: The IO thread/);
});

test("a lag that crosses a threshold is a change of level, not a new problem", () => {
  const warn = base({ issues: [{ level: "warn", code: "lag", text: "45 seconds behind" }] });
  const err = base({ issues: [{ level: "error", code: "lag", text: "15 minutes behind" }] });
  const ev = diffEvents(warn, err, 2);
  assert.equal(ev.length, 1);
  assert.match(ev[0].text, /^Worse:/);
});

test("replicas connecting, changing state and leaving", () => {
  const r = (state: string) => ({ name: "dr", host: "10.0.0.2", state, sync: "", lagSecs: null, lagBytes: null });
  const none = base({ role: "standalone", upstream: null, configured: false });
  const one = base({ role: "primary", upstream: null, downstream: [r("streaming")] });
  assert.deepEqual(texts(diffEvents(none, one, 2)), ["Role changed: standalone → a primary", "Replication is now set up", "Replica connected: dr (10.0.0.2)"]);
  assert.deepEqual(texts(diffEvents(one, { ...one, downstream: [r("catchup")] }, 3)), ["Replica dr (10.0.0.2): streaming → catchup"]);
  assert.deepEqual(texts(diffEvents(one, { ...one, downstream: [] }, 4)).slice(-1), ["Replica disconnected: dr (10.0.0.2)"]);
});

test("a changed source is reported", () => {
  const moved = base({ upstream: { ...base().upstream!, host: "db2" } });
  assert.deepEqual(texts(diffEvents(base(), moved, 2)), ["Now follows db2:3306 (was db1:3306)"]);
});

test("a sample takes the replica's lag, else the worst downstream lag", () => {
  assert.equal(sampleOf(base({ upstream: { ...base().upstream!, lagSecs: 7 } }), 1).lag, 7);
  const d = (l: number | null) => ({ name: "x", host: "", state: "streaming", sync: "", lagSecs: l, lagBytes: null });
  assert.equal(sampleOf(base({ upstream: null, downstream: [d(3), d(9), d(null)] }), 1).lag, 9);
  assert.equal(sampleOf(base({ upstream: null }), 1).lag, null);
});

test("the store keeps events across looks and notes an outage once", () => {
  const k = "test:server";
  clearStore(k);
  observe(k, base(), 1000);
  observeError(k, "connection lost", 2000);
  observeError(k, "connection lost", 3000);
  observe(k, base(), 4000);
  const s = storeFor(k);
  assert.equal(s.samples.length, 2);
  assert.deepEqual(s.events.map((e) => e.level), ["info", "error", "ok"]);
  clearStore(k);
});

test("the chart scales to the largest value and breaks where the tab was closed", () => {
  const s = (t: number, lag: number | null) => ({ t, lag, backlog: null });
  const c = chartPath([s(0, 0), s(5000, 10), s(10000, 5), s(200000, 5)], "lag", 100, 50);
  assert.equal(c.max, 10);
  assert.equal(c.points, 4);
  assert.equal((c.d.match(/M/g) || []).length, 2);
  assert.equal(chartPath([s(0, null)], "lag", 100, 50).d, "");
  assert.match(chartPath([s(0, 4)], "lag", 100, 50).d, /^M50\.0,/);
});
