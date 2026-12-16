import assert from "node:assert/strict";
import test from "node:test";
import type { DeployInfo, DeploySpec, Detected } from "../types/deploy.ts";
import { scriptChanges, adopt, blankSpec, liveDir, releasesAllowed, releasesDir, deployOf, envProblem, isLocalUpstream, siteCandidates, envSuggestions, explainFailure, failedStage, foundText, intervalLabel, parseDotenv, resultTone, shortSha, slugify, specFromDetected, specProblem, summarize, withoutSite, workDir, previewName, isFreeName } from "./deploy.ts";
import type { Site } from "../types/manage.ts";

const spec = (o: Partial<DeploySpec> = {}): DeploySpec => blankSpec({ id: "shop", dir: "/var/www/shop", owner: "deploy", serve: "process", supervisor: "systemd", port: 3000, ...o });
const info = (o: Partial<DeployInfo> = {}): DeployInfo => ({ id: "shop", spec: spec(), last: null, history: [], head: "", branch: "main", subject: "", dirty: 0, pinned: "", bad: "", checked: 0, auto: false, service: "active", ...o });
const run = (result: "ok" | "fail" | "rolledback", message = "m") => ({ at: 1, result, sha: "abc", secs: 3, message });

test("small labels", () => {
  assert.equal(shortSha("0123456789abcdef"), "0123456");
  assert.equal(shortSha(""), "");
  assert.deepEqual(["ok", "fail", "rolledback", "x"].map(resultTone), ["ok", "bad", "warn", ""]);
  assert.deepEqual([1, 5, 60, 120, 1440].map(intervalLabel), ["every minute", "every 5 minutes", "every hour", "every 2 hours", "every day"]);
  assert.equal(slugify("www.My-Shop.example.com"), "my-shop-example-com");
  assert.equal(slugify("!!!"), "site");
});

test("a deploy is summed up by the worst thing about it", () => {
  assert.equal(summarize(info({ last: run("ok") })).label, "Deployed");
  assert.equal(summarize(info({ last: run("ok", "Warning: after deploy failed") })).tone, "warn");
  assert.equal(summarize(info()).label, "Not deployed yet");
  assert.deepEqual(summarize(info({ last: run("fail", "build failed") })), { tone: "bad", label: "Failed", detail: "build failed" });
  assert.equal(summarize(info({ last: run("rolledback") })).tone, "warn");
  assert.equal(summarize(info({ last: run("ok"), pinned: "abc" })).label, "Paused");
  assert.equal(summarize(info({ last: run("ok"), dirty: 2 })).detail.startsWith("2 changed files"), true);
  assert.equal(summarize(info({ last: run("ok"), service: "failed" })).tone, "bad");
  assert.equal(summarize(info({ last: run("ok"), service: "inactive" })).label, "Stopped");
  assert.equal(summarize(info({ spec: null })).tone, "bad");
});

test("a spec is checked like the server does", () => {
  assert.equal(specProblem(spec()), null);
  for (const bad of [
    spec({ id: "a b" }), spec({ id: "" }), spec({ dir: "var/www" }), spec({ dir: "/" }), spec({ dir: "/var/../etc" }), spec({ dir: "/var/www/my site" }),
    spec({ owner: "A;b" }), spec({ owner: "root" }), spec({ port: null }), spec({ port: 70000 }), spec({ supervisor: "pm2", pm2Name: "a b" }), spec({ version: "20; rm" }),
    spec({ healthUrl: "ftp://x" }), spec({ publishDir: "../x" }), spec({ publishDir: "/abs" }), spec({ appDir: "../x" }), spec({ appDir: "/abs" }), spec({ appDir: "a b" }), spec({ intervalMin: 0 }), spec({ intervalMin: 90 }),
  ]) assert.notEqual(specProblem(bad), null, JSON.stringify(bad));
  assert.equal(specProblem(spec({ serve: "static", supervisor: "none", port: null })), null);
  assert.equal(specProblem(spec({ intervalMin: 120 })), null);
  assert.equal(specProblem(spec({ appDir: "apps/web" })), null);
});

