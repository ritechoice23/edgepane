import assert from "node:assert/strict";
import test from "node:test";
import type { Site } from "../types/manage.ts";
import type { AppSpec, Pm2Project, Pm2Proc } from "../types/ops.ts";
import { autoDescription, cleanSpec, defaultSpec, fmtMem, fmtUptime, fromProject, groupProcs, parseEnv, sitesOnPorts, specProblem, startupState, tone, upstreamPort } from "./pm2.ts";

const proc = (o: Partial<Pm2Proc>): Pm2Proc => ({
  id: 0, name: "api", namespace: "default", pid: 1, status: "online", restarts: 0, unstable: 0, uptime: 60, cpu: 1, mem: 1000, script: "/a/s.js", cwd: "/a", interpreter: "node", mode: "fork", instances: 1,
  outLog: "", errLog: "", version: "", nodeVersion: "", args: "", nodeArgs: "", git: null, watch: false, autorestart: true, maxMemory: null, ports: [], env: [], ...o,
});

test("status tones", () => {
  assert.equal(tone("online"), "ok");
  assert.equal(tone("errored"), "bad");
  assert.equal(tone("waiting restart"), "warn");
  assert.equal(tone("launching"), "warn");
  assert.equal(tone("stopped"), "");
  assert.equal(tone("something new"), "");
});

test("workers of a cluster app are one group with the worst status", () => {
  const g = groupProcs([
    proc({ id: 0, name: "web", mode: "cluster", cpu: 2, mem: 100, restarts: 1, uptime: 500, ports: [3000] }),
    proc({ id: 1, name: "web", mode: "cluster", cpu: 3, mem: 200, restarts: 2, uptime: 30, status: "errored", ports: [3000] }),
    proc({ id: 2, name: "api", ports: [4000, 9229] }),
  ]);
  assert.deepEqual(g.map((x) => x.name), ["api", "web"]);
  const web = g[1];
  assert.deepEqual([web.ids, web.status, web.cpu, web.mem, web.restarts, web.uptime, web.count, web.ports], [[0, 1], "errored", 5, 300, 3, 30, 2, [3000]]);
  assert.equal(g[0].count, 1);
});

test("a group of stopped and online workers is not shown as online", () => {
  const g = groupProcs([proc({ id: 0, name: "w" }), proc({ id: 1, name: "w", status: "stopped", uptime: null })]);
  assert.equal(g[0].status, "stopped");
  assert.equal(g[0].uptime, 60);
});

test("formatting", () => {
  assert.deepEqual([fmtUptime(null), fmtUptime(5), fmtUptime(90), fmtUptime(3700), fmtUptime(90000)], ["–", "5s", "1m", "1h 1m", "1d 1h"]);
  assert.deepEqual([fmtMem(0), fmtMem(500), fmtMem(5 * 1024 * 1024), fmtMem(250 * 1024 * 1024), fmtMem(3 * 1024 ** 3)], ["–", "1 KB", "5.0 MB", "250 MB", "3.0 GB"]);
});

test("proxy ports come from the upstream address", () => {
  assert.equal(upstreamPort("http://127.0.0.1:3000"), 3000);
  assert.equal(upstreamPort("http://localhost:3000/"), 3000);
  assert.equal(upstreamPort("http://127.0.0.1:3000/api?x=1"), 3000);
  assert.equal(upstreamPort("http://[::1]:8080"), 8080);
  assert.equal(upstreamPort("http://backend"), null);
  assert.equal(upstreamPort("http://127.0.0.1:99999"), null);
  assert.equal(upstreamPort(null), null);
});

test("websites are matched to an app by port", () => {
  const site = (name: string, upstream: string | null) => ({ id: name, name, upstream, domains: [name], server: "nginx", file: "", enabled: true, canToggle: true, root: null, ports: [], ssl: false, kind: "proxy", cert: null }) as Site;
  const sites = [site("a", "http://127.0.0.1:3000"), site("b", "http://127.0.0.1:4000"), site("c", null)];
  assert.deepEqual(sitesOnPorts([3000, 5000], sites).map((s) => s.name), ["a"]);
  assert.deepEqual(sitesOnPorts([], sites), []);
});

