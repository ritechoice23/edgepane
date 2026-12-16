// Helpers for the Websites window (its deploys): labels, how a deploy is summed up, the draft a detected project becomes,
// the same checks the server runs (see sitedeploy.rs) and plain-English help for a failed log.
import type { DeployInfo, DeploySpec, Detected, Inspect, Pair, RunResult, ServeKind, StageKey, Steps, Supervisor } from "../types/deploy.ts";
import type { Site } from "../types/manage.ts";
import { upstreamPort } from "./pm2.ts";

export type Tone = "ok" | "warn" | "bad" | "";

export const STAGES: { key: StageKey; label: string; hint: string; file: string }[] = [
  { key: "beforeInstall", label: "Before install", hint: "Runs first: install system tools, check something, set a variable.", file: "before_install" },
  { key: "install", label: "Install", hint: "Fetch dependencies.", file: "install" },
  { key: "build", label: "Build", hint: "Compile or bundle the project.", file: "build" },
  { key: "release", label: "Release", hint: "Migrations and cache warm-up. Runs before the app restarts.", file: "release" },
  { key: "start", label: "Start", hint: "The command that runs the app. It must listen on $PORT.", file: "start" },
  { key: "afterDeploy", label: "After deploy", hint: "Runs once the new version is live: warm a cache, tell someone.", file: "after_deploy" },
  { key: "onFailure", label: "On failure", hint: "Runs when a deploy fails, before it goes back to the last good version.", file: "on_failure" },
];

export const SERVE_LABEL: Record<ServeKind, string> = {
  static: "Static files",
  process: "App process",
  "php-fpm": "PHP",
  container: "Container",
};

export const SUPERVISOR_LABEL: Record<Supervisor, string> = {
  systemd: "systemd service",
  pm2: "PM2",
  none: "Not restarted by EdgePane",
};

/** Where EdgePane keeps the project folders it creates, so they are easy to find among everything else on a server. */
export const PROJECTS_ROOT = "/var/www/edgepane";

/** The folder for a project called this: inside PROJECTS_ROOT. */
export const projectDir = (name: string) => `${PROJECTS_ROOT}/${slugify(name)}`;

export const shortSha = (s: string) => (s ? s.slice(0, 7) : "");

export function resultTone(r: RunResult | string): Tone {
  return r === "ok" ? "ok" : r === "fail" ? "bad" : r === "rolledback" ? "warn" : "";
}

export function resultLabel(r: RunResult | string): string {
  return r === "ok" ? "Deployed" : r === "fail" ? "Failed" : r === "rolledback" ? "Rolled back" : r;
}

export function triggerLabel(t: string): string {
  return t === "auto" ? "Automatic" : t === "rollback" ? "Roll back" : "By hand";
}

export function intervalLabel(min: number): string {
  if (min < 60) return min === 1 ? "every minute" : `every ${min} minutes`;
  const h = min / 60;
  return h === 1 ? "every hour" : h === 24 ? "every day" : `every ${h} hours`;
}

export const INTERVALS = [1, 2, 5, 10, 15, 30, 60, 120, 360, 1440];

/** What the list shows for one deploy: the colour, a word, and why. */
export interface Summary {
  tone: Tone;
  label: string;
  detail: string;
}

export function summarize(d: DeployInfo): Summary {
  if (!d.spec) return { tone: "bad", label: "Unreadable", detail: "The saved deploy could not be read." };
  const last = d.last;
  if (d.service === "failed") return { tone: "bad", label: "Service failed", detail: "The service stopped with an error." };
  if (last?.result === "fail") return { tone: "bad", label: "Failed", detail: last.message };
  if (last?.result === "rolledback") return { tone: "warn", label: "Rolled back", detail: last.message };
  if (last?.message.startsWith("Warning:")) return { tone: "warn", label: "Deployed with warnings", detail: last.message };
  if (d.pinned) return { tone: "warn", label: "Paused", detail: "Automatic deploys wait after a roll back. Deploy the latest version to resume." };
  if (d.dirty > 0) return { tone: "warn", label: "Local changes", detail: `${d.dirty} changed file${d.dirty === 1 ? "" : "s"} in the folder. Deploys stop until they are committed or removed.` };
  if (!last) return { tone: "", label: "Not deployed yet", detail: "Run the first deploy." };
  if (d.service === "inactive" && d.spec.supervisor === "systemd") return { tone: "warn", label: "Stopped", detail: "The service is not running." };
  return { tone: "ok", label: "Deployed", detail: last.message };
}

