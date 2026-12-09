import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { AUDITED, auditEntry } from "./audit.js";

export { listen, open, save };

// Thin wrappers so views never build command names by hand.
const raw = {
  connect: (req) => invoke("connect", { req }),
  connectSaved: (id, acceptFingerprint = null) => invoke("connect_saved", { id, acceptFingerprint }),
  disconnect: (id) => invoke("disconnect", { id }),
  systemInfo: (id) => invoke("system_info", { id }),
  snapshot: (id) => invoke("monitor_snapshot", { id }),
  killProcess: (id, pid, signal, sudo) => invoke("kill_process", { id, pid, signal, sudo }),
  listDir: (id, path, sudo) => invoke("list_dir", { id, path, sudo }),
  readText: (id, path, sudo) => invoke("read_text", { id, path, sudo }),
  writeText: (id, path, content, sudo) => invoke("write_text", { id, path, content, sudo }),
  makeDir: (id, path, sudo) => invoke("make_dir", { id, path, sudo }),
  deletePath: (id, path, sudo) => invoke("delete_path", { id, path, sudo }),
  renamePath: (id, from, to, sudo) => invoke("rename_path", { id, from, to, sudo }),
  upload: (id, local, remote, sudo) => invoke("upload", { id, local, remote, sudo }),
  download: (id, remote, local, sudo) => invoke("download", { id, remote, local, sudo }),
  servicesList: (id) => invoke("services_list", { id }),
  serviceAction: (id, unit, action) => invoke("service_action", { id, unit, action }),
  serviceLogs: (id, unit) => invoke("service_logs", { id, unit }),
  appsCatalog: (id) => invoke("apps_catalog", { id }),
  appInstall: (id, job, pm, packages) => invoke("app_install", { id, job, pm, packages }),
  appRemove: (id, job, pm, packages) => invoke("app_remove", { id, job, pm, packages }),
  sitesList: (id) => invoke("sites_list", { id }),
  siteToggle: (id, server, name, enable) => invoke("site_toggle", { id, server, name, enable }),
  siteCreate: (id, job, site) => invoke("site_create", { id, job, site }),
  certsScan: (id) => invoke("certs_scan", { id }),
  certsRenew: (id, job, name, dry, force) => invoke("certs_renew", { id, job, name, dry, force }),
  certsDelete: (id, job, name) => invoke("certs_delete", { id, job, name }),
  certsAutorenew: (id, job) => invoke("certs_autorenew", { id, job }),
  httpsPreflight: (id, domains) => invoke("https_preflight", { id, domains }),
  siteHttps: (id, job, req) => invoke("site_https", { id, job, req }),
  pathsExist: (id, patterns) => invoke("paths_exist", { id, patterns }),
  confRead: (id, path, style, keys) => invoke("conf_read", { id, path, style, keys }),
  confLive: (id, probe, keys) => invoke("conf_live", { id, probe, keys }),
  confApply: (id, path, style, changes, check, units, mode) => invoke("conf_apply", { id, path, style, changes, check, units, mode }),
  confWrite: (id, path, content, check, units, mode) => invoke("conf_write", { id, path, content, check, units, mode }),
  unitsApply: (id, units, mode) => invoke("units_apply", { id, units, mode }),
  powerAction: (id, action) => invoke("power_action", { id, action }),
  cronRead: (id, scope) => invoke("cron_read", { id, scope }),
  cronWrite: (id, scope, text) => invoke("cron_write", { id, scope, text }),
  cronInfo: (id) => invoke("cron_info", { id }),
  cronLogs: (id) => invoke("cron_logs", { id }),
  updatesCheck: (id) => invoke("updates_check", { id }),
  updatesRun: (id, job, action, packages) => invoke("updates_run", { id, job, action, packages }),
  reposList: (id) => invoke("repos_list", { id }),
  repoToggle: (id, file, kind, index, section, enable) => invoke("repo_toggle", { id, file, kind, index, section, enable }),
  repoAdd: (id, job, spec) => invoke("repo_add", { id, job, spec }),
  repoRemove: (id, file) => invoke("repo_remove", { id, file }),
  fwStatus: (id) => invoke("fw_status", { id }),
  fwAdd: (id, backend, zone, rule) => invoke("fw_add", { id, backend, zone, rule }),
  fwRemove: (id, backend, zone, refs) => invoke("fw_remove", { id, backend, zone, refs }),
  fwEnable: (id, backend, zone, enable, sshPort) => invoke("fw_enable", { id, backend, zone, enable, sshPort }),
  fwDefault: (id, direction, policy, sshPort) => invoke("fw_default", { id, direction, policy, sshPort }),
  fail2banUnban: (id, jail, ip) => invoke("fail2ban_unban", { id, jail, ip }),
  usersList: (id) => invoke("users_list", { id }),
  userCreate: (id, req) => invoke("user_create", { id, req }),
  userUpdate: (id, name, fullName, shell) => invoke("user_update", { id, name, fullName, shell }),
  userSetGroups: (id, name, groups) => invoke("user_set_groups", { id, name, groups }),
  userPassword: (id, name, password, forceChange) => invoke("user_password", { id, name, password, forceChange }),
  userSetEnabled: (id, name, enabled) => invoke("user_set_enabled", { id, name, enabled }),
  userNopasswd: (id, name, enable) => invoke("user_nopasswd", { id, name, enable }),
  userDelete: (id, name, removeHome) => invoke("user_delete", { id, name, removeHome }),
  groupCreate: (id, name) => invoke("group_create", { id, name }),
  groupDelete: (id, name) => invoke("group_delete", { id, name }),
  groupMembers: (id, name, members) => invoke("group_members", { id, name, members }),
  namesList: (id) => invoke("names_list", { id }),
  sshKeysRead: (id, name) => invoke("ssh_keys_read", { id, name }),
  sshKeysWrite: (id, name, text) => invoke("ssh_keys_write", { id, name, text }),
  loginActivity: (id) => invoke("login_activity", { id }),
  pathInfo: (id, path, sudo) => invoke("path_info", { id, path, sudo }),
  pathPerms: (id, path, mode, owner, group, recursive, sudo) => invoke("path_perms", { id, path, mode, owner, group, recursive, sudo }),
  shellOpen: (id, term, cols, rows) => invoke("shell_open", { id, term, cols, rows }),
  shellInput: (id, term, data) => invoke("shell_input", { id, term, data }),
  shellResize: (id, term, cols, rows) => invoke("shell_resize", { id, term, cols, rows }),
  shellClose: (id, term) => invoke("shell_close", { id, term }),
  profilesList: () => invoke("profiles_list"),
  profileSave: (profile) => invoke("profile_save", { profile }),
  profileDelete: (id) => invoke("profile_delete", { id }),
  profileMeta: (id, meta) => invoke("profile_meta", { id, meta }),

  // database explorer (MySQL / MariaDB / PostgreSQL through the SSH connection)
  dbDetect: (id) => invoke("db_detect", { id }),
  dbConnect: (id, engine, opts = {}) => invoke("db_connect", { id, engine, opts }),
  dbDisconnect: (id, engine) => invoke("db_disconnect", { id, engine }),
  dbForgetSaved: (id, engine) => invoke("db_forget_saved", { id, engine }),
  dbRemoveAccess: (id, engine) => invoke("db_remove_access", { id, engine }),
  dbSetReadonly: (id, engine, readonly) => invoke("db_set_readonly", { id, engine, readonly }),
  dbDatabases: (id, engine) => invoke("db_databases", { id, engine }),
  dbTree: (id, engine, db) => invoke("db_tree", { id, engine, db }),
  dbDescribe: (id, engine, db, schema, table) => invoke("db_describe", { id, engine, db, schema, table }),
  dbObjectSource: (id, engine, db, schema, kind, name) => invoke("db_object_source", { id, engine, db, schema, kind, name }),
  dbRows: (id, engine, req) => invoke("db_rows", { id, engine, req }),
  dbCount: (id, engine, db, schema, table, filters) => invoke("db_count", { id, engine, db, schema, table, filters }),
  dbQuery: (id, engine, req) => invoke("db_query", { id, engine, req }),
  dbCancel: (id, engine, tab) => invoke("db_cancel", { id, engine, tab }),
  dbBuild: (engine, kind, args) => invoke("db_build", { engine, kind, args }),
  dbRowUpdate: (id, engine, db, schema, table, key, changes) => invoke("db_row_update", { id, engine, db, schema, table, key, changes }),
  dbRowInsert: (id, engine, db, schema, table, values) => invoke("db_row_insert", { id, engine, db, schema, table, values }),
  dbRowDelete: (id, engine, db, schema, table, keys) => invoke("db_row_delete", { id, engine, db, schema, table, keys }),
  dbUsers: (id, engine) => invoke("db_users", { id, engine }),
  dbGrants: (id, engine, user, host) => invoke("db_grants", { id, engine, user, host }),
  dbProcesses: (id, engine) => invoke("db_processes", { id, engine }),
  dbKill: (id, engine, pid) => invoke("db_kill", { id, engine, pid }),
  dbVariables: (id, engine) => invoke("db_variables", { id, engine }),
  dbExportTable: (id, engine, req) => invoke("db_export_table", { id, engine, req }),
  dbWriteFile: (path, content) => invoke("db_write_file", { path, content }),
  dbWriteXlsx: (path, columns, types, rows) => invoke("db_write_xlsx", { path, columns, types, rows }),
  dbQueriesList: (id, engine) => invoke("db_queries_list", { id, engine }),
  dbQuerySave: (id, engine, query) => invoke("db_query_save", { id, engine, query }),
  dbQueryDelete: (id, engine, queryId) => invoke("db_query_delete", { id, engine, queryId }),
  dbCsvHead: (path, delimiter) => invoke("db_csv_head", { path, delimiter }),
  dbImportCsv: (id, engine, req) => invoke("db_import_csv", { id, engine, req }),
  dbBackup: (id, engine, db, path) => invoke("db_backup", { id, engine, db, path }),
  dbRestore: (id, engine, db, path) => invoke("db_restore", { id, engine, db, path }),

  // credential vault (encrypted, lives in the data folder)
  vaultStatus: () => invoke("vault_status"),
  vaultCreate: (password, remember) => invoke("vault_create", { password, remember }),
  vaultUnlock: (password, remember) => invoke("vault_unlock", { password, remember }),
  vaultRecover: (recoveryKey, newPassword) => invoke("vault_recover", { recoveryKey, newPassword }),
  vaultLock: () => invoke("vault_lock"),
  vaultChangePassword: (old, next) => invoke("vault_change_password", { old, new: next }),
  vaultForgetDevice: () => invoke("vault_forget_device"),
  vaultPut: (id, secret) => invoke("vault_put", { id, secret }),
  vaultDelete: (id) => invoke("vault_delete", { id }),
  vaultSaved: () => invoke("vault_saved"),
  vaultReveal: (id, password) => invoke("vault_reveal", { id, password }),

  // data folder, preferences, audit log, versions
  dataDirGet: () => invoke("data_dir_get"),
  dataDirSet: (path, moveExisting) => invoke("data_dir_set", { path, moveExisting }),
  dataDirProbe: (path) => invoke("data_dir_probe", { path }),
  prefsGet: () => invoke("prefs_get"),
  prefsSet: (prefs) => invoke("prefs_set", { prefs }),
  auditQuery: (query) => invoke("audit_query", { query }),
  auditExport: (query, format) => invoke("audit_export", { query, format }),
  snapList: (server, path) => invoke("snap_list", { server, path }),
  snapRead: (server, snap) => invoke("snap_read", { server, snap }),
  snapRestore: (id, snap) => invoke("snap_restore", { id, snap }),

  // observability
  alertsActive: () => invoke("alerts_active"),
  overview: (id) => invoke("overview", { id }),
  historyQuery: (server, secs, points) => invoke("history_query", { server, secs, points }),
  logsQuery: (id, query) => invoke("logs_query", { id, query }),
  findPaths: (id, text, sudo) => invoke("find_paths", { id, text, sudo }),
  changes: (id, since, baseline) => invoke("changes", { id, since, baseline }),
  baselineSet: (id) => invoke("baseline_set", { id }),
  fpInfo: (server) => invoke("fp_info", { server }),
  loginReview: (id) => invoke("login_review", { id }),

  // local agent interface
  agentGet: () => invoke("agent_get"),
  agentSet: (enabled, port, level) => invoke("agent_set", { enabled, port, level }),
  agentRotateToken: () => invoke("agent_rotate_token"),
  agentPending: () => invoke("agent_pending"),
  agentDecide: (id, approve) => invoke("agent_decide", { id, approve }),
  agentsDetect: () => invoke("agents_detect"),
  agentsConfigure: (ids = []) => invoke("agents_configure", { ids }),
  agentsRemove: (ids = []) => invoke("agents_remove", { ids }),
};

