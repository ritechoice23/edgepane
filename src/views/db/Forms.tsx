import { useEffect, useState } from "react";
import type { DbColumnInfo, DbCsvHead, DbEngine } from "../../types/db.ts";
import Modal from "../../components/Modal.tsx";
import { api, open } from "../../api.ts";
import { TYPES } from "../../lib/dbutil.ts";
import { SqlPreview, errMsg } from "./ui.tsx";
import type { DbCtx } from "./ui.tsx";
import { useToast } from "../../components/Toast.tsx";
import { UiIcon } from "../../components/Icons.tsx";

export type ColumnDefaultKind = "none" | "null" | "value" | "expr";
export type ColumnDefault = { kind: ColumnDefaultKind; value: string };

/** A column as edited in the forms (and sent to `db_build`). */
export type ColumnForm = {
  name: string;
  type: string;
  nullable: boolean;
  auto: boolean;
  pk: boolean;
  comment: string;
  default: ColumnDefault;
};

export const blankColumn = (engine: DbEngine): ColumnForm => ({ name: "", type: engine === "postgres" ? "text" : "varchar(255)", nullable: true, auto: false, pk: false, comment: "", default: { kind: "none", value: "" } });

/** Turn a column from the structure view into the form shape (and back, in `toBackendColumn`). */
export function fromDescribed(c: DbColumnInfo): ColumnForm {
  const def = c.default;
  const isExpr = def != null && /^(current_timestamp|now\(\)|nextval|uuid|gen_random|\(|curdate)/i.test(String(def));
  return {
    name: c.name,
    type: c.type,
    nullable: c.nullable,
    auto: /auto_increment|identity/i.test(c.extra || ""),
    pk: c.key === "PRI",
    comment: c.comment || "",
    default: def == null ? { kind: "none", value: "" } : isExpr ? { kind: "expr", value: String(def).replace(/^'+|'+$/g, "") } : { kind: "value", value: String(def).replace(/^'(.*)'(::.+)?$/, "$1") },
  };
}

interface DefaultFieldProps {
  value: ColumnDefault;
  onChange: (v: ColumnDefault) => void;
}

function DefaultField({ value, onChange }: DefaultFieldProps) {
  return (
    <div className="db-default">
      <select value={value.kind} onChange={(e) => onChange({ ...value, kind: e.target.value as ColumnDefaultKind })}>
        <option value="none">No default</option>
        <option value="null">NULL</option>
        <option value="value">Value</option>
        <option value="expr">Function</option>
      </select>
      {(value.kind === "value" || value.kind === "expr") && <input className="mono" placeholder={value.kind === "expr" ? "CURRENT_TIMESTAMP" : "value"} value={value.value} onChange={(e) => onChange({ ...value, value: e.target.value })} />}
    </div>
  );
}

interface ColumnFieldsProps {
  engine: DbEngine;
  c: ColumnForm;
  onChange: (c: ColumnForm) => void;
  showPk?: boolean;
  showName?: boolean;
}

function ColumnFields({ engine, c, onChange, showPk = true, showName = true }: ColumnFieldsProps) {
  const set = <K extends keyof ColumnForm>(k: K, v: ColumnForm[K]) => onChange({ ...c, [k]: v });
  return (
    <div className="form-grid">
      {showName && (
        <label className="field">
          <span>Name</span>
          <input autoFocus className="mono" value={c.name} onChange={(e) => set("name", e.target.value)} />
        </label>
      )}
      <label className="field">
        <span>Type</span>
        <input className="mono" list={`types-${engine}`} value={c.type} onChange={(e) => set("type", e.target.value)} />
        <datalist id={`types-${engine}`}>
          {TYPES[engine].map((t) => (
            <option key={t} value={t} />
          ))}
        </datalist>
      </label>
      <div className="field">
        <span>Default</span>
        <DefaultField value={c.default} onChange={(v) => set("default", v)} />
      </div>
      <div className="field db-checks">
        <label>
          <input type="checkbox" checked={c.nullable} onChange={(e) => set("nullable", e.target.checked)} /> Allow NULL
        </label>
        <label>
          <input type="checkbox" checked={c.auto} onChange={(e) => set("auto", e.target.checked)} /> {engine === "postgres" ? "Identity (auto number)" : "Auto increment"}
        </label>
        {showPk && (
          <label>
            <input type="checkbox" checked={c.pk} onChange={(e) => set("pk", e.target.checked)} /> Primary key
          </label>
        )}
      </div>
      {engine === "mysql" && (
        <label className="field span2">
          <span>Comment</span>
          <input value={c.comment} onChange={(e) => set("comment", e.target.value)} />
        </label>
      )}
    </div>
  );
}

/** Add or change one column; shows the generated statements before running them. */
export interface ColumnDialogProps {
  ctx: DbCtx;
  db: string;
  schema: string;
  table: string;
  /** the column being changed; omit to add a new one */
  column?: DbColumnInfo | null;
  onClose: () => void;
  onDone: () => void;
}

export function ColumnDialog({ ctx, db, schema, table, column, onClose, onDone }: ColumnDialogProps) {
  const [c, setC] = useState<ColumnForm>(column ? fromDescribed(column) : blankColumn(ctx.engine));
  const [stmts, setStmts] = useState<string[] | null>(null);
  const [err, setErr] = useState("");
  const editing = !!column;
  const next = async () => {
    try {
      const out = await api.dbBuild(ctx.engine, editing ? "modify_column" : "add_column", { db, schema, table, column: c });
      // A renamed column needs its own statement first.
      if (column && column.name !== c.name) out.unshift(...(await api.dbBuild(ctx.engine, "rename_column", { db, schema, table, column: column.name, to: c.name })));
      setStmts(out);
    } catch (e) {
      setErr(errMsg(e));
    }
  };
  if (stmts) return <SqlPreview ctx={ctx} title={column ? `Change column ${column.name}` : "Add column"} statements={stmts} db={db} schema={schema} onDone={onDone} onClose={onClose} />;
  return (
    <Modal
      title={column ? `Change column · ${column.name}` : `Add column · ${table}`}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!c.name.trim() || !c.type.trim()} onClick={next}>
            Preview SQL
          </button>
        </>
      }
    >
      {err && <div className="error-box">{err}</div>}
      <ColumnFields engine={ctx.engine} c={c} onChange={setC} showPk={false} />
      {editing && ctx.engine === "mysql" && <p className="muted small">Changing a type can convert or truncate existing values.</p>}
    </Modal>
  );
}

