// Small, pure helpers for the Database app: error codes from the backend, cell and key building,
// and turning result rows into CSV / JSON / SQL text. Quoting here only ever shapes *exported text*;
// every statement that runs on a server is built (and quoted) in the backend.

/** Backend errors carry a code before a `|`: NEED_SETUP|auto, NEED_CREDENTIALS|why, READONLY|why, CONFIRM|why. */
export function parseErr(e) {
  const text = typeof e === "string" ? e : e?.message || JSON.stringify(e);
  const m = /^(NEED_SETUP|NEED_CREDENTIALS|READONLY|CONFIRM)\|([\s\S]*)$/.exec(text);
  if (m) return { code: m[1], msg: m[2] };
  if (text === "DB_NOT_CONNECTED") return { code: "DB_NOT_CONNECTED", msg: "The database connection was closed." };
  return { code: "", msg: text };
}

export const fmtBytes = (n) => {
  n = Number(n) || 0;
  if (n < 1024) return `${n} B`;
  const u = ["KB", "MB", "GB", "TB"];
  let i = -1;
  do {
    n /= 1024;
    i++;
  } while (n >= 1024 && i < u.length - 1);
  return `${n >= 100 ? n.toFixed(0) : n.toFixed(1)} ${u[i]}`;
};

export const fmtNum = (n) => (n == null ? "" : Number(n).toLocaleString("en-US"));

export const qIdent = (engine, name) => (engine === "postgres" ? `"${String(name).replace(/"/g, '""')}"` : `\`${String(name).replace(/`/g, "``")}\``);
const BS = String.fromCharCode(92);
const dbl = (s) => s.split(BS).join(BS + BS);
export const qLit = (engine, v) =>
  v == null ? "NULL" : engine === "postgres" ? `'${String(v).replace(/'/g, "''")}'` : `'${dbl(String(v)).replace(/'/g, "''")}'`;

export const cellOf = (v) => (v == null ? { kind: "null" } : { kind: "value", value: String(v) });

/** Names of the primary-key columns (empty when the table has none). */
export const pkCols = (columns) => (columns || []).filter((c) => c.key === "PRI").map((c) => c.name);

/** The backend's "which row" description for one grid row. */
export function keyOf(gridCols, row, pk) {
  return pk.map((name) => {
    const i = gridCols.findIndex((c) => c.name === name);
    return { col: name, cell: cellOf(i < 0 ? null : row[i]) };
  });
}

const csvField = (v) => {
  if (v == null) return "";
  const s = String(v);
  return /[",\n\r]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
};

export const toCsv = (columns, rows) => [columns.map((c) => csvField(c.name)).join(","), ...rows.map((r) => r.map(csvField).join(","))].join("\n") + "\n";

export const toJson = (columns, rows) => JSON.stringify(rows.map((r) => Object.fromEntries(columns.map((c, i) => [c.name, r[i]]))), null, 2) + "\n";

export const toSql = (engine, table, columns, rows) => {
  const names = columns.map((c) => qIdent(engine, c.name)).join(", ");
  return rows.map((r) => `INSERT INTO ${qIdent(engine, table)} (${names}) VALUES (${r.map((v) => qLit(engine, v)).join(", ")});`).join("\n") + "\n";
};

export const EXPORTERS = {
  csv: { label: "CSV", ext: "csv", make: (e, t, c, r) => toCsv(c, r) },
  json: { label: "JSON", ext: "json", make: (e, t, c, r) => toJson(c, r) },
  sql: { label: "SQL INSERTs", ext: "sql", make: (e, t, c, r) => toSql(e, t, c, r) },
  xlsx: { label: "Excel", ext: "xlsx", binary: true },
};

/** Save grid rows (a page or a query result) in any export format. */
export async function writeRows(api, path, format, engine, table, columns, rows) {
  const x = EXPORTERS[format];
  if (x.binary) return api.dbWriteXlsx(path, columns.map((c) => c.name), columns.map((c) => c.ty || c.type || ""), rows);
  return api.dbWriteFile(path, x.make(engine, table, columns, rows));
}

/** Types offered in the column designer. */
export const TYPES = {
  mysql: ["int", "bigint", "smallint", "tinyint", "decimal(10,2)", "float", "double", "varchar(255)", "char(36)", "text", "mediumtext", "longtext", "json", "date", "datetime", "timestamp", "time", "year", "boolean", "blob", "longblob"],
  postgres: ["integer", "bigint", "smallint", "numeric(10,2)", "real", "double precision", "varchar(255)", "char(36)", "text", "uuid", "jsonb", "json", "boolean", "date", "timestamp", "timestamptz", "time", "bytea", "serial", "bigserial"],
};

export const PRIVILEGES = {
  mysql: { global: ["ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "ALTER", "INDEX", "REFERENCES", "TRIGGER", "EXECUTE", "CREATE VIEW", "SHOW VIEW", "CREATE ROUTINE", "ALTER ROUTINE", "EVENT", "LOCK TABLES", "CREATE TEMPORARY TABLES", "RELOAD", "PROCESS", "FILE", "SUPER", "REPLICATION SLAVE", "REPLICATION CLIENT", "CREATE USER", "SHUTDOWN"] },
  postgres: { database: ["ALL PRIVILEGES", "CONNECT", "CREATE", "TEMPORARY"], schema: ["ALL PRIVILEGES", "USAGE", "CREATE"], all_tables: ["ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER"], table: ["ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER"] },
};

export const statementOf = (text, selFrom, selTo) => (selTo > selFrom ? text.slice(selFrom, selTo) : text);
