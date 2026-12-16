import assert from "node:assert/strict";
import test from "node:test";
import type { DeployInfo, DeploySpec } from "../types/deploy.ts";
import type { Site } from "../types/manage.ts";
import { blankSpec } from "./deploy.ts";
import { buildRows, busyReason, keepDraft, launchTarget, linkSites, listFocusTarget, sectionOf, needsSudoFor, orphans, pickPm2Group, pickSel, selKey, sharedLinkIds, siteOfDeploy, staleLink, viewOf } from "./links.ts";
import type { RowOptions } from "./links.ts";

const spec = (o: Partial<DeploySpec> = {}): DeploySpec => blankSpec({ id: "shop", dir: "/var/www/shop", owner: "deploy", serve: "process", supervisor: "systemd", port: 3000, ...o });
const dep = (id: string, o: Partial<DeploySpec> = {}, rest: Partial<DeployInfo> = {}): DeployInfo => ({ id, spec: spec({ id, ...o }), last: null, history: [], head: "", branch: "main", subject: "", dirty: 0, pinned: "", bad: "", checked: 0, auto: false, service: "active", ...rest });
const site = (o: Partial<Site> = {}): Site => ({ id: "s1", server: "nginx", name: "shop", file: "/etc/nginx/sites-available/shop", enabled: true, canToggle: true, domains: ["shop.test"], root: null, ports: ["80"], ssl: false, kind: "proxy", upstream: null, cert: null, ...o });
const opts = (o: Partial<RowOptions> = {}): RowOptions => ({ query: "", filter: "all", order: "server", pins: [], siteName: (s) => s.domains[0] || s.name, kindLabel: (k) => k, ...o });

/** every order of a short list */
const orders = <T>(xs: T[]): T[][] => (xs.length <= 1 ? [xs] : xs.flatMap((x, i) => orders([...xs.slice(0, i), ...xs.slice(i + 1)]).map((rest) => [x, ...rest])));
const ids = (xs: { id: string }[]) => xs.map((x) => x.id);

const api = dep("api", { port: 4000 });
const docs = dep("docs", { serve: "static", supervisor: "none", port: null, dir: "/srv/mono", appDir: "docs", publishDir: "dist" });
const blog = dep("blog", { serve: "static", supervisor: "none", port: null, dir: "/srv/mono", appDir: "blog", publishDir: "dist" });

test("what a website is does not depend on the order of the lists", () => {
  const sites = [
    site({ id: "a", name: "a", upstream: "http://127.0.0.1:4000" }),
    site({ id: "d", name: "d", kind: "static", root: "/srv/mono/docs/dist" }),
    site({ id: "b", name: "b", kind: "static", root: "/srv/mono/blog/dist" }),
  ];
  for (const d of orders([api, docs, blog])) {
    for (const s of orders(sites)) {
      const links = linkSites(s, d);
      assert.deepEqual(Object.fromEntries(sites.map((x) => [x.id, links.of(x).deploy?.id])), { a: "api", d: "docs", b: "blog" });
      assert.deepEqual(orphans(d, links), []);
    }
  }
});

test("two projects on one port or in one folder are each ambiguous, and listed as such rather than as projects without a website", () => {
  const one = dep("one", { port: 3000 });
  const two = dep("two", { port: 3000 });
  const lonely = dep("lonely", { port: 5000 });
  const web = site({ upstream: "http://localhost:3000" });
  for (const d of orders([one, two, lonely])) {
    const links = linkSites([web], d);
    assert.equal(links.of(web).deploy, null);
    assert.equal(links.of(web).ambiguous, true);
    assert.deepEqual(ids(links.of(web).candidates).sort(), ["one", "two"]);
    const o = orphans(d, links);
    assert.deepEqual(o.map((x) => [x.deploy.id, x.ambiguous]).sort(), [["lonely", false], ["one", true], ["two", true]]);
    const rows = buildRows([web], d, opts());
    assert.equal(rows.find((r) => r.key === "w:s1")!.sub, "Ambiguous: review");
    assert.equal(rows.find((r) => r.key === "d:one")!.sub.startsWith("Ambiguous: review"), true);
    assert.equal(rows.find((r) => r.key === "d:lonely")!.sub.startsWith("No domain yet"), true);
    assert.equal(rows.find((r) => r.key === "d:one")!.ambiguous, true);
    assert.equal(viewOf({ k: "deploy", id: "one" }, [web], d)!.ambiguous, true, "no second website may be made for it");
    assert.equal(viewOf({ k: "deploy", id: "lonely" }, [web], d)!.ambiguous, false);
  }
  // the same in one shared folder
  const front = dep("front", { serve: "static", supervisor: "none", port: null, dir: "/srv/site", publishDir: "public" });
  const back = dep("back", { serve: "static", supervisor: "none", port: null, dir: "/srv/site", publishDir: "public" });
  const w = site({ kind: "static", root: "/srv/site/public" });
  const links = linkSites([w], [front, back]);
  assert.equal(links.of(w).deploy, null);
  assert.deepEqual(orphans([front, back], links).map((x) => x.ambiguous), [true, true]);
});

