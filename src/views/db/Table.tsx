import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, save } from "../../api.ts";
import { useToast } from "../../components/Toast.tsx";
import { EXPORTERS, cellOf, fmtNum, keyOf, pkCols, writeRows } from "../../lib/dbutil.ts";
import { ImportDialog } from "./ImportDialog.tsx";
import Structure from "./Structure.tsx";
import { Confirm, DataGrid, MenuButton, errMsg } from "./ui.tsx";
import type { DbCtx, GridColumn, GridSort, MenuEntry } from "./ui.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import type { DbCol, DbDescribe, DbExportFormat, DbFilter, DbFilterOp, DbRowsReq, DbTableKind, DbValue } from "../../types/db.ts";

const OPS: [DbFilterOp, string][] = [
  ["contains", "contains"],
  ["=", "equals"],
  ["!=", "is not"],
  ["starts", "starts with"],
  ["ends", "ends with"],
  [">", ">"],
  ["<", "<"],
  [">=", "≥"],
  ["<=", "≤"],
  ["null", "is NULL"],
  ["notnull", "is not NULL"],
];
const SIZES = [100, 500, 1000, 5000];

/** One table or view: its rows (browse, filter, sort, edit, import, export) and its structure. */
export interface TableViewProps {
  ctx: DbCtx;
  db: string;
  schema: string;
  table: string;
  kind: DbTableKind;
  startTab?: "data" | "structure";
  onChanged?: () => void;
}

