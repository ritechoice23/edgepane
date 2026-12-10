// Helpers for the Node (PM2) app and the Node site form: grouping, formatting, and the same checks the server runs
// (see deploy.rs), so a mistake shows next to the field instead of after a round trip.
import type { Site } from "../types/manage.ts";
import type { AppSpec, EnvVar, Pm2Project, Pm2Proc } from "../types/ops.ts";

export type Tone = "ok" | "warn" | "bad" | "";

export function tone(status: string): Tone {
  if (status === "online") return "ok";
  if (status === "errored") return "bad";
  if (status === "launching" || status === "stopping" || status === "waiting restart") return "warn";
  return "";
}

/** Worst first: what a group of workers shows when they do not agree. */
const ORDER = ["errored", "waiting restart", "launching", "stopping", "stopped", "online"];
const rank = (s: string) => {
  const i = ORDER.indexOf(s);
  return i < 0 ? ORDER.length : i;
};

/** One app. A cluster app is several PM2 processes with the same name; they are shown and controlled together. */
export interface Pm2Group {
  name: string;
  /** PM2 ids of every process of the app */
  ids: number[];
  procs: Pm2Proc[];
  status: string;
  cpu: number;
  mem: number;
  restarts: number;
  uptime: number | null;
  mode: "fork" | "cluster";
  /** how many processes run it (PM2 does not update its own `instances` after a scale) */
  count: number;
  ports: number[];
  cwd: string;
}

export function groupProcs(procs: Pm2Proc[]): Pm2Group[] {
  const by = new Map<string, Pm2Proc[]>();
  for (const p of procs) by.set(p.name, [...(by.get(p.name) || []), p]);
  return [...by.entries()]
    .map(([name, list]): Pm2Group => {
      const up = list.map((p) => p.uptime).filter((u): u is number => u !== null);
      return {
        name,
        ids: list.map((p) => p.id),
        procs: list,
        status: list.map((p) => p.status).sort((a, b) => rank(a) - rank(b))[0] || "",
        cpu: list.reduce((n, p) => n + p.cpu, 0),
        mem: list.reduce((n, p) => n + p.mem, 0),
        restarts: list.reduce((n, p) => n + p.restarts, 0),
        uptime: up.length ? Math.min(...up) : null,
        mode: list[0].mode,
        count: list.length,
        ports: [...new Set(list.flatMap((p) => p.ports))].sort((a, b) => a - b),
        cwd: list[0].cwd,
      };
    })
    .sort((a, b) => a.name.localeCompare(b.name));
}

export function fmtUptime(s: number | null): string {
  if (s === null) return "–";
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
  return `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h`;
}

export function fmtMem(b: number): string {
  if (b <= 0) return "–";
  if (b < 1024 * 1024) return `${Math.max(1, Math.round(b / 1024))} KB`;
  if (b < 1024 ** 3) return `${(b / 1024 / 1024).toFixed(b < 100 * 1024 * 1024 ? 1 : 0)} MB`;
  return `${(b / 1024 ** 3).toFixed(1)} GB`;
}