test("a remote upstream, a pool of upstreams and a relative root claim nothing", () => {
  const remote = site({ upstream: "http://10.0.0.5:3000" });
  const pool = site({ id: "p", upstream: "http://127.0.0.1:4000", upstreamCount: 2 } as Partial<Site>);
  const rel = site({ id: "r", kind: "static", root: "html" });
  const list = [api, dep("html", { serve: "static", supervisor: "none", port: null, dir: "/html", publishDir: "." }), dep("app", { port: 3000 })];
  const links = linkSites([remote, pool, rel], list);
  assert.equal(links.claimed.size, 0);
  assert.deepEqual(orphans(list, links).map((x) => x.ambiguous), [false, false, false]);
});

test("loopback upstreams are found with or without a scheme, and in IPv6", () => {
  for (const upstream of ["http://127.0.0.1:4000", "127.0.0.1:4000", "http://localhost:4000", "https://[::1]:4000", "[::1]:4000"]) {
    const w = site({ upstream });
    assert.equal(linkSites([w], [api]).of(w).deploy, api, upstream);
  }
});

test("a deployment that exists but cannot be read still belongs to its website, and is not offered as a new setup", () => {
  const broken: DeployInfo = { ...dep("shop"), spec: null };
  const w = site({ deploymentId: "shop" });
  const links = linkSites([w], [broken]);
  assert.equal(links.of(w).deploy, null);
  assert.equal(links.of(w).candidates.length, 0);
  assert.equal(staleLink(w, [broken]), false, "it is on the server: it is unreadable, not gone");
  assert.equal(staleLink(w, []), true, "its setup was removed");
  assert.equal(staleLink(site(), []), false);
  assert.deepEqual(orphans([broken], links).map((x) => x.deploy.id), ["shop"]);
});

test("two websites on one project: the enabled one stands for it, and both are counted", () => {
  const shop = dep("shop", { port: 3000 });
  const off = site({ id: "off", name: "off", enabled: false, upstream: "http://127.0.0.1:3000" });
  const on = site({ id: "on", name: "on", upstream: "http://127.0.0.1:3000" });
  for (const s of orders([off, on])) {
    const links = linkSites(s, [shop]);
    assert.equal(siteOfDeploy("shop", links)!.id, "on");
    assert.deepEqual(orphans([shop], links), []);
    assert.equal(pickSel("shop", s, [shop]) && (pickSel("shop", s, [shop]) as { id: string }).id, "on");
    const view = viewOf({ k: "deploy", id: "shop" }, s, [shop])!;
    assert.deepEqual([view.site!.id, view.users, view.key, view.ambiguous], ["on", 2, "w:on", false]);
    assert.equal(buildRows(s, [shop], opts()).filter((r) => r.sub.includes("shared by 2 websites")).length, 2);
  }
  // with both off, server order decides
  const both = [{ ...off, id: "x" }, { ...off, id: "y" }];
  assert.equal(siteOfDeploy("shop", linkSites(both, [shop]))!.id, "x");
});

test("two websites naming the same deployment in their own configuration cannot both own it", () => {
  const shop = dep("shop");
  const a = site({ id: "a", deploymentId: "shop" });
  const b = site({ id: "b", deploymentId: "shop" });
  const c = site({ id: "c", deploymentId: "other" });
  assert.deepEqual([...sharedLinkIds([a, b, c])], ["shop"]);
  for (const s of orders([a, b])) {
    const links = linkSites(s, [shop]);
    assert.equal(links.of(a).deploy, null);
    assert.equal(links.of(a).ambiguous, true);
    assert.equal(links.of(b).deploy, null);
    assert.deepEqual(orphans([shop], links).map((x) => x.ambiguous), [true]);
  }
  assert.equal(linkSites([a], [shop]).of(a).deploy, shop);
});

