import { api } from "../../api.ts";
import { adopt, projectDir, slugify, specFromDetected } from "../../lib/deploy.ts";
import { pickPm2Group } from "../../lib/links.ts";
import { groupProcs } from "../../lib/pm2.ts";
import type { Inspect } from "../../types/deploy.ts";
import type { Initial } from "./Project.tsx";

/** Where to look: a site's folder and the port its proxy forwards to. */
export interface Target {
  root: string;
  name: string;
  port: number | null;
  owner?: string;
  repo?: string;
  /** the connected GitHub account the code was fetched with */
  account?: string;
  /** where the website is inside the repository, when not at the top */
  appDir?: string;
}

export type Found =
  | { kind: "ready"; initial: Initial }
  /** nothing to deploy yet: the folder is missing, is not a repository, or has no remote */
  | { kind: "stop"; dir: string; title: string; text: string; clone?: boolean };

const base = (p: string) => p.replace(/\/+$/, "").split("/").pop() || "";

/** A name no other deploy on this server uses. */
export function uniqueId(want: string, taken: string[]): string {
  let id = want;
  for (let n = 2; taken.includes(id); n++) id = `${want.slice(0, 36)}-${n}`;
  return id;
}

/** Look at a folder (changing nothing) and turn what is found into the start of a deploy. */
export async function inspectTarget(serverId: string, t: Target, me: string, taken: string[]): Promise<Found> {
  let dir = t.root || projectDir(t.name);
  let r: Inspect = await api.siteInspect(serverId, dir, t.port, t.appDir);
  // the program on the port may live somewhere else than the folder we guessed
  const cwd = r.process?.cwd;
  if ((r.error || !r.top) && cwd && cwd !== dir && cwd.startsWith("/")) {
    dir = cwd;
    r = await api.siteInspect(serverId, dir, t.port, t.appDir);
  }
  if (r.error && t.appDir && r.top) return { kind: "stop", dir: r.top, title: "That folder is not in the repository", text: `There is no folder called ${t.appDir} at the top of ${r.top}. Check the name, or leave it empty if the website is at the top.` };
  if (r.error) return { kind: "stop", dir, title: "The code is not on this server yet", text: `There is no folder at ${dir}. Get the code from a repository first.`, clone: true };
  if (!r.top) return { kind: "stop", dir, title: "This folder is not a Git repository", text: `${dir} was not copied from a repository, so EdgePane has nothing to fetch updates from. Connecting an existing folder to a repository is not available yet. Clone the project into a new folder, or run git init and add the remote yourself.` };
  const repo = r.remote || t.repo || "";
  if (!r.remote) return { kind: "stop", dir: r.top, title: "The repository has no remote", text: `${r.top} is a Git repository, but it has no remote called origin to fetch from. Add one with git remote add origin <address>, then look again.` };

  const owner = t.owner || r.owner || me;
  let pm2Name = "";
  if (r.process?.supervisor === "pm2") {
    try {
      const l = await api.pm2List(serverId, owner);
      // the port decides; two apps in one folder (a monorepo) cannot be told apart by it, so then the name is asked for
      pm2Name = pickPm2Group(groupProcs(l.procs), t.port, r.process.cwd)?.name ?? "";
    } catch {
      /* the name is asked for instead */
    }
  }
  const adoption = adopt(r.process, pm2Name);
  const d = r.detected!;
  const id = uniqueId(slugify(t.name || base(r.top)), taken);
  const spec = specFromDetected({ id, dir: r.top, owner, appDir: t.appDir }, d, { repo, branch: r.branch === "HEAD" ? "" : r.branch, port: t.port, adoption });
  return { kind: "ready", initial: { spec, env: d.env.map((e) => ({ ...e })), detected: d, adoption: { note: adoption.note, warn: adoption.warn }, dirty: r.dirty, adopted: !!r.process, account: t.account } };
}
