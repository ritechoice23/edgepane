import type { LogQuery } from "../types/security.ts";
import type { Site } from "../types/manage.ts";
import type { OpenApp } from "../os/registry.tsx";

/** A log file a website's configuration points at. */
export interface LogSource {
  file: string;
  label: string;
}

/** The log to show first for a site: its error log, otherwise whichever it has. */
export function preferredLog(sources: readonly LogSource[] | undefined): LogSource | null {
  if (!sources?.length) return null;
  return sources.find((source) => source.label === "Error log") ?? sources[0];
}

/** Opening Logs for one systemd unit: the journal, just that unit, the last hour. */
export function serviceLogQuery(unit: string): Partial<LogQuery> {
  return { file: "", unit, since: "1h" };
}

export function openWebsiteWorkspace(site: Site, openApp: OpenApp) {
  const log = preferredLog(site.logs);
  const service = site.server === "nginx" ? "nginx.service" : site.file.startsWith("/etc/httpd/") ? "httpd.service" : "apache2.service";
  openApp("editor", { path: site.file }, "left");
  openApp("logs", { query: log ? { file: log.file } : serviceLogQuery(service), logSources: site.logs, configPath: site.file }, "right");
}

/** "nginx.service" and "nginx" name the same unit. */
export const unitBase = (unit: string) => unit.replace(/\.service$/, "");

export function sameUnit(a: string, b: string): boolean {
  return unitBase(a).toLowerCase() === unitBase(b).toLowerCase();
}