export interface CreateTableProps {
  ctx: DbCtx;
  db: string;
  schema: string;
  onClose: () => void;
  onDone: () => void;
}

export function CreateTable({ ctx, db, schema, onClose, onDone }: CreateTableProps) {
  const [name, setName] = useState("");
  const [cols, setCols] = useState<ColumnForm[]>(() => [{ ...blankColumn(ctx.engine), name: "id", type: ctx.engine === "postgres" ? "bigint" : "bigint unsigned", nullable: false, auto: true, pk: true }, blankColumn(ctx.engine)]);
  const [stmts, setStmts] = useState<string[] | null>(null);
  const [err, setErr] = useState("");
  const set = (i: number, c: ColumnForm) => setCols((l) => l.map((x, k) => (k === i ? c : x)));
  const used = cols.filter((c) => c.name.trim());
  const next = async () => {
    try {
      setStmts(await api.dbBuild(ctx.engine, "create_table", { db, schema, name, columns: used }));
    } catch (e) {
      setErr(errMsg(e));
    }
  };
  if (stmts) return <SqlPreview ctx={ctx} title={`Create table ${name}`} statements={stmts} db={db} schema={schema} onDone={onDone} onClose={onClose} />;
  return (
    <Modal
      title={`New table in ${db}${schema && ctx.engine === "postgres" ? "." + schema : ""}`}
      wide
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={() => setCols((l) => [...l, blankColumn(ctx.engine)])}>
            + Column
          </button>
          <span className="grow" />
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!name.trim() || !used.length} onClick={next}>
            Preview SQL
          </button>
        </>
      }
    >
      {err && <div className="error-box">{err}</div>}
      <label className="field" style={{ maxWidth: 320, marginBottom: 12 }}>
        <span>Table name</span>
        <input autoFocus className="mono" value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <div className="db-coltable">
        <div className="db-coltable-head">
          <span>Column</span>
          <span>Type</span>
          <span title="Allow NULL">Null</span>
          <span title="Auto number">Auto</span>
          <span title="Primary key">PK</span>
          <span>Default</span>
          <span />
        </div>
        {cols.map((c, i) => (
          <div key={i} className="db-coltable-row">
            <input className="mono" placeholder="name" value={c.name} onChange={(e) => set(i, { ...c, name: e.target.value })} />
            <input className="mono" list={`types-${ctx.engine}`} value={c.type} onChange={(e) => set(i, { ...c, type: e.target.value })} />
            <input type="checkbox" checked={c.nullable} onChange={(e) => set(i, { ...c, nullable: e.target.checked })} />
            <input type="checkbox" checked={c.auto} onChange={(e) => set(i, { ...c, auto: e.target.checked })} />
            <input type="checkbox" checked={c.pk} onChange={(e) => set(i, { ...c, pk: e.target.checked, nullable: e.target.checked ? false : c.nullable })} />
            <DefaultField value={c.default} onChange={(v) => set(i, { ...c, default: v })} />
            <button className="tbtn danger" title="Remove" onClick={() => setCols((l) => l.filter((_, k) => k !== i))}>
              <UiIcon name="close" size={11} />
            </button>
          </div>
        ))}
        <datalist id={`types-${ctx.engine}`}>
          {TYPES[ctx.engine].map((t) => (
            <option key={t} value={t} />
          ))}
        </datalist>
      </div>
    </Modal>
  );
}

