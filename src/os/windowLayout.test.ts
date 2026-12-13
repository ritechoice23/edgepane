import assert from "node:assert/strict";
import { test } from "node:test";
import type { WinState } from "./registry.tsx";
import { fitWindow, placeWindow, snapSideAt, snapWindow } from "./windowLayout.ts";

test("shrinking the workspace keeps window controls and content in reach", () => {
  const bounds = { x: 900, y: 600, w: 700, h: 450 };
  assert.deepEqual(fitWindow(bounds, 800, 500), { x: 100, y: 50, w: 700, h: 450 });
  assert.deepEqual(fitWindow(bounds, 320, 200), { x: 0, y: 0, w: 320, h: 200 });
});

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

test("only drops near the side edges inside the workspace snap a window", () => {
  const desk = { left: 10, right: 970, top: 30, bottom: 590 };
  assert.equal(snapSideAt(10, 200, desk), "left");
  assert.equal(snapSideAt(969, 200, desk), "right");
  assert.equal(snapSideAt(34, 200, desk), null);
  assert.equal(snapSideAt(9, 200, desk), null);
  assert.equal(snapSideAt(969, 29, desk), null);
  assert.equal(snapSideAt(969, 590, desk), null);
});

function testWindow(id: string, state: Partial<WinState> = {}): WinState {
  return { id, app: "files", title: "Files", props: {}, x: 100, y: 60, w: 700, h: 420, z: 10, min: false, max: false, ...state };
}

test("dropping a second window on either edge tiles the maximized window opposite it", () => {
  const maximized = testWindow("first", { max: true });
  const dragged = testWindow("second", { x: 0, z: 11 });
  const position = { x: 200, y: 60 };

  for (const side of ["left", "right"] as const) {
    const [first, second] = snapWindow([maximized, dragged], dragged.id, side, position);
    assert.deepEqual(first, { ...maximized, max: false, snap: side === "left" ? "right" : "left" });
    assert.deepEqual(second, { ...dragged, ...position, snap: side });
  }
});

test("a keyboard snap pairs with the highest visible maximized window and can restore", () => {
  const lower = testWindow("lower", { max: true });
  const partner = testWindow("partner", { max: true, z: 11 });
  const minimized = testWindow("minimized", { max: true, min: true, z: 12 });
  const closing = testWindow("closing", { max: true, closing: true, z: 13 });
  const active = testWindow("active", { z: 14 });
  const paired = snapWindow([lower, partner, minimized, closing, active], active.id, "right");
  assert.deepEqual(paired, [lower, { ...partner, max: false, snap: "left" }, minimized, closing, { ...active, snap: "right" }]);
  const restored = snapWindow(paired, active.id, "right");
  assert.deepEqual(restored, [...paired.slice(0, 4), { ...active, snap: undefined }]);
});
