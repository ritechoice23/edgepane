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

// ---------------------------------------------------------------- Node apps (PM2)

export interface Pm2Daemon {
  user: string;
  home: string;
  running: boolean;
}

export interface Pm2Status {
  user: string;
  home: string;
  node: string;
  npm: string;
  /** PM2's version for the signed-in account; empty when it is not installed */
  pm2: string;
  daemons: Pm2Daemon[];
  /** other accounts' PM2 folders could be looked at (administrator rights) */
  allUsers: boolean;
}

export interface Pm2EnvPair {
  name: string;
  value: string;
}

export interface Pm2Proc {
  id: number;
  name: string;
  namespace: string;
  pid: number;
  /** online, stopped, errored, launching, stopping or waiting restart */
  status: string;
  restarts: number;
  unstable: number;
  /** seconds since it started; only for a running process */
  uptime: number | null;
  cpu: number;
  mem: number;
  script: string;
  cwd: string;
  interpreter: string;
  mode: "fork" | "cluster";
  instances: number;
  outLog: string;
  errLog: string;
  version: string;
  nodeVersion: string;
  args: string;
  nodeArgs: string;
  git: string | null;
  watch: boolean;
  autorestart: boolean;
  maxMemory: number | null;
  ports: number[];
  env: Pm2EnvPair[];
}

export interface Pm2Listing {
  user: string;
  node: string;
  pm2: string;
  running: boolean;
  /** enabled or disabled; empty without systemd */
  startup: string;
  saved: string[] | null;
  unsaved: boolean;
  procs: Pm2Proc[];
}

export interface Pm2Project {
  exists: boolean;
  name: string;
  hasPackage: boolean;
  scripts: string[];
  main: string | null;
  ecosystem: string | null;
  entry: string | null;
  git: boolean;
  installed: boolean;
}

export interface EnvVar {
  name: string;
  value: string;
}

export type StartMode = "auto" | "npm" | "script" | "ecosystem";

/** How to run one Node app under PM2 (the same shape the Websites app sends for a new Node site). */
export interface AppSpec {
  name: string;
  mode: StartMode;
  script: string | null;
  interpreter: string | null;
  cluster: boolean;
  instances: number | null;
  port: number | null;
  env: EnvVar[];
  maxMemory: string | null;
  autorestart: boolean;
  install: boolean;
  build: string | null;
  ecosystem: boolean;
}
