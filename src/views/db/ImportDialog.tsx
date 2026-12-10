import { useEffect, useState } from "react";
import type { DbColumnInfo, DbCsvHead } from "../../types/db.ts";
import Modal from "../../components/Modal.tsx";
import { api, open } from "../../api.ts";
import { errMsg } from "./ui.tsx";
import type { DbCtx } from "./ui.tsx";
import { useToast } from "../../components/Toast.tsx";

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
