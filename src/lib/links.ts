// How the Websites window ties websites (web server configurations) to deployments, and what each row, view and selection stands for.
// Pure functions, so the rules can be tested without the window.
import type { DeployInfo } from "../types/deploy.ts";
import type { Site } from "../types/manage.ts";
import type { Target } from "../views/sites/inspect.ts";
import { liveDir, shortSha, siteCandidates, summarize, workDir } from "./deploy.ts";
import { ago } from "./format.ts";

/** What is selected in the list. */
export type Sel =
  | { k: "site"; id: string }
  /** a project that has code on the server but no website yet */
  | { k: "deploy"; id: string }
  /** the review of what was found, before deploys are set up for a website */
  | { k: "setup"; siteId: string }
  /** the same, for a folder with no website */
  | { k: "folder"; target: Target };

export interface Row {
  key: string;
  sel: Sel;
  name: string;
  sub: string;
  tone: "" | "ok" | "warn" | "bad";
  off: boolean;
  /** a project more than one website, or more than one project, could be: it is not safe to act on it as if it had one */
  ambiguous?: boolean;
}

/** A stable text for a selection, to tell whether it changed. */
export const selKey = (sel: Sel | null): string => (sel ? JSON.stringify(sel) : "");

// ------------------------------------------------------------------------ links

/** Deployment ids that more than one website names with its own `deploymentId` (a copied configuration, say). Neither website can be said to own the deploy. */
export function sharedLinkIds(sites: Site[]): Set<string> {
  const seen = new Set<string>();
  const shared = new Set<string>();
  for (const s of sites) {
    if (!s.deploymentId) continue;
    if (seen.has(s.deploymentId)) shared.add(s.deploymentId);
    else seen.add(s.deploymentId);
  }
  return shared;
}

export interface Link {
  /** every project this website could be */
  candidates: DeployInfo[];
  /** the one project it is, or null when there is none or more than one */
  deploy: DeployInfo | null;
  /** it could be more than one project, or its project is named by another website too */
  ambiguous: boolean;
}

export function linkOf(site: Site, deploys: DeployInfo[], shared: Set<string> = new Set()): Link {
  const candidates = siteCandidates(site, deploys);
  const clash = !!site.deploymentId && shared.has(site.deploymentId);
  const unique = candidates.length === 1 && !clash;
  return { candidates, deploy: unique ? candidates[0] : null, ambiguous: candidates.length > 1 || (clash && candidates.length > 0) };
}

export interface Links {
  of: (site: Site) => Link;
  /** every project some website could be, uniquely or not */
  claimed: Set<string>;
  /** the websites that are uniquely a project, in server order, by project id */
  users: Map<string, Site[]>;
}

export function linkSites(sites: Site[], deploys: DeployInfo[]): Links {
  const shared = sharedLinkIds(sites);
  const byId = new Map<string, Link>();
  const claimed = new Set<string>();
  const users = new Map<string, Site[]>();
  for (const s of sites) {
    const link = linkOf(s, deploys, shared);
    byId.set(s.id, link);
    for (const d of link.candidates) claimed.add(d.id);
    if (link.deploy) users.set(link.deploy.id, [...(users.get(link.deploy.id) ?? []), s]);
  }
  return { of: (site) => byId.get(site.id) ?? linkOf(site, deploys, shared), claimed, users };
}

/** The website that stands for a project: an enabled one first, then server order. */
export function siteOfDeploy(deployId: string, links: Links): Site | null {
  const all = links.users.get(deployId) ?? [];
  return all.find((s) => s.enabled) ?? all[0] ?? null;
}

/** The projects no website is uniquely, each marked when some website could be it (so a new website would be a second one). */
export function orphans(deploys: DeployInfo[], links: Links): { deploy: DeployInfo; ambiguous: boolean }[] {
  return deploys.filter((d) => !links.users.has(d.id)).map((d) => ({ deploy: d, ambiguous: links.claimed.has(d.id) }));
}

/** True when the website's deployment is named in its configuration but is not among the deployments on the server (its setup was removed). */
export const staleLink = (site: Site, deploys: DeployInfo[]): boolean => !!site.deploymentId && !deploys.some((d) => d.id === site.deploymentId);

// ------------------------------------------------------------------------ rows

export interface RowOptions {
  query: string;
  filter: string;
  order: string;
  pins: string[];
  siteName: (s: Site) => string;
  kindLabel: (kind: string) => string;
}

