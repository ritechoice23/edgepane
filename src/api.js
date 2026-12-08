import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";

export { listen, open, save };

// Thin wrappers so views never build command names by hand.
export const api = {
  connect: (req) => invoke("connect", { req }),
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
  pathsExist: (id, patterns) => invoke("paths_exist", { id, patterns }),
  confRead: (id, path, style, keys) => invoke("conf_read", { id, path, style, keys }),
  confApply: (id, path, style, changes, check, units, mode) => invoke("conf_apply", { id, path, style, changes, check, units, mode }),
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
  shellOpen: (id, term, cols, rows) => invoke("shell_open", { id, term, cols, rows }),
  shellInput: (id, term, data) => invoke("shell_input", { id, term, data }),
  shellResize: (id, term, cols, rows) => invoke("shell_resize", { id, term, cols, rows }),
  shellClose: (id, term) => invoke("shell_close", { id, term }),
  profilesList: () => invoke("profiles_list"),
  profileSave: (profile) => invoke("profile_save", { profile }),
  profileDelete: (id) => invoke("profile_delete", { id }),
};

export const errText = (e) => (typeof e === "string" ? e : e?.message || JSON.stringify(e));
export const uid = () => crypto.randomUUID();
