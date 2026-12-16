import { invoke } from "@tauri-apps/api/core";
import type {
  Address,
  ArchivedSite,
  ApplyResult,
  CertScan,
  ConfChange,
  ConfStyle,
  ConfValue,
  CronInfo,
  TimeInfo,
  HttpsReq,
  JobFix,
  RepoCheck,
  KeyRef,
  NewSite,
  Preflight,
  Repos,
  Sites,
  UpdateInfo,
} from "../types/manage.ts";

export const manageCommands = {
  sitesList: (id: string) => invoke<Sites>("sites_list", { id }),
  siteAddDomain: (id: string, file: string, primary: string, domain: string, action: "add" | "primary" | "remove" = "add") =>
    invoke<ApplyResult>("site_add_domain", { id, file, primary, domain, action }),
  siteAddress: (id: string, host: string) => invoke<Address>("site_address", { id, host }),
  siteAccess: (id: string, file: string, primary: string, ip: string | null) => invoke<ApplyResult>("site_access", { id, file, primary, ip }),
  siteRetarget: (id: string, file: string, primary: string, from: string, to: string) => invoke<ApplyResult>("site_retarget", { id, file, primary, from, to }),
  siteOpen: (domain: string, ssl: boolean) => invoke<void>("site_open", { domain, ssl }),
  siteArchives: (id: string) => invoke<ArchivedSite[]>("site_archives", { id }),
  siteRestore: (id: string, archive: string) => invoke<void>("site_restore", { id, archive }),
  /** `siblings` is the list of related files the user was shown; the delete is refused when it no longer matches */
  siteDelete: (id: string, file: string, domains: string[], siblings?: string[]) =>
    invoke<string>("site_delete", { id, file, domains, siblings }),
  /** Tie a website that was set up by hand to a deployment (writes the marker into its configuration). */
  siteLinkDeployment: (id: string, file: string, primary: string, deploymentId: string) =>
    invoke<ApplyResult>("site_link_deployment", { id, file, primary, deploymentId }),
  siteToggle: (id: string, server: string, name: string, enable: boolean) =>
    invoke<string>("site_toggle", { id, server, name, enable }),
  siteCreate: (id: string, job: string, site: NewSite) => invoke<void>("site_create", { id, job, site }),
  certsScan: (id: string) => invoke<CertScan>("certs_scan", { id }),
  certsRenew: (id: string, job: string, name: string | null, dry: boolean, force: boolean) =>
    invoke<void>("certs_renew", { id, job, name, dry, force }),
  certsDelete: (id: string, job: string, name: string) => invoke<void>("certs_delete", { id, job, name }),
  certsAutorenew: (id: string, job: string) => invoke<void>("certs_autorenew", { id, job }),
  httpsPreflight: (id: string, domains: string[]) => invoke<Preflight>("https_preflight", { id, domains }),
  siteHttps: (id: string, job: string, req: HttpsReq) => invoke<void>("site_https", { id, job, req }),
  pathsExist: (id: string, patterns: string[]) => invoke<string[]>("paths_exist", { id, patterns }),
  confRead: (id: string, path: string, style: ConfStyle, keys: KeyRef[]) =>
    invoke<ConfValue[]>("conf_read", { id, path, style, keys }),
  confLive: (id: string, probe: string, keys: string[]) => invoke<ConfValue[]>("conf_live", { id, probe, keys }),
  confApply: (
    id: string,
    path: string,
    style: ConfStyle,
    changes: ConfChange[],
    check: string,
    units: string[],
    mode: string,
  ) => invoke<ApplyResult>("conf_apply", { id, path, style, changes, check, units, mode }),
  confWrite: (id: string, path: string, content: string, check: string, units: string[], mode: string) =>
    invoke<ApplyResult>("conf_write", { id, path, content, check, units, mode }),
  unitsApply: (id: string, units: string[], mode: string) => invoke<string>("units_apply", { id, units, mode }),
  powerAction: (id: string, action: string) => invoke<void>("power_action", { id, action }),
  timeInfo: (id: string) => invoke<TimeInfo>("time_info", { id }),
  timeZones: (id: string) => invoke<string[]>("time_zones", { id }),
  timeSetZone: (id: string, zone: string) => invoke<void>("time_set_zone", { id, zone }),
  timeSetNtp: (id: string, enable: boolean) => invoke<void>("time_set_ntp", { id, enable }),
  timeSetClock: (id: string, datetime: string) => invoke<void>("time_set_clock", { id, datetime }),
  cronRead: (id: string, scope: string) => invoke<string>("cron_read", { id, scope }),
  cronWrite: (id: string, scope: string, text: string) => invoke<void>("cron_write", { id, scope, text }),
  cronInfo: (id: string) => invoke<CronInfo>("cron_info", { id }),
  cronLogs: (id: string) => invoke<string>("cron_logs", { id }),
  updatesCheck: (id: string) => invoke<UpdateInfo>("updates_check", { id }),
  updatesRun: (id: string, job: string, action: string, packages?: string[] | null) =>
    invoke<void>("updates_run", { id, job, action, packages }),
  reposList: (id: string) => invoke<Repos>("repos_list", { id }),
  repoToggle: (id: string, file: string, kind: string, index: number, section: string | null, enable: boolean) =>
    invoke<void>("repo_toggle", { id, file, kind, index, section, enable }),
  repoAdd: (id: string, job: string, spec: string) => invoke<void>("repo_add", { id, job, spec }),
  repoRemove: (id: string, file: string) => invoke<void>("repo_remove", { id, file }),
  repoEntryGet: (id: string, file: string, kind: string, index: number, section: string | null) =>
    invoke<string>("repo_entry_get", { id, file, kind, index, section }),
  repoEntrySave: (id: string, file: string, kind: string, index: number, section: string | null, text: string) =>
    invoke<void>("repo_entry_save", { id, file, kind, index, section, text }),
  reposCheck: (id: string) => invoke<RepoCheck>("repos_check", { id }),
  jobFixMany: (id: string, job: string, fixes: { id: string; target: string | null }[]) => invoke<void>("job_fix_many", { id, job, fixes }),
  jobDiagnose: (text: string) => invoke<JobFix[]>("job_diagnose", { text }),
  jobFix: (id: string, job: string, fix: string, target: string | null) => invoke<void>("job_fix", { id, job, fix, target }),
};