test("a site that builds releases is served from its current link", () => {
  assert.equal(liveDir(spec()), "/var/www/shop");
  assert.equal(liveDir(spec({ releases: true })), "/var/www/shop-releases/current");
  assert.equal(liveDir(spec({ releases: true, appDir: "apps/web" })), "/var/www/shop-releases/current/apps/web");
  assert.equal(liveDir(spec({ releases: true, dir: "/var/www/shop/" })), "/var/www/shop-releases/current");
  assert.equal(releasesDir(spec({ dir: "/var/www/shop/" })), "/var/www/shop-releases");
  assert.equal(blankSpec({ id: "a", dir: "/var/www/a", owner: "deploy" }).releases, false);
});

test("releases are only offered where the site follows a link, and the shared paths are checked", () => {
  assert.equal(releasesAllowed(spec({ serve: "static", supervisor: "none" })), null);
  assert.equal(releasesAllowed(spec({ serve: "process", supervisor: "systemd", unit: "" })), null);
  for (const s of [spec({ serve: "process", supervisor: "pm2" }), spec({ serve: "process", supervisor: "systemd", unit: "shop.service" }), spec({ serve: "php-fpm" }), spec({ serve: "container" })]) {
    assert.notEqual(releasesAllowed(s), null, JSON.stringify(s));
  }
  const on = (o: Partial<DeploySpec>) => spec({ serve: "static", supervisor: "none", port: null, releases: true, ...o });
  assert.equal(specProblem(on({ shared: ["storage", "public/uploads", ".env"] })), null);
  for (const bad of [["../x"], ["a/../b"], [".git"], ["a b"], [""], ["/abs"], ["a//b"], ["."], Array.from({ length: 21 }, (_, i) => "p" + i)]) {
    assert.notEqual(specProblem(on({ shared: bad })), null, JSON.stringify(bad));
  }
  assert.notEqual(specProblem(spec({ serve: "process", supervisor: "pm2", releases: true })), null);
  // off: the shared list is not looked at
  assert.equal(specProblem(spec({ releases: false, shared: ["../x"] })), null);
});

test("where a site's files are, when it is not at the top of the repository", () => {
  assert.equal(workDir(spec()), "/var/www/shop");
  assert.equal(workDir(spec({ appDir: "apps/web" })), "/var/www/shop/apps/web");
  assert.equal(workDir(spec({ dir: "/var/www/shop/", appDir: "/web/" })), "/var/www/shop/web");
});

test("environment variables", () => {
  assert.equal(envProblem([{ name: "A", value: "1" }]), null);
  assert.match(envProblem([{ name: "A B", value: "1" }])!, /not a valid/);
  assert.match(envProblem([{ name: "A", value: "1" }, { name: "A", value: "2" }])!, /twice/);
  assert.match(envProblem([{ name: "A", value: "x\ny" }])!, /one line/);
});

test(".env text becomes a list", () => {
  assert.deepEqual(
    parseDotenv("# comment\nA=1\nexport B=\"two words\"\nC='x # y'\nD=plain # trailing\nbad line\n1X=no\nA=last\n"),
    [{ name: "A", value: "last" }, { name: "B", value: "two words" }, { name: "C", value: "x # y" }, { name: "D", value: "plain" }],
  );
});

const found = (o: Partial<Detected> = {}): Detected => ({
  language: "node", framework: "Next.js", runtime: "node", version: "20", serve: "process", port: 3000, publishDir: "", steps: { beforeInstall: "", install: "npm ci", build: "npm run build", release: "", start: "exec npm start", afterDeploy: "", onFailure: "" },
  services: [], envNames: ["DATABASE_URL", "APP_KEY"], env: [{ name: "HOST", value: "127.0.0.1" }], notes: [], confidence: "high", hasDockerfile: false, ...o,
});

test("a detected project becomes a draft, and what already runs takes priority", () => {
  const base = { id: "shop", dir: "/var/www/shop", owner: "deploy" };
  const plain = specFromDetected(base, found(), { repo: "https://github.com/a/b.git", branch: "main" });
  assert.deepEqual([plain.serve, plain.supervisor, plain.port, plain.runtime, plain.version, plain.steps.install, plain.autoDeploy], ["process", "systemd", 3000, "node", "20", "npm ci", true]);
  assert.equal(plain.intervalMin, 5);
  assert.equal(blankSpec({ ...base, autoDeploy: false }).autoDeploy, false);
  const st = specFromDetected(base, found({ serve: "static", port: 3000, publishDir: "dist" }), { repo: "", branch: "" });
  assert.deepEqual([st.supervisor, st.port, st.publishDir], ["none", null, "dist"]);
  const onPort = specFromDetected(base, found(), { repo: "", branch: "", port: 4100, adoption: adopt({ pid: 9, cwd: "/x", cmd: "node", supervisor: "systemd", unit: "api.service" }, "") });
  assert.deepEqual([onPort.port, onPort.supervisor, onPort.unit], [4100, "systemd", "api.service"]);
});

