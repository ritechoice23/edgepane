// What the Server Settings app knows how to edit. Presentation only: the file format,
// which keys to show, and how to apply them live in one place per service.
//
// field.type: toggle | text | number | select
//   toggle: {on, off, def}  — the literal words written to the file
//   select: {options: [[value, label], ...]}
//   when:   {key: [values]} — only show this field when another field has one of these values
//   section: INI [section] or nginx block name the key belongs to

import type { ConfStyle, UnitMode } from "../types/manage.ts";

interface FieldBase {
  key: string;
  label: string;
  help?: string;
  /** INI [section] or nginx block name the key belongs to */
  section?: string;
  /** only show this field when another field has one of these values */
  when?: Record<string, string[]>;
}

/** The literal words written to the file for on and off; `def` is whether it is on when unset. */
export interface ToggleField extends FieldBase {
  type: "toggle";
  on: string;
  off: string;
  def: boolean;
}
export interface TextField extends FieldBase {
  type: "text";
  placeholder?: string;
  def: string;
}
export interface NumberField extends FieldBase {
  type: "number";
  unit?: string;
  def: string;
}
export interface SelectField extends FieldBase {
  type: "select";
  def: string;
  /** [value, label] */
  options: [value: string, label: string][];
}
export type Field = ToggleField | TextField | NumberField | SelectField;

export interface FieldGroup {
  group: string;
  fields: Field[];
}

/** A one-click starting point: field key -> value. */
export interface Preset {
  label: string;
  desc: string;
  values: Record<string, string>;
}

/** Per-file details filled in by `Target.meta(path)`. */
export interface TargetMeta {
  title: string;
  sub: string;
  /** which syntax check to run before applying */
  check: string;
  /** service units to reload / restart (first one that exists wins) */
  units: string[];
  mode: UnitMode;
  /** how to find the service version / presence, when it is not implied by the file */
  probe?: string;
  needsRestart?: boolean;
}

/** One kind of config file we can detect and edit as a form. */
export interface Target {
  id: string;
  brand: string;
  cat: string;
  style: ConfStyle;
  groups: FieldGroup[];
  presets: Preset[];
  /** glob patterns, `*` matches one path segment */
  paths: string[];
  danger?: string;
  meta: (path: string) => TargetMeta;
}

const T = (on: string, off: string, def: boolean): Pick<ToggleField, "type" | "on" | "off" | "def"> => ({ type: "toggle", on, off, def });

const PHP_INI: FieldGroup[] = [
  { group: "Limits", fields: [
    { key: "memory_limit", label: "Memory limit", help: "Most memory a single script may use.", type: "text", placeholder: "128M", def: "128M" },
    { key: "max_execution_time", label: "Max execution time", help: "Seconds before a script is stopped.", type: "number", unit: "sec", def: "30" },
    { key: "max_input_vars", label: "Max input variables", help: "Form fields accepted per request.", type: "number", def: "1000" },
  ] },
  { group: "Uploads", fields: [
    { key: "file_uploads", label: "Allow file uploads", help: "Lets PHP scripts receive uploaded files.", ...T("On", "Off", true) },
    { key: "upload_max_filesize", label: "Largest upload", help: "Per-file size limit.", type: "text", placeholder: "2M", def: "2M" },
    { key: "post_max_size", label: "Largest request", help: "Keep this at or above the upload limit.", type: "text", placeholder: "8M", def: "8M" },
  ] },
  { group: "Behaviour", fields: [
    { key: "date.timezone", label: "Timezone", help: "For example UTC or Africa/Lagos.", type: "text", placeholder: "UTC", def: "" },
    { key: "display_errors", label: "Show errors on pages", help: "Turn off on production servers.", ...T("On", "Off", false) },
    { key: "expose_php", label: "Advertise PHP version", help: "Adds an X-Powered-By header.", ...T("On", "Off", true) },
    { key: "allow_url_fopen", label: "Allow opening URLs as files", help: "fopen() and file_get_contents() on http:// URLs.", ...T("On", "Off", true) },
  ] },
  { group: "OPcache (speed)", fields: [
    { key: "opcache.enable", label: "Enable OPcache", help: "Keeps compiled scripts in memory. Big speed-up.", ...T("1", "0", true) },
    { key: "opcache.memory_consumption", label: "OPcache memory", help: "Megabytes reserved for cached code.", type: "number", unit: "MB", def: "128" },
    { key: "opcache.validate_timestamps", label: "Check files for changes", help: "Turn off in production for speed; redeploys then need a reload.", ...T("1", "0", true) },
  ] },
];