test("the start form is checked like the server checks it", () => {
  const ok: AppSpec = { ...defaultSpec("api"), mode: "script", script: "server.js" };
  assert.equal(specProblem(ok), null);
  assert.equal(specProblem(defaultSpec("api")), null);
  const bad: [string, Partial<AppSpec>][] = [
    ["name", { name: "a b" }],
    ["no file", { script: "" }],
    ["parent folder", { script: "../x.js" }],
    ["absolute", { script: "/etc/x.js" }],
    ["npm name", { mode: "npm", script: "a b" }],
    ["cluster with npm", { mode: "npm", script: "start", cluster: true }],
    ["cluster with bun", { cluster: true, interpreter: "bun" }],
    ["too many workers", { cluster: true, instances: 65 }],
    ["port", { port: 70000 }],
    ["memory", { maxMemory: "3GB" }],
    ["env name", { env: [{ name: "A B", value: "" }] }],
    ["env twice", { env: [{ name: "A", value: "1" }, { name: "A", value: "2" }] }],
    ["env multi-line", { env: [{ name: "A", value: "1\n2" }] }],
    ["build multi-line", { build: "a\nb" }],
    ["config from auto", { mode: "auto", ecosystem: true }],
  ];
  for (const [what, patch] of bad) assert.notEqual(specProblem({ ...ok, ...patch }), null, what);
});

test("cleaning a spec drops what does not apply", () => {
  const s = cleanSpec({ ...defaultSpec(" api "), mode: "auto", script: "x.js", interpreter: "bun", cluster: true, instances: 4, maxMemory: " 300m ", build: "  ", env: [{ name: " A ", value: " v " }, { name: " ", value: "z" }], ecosystem: true });
  assert.deepEqual([s.name, s.script, s.interpreter, s.maxMemory, s.build, s.ecosystem], ["api", null, null, "300M", null, false]);
  assert.deepEqual(s.env, [{ name: "A", value: " v " }], "values keep their spaces");
  assert.equal(s.cluster, true, "auto may resolve to a file");
  const npm = cleanSpec({ ...defaultSpec("a"), mode: "npm", script: "start", cluster: true, instances: 2 });
  assert.deepEqual([npm.cluster, npm.instances], [false, null]);
  const file = cleanSpec({ ...defaultSpec("a"), mode: "script", script: "a.js", interpreter: "bun", cluster: true, instances: 2 });
  assert.equal(file.interpreter, null, "a cluster runs Node");
});

test(".env text is read", () => {
  const { vars, skipped } = parseEnv(`# comment
NODE_ENV=production
export PORT = 3000
SECRET="a b # not a comment"
URL='http://x/y?a=1'
TRAIL=value # a comment
EMPTY=
PORT=4000
not a variable
`);
  assert.deepEqual(vars, [
    { name: "NODE_ENV", value: "production" },
    { name: "PORT", value: "4000" },
    { name: "SECRET", value: "a b # not a comment" },
    { name: "URL", value: "http://x/y?a=1" },
    { name: "TRAIL", value: "value" },
    { name: "EMPTY", value: "" },
  ]);
  assert.equal(skipped, 1);
  assert.deepEqual(parseEnv("A=1\r\nB=2\r\n").vars.map((v) => v.name), ["A", "B"]);
});

test("a folder suggests the form's defaults", () => {
  const p: Pm2Project = { exists: true, name: "My App!", hasPackage: true, scripts: ["start", "build"], main: null, ecosystem: null, entry: null, git: true, installed: false };
  const s = fromProject(p, defaultSpec());
  assert.deepEqual([s.name, s.install, s.build], ["My-App-", true, "npm run build"]);
  assert.equal(specProblem(s), null);
  const kept = fromProject({ ...p, installed: true, scripts: [] }, { ...defaultSpec("mine"), build: "make" });
  assert.deepEqual([kept.name, kept.install, kept.build], ["mine", false, "make"]);
});

test("auto mode says what it will do", () => {
  const base: Pm2Project = { exists: true, name: "a", hasPackage: true, scripts: [], main: null, ecosystem: null, entry: null, git: false, installed: false };
  assert.match(autoDescription(null), /looks in the folder/);
  assert.match(autoDescription({ ...base, exists: false }), /does not exist/);
  assert.match(autoDescription({ ...base, ecosystem: "ecosystem.config.js", scripts: ["start"] }), /ecosystem\.config\.js/);
  assert.match(autoDescription({ ...base, scripts: ["start"] }), /npm start/);
  assert.match(autoDescription({ ...base, main: "app.js", entry: "server.js" }), /app\.js/);
  assert.match(autoDescription({ ...base, entry: "server.js" }), /server\.js/);
  assert.match(autoDescription(base), /choose how/);
});

test("boot start is read from systemctl's answer", () => {
  assert.equal(startupState("enabled\n"), "on");
  for (const off of ["disabled", "not-found", "masked", "static"]) assert.equal(startupState(off), "off", off);
  assert.equal(startupState(""), "unknown");
});