// ------------------------------------------------------------------------ websites and their deploys

/** An upstream on this server itself: only then can a port on it be a program running here. A remote address says nothing about local processes. */
export const isLocalUpstream = (upstream: string | null | undefined): boolean =>
  !!upstream && /^(?:https?:\/\/)?(?:localhost|127(?:\.\d{1,3}){3}|\[::1\]):/i.test(upstream.trim());

/** How many upstreams the website forwards to. The server reports it; an older server does not, so an unknown count is one. */
export const upstreamCountOf = (site: Site): number => {
  const n = (site as Site & { upstreamCount?: number | null }).upstreamCount;
  return typeof n === "number" && n > 0 ? n : 1;
};

/** Only associate a unique routing match. A configuration name alone is not proof of ownership. */
export function siteCandidates(site: Site, deploys: DeployInfo[]): DeployInfo[] {
  if (site.deploymentId) return deploys.filter(d => d.id === site.deploymentId && d.spec);
  if (site.upstream) {
    // several upstreams (a load-balanced pool) do not stand for one program
    if (upstreamCountOf(site) > 1 || !isLocalUpstream(site.upstream)) return [];
    const port = upstreamPort(site.upstream);
    return port ? deploys.filter(d => d.spec?.port === port && ["process", "container"].includes(d.spec.serve)) : [];
  }
  // a relative root (nginx `root html;`) is relative to the server's prefix, not to any project folder
  if (!site.root || !site.root.startsWith("/") || !["static", "php"].includes(site.kind)) return [];
  const normal = (path: string) => path.split("/").filter(part => part && part !== ".").join("/");
  const root = normal(site.root);
  const matches = deploys.filter(d => {
    const s = d.spec;
    if (!s || s.serve !== (site.kind === "php" ? "php-fpm" : "static")) return false;
    // a site that builds releases is served from its current link once its web server is pointed there, and from the code folder before
    const dirs = [workDir(s), liveDir(s)].map(d => normal(d + "/" + s.publishDir));
    return !!root && dirs.some(dir => !!dir && root === dir);
  });
  return matches;
}

export function deployOf(site: Site, deploys: DeployInfo[]): DeployInfo | null {
  const matches = siteCandidates(site, deploys);
  return matches.length === 1 ? matches[0] : null;
}

export function withoutSite(deploys: DeployInfo[], sites: Site[]): DeployInfo[] {
  const linked = new Set(sites.map(site => deployOf(site, deploys)?.id));
  return deploys.filter(d => !linked.has(d.id));
}

// ------------------------------------------------------------------------ checks (as the server runs them)

export const validSiteId = (s: string) => /^[A-Za-z0-9][A-Za-z0-9_-]{0,39}$/.test(s);

/** Where a website's files are on the server: the repository folder, plus the folder inside it when the site is not at the top. */
export function workDir(s: Pick<DeploySpec, "dir" | "appDir">): string {
  const sub = (s.appDir || "").replace(/^\/+|\/+$/g, "");
  return sub ? `${s.dir.replace(/\/+$/, "")}/${sub}` : s.dir;
}

/** The folder that serves the website: the `current` link of its releases when it builds them, else where the code is. */
export function liveDir(s: Pick<DeploySpec, "dir" | "appDir" | "releases">): string {
  if (!s.releases) return workDir(s);
  const sub = (s.appDir || "").replace(/^\/+|\/+$/g, "");
  const base = `${s.dir.replace(/\/+$/, "")}-releases/current`;
  return sub ? `${base}/${sub}` : base;
}

/** The folder with all of a site's releases, next to its code folder. */
export const releasesDir = (s: Pick<DeploySpec, "dir">) => `${s.dir.replace(/\/+$/, "")}-releases`;

