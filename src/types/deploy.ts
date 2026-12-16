// Shapes the deploy commands (src-tauri/src/sitedeploy.rs and detect.rs) send and receive.

/** One script per deploy stage. An empty stage is skipped. */
export interface Steps {
  beforeInstall: string;
  install: string;
  build: string;
  /** migrations, cache warm-up: after the build and before the app is restarted */
  release: string;
  /** a service's command; for a container, the command that brings it up */
  start: string;
  afterDeploy: string;
  onFailure: string;
}

export type StageKey = keyof Steps;

export type ServeKind = "static" | "process" | "php-fpm" | "container";
export type Supervisor = "systemd" | "pm2" | "none";

/** How a site is fetched, built and run. It is kept on the server, next to the site. */
export interface DeploySpec {
  /** the site's name; also the name of its state folder, service and cron file */
  id: string;
  /** the folder with the code (the top of the Git repository) */
  dir: string;
  /** where the website is inside the repository, relative to dir; empty means the top */
  appDir: string;
  /** the account that owns the code and runs every stage */
  owner: string;
  repo: string;
  /** empty: the branch the folder is on */
  branch: string;
  language: string;
  framework: string;
  /** the tool a version manager installs for the stages (node, python...); empty uses the server's own */
  runtime: string;
  version: string;
  serve: ServeKind;
  supervisor: Supervisor;
  /** an existing systemd service to restart; empty lets EdgePane create one */
  unit: string;
  pm2Name: string;
  port: number | null;
  publishDir: string;
  healthUrl: string;
  /** the status the health check must get; 0 or absent: any 2xx */
  healthStatus?: number;
  steps: Steps;
  disabledStages?: string[];
  logRetention?: number;
  autoRollback: boolean;
  autoDeploy: boolean;
  /** minutes between checks of the repository */
  intervalMin: number;
  /** build each deploy in its own folder and switch a `current` link to it (see liveDir); off by default */
  releases?: boolean;
  /** how many releases to keep, 2 to 10 */
  keepReleases?: number;
  /** paths inside the website that every release shares (uploads, .env), relative to its folder */
  shared?: string[];
}

/** One kept release of a site that builds them. */
export interface ReleaseInfo {
  /** the folder name: <commit>-<time>-<pid> */
  id: string;
  sha: string;
  at: number;
  /** `current` names this one */
  live: boolean;
}

export interface Pair {
  name: string;
  value: string;
}

/** What the project looks like it needs. */
export interface Detected {
  language: string;
  framework: string;
  runtime: string;
  version: string;
  serve: ServeKind;
  port: number | null;
  publishDir: string;
  steps: Steps;
  services: string[];
  envNames: string[];
  env: Pair[];
  notes: string[];
  confidence: "high" | "medium" | "low";
  hasDockerfile: boolean;
}

export interface ProcInfo {
  pid: number;
  cwd: string;
  cmd: string;
  supervisor: "systemd" | "pm2" | "docker" | "none";
  unit: string;
}

/** A folder looked at without changing anything. */
export interface Inspect {
  error: string;
  /** the top of the Git repository; empty when the folder is not one */
  top: string;
  remote: string;
  branch: string;
  head: string;
  dirty: number;
  owner: string;
  detected: Detected | null;
  process: ProcInfo | null;
}

export type RunResult = "ok" | "fail" | "rolledback";

export interface Run {
  at: number;
  result: RunResult;
  sha: string;
  secs: number;
  message: string;
}

export interface HistoryRow {
  logId?: number | null;
  at: number;
  result: RunResult;
  sha: string;
  prev: string;
  secs: number;
  /** run, auto or rollback */
  trigger: string;
  subject: string;
}

/** One deploy as it stands on the server. */
export interface DeployInfo {
  revision?: string;
  id: string;
  spec: DeploySpec | null;
  last: Run | null;
  /** newest first */
  history: HistoryRow[];
  head: string;
  branch: string;
  subject: string;
  /** changed tracked files */
  dirty: number;
  /** the commit a rollback went to; auto-deploy waits for the next deploy by hand */
  pinned: string;
  /** the commit that failed to deploy */
  bad: string;
  checked: number;
  pauseUntil?: number;
  verified?: boolean;
  runnerCurrent?: boolean;
  auto: boolean;
  /** active, inactive, failed, or empty */
  service: string;
  /** a deploy is running on the server now */
  running?: boolean;
  /** one more deploy waits for the running one to end (see deployQueue) */
  queued?: boolean;
  envPending?: boolean;
  interrupted?: boolean;
  /** the first deploy was confirmed (or the site deployed before that was required) */
  trusted?: boolean;
  /** why the owner account is too powerful for a website; empty when fine */
  ownerWarning?: string;
  /** the last automatic check that failed before changing anything */
  pollAt?: number;
  pollMessage?: string;
  /** the complete releases still on the server, newest first (only when the site builds them) */
  releases?: ReleaseInfo[];
  /** the release `current` names; empty before the first release */
  liveRelease?: string;
}

export interface DeployInput {
  revision?: string;
  spec: DeploySpec;
  /** absent keeps what is on the server */
  env?: Pair[];
}

/** One thing a site needs on its server, and whether it is there. */
export interface Need {
  id: string;
  label: string;
  /** ok, missing, warn (there, but not right) or optional */
  state: "ok" | "missing" | "warn" | "optional";
  detail: string;
  /** what the install button does, or empty when there is nothing to click */
  fix: string;
  fixLabel: string;
}
export interface NeedsReq {
  owner: string;
  runtime: string;
  version: string;
  serve: ServeKind;
  services: string[];
}
