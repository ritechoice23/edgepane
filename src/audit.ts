// Which backend calls change a server, and how each one reads in the activity log.
// Passwords, file contents and key material are never copied into an entry.
import type { AuditIn } from "./types/core.ts";
import type { ConfChange } from "./types/manage.ts";
import type { F2bAction, F2bJailCfg, NewRule, RuleRef } from "./types/security.ts";
import type { FileAction, FileTransfer } from "./types/files.ts";

const cap = (s: string) => (s ? s[0].toUpperCase() + s.slice(1) : "");
const list = (a: string[] | null | undefined, n = 4) => (Array.isArray(a) ? (a.length > n ? `${a.slice(0, n).join(", ")} +${a.length - n}` : a.join(", ")) : "");
const onOff = (v: unknown, on: string, off: string) => (v ? on : off);

/** [action, target?, detail?] for one call. */
export type AuditParts = [action: string, target?: string, detail?: string];
/** Builds the entry text from the call's arguments after the server id. Must not throw on missing arguments. */
export type AuditFn = (...args: unknown[]) => AuditParts;
/** [category, text builder, source?] */
export type AuditSpec = readonly [category: string, fn: AuditFn, source?: AuditIn["source"]];

// Each spec is written with its real argument types, then stored with `unknown[]` arguments: the backend wrapper
// only knows the arguments as a list, and the builders are tolerant of missing ones.
const spec = <A extends unknown[]>(category: string, fn: (...args: A) => AuditParts, source?: AuditIn["source"]): AuditSpec => [category, fn as AuditFn, source];