/** Whether a site can build releases: it must follow a link, so only static files and EdgePane's own systemd service. */
export function releasesAllowed(s: Pick<DeploySpec, "serve" | "supervisor" | "unit">): string | null {
  if (s.serve === "static") return null;
  if (s.serve === "process" && s.supervisor === "systemd" && !s.unit) return null;
  if (s.serve === "process" && s.supervisor === "systemd") return "This site runs an existing service. Releases need EdgePane's own service, which can follow the link.";
  if (s.serve === "process") return "Releases need a systemd service. PM2 and plain processes keep their own folder.";
  return "Releases work for static sites and apps run by EdgePane's systemd service.";
}

/** A short name made from a domain or a folder, usable as the id. */
export function slugify(s: string): string {
  const t = s.toLowerCase().replace(/^www\./, "").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40);
  return t || "site";
}

/** The free wildcard-DNS service whose names point at the IP written inside them. HTTP only. */
export const FREE_SUFFIX = ".sslip.io";

export const isFreeName = (domain: string) => domain.trim().replace(/\.$/, "").toLowerCase().endsWith(FREE_SUFFIX);

/** A free address, like `shop.203-0-113-7.sslip.io`, or null when the site name or the IPv4 address is no good. */
export function previewName(site: string, ip: string): string | null {
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(ip.trim());
  if (!m || m.slice(1).some((o) => Number(o) > 255 || (o.length > 1 && o.startsWith("0")))) return null;
  const label = site.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40).replace(/-+$/, "");
  return label ? `${label}.${m.slice(1).map(Number).join("-")}${FREE_SUFFIX}` : null;
}