test("the list: websites first, then ambiguous and unlinked projects, searchable and filterable", () => {
  const shop = dep("shop", { port: 3000 }, { head: "0123456789", last: { at: 1, result: "ok", sha: "a", secs: 1, message: "ok" } });
  const web = site({ id: "w", upstream: "http://127.0.0.1:3000" });
  const bare = site({ id: "bare", name: "bare", domains: [], kind: "static", root: "/srv/other", ssl: true });
  const off = site({ id: "off", name: "off", domains: ["off.test"], enabled: false, kind: "php", root: "/srv/php" });
  const lone = dep("lone", { port: 9000, dir: "/srv/lone" });
  const rows = buildRows([bare, off, web], [lone, shop], opts());
  assert.deepEqual(rows.map((r) => r.key), ["w:bare", "w:off", "w:w", "d:lone"]);
  assert.equal(rows[0].sub, "static · HTTPS");
  assert.equal(rows[1].sub, "Off · php");
  assert.equal(rows[1].tone, "");
  assert.equal(rows[2].sub.startsWith("main · 0123456"), true);
  assert.deepEqual(buildRows([bare, off, web], [lone, shop], opts({ filter: "unlinked" })).map((r) => r.key), ["d:lone"]);
  assert.deepEqual(buildRows([bare, off, web], [lone, shop], opts({ filter: "off" })).map((r) => r.key), ["w:off"]);
  assert.deepEqual(buildRows([bare, off, web], [lone, shop], opts({ query: "SHOP" })).map((r) => r.key), ["w:w"]);
  assert.deepEqual(buildRows([bare, off, web], [lone, shop], opts({ query: "/srv/lone" })).map((r) => r.key), ["d:lone"], "a project is found by its folder");
  assert.deepEqual(buildRows([bare, off, web], [lone, shop], opts({ pins: ["w:w"] })).map((r) => r.key), ["w:w", "w:bare", "w:off", "d:lone"]);
  assert.deepEqual(buildRows([bare, off, web], [lone, shop], opts({ order: "name" })).slice(0, 3).map((r) => r.name), ["bare", "off.test", "shop.test"]);
});

test("a view follows its selection, and the launch from another window finds the project", () => {
  const web = site({ id: "w", upstream: "http://127.0.0.1:4000" });
  assert.equal(viewOf(null, [web], [api]), null);
  assert.deepEqual(viewOf({ k: "site", id: "w" }, [web], [api]), { mode: "view", site: web, deploy: api, key: "w:w", ambiguous: false, users: 1 });
  assert.equal(viewOf({ k: "site", id: "gone" }, [web], [api])!.site, null);
  assert.equal(viewOf({ k: "setup", siteId: "w" }, [web], [api])!.mode, "setup");
  assert.equal(viewOf({ k: "folder", target: { root: "/x", name: "x", port: null } }, [], [])!.key, "f:/x");
  assert.deepEqual(pickSel("api", [web], [api]), { k: "site", id: "w" });
  assert.deepEqual(pickSel("api", [], [api]), { k: "deploy", id: "api" });
  assert.equal(selKey(null), "");
  // a monorepo's apps share a top folder: the app's own folder is the precise answer
  for (const d of orders([docs, blog])) {
    assert.equal(launchTarget(d, { root: "/srv/mono/blog" })!.id, "blog");
    assert.equal(launchTarget(d, { root: "/srv/mono/docs" })!.id, "docs");
    assert.equal(launchTarget(d, { root: "/srv/mono" })!.id, d[0].id, "the top folder alone is shared: the first of them");
    assert.equal(launchTarget(d, { id: "blog", root: "/elsewhere" })!.id, "blog");
    assert.equal(launchTarget(d, { root: "/elsewhere" }), null);
  }
});

test("the project under edit stays put when one read of the server shows something else", () => {
  const shop = dep("shop");
  const sel = '{"k":"site","id":"w"}';
  const first = keepDraft({ sel, current: shop, held: null, dirty: false });
  assert.deepEqual([first.shown, first.stale, first.held?.info], [shop, false, shop]);
  const held = first.held;
  // the link goes ambiguous, the spec is unreadable for one read, or the website drops out: nothing to show
  for (const current of [null, { ...shop, spec: null }, dep("other")]) {
    const k = keepDraft({ sel, current, held, dirty: true });
    assert.equal(k.shown, shop);
    assert.equal(k.stale, true);
    assert.equal(k.held, held);
  }
  // an ordinary refresh of the same project is shown as it is
  const newer = dep("shop", { port: 3100 });
  const k = keepDraft({ sel, current: newer, held, dirty: true });
  assert.deepEqual([k.shown, k.stale], [newer, false]);
  // without edits, or after the user moved elsewhere, nothing is held on to
  assert.deepEqual([keepDraft({ sel, current: null, held, dirty: false }).shown, keepDraft({ sel, current: null, held, dirty: false }).held], [null, null]);
  assert.equal(keepDraft({ sel: '{"k":"site","id":"x"}', current: null, held, dirty: true }).shown, null);
  // an unreadable project is shown as unreadable when nothing is being edited
  const broken = { ...shop, spec: null };
  assert.equal(keepDraft({ sel, current: broken, held: null, dirty: false }).shown, broken);
});