test("adopting a running program", () => {
  const proc = (supervisor: "systemd" | "pm2" | "docker" | "none") => ({ pid: 7, cwd: "/a", cmd: "node a.js", supervisor, unit: supervisor === "systemd" ? "a.service" : "" });
  assert.equal(adopt(null, "").note, "");
  assert.deepEqual([adopt(proc("systemd"), "").spec.unit, adopt(proc("systemd"), "").warn], ["a.service", false]);
  assert.deepEqual([adopt(proc("pm2"), "api").spec.pm2Name, adopt(proc("pm2"), "api").warn], ["api", false]);
  assert.equal(adopt(proc("pm2"), "").warn, true, "a PM2 name is needed to reload it");
  assert.equal(adopt(proc("docker"), "").spec.serve, "container");
  const bare = adopt(proc("none"), "");
  assert.deepEqual([bare.spec.supervisor, bare.warn], ["none", true]);
});

test("variables the project documents are offered, not repeated", () => {
  const s = envSuggestions(found(), [{ name: "APP_KEY", value: "x" }]);
  assert.deepEqual(s, [{ name: "HOST", value: "127.0.0.1" }, { name: "DATABASE_URL", value: "" }]);
  assert.deepEqual(envSuggestions(null, []), []);
});

test("a failed log is explained in plain words", () => {
  const cases: [string, string][] = [
    ["Another deploy is already running.", "busy"],
    ["The folder has local changes to tracked files, so nothing was deployed.", "dirty"],
    ["The folder has commits that are not on origin/main, so it cannot be fast-forwarded.", "diverged"],
    ["fatal: Authentication failed for 'https://github.com/a/b.git/'", "auth"],
    ["Could not fetch from the repository. Check that the server is allowed to read it.", "auth"],
    ["The branch dev was not found on the remote.", "branch"],
    ["Error: listen EADDRINUSE: address already in use :::3000", "port"],
    ["Could not restart api.service. Save the deploy again to repair the permission.", "restart-perm"],
    ["sudo: a password is required", "restart-perm"],
    ["npm ERR! ENOSPC: no space left on device, write", "disk"],
    ["FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory", "memory"],
    ["npm error Missing script: \"build\"", "script"],
    ["npm ERR! code ERESOLVE", "peer"],
    ["sh: 1: composer: not found", "notfound"],
    ["EACCES: permission denied, mkdir '/var/www/shop/node_modules'", "eacces"],
    ["api.service is not running. Last log lines:", "health"],
  ];
  for (const [log, id] of cases) assert.equal(explainFailure(log)?.id, id, log);
  assert.equal(explainFailure("all fine"), null);
  assert.equal(explainFailure("sh: 1: composer: not found")?.detail.includes("composer"), true);
  assert.equal(explainFailure("EADDRINUSE")?.go, "runtime");
  assert.equal(explainFailure("npm: command not found")?.go, "runtime");
  assert.equal(explainFailure("npm error Missing script: \"build\"")?.go, "scripts");
});

test("the stage that failed is read from the log", () => {
  assert.equal(failedStage("==> build\nboom\nThe build step failed.\n"), "build");
  assert.equal(failedStage("The health check step failed."), "health check");
  assert.equal(failedStage("fine"), null);
});

test("what was found in a repository reads as a sentence", () => {
  const d = (o: Partial<Detected>): Detected => ({ language: "node", framework: "Next.js", runtime: "node", version: "20", serve: "process", port: 3000, publishDir: "", steps: spec().steps, services: [], envNames: [], env: [], notes: [], confidence: "high", hasDockerfile: false, ...o });
  assert.equal(foundText(d({})), "Looks like a Next.js project using Node 20. The build and start commands are set up next.");
  assert.match(foundText(d({ framework: "Express", runtime: "", version: "" })), /^Looks like an Express project\./);
  assert.match(foundText(d({ framework: "", language: "unknown", confidence: "low" })), /look at the project once the code is on the server/);
});

