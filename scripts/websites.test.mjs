import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";
import { build } from "vite";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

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
      render(Project, tab, { info: null, initial: { spec, env: [], adoption: { note: "", warn: false }, dirty: 0, adopted: false, detected: { ...spec, env: [], services: [], confidence: "low" } } });
    }
    assert.equal(spec.autoDeploy, true);
    assert.match(render(Plain, "overview", { matches: ["a", "b"] }), /Multiple deployments/);
  } finally {
    await rm(outDir, { recursive: true, force: true });
  }
});
