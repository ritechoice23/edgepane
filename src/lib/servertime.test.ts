import assert from "node:assert/strict";
import test from "node:test";
import { fmtOffset, fromInputValue, offsetMinutes, serverWall, toInputValue, toServerStamp } from "./servertime.ts";

test("offsets read both ways", () => {
  assert.equal(offsetMinutes("+0100"), 60);
  assert.equal(offsetMinutes("-0530"), -330);
  assert.equal(offsetMinutes("junk"), 0);
  assert.equal(fmtOffset("+0100"), "UTC+01:00");
  assert.equal(fmtOffset("-0530"), "UTC-05:30");
  assert.equal(fmtOffset("+0000"), "UTC+00:00");
});

test("the server wall clock shows the server's own hour, whatever this computer's zone is", () => {
  // 2026-12-09 12:00:00 UTC on the server's clock, server is at +01:00 -> 13:00 wall time
  const utc = Date.UTC(2026, 11, 9, 12, 0, 0);
  const wall = serverWall(new Date(utc), 0, "+0100");
  assert.equal(toServerStamp(wall), "2026-12-09 13:00:00");
  // a server 90 s ahead of this computer
  assert.equal(toServerStamp(serverWall(new Date(utc), 90_000, "+0000")), "2026-12-09 12:01:30");
  // crossing midnight
  assert.equal(toServerStamp(serverWall(new Date(Date.UTC(2026, 11, 9, 23, 30, 0)), 0, "+0100")), "2026-12-10 00:30:00");
});

test("input values round-trip", () => {
  const wall = new Date(2026, 11, 9, 14, 30, 5);
  assert.equal(toInputValue(wall), "2026-12-09T14:30:05");
  assert.equal(fromInputValue("2026-12-09T14:30:05"), "2026-12-09 14:30:05");
  assert.equal(fromInputValue("2026-12-09T14:30"), "2026-12-09 14:30:00");
  assert.equal(fromInputValue(""), null);
});
