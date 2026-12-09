import { invoke } from "@tauri-apps/api/core";
import type { BackupDb, BackupDiscovered, BackupItem, BackupJob, BackupView, RestoreReq } from "../types/ops.ts";

export const opsCommands = {
  // backups
  backupJobs: (id: string) => invoke<BackupView[]>("backup_jobs", { id }),
  backupDiscover: (id: string) => invoke<BackupDiscovered>("backup_discover", { id }),
  backupSave: (id: string, job: BackupJob) => invoke<BackupJob>("backup_save", { id, job }),
  backupDelete: (id: string, job: string) => invoke<void>("backup_delete", { id, job }),
  backupRun: (id: string, job: string, run: string) => invoke<void>("backup_run", { id, job, run }),
  backupList: (id: string, job: string) => invoke<BackupItem[]>("backup_list", { id, job }),
  backupRemove: (id: string, job: string, stamp: string) => invoke<void>("backup_remove", { id, job, stamp }),
  backupRestore: (id: string, job: string, stamp: string, req: RestoreReq, run: string) => invoke<void>("backup_restore", { id, job, stamp, req, run }),
  backupDownload: (id: string, job: string, stamp: string, name: string, path: string) => invoke<void>("backup_download", { id, job, stamp, name, path }),
  // fleet
  fleetTagsGet: () => invoke<Record<string, string[]>>("fleet_tags_get"),
  fleetTagsSet: (server: string, tags: string[]) => invoke<string[]>("fleet_tags_set", { server, tags }),
  fleetApply: (ids: string[], kind: "command" | "update", command: string, sudo: boolean, job: string) => invoke<number>("fleet_apply", { ids, kind, command, sudo, job }),
};

export type { BackupDb };