const auditAppend = (id, entry) => invoke("audit_append", { id, entry }).catch(() => {});

// Every call that changes a server is recorded (what, where, ok or failed) without its secrets; see audit.js.
const audited = Object.fromEntries(
  Object.entries(raw).map(([name, fn]) => [
    name,
    !AUDITED[name]
      ? fn
      : async (...args) => {
          try {
            const r = await fn(...args);
            const e = auditEntry(name, args, true);
            if (e) auditAppend(args[0], e);
            return r;
          } catch (err) {
            const e = auditEntry(name, args, false, errText(err));
            if (e) auditAppend(args[0], e);
            throw err;
          }
        },
  ])
);


// ---- Prefetch cache -------------------------------------------------------
// Right after a server connects we quietly run the read-only calls every app
// makes when it opens. A prefetched answer is handed over exactly once to the
// first matching call, so windows open with data already there; every later
// call (refresh buttons, polling) still goes to the server live. Anything that
// changes a server throws that server's prefetched answers away.
const TTL = 90_000;
const slots = new Map(); // `${id}|${name}|${args}` -> { p, at }
const gens = new Map(); // server id -> bump counter, voids in-flight prefetches
const PREFETCHED = new Set(["sitesList", "servicesList", "usersList", "namesList", "cronInfo", "fwStatus", "overview", "systemInfo", "appsCatalog", "certsScan", "listDir", "dbDetect", "reposList", "updatesCheck"]);
const KEEPS = /^(readText|snapshot|serviceLogs|download|httpsPreflight|db|shell|logs|audit|history|snap|alerts|vault|prefs|data|agent|profile|fp|find|changes|login|path(Info|sExist)|conf(Read|Live)|cron(Read|Logs|Info)|ssh(KeysRead))/;
const slotKey = (name, args) => `${args[0]}|${name}|${JSON.stringify(args)}`;

