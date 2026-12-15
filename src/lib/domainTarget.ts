import type { NewSite, Sites } from "../types/manage.ts";
import { slugify } from "./deploy.ts";

export type DomainTarget = { name: string; deploymentId?: string } & (
  | { kind: "proxy"; port?: number }
  | { kind: "static" | "php"; root: string; subdir?: string }
);

export function domainDefaults(target: DomainTarget, info: Sites) {
  const available = info.servers.filter((s): s is typeof s & { name: NewSite["server"] } =>
    s.name === "nginx" || s.name === "apache");
  const active = available.filter(s => s.state === "active");
  const preferred = active.length === 1 ? active[0].name : available.length === 1 ? available[0].name : undefined;
  const base = /^[A-Za-z0-9_-]+$/.test(target.name) ? target.name : slugify(target.name);
  const taken = new Set(info.sites.map(s => s.name.replace(/\.conf$/, "")));
  let name = base;
  for (let i = 2; taken.has(name); i++) name = base + "-" + i;
  const port = target.kind === "proxy" ? target.port : undefined;
  return {
    preferred, name, servers: available.map(s => s.name),
    port: port && Number.isInteger(port) && port > 0 && port <= 65535 ? port : undefined,
  };
}
