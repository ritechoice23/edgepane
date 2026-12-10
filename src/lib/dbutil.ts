// Small, pure helpers for the Database app: error codes from the backend, cell and key building,
// and turning result rows into CSV / JSON / SQL text. Quoting here only ever shapes *exported text*;
// every statement that runs on a server is built (and quoted) in the backend.
import { scaleBytes } from "./format.ts";
import type { api as backendApi } from "../api.ts";
import type { DbCell, DbColumnInfo, DbCol, DbEngine, DbExportFormat, DbKeyVal, DbValue } from "../types/db.ts";

export type DbErrCode = "NEED_SETUP" | "NEED_CREDENTIALS" | "READONLY" | "CONFIRM" | "DB_NOT_CONNECTED" | "";

/** A column as far as exporting is concerned; the type name is `ty` for query results, `type` for table columns. */
export interface ExportColumn {
  name: string;
  ty?: string;
  type?: string;
}

/** Backend errors carry a code before a `|`: NEED_SETUP|auto, NEED_CREDENTIALS|why, READONLY|why, CONFIRM|why. */
export function parseErr(e: unknown): { code: DbErrCode; msg: string } {
  const message = typeof e === "object" && e !== null && "message" in e ? e.message : undefined;
  const text: string = typeof e === "string" ? e : (typeof message === "string" && message) || JSON.stringify(e);
  const m = /^(NEED_SETUP|NEED_CREDENTIALS|READONLY|CONFIRM)\|([\s\S]*)$/.exec(text);
  if (m) return { code: m[1] as DbErrCode, msg: m[2] }; // the regex only admits the four backend codes
  if (text === "DB_NOT_CONNECTED") return { code: "DB_NOT_CONNECTED", msg: "The database connection was closed." };
  return { code: "", msg: text };
}

const DB_BYTE_UNITS = ["B", "KB", "MB", "GB", "TB"];

/** Sizes in the database tools: whole numbers from 100 up, one decimal below that. */
export const fmtBytes = (value: number | string | null | undefined) => {
  const { value: n, unit, index } = scaleBytes(Number(value) || 0, DB_BYTE_UNITS);
  if (index === 0) return `${n} B`;
  return `${n >= 100 ? n.toFixed(0) : n.toFixed(1)} ${unit}`;
};

export const fmtNum = (n: number | string | null | undefined) => (n == null ? "" : Number(n).toLocaleString("en-US"));

const REPL_BYTE_UNITS = ["bytes", "KB", "MB", "GB"];

/** Replication sizes: always one decimal, stops at GB, and small counts read "1,023 bytes". */
export const fmtReplBytes = (n: number) => {
  const { value, unit, index } = scaleBytes(n, REPL_BYTE_UNITS);
  return index === 0 ? `${fmtNum(n)} bytes` : `${value.toFixed(1)} ${unit}`;
};

export const qIdent = (engine: DbEngine, name: string) => (engine === "postgres" ? `"${String(name).replace(/"/g, '""')}"` : `\`${String(name).replace(/`/g, "``")}\``);
const BS = String.fromCharCode(92);
const dbl = (s: string) => s.split(BS).join(BS + BS);
export const qLit = (engine: DbEngine, v: unknown) =>
  v == null ? "NULL" : engine === "postgres" ? `'${String(v).replace(/'/g, "''")}'` : `'${dbl(String(v)).replace(/'/g, "''")}'`;

export const cellOf = (v: unknown): DbCell => (v == null ? { kind: "null" } : { kind: "value", value: String(v) });

/** Names of the primary-key columns (empty when the table has none). */
export const pkCols = (columns: Pick<DbColumnInfo, "name" | "key">[] | null | undefined) => (columns || []).filter((c) => c.key === "PRI").map((c) => c.name);

/** The backend's "which row" description for one grid row. */
export function keyOf(gridCols: Pick<DbCol, "name">[], row: DbValue[], pk: string[]): DbKeyVal[] {
  return pk.map((name) => {
    const i = gridCols.findIndex((c) => c.name === name);
    return { col: name, cell: cellOf(i < 0 ? null : row[i]) };
  });
}