const PHP_POOL: FieldGroup[] = [
  { group: "Worker processes", fields: [
    { key: "pm", section: "www", label: "Process manager", help: "How PHP workers are started.", type: "select", def: "dynamic", options: [["dynamic", "Dynamic — scale between a min and max"], ["static", "Static — a fixed number"], ["ondemand", "On demand — start when needed"]] },
    { key: "pm.max_children", section: "www", label: "Max workers", help: "Upper limit of simultaneous PHP requests. Roughly: spare RAM ÷ memory per worker.", type: "number", def: "5" },
    { key: "pm.start_servers", section: "www", label: "Workers at start", type: "number", def: "2", when: { pm: ["dynamic"] } },
    { key: "pm.min_spare_servers", section: "www", label: "Min idle workers", type: "number", def: "1", when: { pm: ["dynamic"] } },
    { key: "pm.max_spare_servers", section: "www", label: "Max idle workers", type: "number", def: "3", when: { pm: ["dynamic"] } },
    { key: "pm.process_idle_timeout", section: "www", label: "Idle timeout", help: "How long an unused worker lives, e.g. 10s.", type: "text", def: "10s", when: { pm: ["ondemand"] } },
    { key: "pm.max_requests", section: "www", label: "Recycle after requests", help: "Restart a worker after this many requests. 0 = never. Guards against memory leaks.", type: "number", def: "0" },
  ] },
];

const NGINX: FieldGroup[] = [
  { group: "Performance", fields: [
    { key: "worker_processes", label: "Worker processes", help: "“auto” uses one per CPU core.", type: "text", placeholder: "auto", def: "auto" },
    { key: "worker_connections", section: "events", label: "Connections per worker", type: "number", def: "768" },
    { key: "keepalive_timeout", section: "http", label: "Keep-alive timeout", unit: "sec", type: "number", def: "65" },
    { key: "gzip", section: "http", label: "Compress responses (gzip)", help: "Smaller pages, slightly more CPU.", ...T("on", "off", true) },
  ] },
  { group: "Limits & privacy", fields: [
    { key: "client_max_body_size", section: "http", label: "Largest request body", help: "Raise this if uploads fail with 413.", type: "text", placeholder: "1m", def: "1m" },
    { key: "server_tokens", section: "http", label: "Show nginx version", help: "Off hides the version in error pages and headers.", ...T("on", "off", true) },
  ] },
];

const MYSQL: FieldGroup[] = [
  { group: "Connections", fields: [
    { key: "max_connections", section: "mysqld", label: "Max connections", type: "number", def: "151" },
    { key: "bind-address", section: "mysqld", label: "Listen address", help: "127.0.0.1 = this server only. 0.0.0.0 = open to the network.", type: "text", def: "127.0.0.1" },
  ] },
  { group: "Memory", fields: [
    { key: "innodb_buffer_pool_size", section: "mysqld", label: "InnoDB buffer pool", help: "Rule of thumb: 50–70% of RAM on a dedicated database server.", type: "text", placeholder: "128M", def: "128M" },
  ] },
  { group: "Diagnostics", fields: [
    { key: "slow_query_log", section: "mysqld", label: "Log slow queries", ...T("1", "0", false) },
    { key: "long_query_time", section: "mysqld", label: "Slow means longer than", unit: "sec", type: "number", def: "10" },
  ] },
];

