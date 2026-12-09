import { useState } from "react";
import { api } from "../../api.ts";
import { useToast } from "../../components/Toast.tsx";
import { ColumnDialog, IndexDialog } from "./Forms.tsx";
import { SqlPreview, errMsg } from "./ui.tsx";
import type { DbCtx } from "./ui.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import type { DbBuildArgs, DbBuildKind, DbColumnInfo, DbDescribe, DbTableKind } from "../../types/db.ts";

/** Columns, indexes, keys and the CREATE statement of a table (or the definition of a view), with the structure actions. */
export interface StructureProps {
  ctx: DbCtx;
  db: string;
  schema: string;
  table: string;
  kind: DbTableKind;
  desc: DbDescribe | null;
  error: string;
  reload: () => void;
  onChanged: () => void;
}

interface StructureDialog {
  add?: boolean;
  index?: boolean;
  edit?: DbColumnInfo;
  stmts?: string[];
  title?: string;
  danger?: boolean;
}

export default function Structure({ ctx, db, schema, table, kind, desc, error, reload, onChanged }: StructureProps) {
  const toast = useToast();
  const [dlg, setDlg] = useState<StructureDialog | null>(null);
  const isTable = kind === "table";
  const can = isTable && !ctx.readonly;
  const why = !isTable ? "Views cannot be changed here" : ctx.readonly ? "Read-only mode is on" : "";

  const preview = async (title: string, kindName: DbBuildKind, args: DbBuildArgs, danger: boolean) => {
    try {
      setDlg({ stmts: await api.dbBuild(ctx.engine, kindName, { db, schema, table, ...args }), title, danger });
    } catch (e) {
      toast(errMsg(e), "error");
    }
  };

  if (error) return <div className="error-box pre" style={{ margin: 14 }}>{error}</div>;
  if (!desc) return <div className="empty-state">Reading the structure…</div>;

  return (
    <div className="db-struct">
      <div className="db-struct-bar">
        <button className="btn sm" disabled={!can} title={why} onClick={() => setDlg({ add: true })}>
          <UiIcon name="plus" size={12} /> Column
        </button>
        <button className="btn sm" disabled={!can} title={why} onClick={() => setDlg({ index: true })}>
          <UiIcon name="plus" size={12} /> Index
        </button>
        <span className="grow" />
        <button className="btn sm" onClick={reload}>
          <UiIcon name="refresh" size={13} /> Refresh
        </button>
        <button className="btn sm" onClick={() => navigator.clipboard?.writeText(desc.ddl || "")}>
          Copy SQL
        </button>
      </div>

      <h4>Columns</h4>
      <div className="table-wrap db-flex-none">
        <table className="table">
          <thead>
            <tr>
              <th>Name</th>
              <th>Type</th>
              <th>Null</th>
              <th>Default</th>
              <th>Key</th>
              <th>Extra</th>
              <th>Comment</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {desc.columns.map((c) => (
              <tr key={c.name}>
                <td className="mono">{c.name}</td>
                <td className="mono">{c.type}</td>
                <td>{c.nullable ? "yes" : <b>no</b>}</td>
                <td className="mono">{c.default == null ? <span className="muted">—</span> : String(c.default)}</td>
                <td>{c.key === "PRI" ? <span className="pill ok">primary</span> : c.key === "UNI" ? <span className="pill">unique</span> : c.key === "MUL" ? <span className="pill">index</span> : ""}</td>
                <td className="small muted">{c.extra}</td>
                <td className="small muted">{c.comment}</td>
                <td className="actions">
                  <button className="btn sm" disabled={!can} title={why} onClick={() => setDlg({ edit: c })}>
                    Edit
                  </button>
                  <button className="btn sm danger" disabled={!can} title={why} onClick={() => preview(`Drop column ${c.name}`, "drop_column", { column: c.name }, true)}>
                    Drop
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <h4>Indexes</h4>
      <div className="table-wrap db-flex-none">
        <table className="table">
          <thead>
            <tr>
              <th>Name</th>
              <th>Columns</th>
              <th>Type</th>
              <th>Unique</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {desc.indexes.map((x) => (
              <tr key={x.name}>
                <td className="mono">
                  {x.name} {x.primary && <span className="pill ok">primary</span>}
                </td>
                <td className="mono">{x.columns.length ? x.columns.join(", ") : <span className="muted small">{x.definition}</span>}</td>
                <td className="small muted">{x.type}</td>
                <td>{x.unique ? "yes" : "no"}</td>
                <td className="actions">
                  {!x.primary && (
                    <button className="btn sm danger" disabled={!can} title={why} onClick={() => preview(`Drop index ${x.name}`, "drop_index", { name: x.name }, true)}>
                      Drop
                    </button>
                  )}
                </td>
              </tr>
            ))}
            {!desc.indexes.length && (
              <tr>
                <td colSpan={5} className="muted">
                  No indexes
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      {(desc.fks.length > 0 || (desc.constraints?.length ?? 0) > 0) && (
        <>
          <h4>Keys and constraints</h4>
          <div className="table-wrap db-flex-none">
            <table className="table">
              <tbody>
                {desc.fks.map((f) => (
                  <tr key={f.name}>
                    <td className="mono">{f.name}</td>
                    <td className="small">foreign key</td>
                    <td className="mono small">{f.definition}</td>
                  </tr>
                ))}
                {(desc.constraints || []).map((f) => (
                  <tr key={f.name}>
                    <td className="mono">{f.name}</td>
                    <td className="small">check / unique</td>
                    <td className="mono small">{f.definition}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}

      <h4>{isTable ? "CREATE statement" : "Definition"}</h4>
      <pre className="db-ddl">{desc.ddl || "—"}</pre>

      {dlg?.add && <ColumnDialog ctx={ctx} db={db} schema={schema} table={table} onDone={onChanged} onClose={() => setDlg(null)} />}
      {dlg?.edit && <ColumnDialog ctx={ctx} db={db} schema={schema} table={table} column={dlg.edit} onDone={onChanged} onClose={() => setDlg(null)} />}
      {dlg?.index && <IndexDialog ctx={ctx} db={db} schema={schema} table={table} columns={desc.columns} onDone={onChanged} onClose={() => setDlg(null)} />}
      {dlg?.stmts && dlg.title !== undefined && <SqlPreview ctx={ctx} title={dlg.title} statements={dlg.stmts} db={db} schema={schema} danger={dlg.danger} action={dlg.danger ? "Run" : "Run"} onDone={onChanged} onClose={() => setDlg(null)} />}
    </div>
  );
}