const site = (o: Partial<Site> = {}): Site => ({ id: "s1", server: "nginx", name: "shop", file: "/etc/nginx/sites-available/shop", enabled: true, canToggle: true, domains: ["shop.test"], root: "/var/www/shop", ports: ["80"], ssl: false, kind: "static", upstream: null, cert: null, ...o });

test("a website matches only an exact published directory and compatible runtime", () => {
  const files = info({spec: spec({serve:"static", dir:"/srv/shop", publishDir:"."})});
  const php = info({spec: spec({serve:"php-fpm", dir:"/srv/shop", publishDir:"public"})});
  assert.equal(deployOf(site({root:"/srv/shop/"}), [files]), files);
  assert.equal(deployOf(site({root:"/srv/shop/assets"}), [files]), null);
  assert.equal(deployOf(site({root:"/srv/shop/public",kind:"php"}), [files,php]), php);
  assert.equal(deployOf(site({root:"/srv/shop/public"}), [php]), null);
  assert.equal(deployOf(site(), [info()]), null);
});

test("a relative root is not a project folder", () => {
  // nginx resolves `root html;` against its own prefix: it must not equal a deploy whose folder is /html
  const html = info({ spec: spec({ serve: "static", dir: "/html", publishDir: "." }) });
  assert.equal(deployOf(site({ root: "html" }), [html]), null);
  assert.equal(deployOf(site({ root: "/html" }), [html]), html);
  assert.deepEqual(siteCandidates(site({ root: "./html" }), [html]), []);
});

test("a persistent link survives renaming and port changes without falling back to a different project", () => {
  const shop = info({id:"shop",spec:spec({port:3100})});
  const other = info({id:"other",spec:spec({port:3000})});
  const linked = site({name:"renamed", deploymentId:"shop", upstream:"http://127.0.0.1:3000"});
  assert.equal(deployOf(linked,[other,shop]),shop);
  assert.equal(deployOf(linked,[other]),null);
  assert.deepEqual(withoutSite([shop,other],[linked]), [other]);
});

test("legacy projects match by route independent of list order", () => {
  const parent = info({id:"shop",spec:spec({serve:"static"})});
  const child = info({id:"docs",spec:spec({serve:"static",appDir:"docs",publishDir:"dist"})});
  const app = info({id:"api",spec:spec({port:4000})});
  for (const list of [[parent,child,app],[app,child,parent]]) {
    assert.equal(deployOf(site({root:"/var/www/shop/docs/dist"}), list),child);
    assert.equal(deployOf(site({upstream:"http://localhost:4000"}), list),app);
    assert.equal(deployOf(site({upstream:"http://remote.test:4000"}), list),null);
    assert.deepEqual(withoutSite(list, []).map(d => d.id).sort(), ["api", "docs", "shop"]);
    assert.deepEqual(withoutSite(list, [site({root:"/var/www/shop/docs/dist"})]).map(d => d.id).sort(), ["api", "shop"]);
    assert.deepEqual(withoutSite(list, [site({upstream:"http://localhost:4000"}), site({id:"s2", root:"/var/www/shop/docs/dist"})]).map(d => d.id), ["shop"]);
  }
  assert.equal(deployOf(site({upstream:"http://localhost:4000"}),[app,{...app}]),null);
  assert.equal(deployOf(site(),[info({spec:null})]),null);
});

test("a free address is the site name and the server's IPv4 address in a sslip.io name", () => {
  assert.equal(previewName("shop", "203.0.113.7"), "shop.203-0-113-7.sslip.io");
  assert.equal(previewName(" My_Shop!! ", " 198.51.100.20 "), "my-shop.198-51-100-20.sslip.io");
  assert.equal(previewName("a".repeat(60), "1.2.3.4"), `${"a".repeat(40)}.1-2-3-4.sslip.io`);
  for (const ip of ["", "203.0.113", "203.0.113.256", "203.0.113.7.1", "a.b.c.d", "2001:db8::1", "203.0.113.07", "203.0.113.7; rm"]) assert.equal(previewName("shop", ip), null, ip);
  assert.equal(previewName("---", "1.2.3.4"), null);
  assert.ok(isFreeName("shop.203-0-113-7.sslip.io") && isFreeName("SHOP.1-2-3-4.SSLIP.IO.") && !isFreeName("shop.example.com") && !isFreeName("sslip.io.example.com"));
});

