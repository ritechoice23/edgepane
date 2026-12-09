// Pure helpers for the Firewall app: friendly service names, port matching and "is this port reachable?".

import type { FwAction, FwDirection, FwRule, FwStatus, Listening, NewRule } from "../types/security.ts";

/** A well-known service: its usual port, protocol ("" = both), and whether it is a database. */
export interface Service {
  id: string;
  name: string;
  short: string;
  port: string;
  proto: string;
  db?: boolean;
}

export const SERVICES: Service[] = [
  { id: "ssh", name: "SSH (remote login)", short: "SSH", port: "22", proto: "tcp" },
  { id: "http", name: "Web (HTTP)", short: "Web", port: "80", proto: "tcp" },
  { id: "https", name: "Web (HTTPS)", short: "Secure web", port: "443", proto: "tcp" },
  { id: "dns", name: "DNS", short: "DNS", port: "53", proto: "" },
  { id: "smtp", name: "Mail (SMTP)", short: "Mail", port: "25", proto: "tcp" },
  { id: "submission", name: "Mail submission", short: "Mail submission", port: "587", proto: "tcp" },
  { id: "imaps", name: "Mail (IMAPS)", short: "IMAPS", port: "993", proto: "tcp" },
  { id: "pop3s", name: "Mail (POP3S)", short: "POP3S", port: "995", proto: "tcp" },
  { id: "ftp", name: "FTP", short: "FTP", port: "21", proto: "tcp" },
  { id: "mysql", name: "MySQL / MariaDB", short: "MySQL", port: "3306", proto: "tcp", db: true },
  { id: "postgres", name: "PostgreSQL", short: "PostgreSQL", port: "5432", proto: "tcp", db: true },
  { id: "redis", name: "Redis", short: "Redis", port: "6379", proto: "tcp", db: true },
  { id: "mongodb", name: "MongoDB", short: "MongoDB", port: "27017", proto: "tcp", db: true },
  { id: "memcached", name: "Memcached", short: "Memcached", port: "11211", proto: "", db: true },
  { id: "wireguard", name: "WireGuard VPN", short: "WireGuard", port: "51820", proto: "udp" },
  { id: "cockpit", name: "Cockpit", short: "Cockpit", port: "9090", proto: "tcp" },
  { id: "rdp", name: "Remote Desktop", short: "RDP", port: "3389", proto: "tcp" },
];

const byPort = (port: string | number, proto?: string | null) => SERVICES.find((s) => s.port === String(port) && (!s.proto || !proto || s.proto === proto));
export const serviceName = (port: string | number, proto?: string | null) => byPort(port, proto)?.short || "";
export const isDbPort = (port: string | number) => !!SERVICES.find((s) => s.port === String(port) && s.db);

// Names other firewalls use for the same thing (firewalld services, UFW application profiles).
const LABELS: Record<string, string> = {
  ssh: "22", openssh: "22", http: "80", https: "443", dns: "53", smtp: "25", ftp: "21", mysql: "3306", postgresql: "5432",
  redis: "6379", mongodb: "27017", imaps: "993", pop3s: "995", cockpit: "9090", wireguard: "51820",
  "nginx full": "80,443", "nginx http": "80", "nginx https": "443", "apache full": "80,443", apache: "80", "apache secure": "443",
};
export const labelPorts = (label: string | null | undefined) => LABELS[String(label || "").toLowerCase()] || "";

/** Does a port spec like "80", "8000-8100" or "80,443" include `port`? */
export function portCovers(spec: string | null | undefined, port: string | number) {
  const n = Number(port);
  return String(spec || "")
    .split(",")
    .some((part) => {
      const [a, b] = part.split(/[-:]/).map(Number);
      return b ? n >= a && n <= b : a === n;
    });
}

export function validPorts(text: string) {
  const t = text.trim();
  if (!t) return true;
  const ok = (v: string) => /^\d{1,5}$/.test(v) && +v >= 1 && +v <= 65535;
  const parts = t.split(",").map((p) => p.trim());
  return parts.length <= 15 && parts.every((p) => (/^\d+[-:]\d+$/.test(p) ? p.split(/[-:]/).every(ok) && +p.split(/[-:]/)[0] < +p.split(/[-:]/)[1] : ok(p)));
}