export function buildRows(sites: Site[], deploys: DeployInfo[], o: RowOptions): Row[] {
  const links = linkSites(sites, deploys);
  const t = o.query.trim().toLowerCase();
  const out: Row[] = [];
  for (const s of sites) {
    const link = links.of(s);
    const d = link.deploy;
    if (t && ![s.name, ...s.domains, s.root, d?.spec?.dir, d?.id, d?.spec?.repo, d?.spec?.framework, d?.branch].join(" ").toLowerCase().includes(t)) continue;
    const sm = d ? summarize(d) : null;
    let sub: string;
    let tone: Row["tone"] = "ok";
    if (d && sm) {
      tone = sm.tone;
      sub = sm.tone === "bad" || sm.tone === "warn" ? sm.label : d.head ? `${d.branch || d.spec?.branch || "main"} · ${shortSha(d.head)}${d.last && sm.tone === "ok" ? ` · ${ago(d.last.at)}` : ""}` : sm.label;
      const n = links.users.get(d.id)?.length ?? 0;
      if (n > 1) sub += ` · shared by ${n} websites`;
    } else if (link.ambiguous) {
      tone = "warn";
      sub = "Ambiguous: review";
    } else {
      sub = `${o.kindLabel(s.kind)}${s.ssl ? " · HTTPS" : ""}`;
    }
    out.push({ key: `w:${s.id}`, sel: { k: "site", id: s.id }, name: o.siteName(s), sub: s.enabled ? sub : `Off · ${sub}`, tone: s.enabled ? tone : "", off: !s.enabled, ambiguous: link.ambiguous });
  }
  for (const { deploy: d, ambiguous } of orphans(deploys, links)) {
    if (t && ![d.id, d.spec?.dir, d.spec?.repo, d.spec?.framework, d.branch].join(" ").toLowerCase().includes(t)) continue;
    const sm = summarize(d);
    out.push({
      key: `d:${d.id}`,
      sel: { k: "deploy", id: d.id },
      name: d.id,
      sub: `${ambiguous ? "Ambiguous: review" : "No domain yet"} · ${sm.label}`,
      tone: ambiguous && sm.tone !== "bad" ? "warn" : sm.tone,
      off: false,
      ambiguous,
    });
  }
  return out
    .filter((r) => {
      if (o.filter === "attention") return r.tone === "bad" || r.tone === "warn";
      if (o.filter === "off") return r.off;
      if (o.filter === "unlinked") return r.key.startsWith("d:");
      return true;
    })
    .sort((a, b) => {
      const group = Number(b.key.startsWith("w:")) - Number(a.key.startsWith("w:"));
      const pinned = Number(o.pins.includes(b.key)) - Number(o.pins.includes(a.key));
      const attention = (r: Row) => Number(r.tone === "bad" || r.tone === "warn");
      return group || pinned || (o.order === "name" ? a.name.localeCompare(b.name) : o.order === "attention" ? attention(b) - attention(a) : 0);
    });
}

// ------------------------------------------------------------------------ views and selections

export interface View {
  mode: "view" | "setup";
  site: Site | null;
  deploy: DeployInfo | null;
  key: string;
  /** a project that more than one website, or website and project, could be: a second website must not be made for it */
  ambiguous: boolean;
  /** how many websites are this project */
  users: number;
}

export function viewOf(sel: Sel | null, sites: Site[], deploys: DeployInfo[]): View | null {
  if (!sel) return null;
  if (sel.k === "folder") return { mode: "setup", site: null, deploy: null, key: `f:${sel.target.root}`, ambiguous: false, users: 0 };
  if (sel.k === "setup") return { mode: "setup", site: sites.find((s) => s.id === sel.siteId) ?? null, deploy: null, key: `w:${sel.siteId}`, ambiguous: false, users: 0 };
  const links = linkSites(sites, deploys);
  if (sel.k === "site") {
    const site = sites.find((s) => s.id === sel.id) ?? null;
    const link = site ? links.of(site) : null;
    return { mode: "view", site, deploy: link?.deploy ?? null, key: `w:${sel.id}`, ambiguous: !!link?.ambiguous, users: link?.deploy ? links.users.get(link.deploy.id)?.length ?? 0 : 0 };
  }
  const deploy = deploys.find((d) => d.id === sel.id) ?? null;
  const site = deploy ? siteOfDeploy(deploy.id, links) : null;
  return { mode: "view", site, deploy, key: site ? `w:${site.id}` : `d:${sel.id}`, ambiguous: !!deploy && !site && links.claimed.has(deploy.id), users: deploy ? links.users.get(deploy.id)?.length ?? 0 : 0 };
}