function warm(name, args) {
  const id = args[0];
  const gen = gens.get(id) || 0;
  const key = slotKey(name, args);
  const p = audited[name](...args);
  p.catch(() => slots.get(key)?.p === p && slots.delete(key));
  slots.set(key, { p, at: Date.now(), gen });
}

function take(name, args) {
  const key = slotKey(name, args);
  const slot = slots.get(key);
  if (!slot) return null;
  slots.delete(key);
  if (Date.now() - slot.at > TTL || slot.gen !== (gens.get(args[0]) || 0)) return null;
  // Having served this open, line up the next one in the background.
  setTimeout(() => warm(name, args), 0);
  return slot.p;
}

function invalidate(id) {
  gens.set(id, (gens.get(id) || 0) + 1);
  for (const k of [...slots.keys()]) if (k.startsWith(`${id}|`)) slots.delete(k);
}

export const api = Object.fromEntries(
  Object.entries(audited).map(([name, fn]) => [
    name,
    PREFETCHED.has(name)
      ? (...args) => {
          const hit = take(name, args);
          // A failed prefetch falls back to a normal live call.
          return hit ? hit.catch(() => fn(...args)) : fn(...args);
        }
      : (...args) => {
          if (typeof args[0] === "string" && !KEEPS.test(name)) invalidate(args[0]);
          return fn(...args);
        },
  ])
);

// Warm the first-open data for one server, one call at a time so it never
// competes with what the user is doing.
export function prefetchServer(session) {
  const id = session.id;
  const plan = [
    ["overview", [id]], ["servicesList", [id]], ["sitesList", [id]], ["listDir", [id, session.home, !!session.isRoot]],
    ["systemInfo", [id]], ["usersList", [id]], ["fwStatus", [id]], ["certsScan", [id]], ["cronInfo", [id]],
    ["namesList", [id]], ["appsCatalog", [id]], ["dbDetect", [id]], ["reposList", [id]], ["updatesCheck", [id]],
  ];
  let stopped = false;
  (async () => {
    for (const [name, args] of plan) {
      if (stopped) return;
      warm(name, args);
      await slots.get(slotKey(name, args))?.p.catch(() => {});
    }
  })();
  return () => {
    stopped = true;
  };
}

export const errText = (e) => (typeof e === "string" ? e : e?.message || JSON.stringify(e));
export const uid = () => crypto.randomUUID();
