// Which backend calls change a server, and how each one reads in the activity log.
// Passwords, file contents and key material are never copied into an entry.

const cap = (s) => (s ? s[0].toUpperCase() + s.slice(1) : "");
const list = (a, n = 4) => (Array.isArray(a) ? (a.length > n ? `${a.slice(0, n).join(", ")} +${a.length - n}` : a.join(", ")) : "");
const onOff = (v, on, off) => (v ? on : off);

// name -> [category, (...argsAfterId) => [action, target?, detail?], source?]
export const AUDITED = {
  killProcess: ["process", (pid, sig) => [`Sent ${sig} to process ${pid}`, String(pid)]],
  writeText: ["files", (path, content) => ["Edited file", path, `${String(content).length} characters`]],
  makeDir: ["files", (path) => ["Created folder", path]],
  deletePath: ["files", (path) => ["Deleted", path]],
  renamePath: ["files", (from, to) => ["Renamed", `${from} → ${to}`]],
  upload: ["files", (local, remote) => ["Uploaded file", remote, String(local).split(/[\\/]/).pop()]],
  download: ["files", (remote, local) => ["Downloaded file", remote, String(local).split(/[\\/]/).pop()]],
  pathPerms: ["files", (path, mode, owner, group, recursive) => ["Changed permissions", path, [mode && `mode ${mode}`, owner && `owner ${owner}`, group && `group ${group}`, recursive && "recursive"].filter(Boolean).join(", ")]],
  serviceAction: ["services", (unit, action) => [`${cap(action)} ${String(unit).replace(/\.service$/, "")}`, unit]],
  unitsApply: ["services", (units, mode) => [`${cap(mode)} ${list(units)}`, list(units)]],
  appInstall: ["software", (job, pm, pkgs) => ["Installed software", list(pkgs), pm]],
  appRemove: ["software", (job, pm, pkgs) => ["Removed software", list(pkgs), pm]],
  siteToggle: ["sites", (server, name, enable) => [`${onOff(enable, "Enabled", "Disabled")} site ${name}`, name, server]],
  siteCreate: ["sites", (job, site) => ["Created site", site?.domain || site?.name || ""]],
  confWrite: ["settings", (path) => ["Saved config", path, ""]],
  confApply: ["settings", (path, style, changes) => ["Changed settings", path, list((changes || []).map((c) => c.key), 6)]],
  powerAction: ["power", (action) => [action === "reboot" ? "Rebooted the server" : "Shut the server down"]],
  cronWrite: ["cron", (scope) => ["Edited crontab", scope]],
  updatesRun: ["updates", (job, action, pkgs) => [`Software update: ${action}`, list(pkgs)]],
  repoToggle: ["updates", (file, kind, index, section, enable) => [onOff(enable, "Enabled repository", "Disabled repository"), file]],
  repoAdd: ["updates", (job, spec) => ["Added repository", spec?.name || spec?.line || ""]],
  repoRemove: ["updates", (file) => ["Removed repository", file]],
  fwAdd: ["firewall", (backend, zone, rule) => ["Added firewall rule", "", JSON.stringify(rule || {}).slice(0, 200)]],
  fwRemove: ["firewall", (backend, zone, refs) => ["Removed firewall rule", "", `${(refs || []).length || 1} rule(s)`]],
  fwEnable: ["firewall", (backend, zone, enable) => [onOff(enable, "Turned the firewall on", "Turned the firewall off")]],
  fwDefault: ["firewall", (direction, policy) => [`Default ${direction} policy: ${policy}`]],
  fail2banUnban: ["firewall", (jail, ip) => ["Unbanned an address", ip, jail]],
  userCreate: ["users", (req) => ["Created user", req?.name]],
  userUpdate: ["users", (name) => ["Edited user", name]],
  userSetGroups: ["users", (name, groups) => ["Changed groups", name, list(groups, 8)]],
  userPassword: ["users", (name) => ["Changed password", name]],
  userSetEnabled: ["users", (name, enabled) => [onOff(enabled, "Enabled user", "Disabled user"), name]],
  userNopasswd: ["users", (name, enable) => [onOff(enable, "Allowed sudo without a password", "Required a password for sudo"), name]],
  userDelete: ["users", (name, removeHome) => ["Deleted user", name, removeHome ? "home folder removed" : ""]],
  groupCreate: ["users", (name) => ["Created group", name]],
  groupDelete: ["users", (name) => ["Deleted group", name]],
  groupMembers: ["users", (name, members) => ["Changed group members", name, list(members, 8)]],
  sshKeysWrite: ["users", (name, text) => ["Edited SSH keys", name, `${(String(text).match(/^(ssh-|ecdsa-|sk-)/gm) || []).length} key(s)`]],
  shellOpen: ["terminal", () => ["Opened a terminal"], "terminal"],
};

/** The entry to record for a finished call, or null when the call is read-only. */
export function auditEntry(name, args, ok, err) {
  const spec = AUDITED[name];
  if (!spec) return null;
  let [action, target = "", detail = ""] = spec[1](...args.slice(1));
  if (!ok && err) detail = `Failed: ${String(err).split("\n")[0]}`.slice(0, 300);
  return { source: spec[2] || "ui", category: spec[0], action: String(action ?? ""), target: String(target ?? ""), ok: !!ok, detail: String(detail ?? "") };
}