const POSTGRES: FieldGroup[] = [
  { group: "Connections", fields: [
    { key: "listen_addresses", label: "Listen addresses", help: "'localhost' or '*' for all interfaces.", type: "text", def: "localhost" },
    { key: "max_connections", label: "Max connections", type: "number", def: "100" },
  ] },
  { group: "Memory", fields: [
    { key: "shared_buffers", label: "Shared buffers", help: "Commonly 25% of RAM.", type: "text", placeholder: "128MB", def: "128MB" },
    { key: "work_mem", label: "Memory per sort", type: "text", placeholder: "4MB", def: "4MB" },
  ] },
];

const REDIS: FieldGroup[] = [
  { group: "Memory", fields: [
    { key: "maxmemory", label: "Memory limit", help: "e.g. 256mb. Empty or 0 means unlimited.", type: "text", placeholder: "256mb", def: "0" },
    { key: "maxmemory-policy", label: "When full", type: "select", def: "noeviction", options: [["noeviction", "Refuse new writes"], ["allkeys-lru", "Evict least recently used"], ["volatile-lru", "Evict LRU keys with expiry"], ["allkeys-lfu", "Evict least frequently used"]] },
  ] },
  { group: "Persistence & access", fields: [
    { key: "appendonly", label: "Append-only file", help: "Safer persistence, slightly slower writes.", ...T("yes", "no", false) },
    { key: "port", label: "Port", type: "number", def: "6379" },
    { key: "bind", label: "Bind address", help: "127.0.0.1 keeps Redis private to this server.", type: "text", def: "127.0.0.1" },
  ] },
];

const SSHD: FieldGroup[] = [
  { group: "Sign-in", fields: [
    { key: "PermitRootLogin", label: "Root login", type: "select", def: "prohibit-password", options: [["no", "Not allowed"], ["prohibit-password", "SSH keys only"], ["yes", "Allowed"]] },
    { key: "PasswordAuthentication", label: "Password sign-in", help: "Make sure an SSH key works before turning this off.", ...T("yes", "no", true) },
    { key: "PubkeyAuthentication", label: "SSH key sign-in", ...T("yes", "no", true) },
    { key: "Port", label: "SSH port", help: "Changing it can lock you out if the firewall blocks the new port.", type: "number", def: "22" },
  ] },
];


