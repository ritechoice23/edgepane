/** A database included in a backup. */
export interface BackupDb {
  /** "mysql" or "postgres" */
  engine: string;
  name: string;
}

export interface BackupSchedule {
  kind: "off" | "hourly" | "daily" | "weekly";
  hour: number;
  minute: number;
  /** 0 = Sunday */
  weekday: number;
}

export interface BackupJob {
  id: string;
  name: string;
  paths: string[];
  databases: BackupDb[];
  dest: string;
  keep: number;
  schedule: BackupSchedule;
}

export interface BackupStatus {
  /** unix seconds of the last run */
  at: number;
  ok: boolean;
  bytes: number;
  secs: number;
  message: string;
}

export interface BackupView extends BackupJob {
  status: BackupStatus | null;
  /** the schedule is installed on the server */
  scheduled: boolean;
}

export interface BackupDiscovered {
  paths: string[];
  databases: BackupDb[];
  hasCron: boolean;
}

export interface BackupItem {
  stamp: string;
  kb: number;
  files: string[];
}

export interface RestoreReq {
  files: boolean;
  databases: BackupDb[];
  toOriginal: boolean;
}

/** What one server answered to a fleet action. */
export interface FleetResult {
  job: string;
  id: string;
  label: string;
  ok: boolean;
  code: number | null;
  output: string;
  secs: number;
}
