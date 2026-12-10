// IPC types for src-tauri/src/security.rs and observe.rs.

// ---- firewall

export interface RuleRef {
  n: number;
  /** Opaque text echoed back to fw_remove so a stale list can never delete the wrong rule. */
  text: string;
}

export type FwAction = "allow" | "deny" | "reject" | "limit";
export type FwDirection = "in" | "out" | "fwd";
export type FwFamily = "both" | "v4" | "v6";
export type FwBackend = "ufw" | "firewalld" | "none";

export interface FwRule {
  action: FwAction;
  direction: FwDirection;
  port: string;
  proto: string;
  from: string;
  /** Service or application-profile name when there is no plain port. */
  label: string;
  comment: string;
  family: FwFamily;
  refs: RuleRef[];
}

export interface Listening {
  proto: string;
  port: number;
  addr: string;
  process: string;
  local: boolean;
}

export interface Jail {
  name: string;
  banned: string[];
}

export interface FwStatus {
  backend: FwBackend;
  active: boolean;
  defaultIn: string;
  defaultOut: string;
  zone: string;
  rules: FwRule[];
  listening: Listening[];
  sshPorts: number[];
  fail2ban: boolean;
  jails: Jail[];
  /** Package manager found on the server (apt-get, dnf, ...); empty when unknown. */
  pm: string;
}

// ---- fail2ban

/** One running jail, as read from fail2ban-client. */
export interface F2bJail {
  name: string;
  currentlyFailed: number;
  totalFailed: number;
  currentlyBanned: number;
  totalBanned: number;
  banned: string[];
  /** The log files or journal the jail watches. */
  source: string;
  /** Seconds; -1 is forever. */
  banTime: number;
  findTime: number;
  maxRetry: number;
  /** Addresses that are never banned (loopback is always included). */
  ignore: string[];
}

export interface F2bStatus {
  installed: boolean;
  running: boolean;
  /** Starts when the server boots. */
  boot: boolean;
  version: string;
  /** Package manager found on the server; empty when unknown. */
  pm: string;
  /** The address this connection comes from, as the server sees it. */
  myIp: string;
  jails: F2bJail[];
  /** Every jail defined in the configuration, running or not. */
  available: string[];
}

/** What gets saved for a jail. */
export interface F2bJailCfg {
  enabled: boolean;
  /** Seconds, or -1 for forever. */
  banTime: number;
  findTime: number;
  maxRetry: number;
  ignore: string[];
}

export type F2bAction = "start" | "stop" | "restart" | "reload" | "enable" | "disable";

export interface F2bEvent {
  time: string;
  jail: string;
  kind: "ban" | "unban" | "restore" | "found";
  ip: string;
}

/** Rule to add; `proto` may be "" or "any" for both protocols, `from` "" for anywhere. */
export interface NewRule {
  action: FwAction;
  direction: "in" | "out";
  proto: string;
  port: string;
  from: string;
  comment: string;
}

export type FwDefaultDirection = "incoming" | "outgoing";
export type FwPolicy = "allow" | "deny" | "reject";

// ---- users and groups

export type PasswordState = "pass" | "locked" | "none" | "empty" | "unknown";

export interface UserRow {
  name: string;
  uid: number;
  gid: number;
  fullName: string;
  home: string;
  shell: string;
  primaryGroup: string;
  groups: string[];
  state: PasswordState;
  expired: boolean;
  /** Number of authorized SSH keys. */
  keys: number;
  admin: boolean;
  nopasswd: boolean;
  lastLogin: string;
  canLogin: boolean;
  system: boolean;
}

export interface GroupRow {
  name: string;
  gid: number;
  members: string[];
  system: boolean;
}

export interface UsersInfo {
  users: UserRow[];
  groups: GroupRow[];
  shells: string[];
  adminGroup: string;
  /** True when sudo was not available: read-only, no password state. */
  limited: boolean;
}

