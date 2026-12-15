import assert from "node:assert/strict";
import test from "node:test";
import { domainDefaults } from "./domainTarget.ts";
import type { Sites, Site } from "../types/manage.ts";

const info: Sites = { sites: [], tools: [], servers: [{ name: "nginx", state: "inactive" }, { name: "apache", state: "active" }] };
test("a project uses its own port and the active server", () => {
  const result = domainDefaults({ name: "shop", kind: "proxy", port: 4173 }, info);
  assert.equal(result.preferred, "apache");
  assert.equal(result.port, 4173);
});
test("ambiguous routing does not silently select a server or invent port 3000", () => {
  const result = domainDefaults({ name: "shop", kind: "proxy" }, { ...info, servers: info.servers.map(s => ({ ...s, state: "active" })) });
  assert.equal(result.preferred, undefined);
  assert.equal(result.port, undefined);
});
test("folder sites avoid configuration collisions and ignore unsupported servers", () => {
  const result = domainDefaults({ name: "Shop.Web", kind: "php", root: "/srv/app", subdir: "public" },
    { ...info, sites: [{ name: "shop-web.conf" } as Site], servers: [info.servers[0], { name: "caddy", state: "active" }] });
  assert.equal(result.name, "shop-web-2");
  assert.equal(result.preferred, "nginx");
});
