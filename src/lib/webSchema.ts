// What the form knows about nginx and Apache directives: label, help, and which control to use.
// Anything not listed here still shows up (as "Other settings"), so nothing in a file is ever hidden.
//
// type: text | number | toggle {on, off, def} | select {options} | tags (space-separated list) | multi (repeatable line)
// showAll: show every field of this block even when unset (the "main" blocks); otherwise only set
//          fields are listed and the rest live behind "Add setting".
// add:     child blocks the user can create here: [name, label, argsPlaceholder, starter directives]

import type { BlockNode, TreeSyntax } from "./confmodel.ts";

interface WebFieldBase {
  key: string;
  label: string;
  help?: string;
  placeholder?: string;
  unit?: string;
}
export interface WebToggle extends WebFieldBase {
  type: "toggle";
  on: string;
  off: string;
  def: boolean;
}
export interface WebSelect extends WebFieldBase {
  type: "select";
  /** [value, label] */
  options: [value: string, label: string][];
  def?: string;
}
/** text | number are single values; tags is a space-separated list; multi is a repeatable line. */
export interface WebPlain extends WebFieldBase {
  type: "text" | "number" | "tags" | "multi";
}
export type WebField = WebToggle | WebSelect | WebPlain;

export interface WebGroup {
  group: string;
  fields: WebField[];
}

/** A child block the user can create: [name, label, argsPlaceholder, starter directives] */
export type AddSpec = [name: string, label: string, argsPlaceholder: string, starter: [name: string, raw: string][]];

export interface BlockSchema {
  title: string;
  showAll?: boolean;
  argsLabel?: string;
  argsHelp?: string;
  groups: WebGroup[];
  add?: AddSpec[];
}

/** What `schemaFor` returns: unknown blocks get an empty schema, and `add` is always present. */
export type ResolvedSchema = Omit<BlockSchema, "add"> & { add: AddSpec[] };

const T = (on: string, off: string, def: boolean): { type: "toggle"; on: string; off: string; def: boolean } => ({ type: "toggle", on, off, def });

