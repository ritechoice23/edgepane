// Presentation and attribution logic for the activity log and detected changes.
import type { AuditEntry, AuditSource } from "./types/core.ts";
import type { Change, ChangeKind } from "./types/security.ts";

/** The parts of a change these helpers read (a stored Change, or one already reviewed). */
export interface ChangeLike {
  section: string;
  change: string;
  key: string;
  before?: string | null;
  after?: string | null;
}

/** The parts of an audit entry used to explain a change. */
export type AuditRef = Pick<AuditEntry, "category" | "ok" | "source">;

export type Severity = "high" | "normal" | "low";

/** A change annotated by `review`; a "summary" row stands in for a long package list (see `summarizePackages`). */
export interface ReviewedChange<A extends AuditRef = AuditEntry> {
  section: string;
  change: ChangeKind | "summary";
  key: string;
  before?: string | null;
  after?: string | null;
  severity: Severity;
  via: A[];
  items?: ReviewedChange<A>[];
}

export const CATS = {
  files: ["Files", "#4aa3ff"], services: ["Services", "#a78bfa"], software: ["Packages", "#34d399"], sites: ["Websites", "#2dd4bf"], settings: ["Settings", "#94a3b8"],
  cron: ["Scheduled tasks", "#fb923c"], updates: ["Updates", "#60a5fa"], firewall: ["Firewall", "#fb7185"], users: ["Users", "#22d3ee"], power: ["Power", "#f87171"], time: ["Time", "#a78bfa"],
  process: ["Processes", "#fbbf24"], terminal: ["Terminal", "#9ca3af"], alert: ["Alerts", "#f59e0b"], session: ["Sessions", "#9ca3af"], restore: ["Restores", "#c084fc"],
  baseline: ["Baselines", "#9ca3af"], agent: ["Agent", "#e879f9"], database: ["Databases", "#f59e0b"], pm2: ["Node apps", "#4ade80"],
} satisfies Record<string, readonly [label: string, color: string]>;
export type CategoryId = keyof typeof CATS;
const cat = (c: string): readonly [string, string] | undefined => (Object.hasOwn(CATS, c) ? CATS[c as CategoryId] : undefined);
export const catLabel = (c: string) => cat(c)?.[0] || c;
export const catColor = (c: string) => cat(c)?.[1] || "#9ca3af";
export const SOURCES: Record<AuditSource, string> = { ui: "You", terminal: "You (terminal)", agent: "AI agent", system: "System" };

const SECTION_LABEL: Record<string, string> = { pkg: "Package", user: "User", group: "Group", port: "Port", svc: "Startup service", run: "Running service", file: "Config file", cron: "Crontab", fw: "Firewall rule", sys: "System" };
export const sectionLabel = (s: string) => SECTION_LABEL[s] || s;

// Which in-app actions can explain a detected change.
const EXPLAINED_BY: Record<string, string[]> = {
  pkg: ["software", "updates"], user: ["users"], group: ["users"], svc: ["services", "software"], run: ["services", "software", "power", "updates", "process"],
  file: ["files", "settings", "sites", "restore", "users", "software"], cron: ["cron", "restore"], fw: ["firewall"], port: ["services", "software", "firewall", "power"], sys: ["power", "updates", "time"],
};

/** Audit entries (made through this app) that plausibly caused `change`. Empty means it happened outside the app. */
export function explainedBy<A extends AuditRef>(change: ChangeLike, audits: A[]): A[] {
  const cats = EXPLAINED_BY[change.section] || [];
  return audits.filter((a) => a.ok && cats.includes(a.category) && (a.source === "ui" || a.source === "agent"));
}

const first = (v: unknown) => String(v ?? "").split(" ")[0];

function processName(v: string | null | undefined) {
  const m = /\(\("([^"]+)"/.exec(v || "");
  return m ? m[1] : v || "";
}

/** One-line description of a detected change. */
export function describe(c: ChangeLike) {
  const { section: s, change: k, key, before, after } = c;
  if (s === "pkg") return k === "added" ? `Installed ${key} ${after}` : k === "removed" ? `Removed ${key}` : `Updated ${key}: ${before} → ${after}`;
  if (s === "user") return k === "added" ? `New user ${key}` : k === "removed" ? `User ${key} removed` : `User ${key} changed (${first(before) === first(after) ? "home or shell" : "id"})`;
  if (s === "group") return k === "added" ? `New group ${key}` : k === "removed" ? `Group ${key} removed` : `Members of ${key} changed`;
  if (s === "port") return k === "added" ? `Now listening on ${key}${after ? ` (${processName(after)})` : ""}` : k === "removed" ? `Stopped listening on ${key}` : `${key} is now served by ${processName(after)}`;
  if (s === "svc") return k === "added" ? `${key} starts at boot` : `${key} no longer starts at boot`;
  if (s === "run") return k === "added" ? `${key} started` : `${key} stopped`;
  if (s === "file") return k === "added" ? `New config file ${key}` : k === "removed" ? `Config file removed: ${key}` : `Config changed: ${key}`;
  if (s === "cron") return `Crontab of ${key} ${k}`;
  if (s === "fw") return k === "added" ? `Firewall rule added: ${key}` : `Firewall rule removed: ${key}`;
  if (s === "sys" && key === "boot") return "The server was rebooted";
  if (s === "sys" && key === "kernel") return `Kernel changed: ${before} → ${after}`;
  if (s === "sys") return `${key} changed: ${before} → ${after}`;
  return `${k} ${key}`;
}

const SENSITIVE_FILE = /(sshd_config|sudoers|authorized_keys|\/etc\/crontab|cron\.d)/;

/** high = worth looking at first. */
export function severity(c: ChangeLike): Severity {
  if (c.section === "user" && c.change !== "removed") return "high";
  if (c.section === "group" && /(^|\b)(sudo|wheel|admin|root)\b/.test(c.key)) return "high";
  if (c.section === "file" && SENSITIVE_FILE.test(c.key)) return "high";
  if (c.section === "port" && c.change === "added" && !/^(tcp|udp)\/(127\.|\[::1\]|localhost)/.test(c.key)) return "high";
  if (c.section === "fw" && c.change === "removed") return "high";
  if (c.section === "cron") return "high";
  if (c.section === "pkg" || c.section === "run" || c.section === "sys") return "low";
  return "normal";
}

const ORDER: Record<Severity, number> = { high: 0, normal: 1, low: 2 };

/** Annotate changes with severity and whether the app can explain them, most important first. */
export function review<A extends AuditRef>(changes: Change[], audits: A[]): ReviewedChange<A>[] {
  return changes
    .map((c) => ({ ...c, severity: severity(c), via: explainedBy(c, audits) }))
    .sort((a, b) => ORDER[a.severity] - ORDER[b.severity] || Number(a.via.length > 0) - Number(b.via.length > 0) || a.section.localeCompare(b.section) || a.key.localeCompare(b.key));
}

/** Collapse a long package list into one summary row so real changes stay visible. */
export function summarizePackages<A extends AuditRef>(rows: ReviewedChange<A>[]): ReviewedChange<A>[] {
  const pk = rows.filter((r) => r.section === "pkg");
  if (pk.length < 6) return rows;
  const count = (k: ChangeKind) => pk.filter((r) => r.change === k).length;
  const summary: ReviewedChange<A> = { section: "pkg", change: "summary", key: `${count("added")} installed, ${count("changed")} updated, ${count("removed")} removed`, severity: "low", via: pk.flatMap((r) => r.via), items: pk };
  return [...rows.filter((r) => r.section !== "pkg"), summary];
}
