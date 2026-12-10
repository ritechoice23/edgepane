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
  /** Docker volumes, saved from their data folder */
  volumes: string[];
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
  volumes: string[];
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

// ---- Docker
export interface DockerStatus {
  installed: boolean;
  bin: string;
  version: string;
  denied: boolean;
  error: string;
  sudo: boolean;
  compose: boolean;
}

export interface DockerContainer {
  id: string;
  name: string;
  image: string;
  state: string;
  status: string;
  ports: string;
  created: string;
  project: string | null;
  health: string | null;
}

export interface DockerStat {
  name: string;
  cpu: number;
  mem: number;
  memUsage: string;
}

export interface DockerInspect {
  name: string;
  image: string;
  created: string;
  started: string;
  command: string;
  restartPolicy: string;
  restartCount: number;
  env: string[];
  mounts: { kind: string; source: string; dest: string; rw: boolean }[];
  networks: string[];
  ports: string[];
}

export interface DockerImage {
  id: string;
  repo: string;
  tag: string;
  size: string;
  created: string;
  dangling: boolean;
}

export interface DockerStorage {
  volumes: { name: string; driver: string; unused: boolean }[];
  networks: { id: string; name: string; driver: string; scope: string }[];
}

export interface CleanupItem {
  name: string;
  detail: string;
}

export interface DockerService {
  id: string;
  name: string;
  mode: string;
  replicas: string;
  image: string;
  ports: string;
}

export interface DockerSwarm {
  active: boolean;
  manager: boolean;
  services: DockerService[];
  nodes: { id: string; name: string; status: string; availability: string; role: string }[];
}

// ---- Kubernetes
export interface KubeStatus {
  installed: boolean;
  tool: string;
  version: string;
  sudo: boolean;
  error: string;
  contexts: string[];
  current: string;
}

export interface KubeRow {
  ns: string;
  name: string;
  cells: string[];
  /** "ok", "warn", "bad" or empty */
  state: string;
  created: string;
}

export interface KubeTable {
  kind: string;
  headers: string[];
  rows: KubeRow[];
}

export interface KubeUsage {
  ns: string;
  name: string;
  cpu: string;
  mem: string;
}