export interface CreateDatabaseProps {
  ctx: DbCtx;
  onClose: () => void;
  onDone: () => void;
}

export function CreateDatabase({ ctx, onClose, onDone }: CreateDatabaseProps) {
  const pg = ctx.engine === "postgres";
  const [f, setF] = useState({ name: "", charset: pg ? "" : "utf8mb4", collation: pg ? "" : "utf8mb4_unicode_ci", owner: "", encoding: "" });
  const [stmts, setStmts] = useState<string[] | null>(null);
  const [err, setErr] = useState("");
  const set = (k: keyof typeof f, v: string) => setF((p) => ({ ...p, [k]: v }));
  const next = async () => {
    try {
      setStmts(await api.dbBuild(ctx.engine, "create_database", f));
    } catch (e) {
      setErr(errMsg(e));
    }
  };
  if (stmts) return <SqlPreview ctx={ctx} title={`Create database ${f.name}`} statements={stmts} onDone={onDone} onClose={onClose} />;
  return (
    <Modal
      title="New database"
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!f.name.trim()} onClick={next}>
            Preview SQL
          </button>
        </>
      }
    >
      {err && <div className="error-box">{err}</div>}
      <div className="form-grid">
        <label className="field span2">
          <span>Name</span>
          <input autoFocus className="mono" value={f.name} onChange={(e) => set("name", e.target.value)} />
        </label>
        {pg ? (
          <>
            <label className="field">
              <span>Owner (optional)</span>
              <input className="mono" value={f.owner} onChange={(e) => set("owner", e.target.value)} />
            </label>
            <label className="field">
              <span>Encoding (optional)</span>
              <input className="mono" placeholder="UTF8" value={f.encoding} onChange={(e) => set("encoding", e.target.value)} />
            </label>
          </>
        ) : (
          <>
            <label className="field">
              <span>Character set</span>
              <input className="mono" value={f.charset} onChange={(e) => set("charset", e.target.value)} />
            </label>
            <label className="field">
              <span>Collation</span>
              <input className="mono" value={f.collation} onChange={(e) => set("collation", e.target.value)} />
            </label>
          </>
        )}
      </div>
    </Modal>
  );
}

export interface IndexDialogProps {
  ctx: DbCtx;
  db: string;
  schema: string;
  table: string;
  columns: Pick<DbColumnInfo, "name">[];
  onClose: () => void;
  onDone: () => void;
}

export function IndexDialog({ ctx, db, schema, table, columns, onClose, onDone }: IndexDialogProps) {
  const [name, setName] = useState(`idx_${table}_`);
  const [unique, setUnique] = useState(false);
  const [picked, setPicked] = useState<string[]>([]);
  const [stmts, setStmts] = useState<string[] | null>(null);
  const [err, setErr] = useState("");
  const next = async () => {
    try {
      setStmts(await api.dbBuild(ctx.engine, "create_index", { db, schema, table, name, unique, columns: picked }));
    } catch (e) {
      setErr(errMsg(e));
    }
  };
  if (stmts) return <SqlPreview ctx={ctx} title={`Create index ${name}`} statements={stmts} db={db} schema={schema} onDone={onDone} onClose={onClose} />;
  return (
    <Modal
      title={`New index · ${table}`}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!name.trim() || !picked.length} onClick={next}>
            Preview SQL
          </button>
        </>
      }
    >
      {err && <div className="error-box">{err}</div>}
      <label className="field" style={{ marginBottom: 12 }}>
        <span>Index name</span>
        <input autoFocus className="mono" value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <div className="field">
        <span>Columns (in order)</span>
        <div className="db-pick">
          {columns.map((c) => {
            const i = picked.indexOf(c.name);
            return (
              <label key={c.name} className={i >= 0 ? "on" : ""}>
                <input type="checkbox" checked={i >= 0} onChange={(e) => setPicked((l) => (e.target.checked ? [...l, c.name] : l.filter((x) => x !== c.name)))} />
                <span className="mono">{c.name}</span>
                {i >= 0 && <em>{i + 1}</em>}
              </label>
            );
          })}
        </div>
      </div>
      <label className="db-checks" style={{ marginTop: 12 }}>
        <input type="checkbox" checked={unique} onChange={(e) => setUnique(e.target.checked)} /> Unique
      </label>
    </Modal>
  );
}

/** One question with one text answer (rename, a name for a saved query…). */
export interface PromptProps {
  title: string;
  label: string;
  initial?: string;
  action?: string;
  onSubmit: (value: string) => void;
  onClose: () => void;
}

