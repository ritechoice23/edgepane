import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";
import { build } from "vite";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { blankSpec as blank } from "../src/lib/deploy.ts";
import { normalizeSpec, specStatus } from "../src/lib/specNormal.ts";
import { redactOutput, registerSecrets, clearSecrets } from "../src/lib/siteOutput.ts";
import { hideAll, isRevealed, toggleReveal } from "../src/lib/envReveal.ts";

test("Websites renders every project, setup and standalone site tab", async () => {
  const outDir = await mkdtemp(resolve("node_modules/.websites-test-"));
  try {
    await build({
      logLevel: "error",
      build: {
        ssr: true, outDir, emptyOutDir: false,
        rollupOptions: {
          input: { project: "src/views/sites/Project.tsx", plain: "src/views/sites/Plain.tsx", deploy: "src/lib/deploy.ts" },
          output: { entryFileNames: "[name].mjs" },
        },
      },
    });
    const [{ default: Project }, { default: Plain }, { blankSpec }] = await Promise.all(
      ["project", "plain", "deploy"].map(name => import(pathToFileURL(resolve(outDir, name + ".mjs")).href))
    );
    const spec = blankSpec({ id: "demo", owner: "demo", dir: "/var/www/demo" });
    const info = { id: "demo", spec, history: [], head: "", subject: "", service: "", branch: "", dirty: 0, runnerCurrent: true };
    const site = { name: "demo", domains: ["demo.example.org"], file: "/etc/nginx/demo.conf", enabled: true,
      kind: "static", server: "nginx", root: spec.dir, logs: [] };
    const web = { site, certs: [], canHost: true };
    const ctx = { session: { isRoot: true } };
    const initial = { spec, env: [], adoption: { note: "", warn: false }, dirty: 0, adopted: false, detected: { ...spec, env: [], services: [], notes: [], confidence: "low" } };
    const render = (component, tab, props) => {
      const html = renderToStaticMarkup(createElement(component, { ctx, web, tab, ...props }));
      assert.match(html, /role="tabpanel"/);
      assert.equal(html.match(/aria-selected="true"/g)?.length, 1);
      assert.doesNotMatch(html, /\bmise\b/i);
      return html;
    };
    for (const tab of ["overview", "domains", "runtime", "logs", "settings"]) {
      const html = render(Plain, tab, {});
      if (tab === "settings") assert.match(html, /Delete website/);
    }
    for (const tab of ["overview", "domains", "history", "scripts", "environment", "runtime", "logs", "settings"]) {
      const html = render(Project, tab, { info, initial: null });
      if (tab === "settings") assert.match(html, /Keep deployment logs/);
      if (tab === "scripts") assert.match(html, /Deployment scripts/);
    }
    for (const tab of ["settings", "runtime", "scripts", "environment"]) {
      render(Project, tab, { info: null, initial });
    }
    assert.match(render(Plain, "overview", { matches: ["a", "b"] }), /Multiple deployments/);
    const running = { ...info, running: true, trusted: true };
    assert.match(render(Project, "overview", { info: running, initial: null }), /Queue deploy/);
    const queued = render(Project, "overview", { info: { ...running, queued: true }, initial: null });
    assert.match(queued, /A deploy is queued/);
    assert.doesNotMatch(queued, /Queue deploy/);
    const recovery = render(Project, "overview", { info: { ...info, envPending: true, interrupted: true }, initial: null });
    assert.match(recovery, /A deployment was interrupted/);
    assert.match(recovery, /An environment change is pending/);

    // every setting in Runtime and Settings is named for a screen reader: a label that points at a control that exists
    const named = (html, text) => {
      const label = new RegExp(`<label[^>]*for="([^"]+)"[^>]*>${text}</label>`).exec(html);
      assert.ok(label, `no label for ${text}`);
      const control = new RegExp(`<(?:input|select|textarea)[^>]* id="${label[1]}"`);
      assert.ok(control.test(html), `${text} points at nothing`);
    };
    const settings = render(Project, "settings", { info: null, initial });
    for (const text of ["Branch", "Repository", "Website folder in the repository"]) named(settings, text);
    const runtime = render(Project, "runtime", { info: null, initial });
    for (const text of ["Execution account", "Framework", "How it is served", "Health check"]) named(runtime, text);
    assert.doesNotMatch(render(Project, "environment", { info, initial: null }), /role="cell"/);

    // without Sudo, what changes the server is off and says why; as root it is on
    const plainUser = { session: { isRoot: false, user: "me" }, elevated: false };
    const off = renderToStaticMarkup(createElement(Project, { ctx: plainUser, web, tab: "settings", info: null, initial }));
    assert.match(off, /<button[^>]*disabled=""[^>]*title="[^"]*Sudo[^"]*"[^>]*>\s*Set up and deploy/);
    assert.doesNotMatch(render(Project, "settings", { info: null, initial }), /<button[^>]*disabled=""[^>]*>\s*Set up and deploy/);
  } finally {
    await rm(outDir, { recursive: true, force: true });
  }
});

// What the project tabs do between a keystroke and the server, without a screen.
test("a saved draft is not a conflict once the server has cleaned it, and its secrets stay out of the output", () => {
  const saved = blank({ id: "demo", owner: "demo", dir: "/var/www/demo" });
  saved.steps.build = "npm run build";
  // the person types a command and a trailing newline; the server stores what normalizeSpec says it stores
  const draft = { ...saved, steps: { ...saved.steps, build: "npm run build && npm test\n" } };
  const sent = normalizeSpec(draft);
  assert.equal(sent.steps.build, "npm run build && npm test");
  const afterSave = sent;
  assert.deepEqual(specStatus(draft, saved, afterSave), { dirty: true, conflict: false });
  assert.deepEqual(specStatus(afterSave, afterSave, afterSave), { dirty: false, conflict: false });
  // a different change by someone else is a conflict
  assert.equal(specStatus(draft, saved, { ...saved, branch: "release" }).conflict, true);

  // the variables loaded for this site are masked in a log that echoes them, and a reveal belongs to a name, not a row
  registerSecrets("srv:demo", ["s3cr3t-value-123"]);
  try {
    assert.equal(redactOutput("connecting with s3cr3t-value-123 ok"), "connecting with [hidden] ok");
  } finally {
    clearSecrets("srv:demo");
  }
  const shown = toggleReveal(hideAll, "API_TOKEN", 0);
  assert.equal(isRevealed(shown, "API_TOKEN", 0), true);
  assert.equal(isRevealed(shown, "DB_HOST", 0), false);
});
