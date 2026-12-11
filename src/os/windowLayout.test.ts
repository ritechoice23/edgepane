import assert from "node:assert/strict";
import { test } from "node:test";
import { placeWindow } from "./windowLayout.ts";

test("a second tool overlaps the first without hiding its title or left side", () => {
  const files = placeWindow(1440, 872, 292, 760, 480, 0);
  const terminal = placeWindow(1440, 872, 292, 780, 410, 1);

  assert.ok(files.x > 292);
  assert.ok(terminal.x > files.x + 200 && terminal.x < files.x + files.w);
  assert.ok(terminal.y > files.y + 36 && terminal.y < files.y + files.h);
  assert.ok(terminal.x + terminal.w <= 1440);
});

test("a small desktop still fits the whole window", () => {
  const window = placeWindow(960, 592, 420, 1040, 680, 4);

  assert.deepEqual(window, { x: 16, y: 16, w: 928, h: 560 });
});