export default function TableView({ ctx, db, schema, table, kind, startTab = "data", onChanged }: TableViewProps) {
  const toast = useToast();
  const { id, engine } = ctx;
  const [tab, setTab] = useState<"data" | "structure">(startTab);
  const [desc, setDesc] = useState<DbDescribe | null>(null);
  const [descErr, setDescErr] = useState("");
  const [data, setData] = useState<{ columns: DbCol[]; rows: DbValue[][] }>({ columns: [], rows: [] });
  const [total, setTotal] = useState<number | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [filters, setFilters] = useState<DbFilter[]>([]);
  const [applied, setApplied] = useState<DbFilter[]>([]);
  const [showFilters, setShowFilters] = useState(false);
  const [sort, setSort] = useState<GridSort | null>(null);
  const [page, setPage] = useState(0);
  const [size, setSize] = useState(500);
  const [sel, setSel] = useState<Set<number>>(() => new Set());
  const [cellSel, setCellSel] = useState<{ i: number; j: number } | null>(null);
  const [edit, setEdit] = useState<{ i: number; j: number; value: DbValue } | null>(null);
  const [pending, setPending] = useState<Record<number, Record<string, DbValue>>>({}); // { rowIndex: { col: value|null } }
  const [inserts, setInserts] = useState<Record<string, string>[]>([]); // [{ col: value }]
  const [deletes, setDeletes] = useState<Set<number>>(() => new Set());
  const [dlg, setDlg] = useState<{ kind: "delete" | "import" } | null>(null);
  const [applying, setApplying] = useState(false);
  const seq = useRef(0);

  const pk = useMemo(() => pkCols(desc?.columns), [desc]);
  const isTable = kind === "table";
  const canEdit = isTable && pk.length > 0 && !ctx.readonly;
  const dirty = Object.keys(pending).length + inserts.length + deletes.size;

  const loadDesc = useCallback(async () => {
    try {
      setDesc(await api.dbDescribe(id, engine, db, schema, table));
      setDescErr("");
    } catch (e) {
      setDescErr(errMsg(e));
    }
  }, [id, engine, db, schema, table]);

  const load = useCallback(async () => {
    const n = ++seq.current;
    setLoading(true);
    setError("");
    const req: DbRowsReq = { db, schema, table, filters: applied, sortCol: sort?.col || null, sortDesc: !!sort?.desc, offset: page * size, limit: size };
    try {
      const out = await api.dbRows(id, engine, req);
      if (n !== seq.current) return;
      const set = out.sets[0] || { columns: [], rows: [] };
      setData({ columns: set.columns, rows: set.rows });
      setSel(new Set());
      setCellSel(null);
      setPending({});
      setInserts([]);
      setDeletes(new Set());
    } catch (e) {
      if (n === seq.current) setError(errMsg(e));
    } finally {
      if (n === seq.current) setLoading(false);
    }
    api
      .dbCount(id, engine, db, schema, table, applied)
      .then((c) => n === seq.current && setTotal(c))
      .catch(() => n === seq.current && setTotal(null));
  }, [id, engine, db, schema, table, applied, sort, page, size]);

  useEffect(() => {
    loadDesc();
  }, [loadDesc]);
  useEffect(() => {
    load();
  }, [load]);

  // Headers come from the structure when the table is empty (a query with no rows has no columns).
  const columns = useMemo((): GridColumn[] => {
    if (data.columns.length) return data.columns.map((c) => ({ ...c, key: desc?.columns.find((d) => d.name === c.name)?.key }));
    return (desc?.columns || []).map((c) => ({ name: c.name, ty: c.type, key: c.key, binary: /blob|binary|bytea/i.test(c.type) }));
  }, [data.columns, desc]);

  const shownValue = (i: number, j: number): DbValue => {
    const ch = pending[i];
    const name = columns[j].name;
    return ch && name in ch ? ch[name] : data.rows[i][j];
  };

  const pages = total == null ? null : Math.max(1, Math.ceil(total / size));
  const from = data.rows.length ? page * size + 1 : 0;
  const to = page * size + data.rows.length;

  const doSort = (col: string) => {
    setPage(0);
    setSort((s) => (s?.col !== col ? { col, desc: false } : !s.desc ? { col, desc: true } : null));
  };

  const commitEdit = () => {
    if (!edit) return;
    const { i, j, value } = edit;
    setEdit(null);
    setCell(i, j, value);
  };

  const setCell = (i: number, j: number, value: DbValue) => {
    const name = columns[j].name;
    const orig = data.rows[i][j];
    setPending((p) => {
      const row = { ...(p[i] || {}) };
      if (value === orig) delete row[name];
      else row[name] = value;
      const n = { ...p };
      if (Object.keys(row).length) n[i] = row;
      else delete n[i];
      return n;
    });
  };

  const cellMenu = (i: number, j: number): MenuEntry[] => {
    if (!canEdit) return [];
    const gone = deletes.has(i);
    return [
      { sep: true },
      !columns[j].binary && !gone && { label: "Edit cell", run: () => startEdit(i, j) },
      !columns[j].binary && !gone && { label: "Set to NULL", run: () => setCell(i, j, null) },
      { label: gone ? "Keep row" : "Delete row", danger: !gone, run: () => setDeletes((d) => { const n = new Set(d); gone ? n.delete(i) : n.add(i); return n; }) },
    ];
  };

  const startEdit = (i: number, j: number) => {
    if (!canEdit || columns[j].binary || deletes.has(i)) return;
    setEdit({ i, j, value: shownValue(i, j) });
  };

  const apply = async () => {
    setApplying(true);
    try {
      let n = 0;
      for (const [i, ch] of Object.entries(pending)) {
        const row = data.rows[Number(i)];
        await api.dbRowUpdate(id, engine, db, schema, table, keyOf(data.columns, row, pk), Object.entries(ch).map(([col, v]) => ({ col, cell: cellOf(v) })));
        n++;
      }
      for (const ins of inserts) {
        const values = Object.entries(ins).filter(([, v]) => v !== undefined && v !== "").map(([col, v]) => ({ col, cell: cellOf(v) }));
        await api.dbRowInsert(id, engine, db, schema, table, values);
        n++;
      }
      if (deletes.size) {
        await api.dbRowDelete(id, engine, db, schema, table, [...deletes].map((i) => keyOf(data.columns, data.rows[i], pk)));
        n += deletes.size;
      }
      toast(`${n} change${n === 1 ? "" : "s"} saved`);
      onChanged?.();
      load();
    } catch (e) {
      toast(errMsg(e), "error");
      load();
    } finally {
      setApplying(false);
    }
  };

  const exportTable = async (format: DbExportFormat, scope: "all" | "page" = "all") => {
    const x = EXPORTERS[format];
    const path = await save({ defaultPath: `${table}${scope === "page" ? `-page-${page + 1}` : ""}.${x.ext}`, filters: [{ name: x.label, extensions: [x.ext] }] });
    if (!path) return;
    try {
      if (scope === "page") {
        await writeRows(api, path, format, engine, table, columns, data.rows);
        toast(`Exported ${fmtNum(data.rows.length)} rows`);
        return;
      }
      const n = await api.dbExportTable(id, engine, { db, schema, table, format, path, filters: applied });
      toast(`Exported ${fmtNum(n)} rows`);
    } catch (e) {
      toast(errMsg(e), "error");
    }
  };

  const applyFilters = () => {
    setApplied(filters.filter((f) => f.col && (f.op === "null" || f.op === "notnull" || f.value !== "")));
    setPage(0);
  };

  const cellBar = cellSel && data.rows[cellSel.i] ? { name: columns[cellSel.j]?.name, value: shownValue(cellSel.i, cellSel.j), ty: columns[cellSel.j]?.ty } : null;

  return (
    <div className="db-table">
      <div className="db-sub">
        <div className="seg">
          <button className={tab === "data" ? "on" : ""} onClick={() => setTab("data")}>
            data
          </button>
          <button className={tab === "structure" ? "on" : ""} onClick={() => setTab("structure")}>
            structure
          </button>
        </div>
        <span className="muted small mono">{engine === "postgres" ? `${schema || "public"}.${table}` : `${db}.${table}`}</span>
        {!isTable && <span className="pill">{kind === "matview" ? "materialized view" : "view"}</span>}
        <span className="grow" />
        {tab === "data" && (
          <span className="muted small">
            {data.rows.length ? `${fmtNum(from)}–${fmtNum(to)}` : "0"} of {total == null ? "…" : fmtNum(total)} rows
          </span>
        )}
      </div>

      {tab === "structure" ? (
        <Structure ctx={ctx} db={db} schema={schema} table={table} kind={kind} desc={desc} error={descErr} reload={loadDesc} onChanged={() => (onChanged?.(), load())} />
      ) : (
        <>
          <div className="toolbar db-toolbar">
            <button className="btn sm" onClick={load} title="Reload">
              <UiIcon name="refresh" size={13} /> Refresh
            </button>
            <button className={`btn sm ${applied.length ? "on" : ""}`} onClick={() => (setShowFilters((v) => !v), !filters.length && setFilters([{ col: columns[0]?.name || "", op: "contains", value: "" }]))}>
              <UiIcon name="filter" size={13} /> Filter{applied.length ? ` (${applied.length})` : ""}
            </button>
            <button className="btn sm" disabled={!canEdit} title={!isTable ? "Views cannot be edited" : ctx.readonly ? "Read-only mode is on" : !pk.length ? "This table has no primary key" : "Add a row"} onClick={() => setInserts((l) => [...l, {}])}>
              <UiIcon name="plus" size={12} /> Row
            </button>
            <button className="btn sm danger" disabled={!canEdit || !sel.size} onClick={() => setDlg({ kind: "delete" })}>
              Delete {sel.size ? `(${sel.size})` : ""}
            </button>
            <MenuButton
              label={<>Export <UiIcon name="chevronDown" size={10} stroke={2.2} /></>}
              title="Export this page or every row (both respect the filter)"
              items={[
                ...Object.entries(EXPORTERS).map(([k, x]) => ({ label: `${x.label} · current page (${fmtNum(data.rows.length)} rows)…`, run: () => exportTable(k as DbExportFormat, "page"), disabled: !data.rows.length })),
                { sep: true },
                ...Object.entries(EXPORTERS).map(([k, x]) => ({ label: `${x.label} · all rows${total != null ? ` (${fmtNum(total)})` : ""}…`, run: () => exportTable(k as DbExportFormat, "all") })),
              ]}
            />
            <button className="btn sm" disabled={!isTable || ctx.readonly} title={ctx.readonly ? "Read-only mode is on" : "Import rows from a CSV file"} onClick={() => setDlg({ kind: "import" })}>
              Import CSV…
            </button>
            <span className="grow" />
            <select value={size} onChange={(e) => (setSize(Number(e.target.value)), setPage(0))} title="Rows per page">
              {SIZES.map((s) => (
                <option key={s} value={s}>
                  {s} / page
                </option>
              ))}
            </select>
            <button className="tbtn" disabled={page === 0} onClick={() => setPage(0)} title="First page">
              «
            </button>
            <button className="tbtn" disabled={page === 0} onClick={() => setPage((p) => p - 1)}>
              ‹
            </button>
            <span className="muted small">
              {page + 1}
              {pages ? ` / ${pages}` : ""}
            </span>
            <button className="tbtn" disabled={pages ? page + 1 >= pages : data.rows.length < size} onClick={() => setPage((p) => p + 1)}>
              ›
            </button>
            <button className="tbtn" disabled={!pages || page + 1 >= pages} onClick={() => setPage((pages ?? 1) - 1)} title="Last page">
              »
            </button>
          </div>

          {showFilters && (
            <div className="db-filters">
              {filters.map((f, i) => (
                <div key={i} className="db-filter">
                  <select value={f.col} onChange={(e) => setFilters((l) => l.map((x, k) => (k === i ? { ...x, col: e.target.value } : x)))}>
                    {columns.map((c) => (
                      <option key={c.name}>{c.name}</option>
                    ))}
                  </select>
                  <select value={f.op} onChange={(e) => setFilters((l) => l.map((x, k) => (k === i ? { ...x, op: e.target.value as DbFilterOp } : x)))}>
                    {OPS.map(([v, l]) => (
                      <option key={v} value={v}>
                        {l}
                      </option>
                    ))}
                  </select>
                  {f.op !== "null" && f.op !== "notnull" && <input placeholder="value" value={f.value ?? ""} onChange={(e) => setFilters((l) => l.map((x, k) => (k === i ? { ...x, value: e.target.value } : x)))} onKeyDown={(e) => e.key === "Enter" && applyFilters()} />}
                  <button className="tbtn danger" onClick={() => setFilters((l) => l.filter((_, k) => k !== i))}>
                    <UiIcon name="close" size={11} />
                  </button>
                </div>
              ))}
              <div className="db-filter-actions">
                <button className="btn sm" onClick={() => setFilters((l) => [...l, { col: columns[0]?.name || "", op: "contains", value: "" }])}>
                  <UiIcon name="plus" size={12} /> Add
                </button>
                <button className="btn sm primary" onClick={applyFilters}>
                  Apply
                </button>
                <button
                  className="btn sm"
                  onClick={() => {
                    setFilters([]);
                    setApplied([]);
                    setPage(0);
                  }}
                >
                  Clear
                </button>
              </div>
            </div>
          )}

          {error && <div className="error-box pre">{error}</div>}

          <div className={`db-gridwrap ${loading ? "busy" : ""}`}>
            <DataGrid
              columns={columns}
              rows={data.rows}
              sort={sort}
              onSort={doSort}
              selected={sel}
              onSelect={canEdit ? (i, e) => setSel((s) => { const n = new Set(s); if (n.has(i)) n.delete(i); else n.add(i); return n; }) : undefined}
              emptyText={loading ? "Loading…" : applied.length ? "No rows match the filter" : "This table is empty"}
              rowClass={(i) => (deletes.has(i) ? "del" : "")}
              cellClass={(i, j) => `${pending[i] && columns[j].name in pending[i] ? "dirty" : ""} ${cellSel?.i === i && cellSel?.j === j ? "cur" : ""}`}
              onCellClick={(i, j) => setCellSel({ i, j })}
              onCellDoubleClick={startEdit}
              cellMenu={cellMenu}
              cell={(v, i, j) => {
                const val = shownValue(i, j);
                if (edit && edit.i === i && edit.j === j)
                  return (
                    <span className="db-edit">
                      <input
                        autoFocus
                        value={edit.value ?? ""}
                        placeholder={edit.value == null ? "NULL" : ""}
                        onChange={(e) => setEdit({ ...edit, value: e.target.value })}
                        onBlur={commitEdit}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") commitEdit();
                          if (e.key === "Escape") setEdit(null);
                        }}
                      />
                      <button className="tbtn" title="Set to NULL" onMouseDown={(e) => (e.preventDefault(), setEdit({ ...edit, value: null }))}>
                        ∅
                      </button>
                    </span>
                  );
                return val == null ? "NULL" : String(val);
              }}
              top={
                inserts.length
                  ? (tpl) =>
                      inserts.map((ins, k) => (
                        <div key={k} className="dg-row new" style={{ gridTemplateColumns: `54px ${tpl.split(" ").slice(1).join(" ")}`, position: "relative", height: 30 }}>
                          <div className="dg-num">
                            <button className="tbtn danger" title="Discard this row" onClick={() => setInserts((l) => l.filter((_, x) => x !== k))}>
                              <UiIcon name="close" size={11} />
                            </button>
                          </div>
                          {columns.map((c, j) => (
                            <div key={j} className="dg-cell">
                              <input className="db-new" placeholder={desc?.columns.find((d) => d.name === c.name)?.default != null || /auto|identity|generated/i.test(desc?.columns.find((d) => d.name === c.name)?.extra || "") ? "default" : "NULL"} value={ins[c.name] ?? ""} onChange={(e) => setInserts((l) => l.map((x, y) => (y === k ? { ...x, [c.name]: e.target.value } : x)))} />
                            </div>
                          ))}
                        </div>
                      ))
                  : null
              }
            />
          </div>

          {cellBar && (
            <div className="db-cellbar">
              <b>{cellBar.name}</b>
              <em>{cellBar.ty}</em>
              <pre>{cellBar.value == null ? "NULL" : String(cellBar.value)}</pre>
              <button className="btn sm" onClick={() => navigator.clipboard?.writeText(cellBar.value == null ? "" : String(cellBar.value))}>
                Copy
              </button>
            </div>
          )}

          {(dirty > 0 || applying) && (
            <div className="db-changes">
              <b>{dirty}</b> pending change{dirty === 1 ? "" : "s"}
              <span className="muted small">
                {Object.keys(pending).length ? ` · ${Object.keys(pending).length} edited` : ""}
                {inserts.length ? ` · ${inserts.length} new` : ""}
                {deletes.size ? ` · ${deletes.size} to delete` : ""}
              </span>
              <span className="grow" />
              <button className="btn" disabled={applying} onClick={load}>
                Discard
              </button>
              <button className="btn primary" disabled={applying} onClick={apply}>
                {applying ? "Saving…" : "Apply changes"}
              </button>
            </div>
          )}
        </>
      )}

      {dlg?.kind === "delete" && (
        <Confirm
          title={`Delete ${sel.size} row${sel.size === 1 ? "" : "s"}?`}
          text={`The selected row${sel.size === 1 ? "" : "s"} will be marked for deletion. Nothing is removed from the server until you apply the changes.`}
          action="Mark for deletion"
          danger
          onYes={() => setDeletes((d) => new Set([...d, ...sel]))}
          onClose={() => setDlg(null)}
        />
      )}
      {dlg?.kind === "import" && <ImportDialog ctx={ctx} db={db} schema={schema} table={table} columns={desc?.columns || []} onDone={() => (onChanged?.(), load())} onClose={() => setDlg(null)} />}
    </div>
  );
}
