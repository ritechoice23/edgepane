import assert from "node:assert/strict";
import { test } from "node:test";
import type { WinState } from "./registry.tsx";
import { restoreWorkspace, serializeWorkspace } from "./workspace.ts";

const apps = { files: { title: "Files" }, terminal: { title: "Terminal" }, editor: { title: "Text Editor" }, logs: { title: "Logs" } };
const win = (over: Partial<WinState>): WinState => ({ id: "w1", app: "files", props: {}, title: "Files", x: 40, y: 30, w: 700, h: 400, z: 12, min: false, max: false, ...over });

test("a terminal's startup command and elevation are never saved", () => {
  const raw = serializeWorkspace([win({ app: "terminal", props: { cwd: "/srv", cmd: "sudo rm -rf /" } })]);
  assert.ok(!raw.includes("sudo"));
  assert.ok(!raw.includes("/srv"));
});

test("placement and safe tool context survive a round trip", () => {
  const raw = serializeWorkspace([
    win({ app: "editor", props: { path: "/etc/nginx/sites-enabled/a.conf" }, snap: "left" }),
    win({ id: "w2", app: "logs", props: { query: { file: "/var/log/nginx/error.log", text: "secret" } }, snap: "right", z: 13 }),
  ]);
  const back = restoreWorkspace(raw, apps, 1400, 800);
  assert.equal(back.length, 2);
  assert.equal(back[0].props.path, "/etc/nginx/sites-enabled/a.conf");
  assert.equal(back[0].snap, "left");
  assert.deepEqual(back[1].props.query, { file: "/var/log/nginx/error.log" });
  assert.equal(back[1].snap, "right");
});

test("saved windows are fitted to a smaller display", () => {
  const raw = serializeWorkspace([win({ x: 1000, y: 700, w: 900, h: 600 })]);
  const [w] = restoreWorkspace(raw, apps, 800, 500);
  assert.ok(w.x >= 0 && w.x + w.w <= 800);
  assert.ok(w.y >= 0 && w.y + w.h <= 500);
});

test("unknown apps, bad data and editors without a file are dropped", () => {
  assert.deepEqual(restoreWorkspace("not json", apps, 800, 600), []);
  assert.deepEqual(restoreWorkspace(null, apps, 800, 600), []);
  const raw = JSON.stringify([
    { app: "nope", x: 0, y: 0, w: 500, h: 300, z: 1 },
    { app: "editor", x: 0, y: 0, w: 500, h: 300, z: 2, props: { path: "relative" } },
    { app: "files", x: "a", y: 0, w: 500, h: 300, z: 3 },
  ]);
  assert.deepEqual(restoreWorkspace(raw, apps, 800, 600), []);
});