export const NGINX: Record<string, BlockSchema> = {
  main: {
    title: "Server-wide",
    showAll: true,
    groups: [
      { group: "Process", fields: [
        { key: "user", label: "Run as user", type: "text", placeholder: "www-data" },
        { key: "worker_processes", label: "Worker processes", help: "“auto” uses one per CPU core.", type: "text", placeholder: "auto" },
        { key: "error_log", label: "Error log", type: "text", placeholder: "/var/log/nginx/error.log warn" },
        { key: "pid", label: "PID file", type: "text", placeholder: "/run/nginx.pid" },
      ] },
    ],
    add: [],
  },
  events: {
    title: "Connections",
    showAll: true,
    groups: [{ group: "Connections", fields: [{ key: "worker_connections", label: "Connections per worker", type: "number", placeholder: "768" }] }],
  },
  http: {
    title: "Web traffic (all sites)",
    showAll: true,
    groups: [
      { group: "Performance", fields: [
        { key: "sendfile", label: "Fast file sending", ...T("on", "off", false) },
        { key: "keepalive_timeout", label: "Keep-alive timeout", help: "e.g. 65s", type: "text", placeholder: "65" },
        { key: "gzip", label: "Compress responses (gzip)", help: "Smaller pages, slightly more CPU.", ...T("on", "off", false) },
      ] },
      { group: "Limits & privacy", fields: [
        { key: "client_max_body_size", label: "Largest request body", help: "Raise this if uploads fail with 413.", type: "text", placeholder: "1m" },
        { key: "server_tokens", label: "Show nginx version", help: "Off hides the version in error pages and headers.", ...T("on", "off", true) },
      ] },
      { group: "Includes", fields: [{ key: "include", label: "Include files", help: "Other config files loaded here.", type: "multi" }] },
    ],
    add: [["server", "Website (server)", "", [["listen", "80"], ["server_name", "example.com"], ["root", "/var/www/html"]]], ["upstream", "Upstream group", "backend", [["server", "127.0.0.1:3000"]]]],
  },
  server: {
    title: "Website",
    showAll: true,
    groups: [
      { group: "Site", fields: [
        { key: "server_name", label: "Domains", help: "Names this site answers to. Press Enter after each one.", type: "tags", placeholder: "example.com" },
        { key: "listen", label: "Listens on", help: "Port and options, e.g. 80, 443 ssl http2, [::]:80.", type: "multi", placeholder: "80" },
        { key: "root", label: "Folder", help: "Where the site’s files live.", type: "text", placeholder: "/var/www/example" },
        { key: "index", label: "Index files", type: "text", placeholder: "index.html index.php" },
      ] },
      { group: "HTTPS", fields: [
        { key: "ssl_certificate", label: "Certificate", type: "text", placeholder: "/etc/letsencrypt/live/example.com/fullchain.pem" },
        { key: "ssl_certificate_key", label: "Private key", type: "text", placeholder: "/etc/letsencrypt/live/example.com/privkey.pem" },
        { key: "ssl_protocols", label: "Allowed protocols", type: "text", placeholder: "TLSv1.2 TLSv1.3" },
      ] },
      { group: "Redirects", fields: [
        { key: "return", label: "Redirect everything", help: "e.g. 301 https://$host$request_uri", type: "text", placeholder: "301 https://$host$request_uri" },
        { key: "rewrite", label: "Rewrite rules", type: "multi", placeholder: "^/old/(.*)$ /new/$1 permanent" },
      ] },
      { group: "Limits & logs", fields: [
        { key: "client_max_body_size", label: "Largest request body", type: "text", placeholder: "1m" },
        { key: "gzip", label: "Compress responses (gzip)", ...T("on", "off", false) },
        { key: "access_log", label: "Access log", type: "text", placeholder: "/var/log/nginx/example.access.log" },
        { key: "error_log", label: "Error log", type: "text", placeholder: "/var/log/nginx/example.error.log" },
      ] },
    ],
    add: [["location", "Location (a URL path)", "/new-path", [["try_files", "$uri $uri/ =404"]]]],
  },
  location: {
    title: "Location",
    groups: [
      { group: "Serve", fields: [
        { key: "root", label: "Folder", type: "text", placeholder: "/var/www/example" },
        { key: "alias", label: "Alias folder", help: "Maps this path to a different folder.", type: "text" },
        { key: "index", label: "Index files", type: "text", placeholder: "index.html" },
        { key: "try_files", label: "Try files in order", type: "text", placeholder: "$uri $uri/ =404" },
        { key: "autoindex", label: "List folder contents", ...T("on", "off", false) },
      ] },
      { group: "Forward", fields: [
        { key: "proxy_pass", label: "Proxy to app", help: "Send requests to another server, e.g. http://127.0.0.1:3000", type: "text", placeholder: "http://127.0.0.1:3000" },
        { key: "proxy_set_header", label: "Headers to the app", type: "multi", placeholder: "Host $host" },
        { key: "proxy_read_timeout", label: "App response timeout", type: "text", placeholder: "60s" },
        { key: "fastcgi_pass", label: "PHP-FPM socket", type: "text", placeholder: "unix:/run/php/php8.3-fpm.sock" },
        { key: "fastcgi_param", label: "PHP parameters", type: "multi", placeholder: "SCRIPT_FILENAME $document_root$fastcgi_script_name" },
      ] },
      { group: "Respond", fields: [
        { key: "return", label: "Return / redirect", type: "text", placeholder: "301 https://example.com$request_uri" },
        { key: "expires", label: "Browser cache time", help: "e.g. 30d, max, off", type: "text", placeholder: "30d" },
        { key: "add_header", label: "Response headers", type: "multi", placeholder: "X-Frame-Options SAMEORIGIN" },
      ] },
      { group: "Access", fields: [
        { key: "allow", label: "Allow", type: "multi", placeholder: "10.0.0.0/8" },
        { key: "deny", label: "Deny", type: "multi", placeholder: "all" },
        { key: "auth_basic", label: "Password prompt", help: "The realm shown to visitors, or off.", type: "text", placeholder: "Restricted" },
        { key: "auth_basic_user_file", label: "Password file", type: "text", placeholder: "/etc/nginx/.htpasswd" },
        { key: "client_max_body_size", label: "Largest request body", type: "text" },
      ] },
    ],
    add: [],
  },
  upstream: {
    title: "Upstream group",
    showAll: true,
    groups: [{ group: "Servers", fields: [
      { key: "server", label: "Servers", help: "Address and options, e.g. 127.0.0.1:3000 weight=2", type: "multi", placeholder: "127.0.0.1:3000" },
      { key: "keepalive", label: "Idle connections kept", type: "number", placeholder: "16" },
    ] }],
  },
};