/** The port a proxy site forwards to, from its upstream address such as `http://127.0.0.1:3000/`. */
export function upstreamPort(upstream: string | null): number | null {
  const m = upstream?.match(/:(\d{1,5})(?:[/?#]|$)/);
  const n = m ? Number(m[1]) : NaN;
  return n > 0 && n < 65536 ? n : null;
}

/** The websites that forward to any of these ports. */
export function sitesOnPorts(ports: number[], sites: Site[]): Site[] {
  return sites.filter((s) => {
    const p = upstreamPort(s.upstream);
    return p !== null && ports.includes(p);
  });
}

// --------------------------------------------------------------------------- the start form

export const defaultSpec = (name = ""): AppSpec => ({
  name,
  mode: "auto",
  script: null,
  interpreter: null,
  cluster: false,
  instances: null,
  port: null,
  env: [],
  maxMemory: null,
  autorestart: true,
  install: true,
  build: null,
  ecosystem: false,
});

const NAME = /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/;
const ENV_NAME = /^[A-Za-z_][A-Za-z0-9_]{0,127}$/;
const FILE = /^(?![/-])(?!.*\.\.)[A-Za-z0-9_./-]{1,200}$/;

/** What is wrong with this start form, in words; null when the server would accept it. */
export function specProblem(s: AppSpec): string | null {
  if (!NAME.test(s.name)) return "Give the app a name: letters, numbers, - _ and .";
  if (s.mode === "npm" && s.script && !/^[A-Za-z0-9:_-]{1,64}$/.test(s.script)) return "The npm script name has invalid characters.";
  if ((s.mode === "script" || s.mode === "ecosystem") && !(s.script && FILE.test(s.script))) return "Enter the file to start, relative to the app folder.";
  if (s.cluster && s.mode !== "script" && s.mode !== "auto") return "Cluster mode needs a start file.";
  if (s.cluster && s.interpreter) return "Cluster mode only works with Node.";
  if (s.cluster && s.instances !== null && (s.instances < 1 || s.instances > 64)) return "Workers must be between 1 and 64.";
  if (s.port !== null && (s.port < 1 || s.port > 65535)) return "The port must be between 1 and 65535.";
  if (s.maxMemory && !/^\d{1,5}[KMG]$/.test(s.maxMemory)) return "The memory limit looks like 300M or 1G.";
  const seen = new Set<string>();
  for (const e of s.env) {
    if (!ENV_NAME.test(e.name)) return `“${e.name}” is not a valid variable name.`;
    if (seen.has(e.name)) return `${e.name} is set twice.`;
    seen.add(e.name);
    if (/[\r\n\0]/.test(e.value)) return `The value of ${e.name} must be one line.`;
  }
  if (s.build && /[\r\n\0]/.test(s.build)) return "The build command must be one line.";
  if (s.ecosystem && (s.mode === "auto" || s.mode === "ecosystem")) return "Choose how the app starts before saving it as a PM2 config file.";
  return null;
}

/** The spec to send: empty text fields become null, and settings that do not apply are dropped. */
export function cleanSpec(s: AppSpec): AppSpec {
  const t = (v: string | null) => (v && v.trim() ? v.trim() : null);
  const cluster = s.cluster && (s.mode === "script" || s.mode === "auto");
  return {
    ...s,
    name: s.name.trim(),
    script: s.mode === "auto" ? null : t(s.script),
    interpreter: s.mode === "script" && !cluster ? t(s.interpreter) : null,
    cluster,
    instances: cluster ? s.instances : null,
    maxMemory: t(s.maxMemory)?.toUpperCase() ?? null,
    build: t(s.build),
    env: s.env.filter((e) => e.name.trim()).map((e) => ({ name: e.name.trim(), value: e.value })),
    ecosystem: s.ecosystem && s.mode !== "auto" && s.mode !== "ecosystem",
  };
}

/** Read `KEY=value` lines (a .env file): comments, `export`, and quotes around the value are handled. */
export function parseEnv(text: string): { vars: EnvVar[]; skipped: number } {
  const vars: EnvVar[] = [];
  let skipped = 0;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith("#")) continue;
    const m = line.replace(/^export\s+/, "").match(/^([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*)$/);
    if (!m) {
      skipped++;
      continue;
    }
    let v = m[2];
    const q = v[0];
    if ((q === '"' || q === "'") && v.lastIndexOf(q) > 0) v = v.slice(1, v.lastIndexOf(q));
    else v = v.replace(/\s+#.*$/, "");
    const at = vars.findIndex((x) => x.name === m[1]);
    if (at >= 0) vars[at] = { name: m[1], value: v };
    else vars.push({ name: m[1], value: v });
  }
  return { vars, skipped };
}

/** Defaults a folder suggests for the start form. */
export function fromProject(p: Pm2Project, spec: AppSpec): AppSpec {
  const next = { ...spec };
  if (p.name && !spec.name) next.name = p.name.replace(/[^A-Za-z0-9_.-]+/g, "-").replace(/^[^A-Za-z0-9]+/, "").slice(0, 64);
  next.install = p.hasPackage && !p.installed;
  if (!spec.build && p.scripts.includes("build")) next.build = "npm run build";
  return next;
}

/** One line saying how an `auto` app would start, from what the folder holds. */
export function autoDescription(p: Pm2Project | null): string {
  if (!p) return "PM2 looks in the folder when it starts.";
  if (!p.exists) return "This folder does not exist on the server.";
  if (p.ecosystem) return `Starts from ${p.ecosystem}.`;
  if (p.scripts.includes("start")) return "Starts with npm start.";
  if (p.main) return `Starts ${p.main} (the main file in package.json).`;
  if (p.entry) return `Starts ${p.entry}.`;
  return "No start script, main file or PM2 config found: choose how it starts.";
}

/** Does a reboot bring PM2 back? `systemctl is-enabled` says "enabled"; anything else it prints means no. Silence means
 *  there is no systemd to ask. */
export function startupState(startup: string): "on" | "off" | "unknown" {
  const s = startup.trim();
  return s === "enabled" ? "on" : s ? "off" : "unknown";
}
