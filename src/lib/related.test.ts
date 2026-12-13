import assert from "node:assert/strict";
import { test } from "node:test";
import { openWebsiteWorkspace, preferredLog, sameUnit, serviceLogQuery, unitBase } from "./related.ts";
import type { Site } from "../types/manage.ts";
import type { OpenApp } from "../os/registry.tsx";

test("a site's error log is shown before its access log", () => {
  const access = { file: "/var/log/nginx/a.log", label: "Access log" };
  const error = { file: "/var/log/nginx/e.log", label: "Error log" };
  assert.equal(preferredLog([access, error]), error);
  assert.equal(preferredLog([access]), access);
  assert.equal(preferredLog([]), null);
  assert.equal(preferredLog(undefined), null);
});

test("a service opens the journal filtered to its unit", () => {
  assert.deepEqual(serviceLogQuery("nginx.service"), { file: "", unit: "nginx.service", since: "1h" });
});

test("unit names match with or without the .service suffix", () => {
  assert.equal(unitBase("sshd.service"), "sshd");
  assert.ok(sameUnit("Nginx", "nginx.service"));
  assert.ok(!sameUnit("nginx", "nginx-extra.service"));
});

test("the website workspace opens its config and logs on opposite sides", () => {
  const site: Site = { id: "apache:site.conf", file: "/etc/httpd/conf.d/site.conf", server: "apache", name: "site.conf", enabled: true, canToggle: false, domains: ["example.test"], root: null, ports: ["80"], ssl: false, kind: "static", upstream: null, cert: null };
  const opened: Parameters<OpenApp>[] = [];
  const record: OpenApp = (...args) => { opened.push(args); };

  openWebsiteWorkspace(site, record);
  assert.deepEqual(opened.splice(0), [
    ["editor", { path: site.file }, "left"],
    ["logs", { query: { file: "", unit: "httpd.service", since: "1h" }, logSources: undefined, configPath: site.file }, "right"],
  ]);

  const logs = [{ file: "/var/log/httpd/site.log", label: "Error log" }];
  openWebsiteWorkspace({ ...site, logs }, record);
  assert.deepEqual(opened[1], ["logs", { query: { file: logs[0].file }, logSources: logs, configPath: site.file }, "right"]);
});