export const APACHE: Record<string, BlockSchema> = {
  main: {
    title: "Server-wide",
    showAll: true,
    groups: [
      { group: "Basics", fields: [
        { key: "ServerName", label: "Server name", type: "text", placeholder: "localhost" },
        { key: "ServerAdmin", label: "Admin email", type: "text", placeholder: "webmaster@localhost" },
        { key: "Timeout", label: "Timeout", unit: "sec", type: "number", placeholder: "300" },
        { key: "KeepAlive", label: "Keep-alive", ...T("On", "Off", true) },
        { key: "KeepAliveTimeout", label: "Keep-alive timeout", unit: "sec", type: "number", placeholder: "5" },
      ] },
      { group: "Privacy", fields: [
        { key: "ServerTokens", label: "Version in headers", type: "select", options: [["Prod", "Hide (product only)"], ["Minor", "Minor version"], ["Full", "Everything"]], def: "Full" },
        { key: "ServerSignature", label: "Signature on error pages", ...T("On", "Off", true) },
      ] },
      { group: "Includes", fields: [{ key: "IncludeOptional", label: "Included files", type: "multi", placeholder: "conf-enabled/*.conf" }] },
    ],
    add: [["VirtualHost", "Website (VirtualHost)", "*:80", [["ServerName", "example.com"], ["DocumentRoot", "/var/www/html"]]], ["Directory", "Folder rules (Directory)", "/var/www/new-folder", [["Require", "all granted"]]]],
  },
  VirtualHost: {
    title: "Website",
    showAll: true,
    argsLabel: "Address",
    argsHelp: "Which address and port this site listens on, e.g. *:80 or *:443.",
    groups: [
      { group: "Site", fields: [
        { key: "ServerName", label: "Domain", type: "text", placeholder: "example.com" },
        { key: "ServerAlias", label: "Other domains", help: "Press Enter after each one.", type: "tags", placeholder: "www.example.com" },
        { key: "ServerAdmin", label: "Admin email", type: "text", placeholder: "webmaster@example.com" },
        { key: "DocumentRoot", label: "Folder", help: "Where the site’s files live.", type: "text", placeholder: "/var/www/example" },
        { key: "DirectoryIndex", label: "Index files", type: "text", placeholder: "index.html index.php" },
      ] },
      { group: "HTTPS", fields: [
        { key: "SSLEngine", label: "Use HTTPS", ...T("on", "off", false) },
        { key: "SSLCertificateFile", label: "Certificate", type: "text", placeholder: "/etc/letsencrypt/live/example.com/fullchain.pem" },
        { key: "SSLCertificateKeyFile", label: "Private key", type: "text", placeholder: "/etc/letsencrypt/live/example.com/privkey.pem" },
        { key: "SSLCertificateChainFile", label: "Chain file", type: "text" },
      ] },
      { group: "Forward to an app", fields: [
        { key: "ProxyPreserveHost", label: "Keep the original Host header", ...T("On", "Off", false) },
        { key: "ProxyPass", label: "Proxy rules", help: "Path then target, e.g. / http://127.0.0.1:3000/", type: "multi", placeholder: "/ http://127.0.0.1:3000/" },
        { key: "ProxyPassReverse", label: "Fix redirects from the app", type: "multi", placeholder: "/ http://127.0.0.1:3000/" },
      ] },
      { group: "Redirects", fields: [
        { key: "Redirect", label: "Redirects", help: "e.g. permanent / https://example.com/", type: "multi", placeholder: "permanent / https://example.com/" },
        { key: "RewriteEngine", label: "Rewrite engine", ...T("On", "Off", false) },
        { key: "RewriteRule", label: "Rewrite rules", type: "multi", placeholder: "^/old/(.*)$ /new/$1 [R=301,L]" },
      ] },
      { group: "Logs", fields: [
        { key: "ErrorLog", label: "Error log", type: "text", placeholder: "${APACHE_LOG_DIR}/error.log" },
        { key: "CustomLog", label: "Access log", type: "multi", placeholder: "${APACHE_LOG_DIR}/access.log combined" },
        { key: "LogLevel", label: "Log detail", type: "select", def: "warn", options: [["error", "Errors only"], ["warn", "Warnings"], ["info", "Info"], ["debug", "Debug"]] },
      ] },
    ],
    add: [["Directory", "Folder rules (Directory)", "/var/www/new-folder", [["Options", "-Indexes +FollowSymLinks"], ["AllowOverride", "All"], ["Require", "all granted"]]], ["Location", "URL rules (Location)", "/new-path", [["Require", "all granted"]]]],
  },
  Directory: dirRules("Folder rules"),
  Location: dirRules("URL rules"),
  Files: dirRules("File rules"),
  FilesMatch: dirRules("File rules"),
};

