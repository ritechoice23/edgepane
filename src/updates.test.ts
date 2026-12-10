import assert from "node:assert/strict";
import test from "node:test";
import { canStartUpdate, createDownloadTracker, describeUpdateError, formatBytes, formatTimeRemaining, parseReleaseNotes, updateIndicatorLabel, updateReducer, type UpdateInfo, type UpdateStatus } from "./updates.ts";

const info: UpdateInfo = { currentVersion: "0.1.0", version: "0.2.0", notes: [] };

test("download tracker reports percent, speed and time left", () => {
  let t = 0;
  const tracker = createDownloadTracker(() => t);
  tracker.apply({ event: "Started", data: { contentLength: 1000 } });
  t = 2000;
  const s = tracker.apply({ event: "Progress", data: { chunkLength: 500 } });
  assert.equal(s.percent, 50);
  assert.equal(s.bytesPerSecond, 250);
  assert.equal(s.secondsRemaining, 2);
  assert.equal(tracker.apply({ event: "Finished" }).percent, 100);
});

test("an unknown size gives no percent", () => {
  const tracker = createDownloadTracker(() => 0);
  tracker.apply({ event: "Started", data: {} });
  assert.equal(tracker.apply({ event: "Progress", data: { chunkLength: 10 } }).percent, null);
});

test("the reducer walks available → downloading → ready → installing", () => {
  const snap = createDownloadTracker(() => 0).snapshot();
  let st: UpdateStatus = updateReducer({ phase: "idle" }, { type: "available", info });
  st = updateReducer(st, { type: "download", info, snapshot: snap });
  assert.equal(st.phase, "downloading");
  st = updateReducer(st, { type: "ready" });
  assert.equal(st.phase, "ready");
  st = updateReducer(st, { type: "installing" });
  assert.equal(st.phase, "installing");
  assert.equal(updateReducer({ phase: "idle" }, { type: "ready" }).phase, "idle");
});

test("buttons only start work from the right state", () => {
  assert.equal(canStartUpdate("available", "download", "download"), true);
  assert.equal(canStartUpdate("downloading", "download", "download"), false);
  assert.equal(canStartUpdate("ready", "download", "install"), true);
  assert.equal(canStartUpdate("error", "install", "install"), true);
  assert.equal(canStartUpdate("error", "install", "download"), false);
});

test("labels, sizes and notes read plainly", () => {
  assert.equal(updateIndicatorLabel({ phase: "available", info }), "Update 0.2.0");
  assert.equal(updateIndicatorLabel({ phase: "idle" }), null);
  assert.equal(formatBytes(1536), "2 KB");
  assert.equal(formatTimeRemaining(75), "1m 15s");
  assert.deepEqual(parseReleaseNotes("## New\n- **Fast** [link](http://x)\n<!-- hidden -->"), ["New", "Fast link"]);
});

test("errors say what to do", () => {
  assert.match(describeUpdateError("signature verification failed", "download"), /security check/);
  assert.match(describeUpdateError("error sending request", "download"), /GitHub/);
  assert.match(describeUpdateError("os error 5", "install"), /replace EdgePane/);
});