const csvField = (v: unknown) => {
  if (v == null) return "";
  const s = String(v);
  return /[",\n\r]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
};

export const toCsv = (columns: ExportColumn[], rows: DbValue[][]) => [columns.map((c) => csvField(c.name)).join(","), ...rows.map((r) => r.map(csvField).join(","))].join("\n") + "\n";

export const toJson = (columns: ExportColumn[], rows: DbValue[][]) => JSON.stringify(rows.map((r) => Object.fromEntries(columns.map((c, i) => [c.name, r[i]]))), null, 2) + "\n";

export const toSql = (engine: DbEngine, table: string, columns: ExportColumn[], rows: DbValue[][]) => {
  const names = columns.map((c) => qIdent(engine, c.name)).join(", ");
  return rows.map((r) => `INSERT INTO ${qIdent(engine, table)} (${names}) VALUES (${r.map((v) => qLit(engine, v)).join(", ")});`).join("\n") + "\n";
};

/** A text format builds its file here; a binary one (xlsx) is written by the backend. */
export type Exporter =
  | { label: string; ext: string; binary?: false; make: (engine: DbEngine, table: string, columns: ExportColumn[], rows: DbValue[][]) => string }
  | { label: string; ext: string; binary: true; make?: undefined };

export const EXPORTERS: Record<DbExportFormat, Exporter> = {
  csv: { label: "CSV", ext: "csv", make: (_e, _t, c, r) => toCsv(c, r) },
  json: { label: "JSON", ext: "json", make: (_e, _t, c, r) => toJson(c, r) },
  sql: { label: "SQL INSERTs", ext: "sql", make: (e, t, c, r) => toSql(e, t, c, r) },
  xlsx: { label: "Excel", ext: "xlsx", binary: true },
};

/** Save grid rows (a page or a query result) in any export format. */
export async function writeRows(api: Pick<typeof backendApi, "dbWriteXlsx" | "dbWriteFile">, path: string, format: DbExportFormat, engine: DbEngine, table: string, columns: ExportColumn[], rows: DbValue[][]) {
  const x = EXPORTERS[format];
  if (x.binary) return api.dbWriteXlsx(path, columns.map((c) => c.name), columns.map((c) => c.ty || c.type || ""), rows);
  return api.dbWriteFile(path, x.make(engine, table, columns, rows));
}

/** Types offered in the column designer. */
export const TYPES: Record<DbEngine, string[]> = {
  mysql: ["int", "bigint", "smallint", "tinyint", "decimal(10,2)", "float", "double", "varchar(255)", "char(36)", "text", "mediumtext", "longtext", "json", "date", "datetime", "timestamp", "time", "year", "boolean", "blob", "longblob"],
  postgres: ["integer", "bigint", "smallint", "numeric(10,2)", "real", "double precision", "varchar(255)", "char(36)", "text", "uuid", "jsonb", "json", "boolean", "date", "timestamp", "timestamptz", "time", "bytea", "serial", "bigserial"],
};

export const PRIVILEGES: Record<DbEngine, Record<string, string[]>> = {
  mysql: { global: ["ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "ALTER", "INDEX", "REFERENCES", "TRIGGER", "EXECUTE", "CREATE VIEW", "SHOW VIEW", "CREATE ROUTINE", "ALTER ROUTINE", "EVENT", "LOCK TABLES", "CREATE TEMPORARY TABLES", "RELOAD", "PROCESS", "FILE", "SUPER", "REPLICATION SLAVE", "REPLICATION CLIENT", "CREATE USER", "SHUTDOWN"] },
  postgres: { database: ["ALL PRIVILEGES", "CONNECT", "CREATE", "TEMPORARY"], schema: ["ALL PRIVILEGES", "USAGE", "CREATE"], all_tables: ["ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER"], table: ["ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER"] },
};

export const statementOf = (text: string, selFrom: number, selTo: number) => (selTo > selFrom ? text.slice(selFrom, selTo) : text);