// One-click starting points. They only fill in the form; nothing is written until you press Save.
const P_PHP: Preset[] = [
  { label: "Production", desc: "Hide errors and PHP version, cache compiled code.", values: { display_errors: "Off", expose_php: "Off", "opcache.enable": "1", "opcache.validate_timestamps": "0", memory_limit: "256M" } },
  { label: "Development", desc: "Show errors, re-check files on every request.", values: { display_errors: "On", expose_php: "On", "opcache.validate_timestamps": "1", memory_limit: "512M" } },
  { label: "Laravel", desc: "Sensible limits for a Laravel app.", values: { memory_limit: "256M", upload_max_filesize: "64M", post_max_size: "64M", max_execution_time: "60", "opcache.enable": "1" } },
  { label: "WordPress", desc: "Bigger uploads and form limits.", values: { memory_limit: "256M", upload_max_filesize: "64M", post_max_size: "64M", max_execution_time: "300", max_input_vars: "3000" } },
];
const P_POOL: Preset[] = [
  { label: "Small server (1–2 GB)", desc: "Up to 10 workers, recycled regularly.", values: { pm: "dynamic", "pm.max_children": "10", "pm.start_servers": "3", "pm.min_spare_servers": "2", "pm.max_spare_servers": "5", "pm.max_requests": "500" } },
  { label: "Medium server (4 GB)", desc: "Up to 30 workers.", values: { pm: "dynamic", "pm.max_children": "30", "pm.start_servers": "8", "pm.min_spare_servers": "4", "pm.max_spare_servers": "12", "pm.max_requests": "500" } },
  { label: "Low memory (on demand)", desc: "Workers only exist while there is traffic.", values: { pm: "ondemand", "pm.max_children": "10", "pm.process_idle_timeout": "10s", "pm.max_requests": "500" } },
];
const P_NGINX: Preset[] = [
  { label: "Performance", desc: "More connections, compression on.", values: { worker_processes: "auto", worker_connections: "2048", keepalive_timeout: "30", gzip: "on" } },
  { label: "Privacy & safety", desc: "Hide the version, cap request size at 16 MB.", values: { server_tokens: "off", client_max_body_size: "16m" } },
  { label: "Large uploads", desc: "Allow request bodies up to 128 MB.", values: { client_max_body_size: "128m" } },
];
const P_MYSQL: Preset[] = [
  { label: "Small server", desc: "1–2 GB RAM.", values: { max_connections: "100", innodb_buffer_pool_size: "256M" } },
  { label: "Medium server", desc: "4–8 GB RAM.", values: { max_connections: "300", innodb_buffer_pool_size: "1G" } },
  { label: "Find slow queries", desc: "Log anything slower than 2 seconds.", values: { slow_query_log: "1", long_query_time: "2" } },
  { label: "Private (this server only)", desc: "Refuse connections from the network.", values: { "bind-address": "127.0.0.1" } },
];
const P_PG: Preset[] = [
  { label: "Small server", desc: "1–2 GB RAM.", values: { shared_buffers: "256MB", work_mem: "4MB", max_connections: "100" } },
  { label: "Medium server", desc: "4–8 GB RAM.", values: { shared_buffers: "1GB", work_mem: "16MB", max_connections: "200" } },
];
const P_REDIS: Preset[] = [
  { label: "Cache", desc: "256 MB, evict old keys when full, no disk writes.", values: { maxmemory: "256mb", "maxmemory-policy": "allkeys-lru", appendonly: "no" } },
  { label: "Durable queue", desc: "Never drop keys, persist to disk.", values: { "maxmemory-policy": "noeviction", appendonly: "yes" } },
];
const P_SSH: Preset[] = [
  { label: "Keys only", desc: "Turn off passwords. Test a key login first!", values: { PasswordAuthentication: "no", PubkeyAuthentication: "yes", PermitRootLogin: "prohibit-password" } },
];