test("the PM2 app on a port: the port decides, the folder only when it is unambiguous", () => {
  const g = (name: string, ports: number[], cwd: string) => ({ name, ports, cwd });
  const web = g("web", [3000], "/srv/mono");
  const worker = g("worker", [], "/srv/mono");
  const api2 = g("api", [4000], "/srv/mono");
  for (const groups of orders([web, worker, api2])) {
    assert.equal(pickPm2Group(groups, 3000, "/srv/mono")!.name, "web", "two apps in one folder: the port tells");
    assert.equal(pickPm2Group(groups, 4000, "/srv/mono")!.name, "api");
    assert.equal(pickPm2Group(groups, 9999, "/srv/mono"), null, "three apps in the folder, none on the port: ask");
    assert.equal(pickPm2Group(groups, null, "/srv/mono"), null);
  }
  assert.equal(pickPm2Group([web, g("solo", [], "/srv/solo")], 9999, "/srv/solo")!.name, "solo", "one app in the folder");
  assert.equal(pickPm2Group([g("a", [3000], "/x"), g("b", [3000], "/y")], 3000, "/x"), null, "two apps claim the port");
  assert.equal(pickPm2Group([web], 3000, undefined)!.name, "web");
  assert.equal(pickPm2Group([web], 1, undefined), null);
});

test("a change is refused for one reason, whichever way it was asked for", () => {
  assert.equal(busyReason({ error: "", running: false, changing: false }), null);
  assert.match(busyReason({ error: "x", running: true, changing: true })!, /Refresh/);
  assert.match(busyReason({ error: "", running: true, changing: true })!, /already running/);
  assert.match(busyReason({ error: "", running: false, changing: true })!, /still being saved/);
});

test("deploying as another account needs Sudo unless the session is that account or root", () => {
  assert.equal(needsSudoFor("deploy", "deploy", false, false), false);
  assert.equal(needsSudoFor("deploy", "me", false, false), true);
  assert.equal(needsSudoFor("deploy", "me", true, false), false);
  assert.equal(needsSudoFor("deploy", "root", false, true), false);
});

test("the list keys step, stop at the ends and jump", () => {
  assert.equal(listFocusTarget("ArrowDown", 0, 3), 1);
  assert.equal(listFocusTarget("ArrowDown", 2, 3), 2);
  assert.equal(listFocusTarget("ArrowUp", 0, 3), 0);
  assert.equal(listFocusTarget("ArrowUp", 2, 3), 1);
  assert.equal(listFocusTarget("Home", 2, 3), 0);
  assert.equal(listFocusTarget("End", 0, 3), 2);
  assert.equal(listFocusTarget("ArrowDown", -1, 3), 0);
  assert.equal(listFocusTarget("Enter", 1, 3), null);
  assert.equal(listFocusTarget("End", 0, 0), null);
});

test("section headings sit above the first website and the first project without one", () => {
  const r = (key: string) => ({ key } as never);
  const rows = [r("w:a"), r("w:b"), r("d:x"), r("d:y")];
  assert.deepEqual(rows.map((_, i) => sectionOf(rows, i)), ["websites", "", "projects", ""]);
  const only = [r("d:x")];
  assert.equal(sectionOf(only, 0), "projects");
});

