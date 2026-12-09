// Types for the database explorer commands (src-tauri/src/db.rs, dbqueries.rs, dbsql.rs, xlsx.rs).
// Field names are exactly as serialized by the Rust side (some structs are snake_case, some camelCase).

/** Engine key sent to the backend. */
export type DbEngine = "mysql" | "postgres";

/** Any JSON value (used for the free-form arguments of `db_build`). */
export type DbJson = string | number | boolean | null | undefined | DbJson[] | { [key: string]: DbJson };

/** Arguments for `db_build`; the accepted keys depend on `DbBuildKind`. */
export type DbBuildArgs = { [key: string]: DbJson };

export type DbBuildKind =
  | "create_database"
  | "drop_database"
  | "create_table"
  | "drop_table"
  | "drop_view"
  | "truncate_table"
  | "rename_table"
  | "add_column"
  | "drop_column"
  | "rename_column"
  | "modify_column"
  | "create_index"
  | "drop_index"
  | "create_user"
  | "drop_user"
  | "set_password"
  | "grant"
  | "revoke";

// ------------------------------------------------------------------ detect / connect

export interface DbDetected {
  engine: DbEngine;
  label: string;
  installed: boolean;
  running: boolean;
  version: string;
  port: number;
  connected: boolean;
  saved: boolean;
}

export interface DbDetectOut {
  engines: DbDetected[];
  /** the SSH user is root or can use sudo without asking for more (serialized snake_case by Rust) */
  can_manage: boolean;
}

export interface DbConnectOpts {
  /** the user agreed to let the app create its own account through sudo */
  bootstrap?: boolean;
  host?: string;
  port?: number;
  user?: string;
  password?: string;
  remember?: boolean;
}

export interface DbSessionInfo {
  engine: DbEngine;
  version: string;
  user: string;
  managed: boolean;
  readonly: boolean;
  defaultDb: string;
}

// ------------------------------------------------------------------ browsing

export interface DbDatabase {
  name: string;
  charset: string;
  collation: string;
  /** table count (MySQL); null on PostgreSQL */
  tables: number | null;
  /** bytes */
  size: number;
  /** PostgreSQL only */
  owner?: string;
  /** PostgreSQL only: the current user may connect */
  connectable?: boolean;
}

export type DbTableKind = "table" | "view" | "matview" | "foreign";

export interface DbTreeTable {
  name: string;
  kind: DbTableKind;
  /** storage engine name (MySQL only) */
  engine?: string;
  rows: number;
  size: number;
  comment: string;
}

export interface DbTreeRoutine {
  name: string;
  /** "PROCEDURE" | "FUNCTION" */
  kind: string;
}

export interface DbTreeTrigger {
  name: string;
  table: string;
}

export interface DbTreeEvent {
  name: string;
}

export interface DbTreeSchema {
  name: string;
  tables: DbTreeTable[];
  routines: DbTreeRoutine[];
  triggers: DbTreeTrigger[];
  events: DbTreeEvent[];
}

export interface DbTree {
  schemas: DbTreeSchema[];
}

export interface DbColumnInfo {
  name: string;
  type: string;
  nullable: boolean;
  default: string | null;
  /** "PRI" for primary-key columns, otherwise the MySQL key flag or "" */
  key: string;
  extra: string;
  comment: string;
}

export interface DbIndexInfo {
  name: string;
  unique: boolean;
  primary: boolean;
  columns: string[];
  type: string;
  /** PostgreSQL only */
  definition?: string;
}

export interface DbForeignKeyInfo {
  name: string;
  columns: string[];
  definition: string;
}

export interface DbConstraintInfo {
  name: string;
  definition: string;
}

export interface DbDescribe {
  columns: DbColumnInfo[];
  indexes: DbIndexInfo[];
  fks: DbForeignKeyInfo[];
  /** PostgreSQL only (check and unique constraints) */
  constraints?: DbConstraintInfo[];
  ddl: string;
}

/** Kind accepted by `db_object_source`. */
export type DbObjectKind = "PROCEDURE" | "FUNCTION" | "trigger" | "event";

// ------------------------------------------------------------------ filters, rows, queries

export type DbFilterOp = "=" | "!=" | ">" | "<" | ">=" | "<=" | "contains" | "starts" | "ends" | "null" | "notnull";

export interface DbFilter {
  col: string;
  op: DbFilterOp;
  value?: string;
}

/** A cell value as it comes back from the server: always text, or null for SQL NULL. */
export type DbValue = string | null;

/** A value for an INSERT / UPDATE. */
export type DbCell = { kind: "value"; value: string } | { kind: "null" } | { kind: "default" };

