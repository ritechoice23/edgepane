// Shapes of the core IPC commands (src-tauri/src: commands.rs, ssh.rs, store.rs, vault.rs, agent.rs, connectors.rs).
import type { Accent } from "../lib/accent.ts";

// ---- connection -----------------------------------------------------------

export type ConnectAuth =
  | { type: "password"; password: string }
  | { type: "key"; path: string; passphrase?: string | null }
  | { type: "keyData"; pem: string; passphrase?: string | null }
  /** the keys held by the OS SSH agent; nothing secret is typed or stored */
  | { type: "agent" };

export interface ConnectReq {
  host: string;
  port: number;
  user: string;
  auth: ConnectAuth;
  sudoPassword?: string | null;
  acceptFingerprint?: string | null;
  /** id of a saved server to connect through (a bastion / jump host) */
  jumpId?: string | null;
}

/** Result of connect / connectSaved. Serialized by Rust in snake_case (`is_root`). */
export interface Connected {
  id: string;
  user: string;
  is_root: boolean;
  home: string;
  /** stable per-server key used for the audit log, snapshots and history */
  key: string;
}

/** An open server connection as the UI tracks it (Connected + the profile it came from). */
export interface Session {
  id: string;
  user: string;
  isRoot: boolean;
  home: string;
  key: string;
  host: string;
  port: number;
  profileId: string | null;
  label: string;
  /** the colour that tells this server apart (a palette name from lib/accent.ts) */
  accent: Accent;
}

/** What the connection holds about sudo (asked locally, nothing goes to the server). */
export interface SudoInfo {
  user: string;
  isRoot: boolean;
  /** a sudo password is held for this connection (it is never sent to the page) */
  hasPassword: boolean;
  /** the user Files and the Editor act as when sudo is on; null is root */
  runAs: string | null;
}

/** What the server says about this account's sudo: works, needs a password, the one held is wrong, not allowed, not installed. */
export type SudoState = "ok" | "password" | "wrong" | "denied" | "missing" | "error";

/** An account on the server, for "Run as" and "Open a terminal as". */
export interface LoginUser {
  name: string;
  uid: number;
  home: string;
  shell: string;
  /** can sign in (has a real shell) */
  login: boolean;
  /** a service account rather than a person */
  system: boolean;
}

/** Output of the `system_info` script; any key can be missing when the server lacks the tool. */
export interface SystemInfo {
  os?: string;
  kernel?: string;
  host?: string;
  arch?: string;
  uptime?: string;
  upsecs?: string;
  since?: string;
  cpus?: string;
  load?: string;
  mem?: string;
  memPct?: string;
  disk?: string;
  diskPct?: string;
  ip?: string;
  /** package manager: apt-get, dnf, yum, pacman, apk or zypper */
  pm?: string;
}

// ---- monitor --------------------------------------------------------------

export interface MonProc {
  pid: number;
  user: string;
  pri: string;
  ni: string;
  /** KiB */
  virt: number;
  /** KiB */
  res: number;
  state: string;
  mem: number;
  threads: number;
  /** cumulative CPU jiffies (user + system); the UI diffs two snapshots */
  ticks: number;
  cmd: string;
}

export interface Snapshot {
  /** one row per `cpu` line of /proc/stat: user nice system idle iowait irq softirq steal */
  cpu: number[][];
  /** selected /proc/meminfo values in KiB (MemTotal, MemFree, MemAvailable, Buffers, Cached, ...) */
  mem: Record<string, number>;
  load: string[];
  uptime: number;
  /** clock ticks per second */
  hz: number;
  procs: MonProc[];
}

export type KillSignal = "TERM" | "KILL" | "HUP" | "INT" | "STOP" | "CONT" | "USR1" | "USR2";

// ---- files ----------------------------------------------------------------

export interface FileEntry {
  name: string;
  is_dir: boolean;
  is_link: boolean;
  size: number;
  /** unix seconds */
  mtime: number;
  mode: string;
  owner: string;
  group: string;
}

export interface Listing {
  path: string;
  entries: FileEntry[];
}

// ---- services -------------------------------------------------------------

export interface Service {
  unit: string;
  active: string;
  sub: string;
  enabled: string;
  description: string;
}

export type ServiceAction = "start" | "stop" | "restart" | "reload" | "enable" | "disable";

// ---- apps catalog ---------------------------------------------------------

export interface VariantInfo {
  label: string;
  package: string;
  installed: boolean;
  version: string | null;
  /** offered by the configured repositories */
  available: boolean;
}

export interface AppInfo {
  id: string;
  label: string;
  desc: string;
  package: string;
  cat: string;
  /** id of the app this is an add-on of; empty when it is a top-level app */
  parent: string;
  installed: boolean;
  version: string | null;
  variants: VariantInfo[];
}

export interface Catalog {
  pm: string;
  /** "built-in", or "custom" when a catalog.json in the data folder is in use */
  source: string;
  revision: string;
  apps: AppInfo[];
}

// ---- profiles -------------------------------------------------------------

/** What we last learned about a saved server; written by the UI. */
export interface ProfileMeta {
  os: string;
  ip: string;
  host: string;
  /** ms since epoch */
  seen: number;
}

export type ProfileAuth = "password" | "key" | "agent";

/** A saved server. No secrets: those are in the vault, keyed by `id`. */
export interface Profile {
  id: string;
  name: string;
  host: string;
  port: number;
  user: string;
  auth: ProfileAuth;
  keyPath: string | null;
  /** id of another saved server this one is reached through */
  jump?: string | null;
  /** the colour the owner picked for this server; absent means automatic */
  accent?: string | null;
  meta: ProfileMeta | null;
}

/** What profileSave accepts: `meta` may be left out to keep the stored one. */
export type ProfileInput = Omit<Profile, "meta"> & { meta?: ProfileMeta | null };

