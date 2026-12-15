import test from "node:test";
import assert from "node:assert/strict";
import { blankSpec } from "./deploy.ts";
import { normalizeSpec, sameNormalized, specStatus } from "./specNormal.ts";

const base = () => blankSpec({ id: "shop", owner: "shop", dir: "/var/www/shop", serve: "process", supervisor: "systemd", port: 3000 });
const withBuild = (build: string) => { const s = base(); s.steps.build = build; return s; };

test("normalizeSpec cleans what the server cleans", () => {
  const raw = {
    ...base(), repo: " https://github.com/a/b.git ", branch: " main ", runtime: " node ", version: " 20 ",
    appDir: " /apps/web/ ", publishDir: "/dist/", healthUrl: " http://127.0.0.1:3000/ ",
    steps: { ...base().steps, build: "npm run build\r\n\r\n", install: "npm ci  \n" },
  };
  const n = normalizeSpec(raw);
  assert.equal(n.repo, "https://github.com/a/b.git");
  assert.equal(n.branch, "main");
  assert.equal(n.runtime, "node");
  assert.equal(n.version, "20");
  assert.equal(n.appDir, "apps/web");
  assert.equal(n.publishDir, "dist");
  assert.equal(n.healthUrl, "http://127.0.0.1:3000/");
  assert.equal(n.steps.build, "npm run build");
  assert.equal(n.steps.install, "npm ci");
  assert.deepEqual(Object.keys(n), Object.keys(raw), "key order is kept so JSON equality is meaningful");
});

test("normalizeSpec clears the process manager fields that do not apply", () => {
  assert.deepEqual(
    (({ supervisor, unit, pm2Name }) => ({ supervisor, unit, pm2Name }))(normalizeSpec({ ...base(), serve: "static", supervisor: "pm2", unit: "x.service", pm2Name: "x" })),
    { supervisor: "none", unit: "", pm2Name: "" });
  const pm2 = normalizeSpec({ ...base(), supervisor: "pm2", unit: "x.service", pm2Name: "" });
  assert.equal(pm2.unit, "");
  assert.equal(pm2.pm2Name, "shop");
  assert.equal(normalizeSpec({ ...base(), supervisor: "systemd", pm2Name: "old" }).pm2Name, "");
  assert.equal(normalizeSpec({ ...base(), runtime: "", version: "20" }).version, "");
});

test("a script that ends in a newline is a change but not a conflict once the server cleaned it", () => {
  const baseline = withBuild("npm run build");
  const draft = withBuild("npm run build\n");
  // before saving: nothing the server would store differs
  assert.deepEqual(specStatus(draft, baseline, baseline), { dirty: false, conflict: false });
  // an edit that does change the server copy, saved: the server kept the trimmed text
  const edited = withBuild("npm run build && npm test\n");
  const serverCopy = withBuild("npm run build && npm test");
  assert.deepEqual(specStatus(edited, baseline, baseline), { dirty: true, conflict: false });
  // the save finished: the server copy replaced the saved one, the draft still has the newline
  assert.deepEqual(specStatus(edited, baseline, serverCopy), { dirty: true, conflict: false });
  // after the screen adopts the server copy nothing is pending
  assert.deepEqual(specStatus(serverCopy, serverCopy, serverCopy), { dirty: false, conflict: false });
});

test("someone else's change on the server is still a conflict", () => {
  const baseline = withBuild("npm run build");
  const draft = withBuild("npm run build && npm test");
  const elsewhere = withBuild("pnpm build");
  assert.deepEqual(specStatus(draft, baseline, elsewhere), { dirty: true, conflict: true });
  assert.equal(sameNormalized(null, null), true);
  assert.equal(sameNormalized(base(), null), false);
});