export interface NewUser {
  name: string;
  fullName: string;
  shell: string;
  password: string;
  admin: boolean;
  groups: string[];
  forceChange: boolean;
  /** Initial authorized SSH public key(s); empty for none. */
  key: string;
}

export interface Names {
  users: string[];
  groups: string[];
}

// ---- sign-in activity and permissions

export interface Login {
  user: string;
  tty: string;
  host: string;
  when: string;
  active: boolean;
}

export interface Activity {
  recent: Login[];
  failed: Login[];
}

export interface PathInfo {
  /** Octal mode, e.g. "644". */
  mode: string;
  owner: string;
  group: string;
  /** snake_case on the wire: the Rust struct has no camelCase rename. */
  is_dir: boolean;
}

// ---- observe: alerts, overview, history

export type AlertSeverity = "warn" | "crit";

export interface Alert {
  id: string;
  conn: string;
  server: string;
  label: string;
  kind: string;
  severity: AlertSeverity;
  message: string;
  /** Unix seconds. */
  since: number;
  /** 0 = not snoozed, -1 = snoozed until the problem clears, otherwise the unix second the snooze ends */
  snoozedUntil: number;
}

/** Alert settings for one server that differ from the global ones. */
export interface AlertRules {
  diskPct: number | null;
  memPct: number | null;
  loadPerCpu: number | null;
  /** services that must be running */
  watch: string[];
}

export interface OverviewDisk {
  mount: string;
  /** Bytes. */
  size: number;
  /** Bytes. */
  used: number;
  pct: number;
}

export interface Overview {
  os: string | null;
  kernel: string | null;
  host: string | null;
  upsecs: number | null;
  cpus: number | null;
  /** 1, 5 and 15 minute load averages as text. */
  load: string[] | null;
  reboot: boolean;
  /** Bytes. */
  memTotal: number;
  memUsed: number;
  swapTotal: number;
  swapUsed: number;
  disks: OverviewDisk[];
  failed: string[];
  errors: string[];
  /** Pending package updates; null when the package manager is not apt. */
  updates: number | null;
  ports: number | null;
  /** Failed SSH sign-ins in the last 24 hours. */
  sshFailures: number | null;
}

export interface HistoryPoint {
  /** Unix seconds. */
  t: number;
  /** Absent on downsampled points. */
  v?: number;
  /** Percent; null on the first sample, which has no previous one to compare. */
  cpu: number | null;
  mem: number;
  swap: number;
  load: number;
  disk: number;
  /** Bytes per second. */
  rx: number;
  tx: number;
  /** Count of failed systemd units. */
  failed: number;
  /** Absent on downsampled points. */
  cpus?: number;
}

// ---- observe: logs, changes, logins

export type LogSince = "15m" | "1h" | "6h" | "24h" | "7d" | "boot" | "";

export interface LogQuery {
  unit: string;
  /** Highest numeric priority to include (3 = errors and worse). */
  priority: number | null;
  since: LogSince;
  text: string;
  lines: number;
  /** A well-known log file, "*" for the journal plus every known file, "" for the journal only. */
  file: string;
  sudo: boolean;
}

export type ChangeKind = "added" | "removed" | "changed";

export interface Change {
  section: string;
  change: ChangeKind;
  key: string;
  before: string | null;
  after: string | null;
}

export interface ChangesOut {
  /** Unix seconds. */
  from: number;
  to: number;
  /** No stored state is old enough: the comparison starts at the oldest one available. */
  approx: boolean;
  hasHistory: boolean;
  truncated: boolean;
  changes: Change[];
}

export interface FpInfo {
  count: number;
  first: number | null;
  last: number | null;
  baseline: number | null;
}

export interface FailedFrom {
  ip: string;
  count: number;
  users: string[];
  last: string;
}

export interface Accepted {
  when: string;
  user: string;
  ip: string;
  method: string;
  /** First seen from this address within the last week. */
  isNew: boolean;
}

export interface LoginReview {
  failed: FailedFrom[];
  failedTotal: number;
  accepted: Accepted[];
  firstRun: boolean;
  newSources: number;
}