export function Prompt({ title, label, initial = "", action = "OK", onSubmit, onClose }: PromptProps) {
  const [v, setV] = useState(initial);
  return (
    <Modal
      title={title}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button
            className="btn primary"
            disabled={!v.trim()}
            onClick={() => {
              onClose();
              onSubmit(v.trim());
            }}
          >
            {action}
          </button>
        </>
      }
    >
      <label className="field">
        <span>{label}</span>
        <input
          autoFocus
          className="mono"
          value={v}
          onChange={(e) => setV(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && v.trim()) {
              onClose();
              onSubmit(v.trim());
            }
          }}
        />
      </label>
    </Modal>
  );
}

export interface ImportDialogProps {
  ctx: DbCtx;
  db: string;
  schema: string;
  table: string;
  columns: Pick<DbColumnInfo, "name">[];
  onClose: () => void;
  onDone: () => void;
}

export function ImportDialog({ ctx, db, schema, table, columns, onClose, onDone }: ImportDialogProps) {
  const toast = useToast();
  const [file, setFile] = useState("");
  const [delim, setDelim] = useState(",");
  const [header, setHeader] = useState(true);
  const [emptyNull, setEmptyNull] = useState(true);
  const [head, setHead] = useState<DbCsvHead | null>(null);
  const [map, setMap] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");

  const pick = async () => {
    const p = await open({ multiple: false, filters: [{ name: "CSV / text", extensions: ["csv", "tsv", "txt"] }] });
    if (p) {
      setFile(p);
      if (String(p).toLowerCase().endsWith(".tsv")) setDelim("\t");
    }
  };

  useEffect(() => {
    if (!file) return;
    api
      .dbCsvHead(file, delim)
      .then((h) => {
        setHead(h);
        setErr("");
      })
      .catch((e) => setErr(errMsg(e)));
  }, [file, delim]);

  // Match CSV columns to table columns by name when the file has a header; otherwise by position.
  useEffect(() => {
    if (!head?.rows.length) return;
    const n = head.rows[0].length;
    const names = columns.map((c) => c.name);
    setMap(Array.from({ length: n }, (_, i) => (header ? names.find((x) => x.toLowerCase() === String(head.rows[0][i]).trim().toLowerCase()) || "" : names[i] || "")));
  }, [head, header, columns]);

  const go = async () => {
    setBusy(true);
    setErr("");
    try {
      const n = await api.dbImportCsv(ctx.id, ctx.engine, { db, schema, table, path: file, delimiter: delim, hasHeader: header, columns: map, emptyAsNull: emptyNull });
      toast(`Imported ${n} rows into ${table}`);
      onDone();
      onClose();
    } catch (e) {
      setErr(errMsg(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      title={`Import CSV · ${table}`}
      wide
      onClose={onClose}
      footer={
        <>
          <span className="muted small grow">{head ? `${head.total - (header ? 1 : 0)} rows in the file` : ""}</span>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={busy || !head || !map.some(Boolean)} onClick={go}>
            {busy ? "Importing…" : "Import"}
          </button>
        </>
      }
    >
      {err && <div className="error-box pre">{err}</div>}
      <div className="db-import-bar">
        <button className="btn" onClick={pick}>
          {file ? "Choose another file…" : "Choose file…"}
        </button>
        <span className="mono muted small grow">{file}</span>
        <label className="db-inline">
          Separator
          <select value={delim} onChange={(e) => setDelim(e.target.value)}>
            <option value=",">comma</option>
            <option value=";">semicolon</option>
            <option value={"\t"}>tab</option>
            <option value="|">pipe</option>
          </select>
        </label>
        <label className="db-inline">
          <input type="checkbox" checked={header} onChange={(e) => setHeader(e.target.checked)} /> First row is a header
        </label>
        <label className="db-inline">
          <input type="checkbox" checked={emptyNull} onChange={(e) => setEmptyNull(e.target.checked)} /> Empty means NULL
        </label>
      </div>
      {head && (
        <div className="db-import-map">
          <div className="muted small">Choose the table column for each column in the file.</div>
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  {map.map((m, i) => (
                    <th key={i}>
                      <select value={m} onChange={(e) => setMap((l) => l.map((x, k) => (k === i ? e.target.value : x)))}>
                        <option value="">(skip)</option>
                        {columns.map((c) => (
                          <option key={c.name} value={c.name}>
                            {c.name}
                          </option>
                        ))}
                      </select>
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {head.rows.map((r, i) => (
                  <tr key={i} className={header && i === 0 ? "muted" : ""}>
                    {map.map((_, j) => (
                      <td key={j} className="mono small">
                        {r[j]}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </Modal>
  );
}