test("script and variable limits count UTF-8 bytes", () => {
  const steps = {...spec().steps, build: "x".repeat(8193)};
  assert.match(specProblem(spec({steps})) ?? "", /8 KB/);
  assert.match(envProblem([{name:"LABEL", value:"\u00e9".repeat(2049)}]) ?? "", /4 KB/);
  assert.equal(envProblem([{name:"LABEL", value:"\u00e9".repeat(2048)}]), null);
});

test("script review shows the changed range for edits, additions and removal", () => {
  assert.equal(scriptChanges("a\nb\nc", "a\nx\nc"), "Line 2\n- b\n+ x");
  assert.equal(scriptChanges("a\nc", "a\nb\nc"), "Line 2\n+ b");
  assert.equal(scriptChanges("a", ""), "Line 1\n- a");
  assert.equal(scriptChanges("a", "a"), "");
});

test("only an upstream on this server can be a program running here", () => {
  for (const up of ["http://127.0.0.1:3000", "127.0.0.1:3000", "http://localhost:3000/app", "https://[::1]:3000", "[::1]:3000", "HTTP://LOCALHOST:3000", "http://127.0.0.2:3000"]) assert.equal(isLocalUpstream(up), true, up);
  for (const up of ["http://10.0.0.5:3000", "http://remote.test:3000", "http://localhost.evil.test:3000", "http://127.0.0.1.evil.test:3000", "http://[2001:db8::1]:3000", "unix:/run/app.sock", "http://localhost", "", null, undefined]) assert.equal(isLocalUpstream(up), false, String(up));
  const app = info({ id: "api", spec: spec({ port: 3000 }) });
  assert.equal(deployOf(site({ upstream: "http://127.0.0.1:3000" }), [app]), app);
  assert.equal(deployOf(site({ upstream: "127.0.0.1:3000" }), [app]), app, "a scheme-less upstream is the same");
  assert.equal(deployOf(site({ upstream: "http://[::1]:3000" }), [app]), app);
  assert.equal(deployOf(site({ upstream: "http://10.0.0.5:3000" }), [app]), null, "the same port on another machine is not this app");
});

test("a website forwarding to several upstreams stands for none of them", () => {
  const app = info({ id: "api", spec: spec({ port: 3000 }) });
  const pool = site({ upstream: "http://127.0.0.1:3000", upstreamCount: 3 } as Partial<Site>);
  assert.deepEqual(siteCandidates(pool, [app]), []);
  assert.equal(deployOf(site({ upstream: "http://127.0.0.1:3000", upstreamCount: 1 } as Partial<Site>), [app]), app);
  assert.equal(deployOf(site({ upstream: "http://127.0.0.1:3000" }), [app]), app, "an older server does not say: one");
  // the explicit marker is the user's own link, and still holds
  assert.equal(deployOf(site({ deploymentId: "api", upstreamCount: 2 } as Partial<Site>), [app]), app);
});

test("a lost connection is said to be one, and not to mean the work did not run", () => {
  for (const log of ["client_loop: send disconnect: Broken pipe", "Connection reset by peer", "ssh: connect to host x port 22: Connection timed out", "Connection to 203.0.113.7 closed.", "process exited with status 255"]) {
    const e = explainFailure(log);
    assert.equal(e?.id, "connection", log);
    assert.equal(`${e!.title}. ${e!.detail}`, "Connection lost. The server may still be running this: check History before running it again.");
  }
  assert.equal(explainFailure("", 255)?.id, "connection", "ssh's own exit status");
  assert.equal(explainFailure("", 1), null);
  // a specific cause in the log wins over the generic one
  assert.equal(explainFailure("sh: 1: composer: not found\nConnection to x closed.")?.id, "notfound");
  assert.equal(explainFailure("The build step failed.\nnpm ERR! 255 errors")?.id ?? null, null);
});
