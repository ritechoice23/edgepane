import type { AppSpec } from "./ops.ts";

export type SiteKind = "static" | "php" | "proxy";

export interface Site {
  deploymentId?: string | null;
  /** another website's configuration (not this one's http/https pair) names the same deployment, so the link is not certain */
  deploymentAmbiguous?: boolean;
  id: string;
  server: string;
  name: string;
  file: string;
  enabled: boolean;
  canToggle: boolean;
  domains: string[];
  root: string | null;
  ports: string[];
  ssl: boolean;
  kind: string;
  /** where the site's own `/` is forwarded to; null when it is not an app proxy */
  upstream: string | null;
  /** how many different addresses the configuration forwards to; more than one means no single app is "the" upstream */
  upstreamCount?: number;
  /** listens as the server that answers requests no other site claims */
  defaultServer?: boolean;
  /** the file carries Certbot's HTTPS lines: names added by hand would not get a certificate */
  certbot?: boolean;
  /** the other configuration files that answer to exactly the same addresses (an http/https pair): one website kept in several files */
  siblings?: string[];
  /** First certificate file the site's config points at. */
  cert: string | null;
  logs?: { file: string; label: string }[];
  /** the one address allowed to open the site, when it is limited (a free preview address starts out that way) */
  access?: string | null;
}

export interface WebServer {
  name: string;
  state: string;
}

export interface Sites {
  servers: WebServer[];
  tools: string[];
  sites: Site[];
  /** configuration files that exist but could not be read, so a website in them is missing from `sites` */
  unreadable?: string[];
}

export interface NewSite {
  deploymentId?: string;
  server: "nginx" | "apache";
  name: string;
  domain: string;
  kind: SiteKind;
  repo?: string | null;
  branch?: string | null;
  subdir?: string | null;
  port?: number | null;
  /** run the repository as a Node app under PM2 behind this site (an app proxy site) */
  app?: AppSpec | null;
  /** install Node.js and PM2 when the server has none */
  installRuntime?: boolean;
  /** serve a folder that is already on the server, such as code a deploy fetched, instead of making a new one */
  root?: string | null;
  /** open the site only from this address; empty for anyone */
  allowIp?: string | null;
}

/** Where the server can be reached from the internet, and where the user is connecting from. */
export interface Address {
  ip: string | null;
  /** only a private network can reach that address */
  private: boolean;
  /** the address this app connects from, as the server sees it; null through a jump host */
  me: string | null;
}

/** ini: `key = value` with [sections]; eq: same, `#` comments; space: `key value`; directive: `key value;` */
export type ConfStyle = "ini" | "eq" | "space" | "directive";

export interface KeyRef {
  key: string;
  section?: string | null;
}

export interface ConfValue {
  key: string;
  value: string | null;
}

export interface ConfChange {
  key: string;
  value: string;
  section?: string | null;
}

export interface ApplyResult {
  message: string;
}

export type UnitMode = "reload" | "restart" | "none";

export type PowerAction = "reboot" | "poweroff";
export type CronScope = "user" | "root";

export interface CronTimer {
  unit: string;
  state: string;
  next: string;
  last: string;
  runs: string;
  desc: string;
}

/** Note: the Rust side serializes these two fields in snake_case. */
export interface CronInfo {
  service: string | null;
  service_state: string;
  service_enabled: string;
  timers: CronTimer[];
  system: string[];
}

export interface Upgradable {
  name: string;
  from: string;
  to: string;
  security: boolean;
}

export interface UpdateInfo {
  pm: string;
  upgradable: Upgradable[];
  rebootRequired: boolean;
  /** Unix seconds of the last package index refresh. */
  checkedAt: number | null;
}

export type UpdateAction = "refresh" | "upgrade" | "full" | "autoremove" | "clean";

export interface Repo {
  id: string;
  file: string;
  /** list | sources | ... */
  kind: string;
  /** Line number (list) or stanza / section index. */
  index: number;
  name: string;
  uri: string;
  suite: string;
  components: string;
  enabled: boolean;
  removable: boolean;
  section: string | null;
}

export interface Repos {
  pm: string;
  repos: Repo[];
}

/** A known package-manager failure found in a job's log, and the repair EdgePane can run for it. */
export interface JobFix {
  id: string;
  title: string;
  detail: string;
  /** Repository address for "disable-repo"; null for the rest. */
  target: string | null;
  /** The repositories it is about (an address, or a section name on dnf); empty for system-wide fixes. */
  repos: string[];
}

/** What refreshing the package lists says about the repositories. */
export interface RepoCheck {
  /** Every repository refreshed without complaint. */
  ok: boolean;
  fixes: JobFix[];
  /** The end of what the package manager printed. */
  output: string;
  /** Unix seconds. */
  checkedAt: number;
}

export interface Cert {
  /** Primary certificate file (the full chain when there is one). */
  path: string;
  /** Other files that hold the same certificate. */
  paths: string[];
  /** Let's Encrypt certificate name, when managed by certbot. */
  name: string | null;
  /** letsencrypt | caddy | acme.sh | self-signed | custom */
  kind: string;
  /** How certbot renews it: nginx, apache, webroot, standalone, manual... */
  auth: string | null;
  subject: string;
  issuer: string;
  domains: string[];
  notBefore: string;
  notAfter: string;
  expires: number;
  daysLeft: number;
  selfSigned: boolean;
  fingerprint: string;
  /** A website's config points at this certificate (so its expiry matters). */
  used: boolean;
}

export interface CertScan {
  tools: string[];
  /** timer | cron | none: whether something renews certificates automatically. */
  renewal: string;
  certs: Cert[];
  /** Certificate files that website configs point at, readable or not. */
  usedFiles: number;
}

export interface DnsCheck {
  domain: string;
  ips: string[];
}

export interface Preflight {
  dns: DnsCheck[];
  local: string[];
  port80: boolean;
  port443: boolean;
  certbot: boolean;
}

export type HttpsMethod = "letsencrypt" | "custom" | "selfsigned" | "existing";

export interface HttpsReq {
  server: string;
  name: string;
  file: string;
  domains: string[];
  method: HttpsMethod;
  email?: string | null;
  agree?: boolean;
  redirect?: boolean;
  cert?: string | null;
  key?: string | null;
  chain?: string | null;
  /** Let's Encrypt certificate name already on the server (method "existing"). */
  existing?: string | null;
}

/** The server's clock, as reported by the server itself. */
export interface TimeInfo {
  /** IANA zone name (for example Africa/Lagos), or a short name when the server has no timedatectl */
  zone: string;
  /** server time, seconds since 1970 (UTC) */
  epoch: number;
  /** UTC offset such as +0100 */
  offset: string;
  /** automatic time sync (NTP) is on */
  ntp: boolean;
  synced: boolean;
  /** the time zone and clock can be changed from here */
  canSet: boolean;
}

/** A website that was deleted and can be restored. Archives made by one deletion share a `group`: they are the files of one website. */
export interface ArchivedSite {
  archive: string;
  original: string;
  domains: string[];
  group?: string | null;
  /** every file the deleted website was kept in, this one included */
  members?: string[];
}