export interface DbKeyVal {
  col: string;
  cell: DbCell;
}

export interface DbRowsReq {
  db: string;
  schema?: string;
  table: string;
  filters?: DbFilter[];
  sortCol?: string | null;
  sortDesc?: boolean;
  offset?: number;
  limit: number;
}

export interface DbQueryReq {
  db?: string;
  schema?: string;
  sql: string;
  /** editor tab id, used by Cancel */
  tab?: string;
  /** rows kept per result set; 0 or omitted means the default (1000) */
  limit?: number;
  /** the user confirmed a risky statement */
  confirmed?: boolean;
}

export interface DbCol {
  name: string;
  /** server type name */
  ty: string;
  binary: boolean;
}

export interface DbQSet {
  columns: DbCol[];
  rows: DbValue[][];
  affected: number;
  truncated: boolean;
}

export interface DbQOut {
  sets: DbQSet[];
  ms: number;
}

// ------------------------------------------------------------------ users & server tools

/** MySQL / MariaDB account row. */
export interface DbMyUser {
  user: string;
  host: string;
  plugin: string;
}

/** PostgreSQL role row. */
export interface DbPgUser {
  user: string;
  superuser: boolean;
  createdb: boolean;
  createrole: boolean;
  login: boolean;
  connLimit: number;
  validUntil: string;
}

export type DbUser = DbMyUser | DbPgUser;

export interface DbProcess {
  id: number;
  user: string;
  host: string;
  db: string;
  state: string;
  secs: number;
  detail: string;
  info: string;
}

export interface DbVariables {
  /** MySQL: name/value rows; PostgreSQL: name, setting, unit, description rows */
  variables: DbQSet;
  /** MySQL: name/value rows; PostgreSQL: per-database statistics rows */
  status: DbQSet;
}

// ------------------------------------------------------------------ files

export type DbExportFormat = "csv" | "json" | "sql" | "xlsx";

export interface DbExportReq {
  db: string;
  schema?: string;
  table: string;
  format: DbExportFormat;
  path: string;
  filters?: DbFilter[];
}

export interface DbCsvHead {
  rows: string[][];
  total: number;
}

export interface DbImportReq {
  db: string;
  schema?: string;
  table: string;
  path: string;
  delimiter: string;
  hasHeader: boolean;
  /** target column for each CSV column, in file order; an empty name skips that CSV column */
  columns: string[];
  emptyAsNull?: boolean;
}

// ------------------------------------------------------------------ saved queries

export interface DbSavedQuery {
  /** empty for a new query; the backend assigns one */
  id: string;
  name: string;
  /** database the query is meant for ("" for none) */
  db?: string;
  schema?: string;
  folder?: string;
  sql: string;
  created?: number;
  updated?: number;
}

// ------------------------------------------------------------- replication

export type DbReplRole = "standalone" | "primary" | "replica" | "both";
export type DbReplHealth = "none" | "ok" | "warn" | "error";

export interface DbReplUpstream {
  host: string;
  port: number;
  /** MySQL: "IO Yes · SQL Yes"; PostgreSQL: the WAL receiver status */
  state: string;
  io: boolean | null;
  sql: boolean | null;
  lagSecs: number | null;
  position: string;
  paused: boolean;
}

export interface DbReplDownstream {
  name: string;
  host: string;
  state: string;
  sync: string;
  lagSecs: number | null;
  lagBytes: number | null;
}

export interface DbReplSlot {
  name: string;
  kind: string;
  active: boolean;
  retainedBytes: number;
}

export interface DbReplication {
  engine: "mysql" | "postgres";
  configured: boolean;
  role: DbReplRole;
  health: DbReplHealth;
  upstream: DbReplUpstream | null;
  downstream: DbReplDownstream[];
  slots: DbReplSlot[];
  publications: string[];
  subscriptions: string[];
  config: { name: string; value: string }[];
  issues: { level: "warn" | "error"; code: string; text: string }[];
  hints: string[];
  activity: DbReplActivity;
}

export interface DbReplItem {
  label: string;
  detail: string;
  done: number | null;
  total: number | null;
  unit: "bytes" | "tables" | "";
}

export interface DbReplActivity {
  items: DbReplItem[];
  backlogBytes: number | null;
}

export interface DbReplLogLine {
  /** the server's own clock, YYYY-MM-DDTHH:MM:SS */
  time: string;
  level: "info" | "warn" | "error";
  text: string;
}

export interface DbReplLog {
  lines: DbReplLogLine[];
  note: string;
}

export type DbReplOp = "start" | "stop" | "pause" | "resume" | "drop_slot";