// name -> [category, (...argsAfterId) => [action, target?, detail?], source?]
export const AUDITED: Record<string, AuditSpec> = {
  killProcess: spec("process", (pid: number | string, sig: string) => [`Sent ${sig} to process ${pid}`, String(pid)]),
  writeText: spec("files", (path: string, content: string) => ["Edited file", path, `${String(content).length} characters`]),
  deletePath: spec("files", (path: string) => ["Deleted", path]),
  fileAction: spec("files", (action?: FileAction) => [`${cap(action?.kind ?? "file")} item`, action && "to" in action ? action.to : action?.path]),
  fileTransfer: spec("files", (request?: FileTransfer) => [`${request?.upload ? "Uploaded" : "Downloaded"} ${request?.directory ? "folder" : "file"}`, request?.remote]),
  pathPerms: spec("files", (path: string, mode?: string | null, owner?: string | null, group?: string | null, recursive?: boolean) => ["Changed permissions", path, [mode && `mode ${mode}`, owner && `owner ${owner}`, group && `group ${group}`, recursive && "recursive"].filter(Boolean).join(", ")]),
  serviceAction: spec("services", (unit: string, action: string) => [`${cap(action)} ${String(unit).replace(/\.service$/, "")}`, unit]),
  unitsApply: spec("services", (units: string[], mode: string) => [`${cap(mode)} ${list(units)}`, list(units)]),
  appInstall: spec("software", (_job: string, pm: string, pkgs: string[]) => ["Installed packages", list(pkgs), pm]),
  appRemove: spec("software", (_job: string, pm: string, pkgs: string[]) => ["Removed packages", list(pkgs), pm]),
  siteToggle: spec("sites", (server: string, name: string, enable: boolean) => [`${onOff(enable, "Enabled", "Disabled")} site ${name}`, name, server]),
  siteCreate: spec("sites", (_job: string, site?: { domain?: string; name?: string }) => ["Created site", site?.domain || site?.name || ""]),
  confWrite: spec("settings", (path: string) => ["Saved config", path, ""]),
  confApply: spec("settings", (path: string, _style: string, changes?: ConfChange[] | null) => ["Changed settings", path, list((changes || []).map((c) => c.key), 6)]),
  powerAction: spec("power", (action: string) => [action === "reboot" ? "Rebooted the server" : "Shut the server down"]),
  timeSetZone: spec("time", (zone: string) => ["Changed the time zone", zone]),
  timeSetNtp: spec("time", (enable: boolean) => [onOff(enable, "Turned automatic time sync on", "Turned automatic time sync off")]),
  timeSetClock: spec("time", (datetime: string) => ["Set the server clock", datetime, "automatic time sync turned off"]),
  cronWrite: spec("cron", (scope: string) => ["Edited crontab", scope]),
  updatesRun: spec("updates", (_job: string, action: string, pkgs?: string[] | null) => [`Package update: ${action}`, list(pkgs)]),
  repoToggle: spec("updates", (file: string, _kind: string, _index: number, _section: string | null, enable: boolean) => [onOff(enable, "Enabled repository", "Disabled repository"), file]),
  // The backend takes the repository as one text line, so the name/line lookup below is empty for it (as before).
  repoAdd: spec("updates", (_job: string, repo?: string | { name?: string; line?: string }) => ["Added repository", (typeof repo === "object" ? repo?.name || repo?.line : undefined) || ""]),
  repoRemove: spec("updates", (file: string) => ["Removed repository", file]),
  repoEntrySave: spec("updates", (file: string) => ["Edited repository", file]),
  jobFixMany: spec("updates", (_job: string, fixes?: { id: string; target?: string | null }[]) => ["Repaired the repositories", list((fixes || []).map((f) => f.target || f.id))]),
  jobFix: spec("updates", (_job: string, fix: string, target?: string | null) => ["Repaired the package manager", target || "", fix]),
  fwAdd: spec("firewall", (_backend: string, _zone: string, rule?: NewRule) => ["Added firewall rule", "", JSON.stringify(rule || {}).slice(0, 200)]),
  fwRemove: spec("firewall", (_backend: string, _zone: string, refs?: RuleRef[]) => ["Removed firewall rule", "", `${(refs || []).length || 1} rule(s)`]),
  fwEnable: spec("firewall", (_backend: string, _zone: string, enable: boolean) => [onOff(enable, "Turned the firewall on", "Turned the firewall off")]),
  fwDefault: spec("firewall", (direction: string, policy: string) => [`Default ${direction} policy: ${policy}`]),
  fail2banUnban: spec("firewall", (jail: string, ip: string) => ["Unbanned an address", ip, jail]),
  f2bBan: spec("firewall", (jail: string, ip: string) => ["Banned an address", ip, jail]),
  f2bUnbanAll: spec("firewall", (jail?: string | null) => [jail ? "Unbanned everyone" : "Unbanned everyone in every jail", jail || ""]),
  f2bJailSave: spec("firewall", (jail: string, cfg?: F2bJailCfg) => [cfg?.enabled === false ? "Turned a Fail2ban jail off" : "Changed a Fail2ban jail", jail, cfg ? `ban ${cfg.banTime}s, ${cfg.maxRetry} tries in ${cfg.findTime}s, ${(cfg.ignore || []).length} allowed` : ""]),
  f2bService: spec("firewall", (action: F2bAction) => [`${cap(action === "enable" ? "start at boot" : action === "disable" ? "don't start at boot" : action)} Fail2ban`]),
  userCreate: spec("users", (req?: { name?: string }) => ["Created user", req?.name]),
  userUpdate: spec("users", (name: string) => ["Edited user", name]),
  userSetGroups: spec("users", (name: string, groups: string[]) => ["Changed groups", name, list(groups, 8)]),
  userPassword: spec("users", (name: string) => ["Changed password", name]),
  userSetEnabled: spec("users", (name: string, enabled: boolean) => [onOff(enabled, "Enabled user", "Disabled user"), name]),
  userNopasswd: spec("users", (name: string, enable: boolean) => [onOff(enable, "Allowed sudo without a password", "Required a password for sudo"), name]),
  userDelete: spec("users", (name: string, removeHome: boolean) => ["Deleted user", name, removeHome ? "home folder removed" : ""]),
  groupCreate: spec("users", (name: string) => ["Created group", name]),
  groupDelete: spec("users", (name: string) => ["Deleted group", name]),
  groupMembers: spec("users", (name: string, members: string[]) => ["Changed group members", name, list(members, 8)]),
  sshKeysWrite: spec("users", (name: string, text: string) => ["Edited SSH keys", name, `${(String(text).match(/^(ssh-|ecdsa-|sk-)/gm) || []).length} key(s)`]),
  // the password itself is never part of an entry
  sudoSetPassword: spec("users", () => ["Saved the sudo password for this session"]),
  sudoForgetPassword: spec("users", () => ["Forgot the sudo password"]),
  runAsSet: spec("users", (user?: string | null) => [user ? `Files and the Editor now act as ${user}` : "Files and the Editor act as root again", user || ""]),
  shellOpen: spec("terminal", () => ["Opened a terminal"], "terminal"),
};

/** The entry to record for a finished call, or null when the call is read-only. */
export function auditEntry(name: string, args: unknown[], ok: boolean, err?: string): AuditIn | null {
  const s = AUDITED[name];
  if (!s) return null;
  let [action, target = "", detail = ""] = s[1](...args.slice(1));
  if (!ok && err) detail = `Failed: ${String(err).split("\n")[0]}`.slice(0, 300);
  return { source: s[2] || "ui", category: s[0], action: String(action ?? ""), target: String(target ?? ""), ok: !!ok, detail: String(detail ?? "") };
}