/** The first thing wrong with a spec, in words, or null. Mirrors check_spec on the server. */
export function specProblem(s: DeploySpec): string | null {
  if (!validSiteId(s.id)) return "The name may only contain letters, numbers, - and _.";
  if (!s.dir.startsWith("/") || s.dir === "/" || /[\s'"`$\\;|&<>*?()[\]{}!#~]/.test(s.dir) || s.dir.split("/").includes("..")) return "The folder must be an absolute path without spaces or special characters.";
  if (s.owner === "root") return "Select an unprivileged deployment account in Runtime.";
  if (!/^[a-z_][a-z0-9_-]{0,31}$/.test(s.owner)) return "Enter the account that owns the code.";
  if (s.serve === "process" && s.supervisor !== "none" && !s.port) return "Enter the port the app listens on.";
  if (s.port !== null && (!Number.isInteger(s.port) || s.port < 1 || s.port > 65535)) return "The port is a number from 1 to 65535.";
  if (s.supervisor === "pm2" && s.pm2Name && !/^[A-Za-z0-9._-]+$/.test(s.pm2Name)) return "The PM2 name may only contain letters, numbers, - _ and .";
  if (s.version && !/^[A-Za-z0-9.-]{1,20}$/.test(s.version)) return "The version looks like 20 or 3.12.";
  if (s.healthUrl && !/^https?:\/\/[^\s'"`$\\]+$/.test(s.healthUrl)) return "The health check address must start with http:// or https://.";
  if (s.appDir && (/^\/|[\s'"`$\\;|&<>*?()[\]{}!#~]/.test(s.appDir) || s.appDir.split("/").includes(".."))) return "The folder in the repository is relative to its top, like apps/web, without spaces.";
  if (s.publishDir && (s.publishDir.startsWith("/") || s.publishDir.split("/").includes(".."))) return "The folder to publish is relative to the project, like dist.";
  if (s.releases) {
    const why = releasesAllowed(s);
    if (why) return why;
    if (s.dir.endsWith("/")) return "Write the folder without a trailing slash to use releases.";
    const shared = s.shared ?? [];
    if (shared.length > 20) return "Share at most 20 paths between releases.";
    for (const p of shared) {
      if (!p || p.startsWith("/") || /[\s'"`$\\;|&<>*?()[\]{}!#~]/.test(p) || p.split("/").some(x => x === ".." || x === "." || x === "" || x === ".git")) return `"${p}" cannot be shared: use a path inside the website like storage or public/uploads.`;
    }
  }
  const bytes = new TextEncoder();
  let total = 0;
  for (const stage of STAGES) {
    const script = s.steps[stage.key].replace(/\r\n?/g, "\n").trimEnd();
    const size = bytes.encode(script).length;
    if (size > 8192) return stage.label + " exceeds 8 KB.";
    if (/[\x00-\x08\x0b-\x1f\x7f-\x9f]/.test(script)) return stage.label + " contains unsupported control characters.";
    total += size;
  }
  if (total > 16384) return "Deployment scripts exceed 16 KB in total.";
  if (s.intervalMin < 1 || s.intervalMin > 1440 || (s.intervalMin < 60 && 60 % s.intervalMin !== 0) || (s.intervalMin >= 60 && (s.intervalMin % 60 !== 0 || 24 % (s.intervalMin / 60) !== 0))) return "Check every 1, 2, 3, 4, 5, 6, 10, 12, 15, 20, 30 minutes, or every 1, 2, 3, 4, 6, 8, 12 or 24 hours.";
  return null;
}

/** Keep common leading and trailing lines out of the script review. */
export function scriptChanges(before: string, after: string) {
  if (before === after) return "";
  const a = before ? before.split("\n") : [];
  const b = after ? after.split("\n") : [];
  let first = 0;
  while (first < a.length && a[first] === b[first]) first++;
  while (a.length > first && b.length > first && a.at(-1) === b.at(-1)) {
    a.pop();
    b.pop();
  }
  return ["Line " + (first + 1), ...a.slice(first).map(line => "- " + line), ...b.slice(first).map(line => "+ " + line)].join("\n");
}

export function envProblem(env: Pair[]): string | null {
  if (env.length > 100) return "Use at most 100 environment variables.";
  const bytes = new TextEncoder();
  const seen = new Set<string>();
  for (const e of env) {
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(e.name)) return `“${e.name || "(empty)"}” is not a valid variable name.`;
    if (bytes.encode(e.value).length > 4096) return e.name + " exceeds 4 KB.";
    if (seen.has(e.name)) return `${e.name} is set twice.`;
    seen.add(e.name);
    if (/[\r\n\0]/.test(e.value)) return `The value of ${e.name} must be one line.`;
  }
  return null;
}

/** `NAME=value` lines (an .env file, `export` allowed, quotes removed) as a list. Later lines win. */
export function parseDotenv(text: string): Pair[] {
  const out = new Map<string, string>();
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim().replace(/^export\s+/, "");
    if (!line || line.startsWith("#")) continue;
    const eq = line.indexOf("=");
    if (eq < 1) continue;
    const name = line.slice(0, eq).trim();
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) continue;
    let value = line.slice(eq + 1).trim();
    const q = value[0];
    if ((q === '"' || q === "'") && value.lastIndexOf(q) > 0) value = value.slice(1, value.lastIndexOf(q));
    else value = value.replace(/\s+#.*$/, "");
    out.set(name, value);
  }
  return [...out].map(([name, value]) => ({ name, value }));
}

export const emptySteps = (): Steps => ({ beforeInstall: "", install: "", build: "", release: "", start: "", afterDeploy: "", onFailure: "" });

export function blankSpec(o: Partial<DeploySpec> & Pick<DeploySpec, "id" | "dir" | "owner">): DeploySpec {
  return {
    appDir: "", repo: "", branch: "", language: "", framework: "", runtime: "", version: "", serve: "static", supervisor: "none", unit: "", pm2Name: "", port: null,
    publishDir: "", healthUrl: "", steps: emptySteps(), disabledStages: [], logRetention: 30, autoRollback: true, autoDeploy: true, intervalMin: 5, releases: false, keepReleases: 3, shared: [], ...o,
  };
}

/** What was found running on the site's port, and what to do about it. */
export interface Adoption {
  spec: Partial<DeploySpec>;
  /** a plain sentence about the running program, or "" */
  note: string;
  warn: boolean;
}

export function adopt(p: Inspect["process"], pm2Name: string): Adoption {
  if (!p) return { spec: {}, note: "", warn: false };
  switch (p.supervisor) {
    case "systemd":
      return { spec: { supervisor: "systemd", unit: p.unit }, note: `This site is served by the existing service ${p.unit}. EdgePane restarts it after a deploy and leaves its file alone.`, warn: false };
    case "pm2":
      return { spec: { supervisor: "pm2", pm2Name }, note: pm2Name ? `This site is served by the PM2 app ${pm2Name}. EdgePane reloads it after a deploy and keeps using PM2.` : "This site is served by an app under PM2. Enter its PM2 name so EdgePane can reload it.", warn: !pm2Name };
    case "docker":
      return { spec: { serve: "container", supervisor: "none" }, note: "This site is served from a Docker container. Check how it is brought up in Start.", warn: false };
    default:
      return { spec: { supervisor: "none" }, note: `A program (process ${p.pid}) is already serving this site and nothing restarts it. EdgePane will update the code but cannot restart it. Choose a systemd service to let EdgePane manage it, after you stop that program.`, warn: true };
  }
}

/** The draft a new deploy starts as: the detector's answer, with what the server already has taking priority. */
export function specFromDetected(base: Pick<DeploySpec, "id" | "dir" | "owner"> & { appDir?: string }, d: Detected, o: { repo: string; branch: string; port?: number | null; adoption?: Adoption }): DeploySpec {
  const serve = d.serve;
  const port = serve === "process" || serve === "container" ? (o.port ?? d.port) : null;
  return blankSpec({
    ...base,
    repo: o.repo,
    branch: o.branch,
    language: d.language,
    framework: d.framework,
    runtime: d.runtime,
    version: d.version,
    serve,
    supervisor: serve === "process" ? "systemd" : "none",
    port,
    publishDir: d.publishDir,
    steps: { ...d.steps },
    ...o.adoption?.spec,
  });
}

/** The names the project documents (an .env.example) that are not set yet, as empty rows to fill in. */
export function envSuggestions(d: Detected | null, have: Pair[]): Pair[] {
  const names = new Set(have.map((e) => e.name));
  const out: Pair[] = [];
  for (const e of d?.env ?? []) if (!names.has(e.name)) out.push({ ...e });
  for (const n of d?.envNames ?? []) if (!names.has(n) && !out.some((x) => x.name === n)) out.push({ name: n, value: "" });
  return out;
}

export const samePairs = (a: Pair[], b: Pair[]) => a.length === b.length && a.every((e, i) => e.name === b[i].name && e.value === b[i].value);
export const sameSpec = (a: DeploySpec | null, b: DeploySpec | null) => JSON.stringify(a) === JSON.stringify(b);

// ----------------------------------------------------------------------------------- failure help

export interface Explain {
  id: string;
  title: string;
  detail: string;
  /** a tab of the window that fixes it */
  go?: "runtime" | "settings" | "scripts" | "environment";
}

/** The SSH connection dropped mid-way: ssh's own exit status 255, a reset or closed connection, a broken pipe or a timeout. */
const CONNECTION_LOST = /\bexit(?:ed)?(?: with)?(?: status| code)? ?:? ?255\b|\bbroken pipe\b|\bconnection (?:was )?(?:lost|closed|reset|timed out)\b|\bconnection to \S+ (?:closed|lost|timed out)|\bpacket_write_wait\b|\b(?:ssh|connection|session)\b.{0,40}timed out/i;
const CONNECTION_HELP = "The server may still be running this: check History before running it again.";

const RULES: { id: string; test: RegExp; title: string; detail: (m: RegExpExecArray) => string; go?: Explain["go"] }[] = [
  { id: "busy", test: /Another deploy is already running/i, title: "A deploy is already running", detail: () => "Wait for it to finish, then try again." },
  { id: "dirty", test: /local changes to tracked files/i, title: "The folder has changes that are not in Git", detail: () => "Someone edited files on the server. Commit them, or restore them with git checkout, then deploy again. Nothing was overwritten." },
  { id: "diverged", test: /commits that are not on origin|cannot be fast-forwarded/i, title: "The server and the repository have drifted apart", detail: () => "The folder has commits the repository does not. Push them or reset the folder by hand, then deploy again. Nothing was overwritten." },
  { id: "auth", test: /could not (read|fetch)|Authentication failed|Permission denied \(publickey\)|could not read Username|repository not found|Invalid username or password/i, title: "The server could not read the repository", detail: () => "If it is private, connect your GitHub account with the GitHub button in the toolbar and get the code again. Public repositories need no access. Otherwise check the address and the branch name in Settings." },
  { id: "branch", test: /branch .* was not found on the remote|couldn't find remote ref|not on a branch/i, title: "The branch was not found", detail: () => "Check the branch name in Settings.", go: "settings" },
  { id: "port", test: /EADDRINUSE|address already in use|port is already allocated|Address already in use/i, title: "Another program is using the port", detail: () => "Stop the other program, or give this app a different port in Runtime.", go: "runtime" },
  { id: "restart-perm", test: /Could not restart .*service|sudo: a password is required|sudo: a terminal is required|no tty present/i, title: "EdgePane may not restart the service", detail: () => "The permission to restart it is missing. Save the deploy again in Settings to put it back.", go: "settings" },
  { id: "disk", test: /ENOSPC|No space left on device/i, title: "The server is out of disk space", detail: () => "Free some space (old logs, Docker images, caches), then deploy again." },
  { id: "memory", test: /JavaScript heap out of memory|Cannot allocate memory|Out of memory|\bKilled\b/i, title: "The server ran out of memory", detail: () => "The build needs more memory than the server has. Add swap space or build with a smaller toolchain, then try again." },
  { id: "script", test: /Missing script: ?"?([\w:.-]+)"?|npm ERR! missing script: ?([\w:.-]+)/i, title: "The project has no script with that name", detail: (m) => `package.json has no “${m[1] || m[2]}” script. Change the command in Scripts.`, go: "scripts" },
  { id: "peer", test: /ERESOLVE|peer dep|unable to resolve dependency tree/i, title: "Two dependencies cannot be installed together", detail: () => "npm found a version conflict. Fix it in package.json, or install with --legacy-peer-deps in Scripts.", go: "scripts" },
  { id: "notfound", test: /(?:sh: \d+: |: line \d+: |^)([\w./+-]+): (?:command )?not found/im, title: "A program the deploy needs is not installed", detail: (m) => `“${m[1]}” was not found for this account. Runtime lists what this site needs on the server, and installs what is missing with one click.`, go: "runtime" },
  { id: "eacces", test: /EACCES|Permission denied/i, title: "The account is not allowed to write there", detail: () => "The folder or a file in it belongs to another account. The deploy runs as the owner chosen in Runtime.", go: "runtime" },
  { id: "health", test: /health check did not pass|is not running\. Last log lines|The app is not running/i, title: "The app started but did not stay up", detail: () => "The new version did not answer, so the old one was put back. Read the last lines of the log above for the reason." },
  { id: "env", test: /(?:Missing|Undefined|Required).{0,40}(?:environment variable|env var)|is not set\b/i, title: "A setting the app needs is missing", detail: () => "Add it in Environment, then deploy again.", go: "environment" },
  // last: a dropped connection can cut any step short, so every specific cause above is tried first
  { id: "connection", test: CONNECTION_LOST, title: "Connection lost", detail: () => CONNECTION_HELP },
];

/** The first known cause found in a deploy's log, in plain words; null when none matches. `code` is the job's exit code: 255 is how ssh reports that it lost the connection. */
export function explainFailure(log: string, code?: number): Explain | null {
  const text = log.length > 60000 ? log.slice(-60000) : log;
  for (const r of RULES) {
    const m = r.test.exec(text);
    if (m) return { id: r.id, title: r.title, detail: r.detail(m), go: r.go };
  }
  if (code === 255) return { id: "connection", title: "Connection lost", detail: CONNECTION_HELP };
  return null;
}

/** The stage that failed, from the log's own "The build step failed." line. */
export function failedStage(log: string): string | null {
  const m = /The (.+?) step failed\./.exec(log);
  return m ? m[1] : null;
}

/** What was found in a repository through the Git host, in a sentence. */
export function foundText(d: Detected): string {
  const what = d.framework || d.language || "";
  if (!what || d.language === "unknown" || d.confidence === "low") return "EdgePane will look at the project once the code is on the server.";
  const rt = d.runtime && d.version ? ` using ${d.runtime[0].toUpperCase()}${d.runtime.slice(1)} ${d.version}` : "";
  return `Looks like ${/^[aeiou]/i.test(what) ? "an" : "a"} ${what} project${rt}. The build and start commands are set up next.`;
}