function dirRules(title: string): BlockSchema {
  return {
    title,
    showAll: true,
    argsLabel: "Applies to",
    groups: [
      { group: "Access", fields: [
        { key: "Require", label: "Who may access", help: "e.g. all granted, all denied, ip 10.0.0.0/8", type: "multi", placeholder: "all granted" },
        { key: "Options", label: "Options", help: "e.g. -Indexes +FollowSymLinks", type: "text", placeholder: "-Indexes +FollowSymLinks" },
        { key: "AllowOverride", label: "Allow .htaccess to change", type: "select", def: "None", options: [["None", "Nothing"], ["All", "Everything"], ["FileInfo", "Rewrites and headers"]] },
        { key: "DirectoryIndex", label: "Index files", type: "text", placeholder: "index.html" },
      ] },
      { group: "Forward & headers", fields: [
        { key: "ProxyPass", label: "Proxy to", type: "text", placeholder: "http://127.0.0.1:3000/" },
        { key: "Header", label: "Response headers", type: "multi", placeholder: "set X-Frame-Options SAMEORIGIN" },
        { key: "AuthType", label: "Password type", type: "text", placeholder: "Basic" },
        { key: "AuthName", label: "Password prompt text", type: "text" },
        { key: "AuthUserFile", label: "Password file", type: "text", placeholder: "/etc/apache2/.htpasswd" },
      ] },
    ],
    add: [],
  };
}

const EMPTY: ResolvedSchema = { title: "", groups: [], add: [] };
/** Schema for a block; `block.root` is the file itself. Block names match case-insensitively. */
export function schemaFor(syntax: TreeSyntax, block: Pick<BlockNode, "root" | "name">): ResolvedSchema {
  const set = syntax === "apache" ? APACHE : NGINX;
  const want = block.root ? "main" : block.name.toLowerCase();
  const key = Object.keys(set).find((k) => k.toLowerCase() === want);
  return { ...EMPTY, ...(key ? set[key] : {}) };
}