const phpVer = (p: string) => p.match(/php\/([\d.]+)\//)?.[1] || "";
const phpUnits = (v: string) => (v ? [`php${v}-fpm`, `php-fpm${v}`, "php-fpm"] : ["php-fpm"]);

/** Every kind of config file we can detect. `meta(path)` fills in per-file details. */
export const TARGETS: Target[] = [
  { id: "nginx", brand: "nginx", cat: "Web", style: "directive", groups: NGINX, presets: P_NGINX, paths: ["/etc/nginx/nginx.conf"],
    meta: () => ({ title: "Nginx", sub: "Web server", check: "nginx", units: ["nginx"], mode: "reload" }) },
  { id: "php-pool", brand: "php", cat: "PHP", style: "ini", groups: PHP_POOL, presets: P_POOL, paths: ["/etc/php/*/fpm/pool.d/www.conf", "/etc/php-fpm.d/www.conf"],
    meta: (p: string) => { const v = phpVer(p); return { title: `PHP ${v || ""} workers`.replace("  ", " "), sub: "PHP-FPM pool", check: `php-fpm:${v}`, units: phpUnits(v), mode: "reload" }; } },
  { id: "php-fpm", brand: "php", cat: "PHP", style: "ini", groups: PHP_INI, presets: P_PHP, paths: ["/etc/php/*/fpm/php.ini", "/etc/php.ini"],
    meta: (p: string) => { const v = phpVer(p); return { title: `PHP ${v || ""} settings`.replace("  ", " "), sub: "For websites (FPM)", probe: `php-fpm:${v}`, check: `php-fpm:${v}`, units: phpUnits(v), mode: "reload" }; } },
  { id: "php-cli", brand: "php", cat: "PHP", style: "ini", groups: PHP_INI, presets: P_PHP, paths: ["/etc/php/*/cli/php.ini"],
    meta: (p: string) => ({ title: `PHP ${phpVer(p)} command line`, sub: "For artisan, composer, cron", probe: `php-cli:${phpVer(p)}`, check: "none", units: [], mode: "none" }) },
  { id: "php-apache", brand: "php", cat: "PHP", style: "ini", groups: PHP_INI, presets: P_PHP, paths: ["/etc/php/*/apache2/php.ini"],
    meta: (p: string) => ({ title: `PHP ${phpVer(p)} for Apache`, sub: "mod_php", check: "apache", units: ["apache2"], mode: "reload" }) },
  { id: "mysql", brand: "mariadb", cat: "Databases", style: "eq", groups: MYSQL, presets: P_MYSQL,
    paths: ["/etc/mysql/mariadb.conf.d/50-server.cnf", "/etc/mysql/mysql.conf.d/mysqld.cnf", "/etc/my.cnf.d/mariadb-server.cnf", "/etc/my.cnf.d/server.cnf"],
    meta: () => ({ title: "MariaDB / MySQL", sub: "Database server", probe: "mysql", check: "none", units: ["mariadb", "mysql", "mysqld"], mode: "restart", needsRestart: true }) },
  { id: "postgres", brand: "postgresql", cat: "Databases", style: "eq", groups: POSTGRES, presets: P_PG, paths: ["/etc/postgresql/*/main/postgresql.conf"],
    meta: (p: string) => ({ title: `PostgreSQL ${p.match(/postgresql\/([\d.]+)\//)?.[1] || ""}`.trim(), sub: "Database server", probe: "postgres", check: "none", units: ["postgresql"], mode: "restart", needsRestart: true }) },
  { id: "redis", brand: "redis", cat: "Databases", style: "space", groups: REDIS, presets: P_REDIS, paths: ["/etc/redis/redis.conf", "/etc/redis.conf"],
    meta: () => ({ title: "Redis", sub: "In-memory store", probe: "redis", check: "none", units: ["redis-server", "redis"], mode: "restart", needsRestart: true }) },
  { id: "sshd", brand: "linux", cat: "Security", style: "space", groups: SSHD, presets: P_SSH, paths: ["/etc/ssh/sshd_config"], danger: "A mistake here can lock you out of this server. The change is validated first, but keep this connection open until you have tested a new one.",
    meta: () => ({ title: "SSH server", sub: "Remote access", probe: "sshd", check: "sshd", units: ["ssh", "sshd"], mode: "reload" }) },
];

export const allPatterns = () => [...new Set(TARGETS.flatMap((t) => t.paths))];

export const globToRe = (g: string) => new RegExp("^" + g.replace(/[.+]/g, "\\$&").replace(/\*/g, "[^/]+").replace(/\?/g, "[^/]") + "$");

export const fieldsOf = (target: Pick<Target, "groups">): Field[] => target.groups.flatMap((g) => g.fields);

const ON = ["on", "1", "true", "yes"];
export const isOn = (f: Pick<Field, "def">, raw: unknown) => (raw === undefined || raw === null ? !!f.def : ON.includes(String(raw).toLowerCase()));

/** Compare two values the way the service would: "On" = "1" = "yes", "256M" = "256m". */
export const sameValue = (f: Pick<Field, "type">, a: unknown, b: unknown) => {
  if (a == null || b == null) return a == b;
  const x = String(a).trim().toLowerCase();
  const y = String(b).trim().toLowerCase();
  if (f.type === "toggle") return ON.includes(x) === ON.includes(y);
  return x === y;
};