// Acceptance row 3: nested directories, same names, shared and remote ports. Change the list order and refresh while editing:
// the right project always wins, or nothing is offered when it is ambiguous, and an edit in progress never disappears.
test("acceptance: one busy server, every order of its lists, a refresh while editing", () => {
  // nested folders: /srv/mono is one repository holding two apps, and /srv/mono/docs also holds a project of its own
  const mono = dep("mono", { serve: "static", supervisor: "none", port: null, dir: "/srv/mono", publishDir: "site" });
  const nested = dep("nested", { serve: "static", supervisor: "none", port: null, dir: "/srv/mono/docs", publishDir: "site" });
  // a site that builds releases: its web server reads the code folder before it is pointed at the link, the link after
  const rel = dep("rel", { serve: "static", supervisor: "none", port: null, dir: "/var/www/rel", publishDir: "dist", releases: true });
  // one port, two projects
  const twinA = dep("twin-a", { port: 3100 });
  const twinB = dep("twin-b", { port: 3100 });
  // a port on another machine: the project that listens here on 3000 is not that website
  const local3000 = dep("local-3000", { port: 3000 });
  const deploys = [mono, nested, rel, twinA, twinB, local3000, api];
  const sites = [
    site({ id: "m", name: "m", kind: "static", root: "/srv/mono/site" }),
    site({ id: "n", name: "n", kind: "static", root: "/srv/mono/docs/site" }),
    site({ id: "r1", name: "r1", kind: "static", root: "/var/www/rel/dist" }),
    site({ id: "r2", name: "r2", kind: "static", root: "/var/www/rel-releases/current/dist", enabled: false }),
    site({ id: "t", name: "t", upstream: "http://127.0.0.1:3100" }),
    site({ id: "x", name: "x", upstream: "http://10.0.0.5:3000" }),
    site({ id: "a1", name: "same", upstream: "http://127.0.0.1:4000", domains: ["same.test"] }),
    site({ id: "a2", name: "same", upstream: "http://127.0.0.1:4000", domains: ["same.test"], server: "apache", file: "/etc/apache2/sites-available/same.conf", enabled: false }),
  ];
  const want = (links: ReturnType<typeof linkSites>) => Object.fromEntries(sites.map((s) => [s.id, links.of(s).deploy?.id ?? (links.of(s).ambiguous ? "?" : null)]));
  const expected = { m: "mono", n: "nested", r1: "rel", r2: "rel", t: "?", x: null, a1: "api", a2: "api" };
  const seen = new Set<string>();
  // 7 projects and 8 websites: sample the orders (all 5040 x 40320 would prove nothing more), always including both ends
  const some = <T,>(xs: T[], n: number) => orders(xs.slice(0, 5)).map((o) => [...o, ...xs.slice(5)]).filter((_, i, all) => i % Math.ceil(all.length / n) === 0);
  for (const d of some(deploys, 24)) {
    for (const s of some(sites, 24)) {
      const links = linkSites(s, d);
      assert.deepEqual(want(links), expected);
      for (const k of buildRows(s, d, opts()).map((r) => r.key).sort()) seen.add(k);
      // the folder shared by two projects answers to neither of them from a link by folder, and the app's own folder wins
      assert.equal(launchTarget(d, { root: "/srv/mono/docs" })!.id, "nested", "the folder of the nested project is its own, not its parent's");
      assert.equal(launchTarget(d, { root: "/srv/mono" })!.id, "mono");
      assert.equal(launchTarget(d, { root: "/var/www/rel-releases/current" })!.id, "rel", "a link from the current release's folder finds its project");
      // an ambiguous website offers no project to act on, and no second website may be made for its projects
      assert.equal(viewOf({ k: "site", id: "t" }, s, d)!.deploy, null);
      assert.equal(viewOf({ k: "deploy", id: "twin-a" }, s, d)!.ambiguous, true);
      assert.equal(viewOf({ k: "deploy", id: "twin-b" }, s, d)!.ambiguous, true);
      assert.equal(viewOf({ k: "site", id: "x" }, s, d)!.deploy, null, "a remote port claims nothing here");
      // the project that is edited
      assert.equal(viewOf({ k: "site", id: "r2" }, s, d)!.deploy!.id, "rel");
    }
  }
  // every website is listed, in every order
  for (const x of sites) assert.ok(seen.has("w:" + x.id), `website ${x.id} is in the list`);

  // the draft: the user is editing `rel` through its first website while the lists are refreshed in other orders,
  // then a second project takes its port... nothing in that sequence may swap or drop the draft
  const sel = selKey({ k: "site", id: "r1" });
  let held = keepDraft({ sel, current: viewOf({ k: "site", id: "r1" }, sites, deploys)!.deploy, held: null, dirty: false }).held;
  assert.equal(held!.info.id, "rel");
  const clash = dep("rel-clone", { serve: "static", supervisor: "none", port: null, dir: "/var/www/rel", publishDir: "dist" });
  const reads = [
    [deploys, sites], [[...deploys].reverse(), [...sites].reverse()], [[deploys[2], ...deploys.filter((x) => x !== deploys[2])], sites],
    [[...deploys, clash], sites],            // two projects now claim the folder: the website is ambiguous
    [[], sites],                             // an empty read of the server
    [deploys, sites.filter((x) => x.id !== "r1")], // the website briefly missing
  ] as const;
  for (const [d, s] of reads) {
    const view = viewOf({ k: "site", id: "r1" }, s as typeof sites, d as typeof deploys);
    const k = keepDraft({ sel, current: view?.deploy ?? null, held, dirty: true });
    assert.equal(k.shown?.id, "rel", "the draft is still the project that was being edited");
    held = k.held;
  }
});