/** The row that stands for a project: its website when it has one. */
export function pickSel(deployId: string, sites: Site[], deploys: DeployInfo[]): Sel {
  const dep = deploys.find((d) => d.id === deployId);
  const site = dep ? siteOfDeploy(dep.id, linkSites(sites, deploys)) : null;
  return site ? { k: "site", id: site.id } : { k: "deploy", id: deployId };
}

/** The project a link from another window means: by id, else by the folder it is in. A monorepo's apps share one top folder, so the folder of the app itself wins. */
export function launchMatches(deploys: DeployInfo[], launch: { id?: string; root?: string }): DeployInfo[] {
  if (launch.id) {
    const byId = deploys.filter((d) => d.id === launch.id);
    if (byId.length) return byId;
  }
  const root = launch.root;
  if (!root) return [];
  const worked = deploys.filter((d) => d.spec && (workDir(d.spec) === root || liveDir(d.spec) === root));
  return worked.length ? worked : deploys.filter((d) => d.spec?.dir === root);
}

export function launchTarget(deploys: DeployInfo[], launch: { id?: string; root?: string }): DeployInfo | null {
  return launchMatches(deploys, launch)[0] ?? null;
}

// ------------------------------------------------------------------------ drafts

export interface Held {
  /** the selection it was shown for */
  sel: string;
  info: DeployInfo;
}

/**
 * The project to show while it is being edited. Once the user has started editing, the project must not disappear from under the draft
 * because of one odd read of the server (unreadable settings, an ambiguous link, the website briefly missing, a link that moved).
 */
export function keepDraft(o: { sel: string; current: DeployInfo | null; held: Held | null; dirty: boolean }): { shown: DeployInfo | null; held: Held | null; stale: boolean } {
  const fresh = o.current?.spec ? o.current : null;
  if (o.dirty && o.held && o.held.sel === o.sel) {
    if (fresh && fresh.id === o.held.info.id) return { shown: fresh, held: { sel: o.sel, info: fresh }, stale: false };
    return { shown: o.held.info, held: o.held, stale: true };
  }
  return { shown: o.current, held: fresh ? { sel: o.sel, info: fresh } : null, stale: false };
}

// ------------------------------------------------------------------------ busy, sudo, processes

/** Why a change cannot start now, or null. One place so every entry (menu, keys, buttons, jobs) refuses the same way. */
export function busyReason(s: { error: string; running: boolean; changing: boolean }): string | null {
  if (s.error) return "Refresh the server before making changes.";
  if (s.running) return "Another website operation is already running.";
  if (s.changing) return "Another change to a website is still being saved. Wait for it to finish.";
  return null;
}

/** A deploy that runs as another account needs the administrator rights of the top bar's Sudo switch. */
export const needsSudoFor = (owner: string, me: string, elevated: boolean, isRoot: boolean): boolean => !elevated && !isRoot && owner !== me;

/** The PM2 app on a port. The port decides; the folder only when nothing else did and exactly one app is there. */
export function pickPm2Group<G extends { name: string; ports: number[]; cwd: string }>(groups: G[], port: number | null, cwd: string | undefined): G | null {
  const byPort = port === null ? [] : groups.filter((g) => g.ports.includes(port));
  if (byPort.length) return byPort.length === 1 ? byPort[0] : null;
  const byCwd = cwd ? groups.filter((g) => g.cwd === cwd) : [];
  return byCwd.length === 1 ? byCwd[0] : null;
}

/** Where list focus goes for a key press: arrows step (and stop at the ends), Home and End jump. Null when the key is not for the list. */
export function listFocusTarget(key: string, index: number, count: number): number | null {
  if (count <= 0) return null;
  const last = count - 1;
  const from = index < 0 ? 0 : index;
  if (key === "ArrowDown") return Math.min(last, index < 0 ? 0 : from + 1);
  if (key === "ArrowUp") return Math.max(0, from - 1);
  if (key === "Home") return 0;
  if (key === "End") return last;
  return null;
}

/** The section heading above each row of the sidebar: websites first, then the projects that have none. */
export function sectionOf(rows: Row[], i: number): "" | "websites" | "projects" {
  const r = rows[i];
  if (i === 0 && r.key.startsWith("w:")) return "websites";
  if (r.key.startsWith("d:") && (i === 0 || rows[i - 1].key.startsWith("w:"))) return "projects";
  return "";
}