/** One host from the OpenSSH config file (`~/.ssh/config`). */
export interface SshConfigHost {
  alias: string;
  host: string;
  user: string | null;
  port: number;
  identityFile: string | null;
  proxyJump: string | null;
  /** a server with the same address, port and user is already saved */
  saved: boolean;
}

export interface SshConfigImported {
  added: number;
  skipped: number;
  notes: string[];
}

/** A saved local port forward. */
export interface Tunnel {
  id: string;
  /** stable key of the server it belongs to (`Session.key`) */
  server: string;
  name: string;
  /** 0 = pick a free port each time */
  localPort: number;
  remoteHost: string;
  remotePort: number;
  /** start whenever the server connects */
  auto: boolean;
}

/** Progress message from the connection watcher (event `conn-state`). */
export interface ConnState {
  id: string;
  label: string;
  state: "reconnecting" | "connected" | "lost";
  attempt: number;
  max: number;
  error: string;
}

// ---- vault ----------------------------------------------------------------

export interface VaultStatus {
  exists: boolean;
  unlocked: boolean;
  /** this device holds the unlock key in its keychain */
  remembered: boolean;
  servers: number;
}

export interface SecretIn {
  password?: string | null;
  passphrase?: string | null;
  sudo?: string | null;
  /** path of a private key file to copy into the vault */
  keyFile?: string | null;
}

/** Everything saved for one server; every field is optional. */
export interface Secret {
  password: string | null;
  keyPem: string | null;
  passphrase: string | null;
  sudo: string | null;
}

export interface SavedSecret {
  password: boolean;
  key: boolean;
  passphrase: boolean;
  sudo: boolean;
}

// ---- data folder, prefs ---------------------------------------------------

export interface DataInfo {
  path: string;
  defaultPath: string;
  custom: boolean;
  bytes: number;
  files: number;
}

export interface DataProbe {
  /** already an EdgePane data folder */
  existing: boolean;
  hasVault: boolean;
  servers: number;
}

export interface Prefs {
  /** keep audit entries this many days (0 = forever) */
  auditDays: number;
  /** previous versions kept per file */
  snapshotKeep: number;
  /** check the connected servers in the background */
  sampling: boolean;
  sampleSecs: number;
  diskPct: number;
  memPct: number;
  loadPerCpu: number;
  notify: boolean;
  /** lock the credential vault after this many idle minutes (0 = never) */
  vaultLockMins: number;
  /** keep server samples in the data folder this many days (0 = this run only) */
  historyDays: number;
  /** warn when the disk is predicted to fill within this many days (0 = off) */
  forecastDays: number;
  /** warn at this many failed SSH sign-ins in the last hour (0 = off) */
  failLogins: number;
  /** remind about a pending restart after this many days (0 = off) */
  rebootDays: number;
  /** hold back pop-ups for warnings between quietFrom and quietTo (hours 0-23) */
  quiet: boolean;
  quietFrom: number;
  quietTo: number;
}

// ---- audit log and versions -----------------------------------------------

export type AuditSource = "ui" | "terminal" | "agent" | "system";

export interface AuditEntry {
  /** schema version of this record */
  v: number;
  /** unix seconds */
  ts: number;
  server: string;
  label: string;
  source: AuditSource;
  category: string;
  action: string;
  target: string;
  ok: boolean;
  detail: string;
  /** id of the file version captured before the change */
  snap: string | null;
  requestId?: string;
  client?: string;
}

/** What the UI may record itself (agent entries are written by Rust only). */
export interface AuditIn {
  source: Exclude<AuditSource, "agent">;
  category: string;
  action: string;
  target: string;
  ok: boolean;
  detail: string;
}

export interface AuditQuery {
  server?: string | null;
  since?: number | null;
  until?: number | null;
  category?: string | null;
  source?: string | null;
  text?: string | null;
  limit?: number;
}

export type SnapKind = "file" | "cron" | "keys";

export interface Snap {
  id: string;
  ts: number;
  server: string;
  kind: SnapKind;
  path: string;
  bytes: number;
  reason: string;
  hash: string;
  sudo: boolean;
}

// ---- local agent interface ------------------------------------------------

export type AgentLevel = "read" | "ask" | "allow";

export interface AgentInfo {
  enabled: boolean;
  port: number;
  level: AgentLevel;
  token: string;
  running: boolean;
  error: string;
  url: string;
}

export interface PendingInfo {
  id: string;
  tool: string;
  server: string;
  summary: string;
  detail: string;
  client: string;
  inline: boolean;
  expiresAt: number;
  /** unix seconds */
  since: number;
}

export interface AgentTarget {
  id: string;
  name: string;
  found: boolean;
  /** our entry is present and matches the current address and token */
  configured: boolean;
  /** our entry is present but out of date (the token or port changed) */
  stale: boolean;
  file: string;
  error: string;
}

export interface AgentOutcome {
  id: string;
  name: string;
  ok: boolean;
  message: string;
}

/** A place other tools keep servers, with how many were found there. */
export interface ImportFound {
  id: "ssh" | "putty" | "filezilla" | "file";
  label: string;
  count: number;
  detail: string;
}

export interface ImportCandidate {
  index: number;
  name: string;
  host: string;
  port: number;
  user: string | null;
  keyPath: string | null;
  /** the source has a saved password for it (the password itself never reaches the page) */
  hasPassword: boolean;
  /** already saved, or repeats an earlier entry */
  saved: boolean;
}

export interface ImportScan {
  candidates: ImportCandidate[];
  /** entries left out, each with the reason */
  skipped: string[];
  /** passwords that could not be read (FileZilla master password) */
  passwordsUnreadable: number;
  notes: string[];
}