export function validAddr(text: string) {
  const t = text.trim();
  const [ip, pre] = t.split("/");
  if (pre !== undefined && !/^\d{1,3}$/.test(pre)) return false;
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(ip)) return ip.split(".").every((o) => +o <= 255) && (pre === undefined || +pre <= 32);
  return /^[0-9a-fA-F:]+$/.test(ip) && ip.includes(":") && (ip.match(/::/g) || []).length <= 1 && (pre === undefined || +pre <= 128);
}

const anywhere = (f: string | null | undefined) => !f || /^any(where)?$/i.test(f);
export const isAnywhere = anywhere;

/** The ports a rule talks about ("" when it is address-only). */
export const rulePorts = (r: Pick<FwRule, "port" | "label">) => r.port || labelPorts(r.label);

/** What a rule means for a port, or null when it does not touch it. */
function matches(r: FwRule, l: Pick<Listening, "proto" | "port">) {
  if (r.direction !== "in") return false;
  if (r.proto && r.proto !== l.proto) return false;
  const ports = rulePorts(r);
  if (ports) return portCovers(ports, l.port);
  return !r.label; // address-only rule applies to every port
}

export type ExposureState = "local" | "off" | "open" | "limited" | "blocked";

export interface Exposure {
  state: ExposureState;
  /** the rule that decided it */
  rule?: FwRule;
  /** no rule matched, so the default policy decided */
  byDefault?: boolean;
}

/**
 * How reachable a listening port is from outside.
 * Returns { state: "local" | "off" | "open" | "limited" | "blocked", rule?, byDefault? }
 * UFW and firewalld both evaluate in order, so the first matching rule decides.
 */
export function exposure(l: Pick<Listening, "local" | "proto" | "port">, fw: Pick<FwStatus, "active" | "rules" | "defaultIn">): Exposure {
  if (l.local) return { state: "local" };
  if (!fw.active) return { state: "off" };
  const rule = fw.rules.find((r) => matches(r, l));
  if (rule) {
    if (rule.action === "allow" || rule.action === "limit") return { state: anywhere(rule.from) ? "open" : "limited", rule };
    return { state: "blocked", rule };
  }
  return fw.defaultIn === "allow" ? { state: "open", byDefault: true } : { state: "blocked", byDefault: true };
}

/** Would removing or denying this rule cut off SSH? */
export const touchesSsh = (r: Pick<FwRule, "direction" | "action" | "proto" | "port" | "label">, sshPorts: number[]) => r.direction === "in" && (r.action === "allow" || r.action === "limit") && sshPorts.some((p) => portCovers(rulePorts(r), p) && (!r.proto || r.proto === "tcp"));

export function ruleTitle(r: FwRule) {
  const ports = rulePorts(r);
  const name = (r.label && !labelPorts(r.label) ? r.label : "") || r.label || (ports && serviceName(ports, r.proto)) || "";
  if (name) return name;
  return ports ? `Port ${ports}` : "All traffic";
}

export const ACTION_TEXT: Record<FwAction, string> = { allow: "Allow", deny: "Block", reject: "Reject", limit: "Rate-limit" };

/** Can this rule be opened in the edit form? (Named profiles we cannot translate to a port, and routed rules, cannot.) */
export const editable = (r: FwRule) => (r.direction === "in" || r.direction === "out") && !(r.label && !labelPorts(r.label));

/** The rule form's values. */
export interface RuleForm {
  action: FwAction;
  direction: "in" | "out";
  /** id of the matching entry in SERVICES, or "" */
  preset: string;
  port: string;
  proto: string;
  scope: "any" | "ip";
  from: string;
  comment: string;
}

/** Form values for an existing rule. */
export function ruleToForm(r: FwRule): RuleForm {
  const port = rulePorts(r);
  const svc = SERVICES.find((s) => s.port === port && (s.proto || "") === (r.proto || ""));
  return { action: r.action, direction: r.direction === "out" ? "out" : "in", preset: svc?.id || "", port, proto: r.proto || "", scope: isAnywhere(r.from) ? "any" : "ip", from: isAnywhere(r.from) ? "" : r.from, comment: r.comment || "" };
}

/** Same rule apart from its note? Then editing must remove first, because the firewall would skip a duplicate. */
export const sameApartFromNote = (r: FwRule, n: NewRule) =>
  r.action === n.action && r.direction === n.direction && (r.proto || "") === (n.proto || "") && rulePorts(r) === n.port.replace(/:/g, "-") && (isAnywhere(r.from) ? "" : r.from) === (n.from || "");
