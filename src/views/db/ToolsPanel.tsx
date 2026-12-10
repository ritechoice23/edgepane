import { useCallback, useEffect, useMemo, useState } from "react";
import type { DbDatabase, DbProcess, DbVariables } from "../../types/db.ts";
import { api, open, save } from "../../api.ts";
import { useToast } from "../../components/Toast.tsx";
import { fmtNum } from "../../lib/dbutil.ts";
import { Confirm, errMsg } from "./ui.tsx";
import type { DbCtx } from "./ui.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { ReplicationPane } from "./Replication.tsx";

interface ToolPaneProps {
  ctx: DbCtx;
}

function Processes({ ctx }: ToolPaneProps) {
  const toast = useToast();
  const [rows, setRows] = useState<DbProcess[]>([]);
  const [error, setError] = useState("");
  const [auto, setAuto] = useState(true);
  const [kill, setKill] = useState<DbProcess | null>(null);
  const load = useCallback(async () => {
    try {
      setRows(await api.dbProcesses(ctx.id, ctx.engine));
      setError("");
    } catch (e) {
      setError(errMsg(e));
    }
  }, [ctx.id, ctx.engine]);
  useEffect(() => {
    load();
    if (!auto) return;
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  }, [load, auto]);
  return (
    <div className="db-pane">
      <div className="toolbar">
        <button className="btn sm" onClick={load}>
          <UiIcon name="refresh" size={13} /> Refresh
        </button>
        <label className="db-inline">
          <input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} /> Every 5 seconds
        </label>
        <span className="muted small">{rows.length} connection{rows.length === 1 ? "" : "s"}</span>
      </div>
      {error && <div className="error-box pre">{error}</div>}
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>Id</th>
              <th>User</th>
              <th>From</th>
              <th>Database</th>
              <th>State</th>
              <th>Seconds</th>
              <th>Statement</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.id}>
                <td className="mono">{r.id}</td>
                <td>{r.user}</td>
                <td className="small">{r.host}</td>
                <td>{r.db}</td>
                <td className="small">{r.state}</td>
                <td>{fmtNum(r.secs)}</td>
                <td className="mono small db-stmt" title={r.info}>{r.info}</td>
                <td className="actions">
                  <button className="btn sm danger" onClick={() => setKill(r)}>
                    End
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {kill && (
        <Confirm
          title={`End connection ${kill.id}?`}
          text={`${kill.user || "This connection"}${kill.info ? " is running: " + kill.info.slice(0, 120) : ""}. Ending it stops its work and rolls back any open transaction.`}
          action="End connection"
          danger
          onYes={async () => {
            try {
              await api.dbKill(ctx.id, ctx.engine, kill.id);
              toast("Connection ended");
              load();
            } catch (e) {
              toast(errMsg(e), "error");
            }
          }}
          onClose={() => setKill(null)}
        />
      )}
    </div>
  );
}

function Variables({ ctx }: ToolPaneProps) {
  const [data, setData] = useState<DbVariables | null>(null);
  const [error, setError] = useState("");
  const [which, setWhich] = useState<keyof DbVariables>("variables");
  const [q, setQ] = useState("");
  useEffect(() => {
    api.dbVariables(ctx.id, ctx.engine).then(setData).catch((e) => setError(errMsg(e)));
  }, [ctx.id, ctx.engine]);
  const set = data?.[which];
  const rows = useMemo(() => (set ? set.rows.filter((r) => r.some((c) => c && String(c).toLowerCase().includes(q.toLowerCase()))) : []), [set, q]);
  return (
    <div className="db-pane">
      <div className="toolbar">
        <div className="seg">
          <button className={which === "variables" ? "on" : ""} onClick={() => setWhich("variables")}>
            {ctx.engine === "postgres" ? "settings" : "variables"}
          </button>
          <button className={which === "status" ? "on" : ""} onClick={() => setWhich("status")}>
            {ctx.engine === "postgres" ? "activity" : "status"}
          </button>
        </div>
        <input className="search" placeholder="Search…" value={q} onChange={(e) => setQ(e.target.value)} />
        <span className="muted small">{rows.length} shown</span>
      </div>
      {error && <div className="error-box pre">{error}</div>}
      {!data && !error && <div className="empty-state">Reading…</div>}
      {set && (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                {set.columns.map((c) => (
                  <th key={c.name}>{c.name}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r, i) => (
                <tr key={i}>
                  {r.map((c, j) => (
                    <td key={j} className="mono small">
                      {c}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

interface BackupsProps {
  ctx: DbCtx;
  dbs: DbDatabase[];
  initialDb?: string;
  mode?: string;
}

function Backups({ ctx, dbs, initialDb = "", mode = "" }: BackupsProps) {
  const toast = useToast();
  const [db, setDb] = useState(mode === "backup" ? initialDb : "");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [target, setTarget] = useState(mode === "restore" ? initialDb : "");
  const stamp = new Date().toISOString().slice(0, 10);

  const backup = async () => {
    const path = await save({ defaultPath: `${db || "all-databases"}-${stamp}.sql`, filters: [{ name: "SQL dump", extensions: ["sql"] }] });
    if (!path) return;
    setBusy("backup");
    setError("");
    try {
      await api.dbBackup(ctx.id, ctx.engine, db, path);
      toast("Backup saved");
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy("");
    }
  };

  const restore = async () => {
    const path = await open({ multiple: false, filters: [{ name: "SQL dump", extensions: ["sql", "gz"] }] });
    if (!path) return;
    setBusy("restore");
    setError("");
    try {
      await api.dbRestore(ctx.id, ctx.engine, target, path);
      toast("Restore finished");
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy("");
    }
  };

  const [confirm, setConfirm] = useState(false);
  return (
    <div className="db-pane db-backups">
      <p className="muted">Backups run on the server as an administrator (through its local socket), so they work with every database on it. The file is saved on this computer.</p>
      {error && <div className="error-box pre">{error}</div>}
      <div className="db-card">
        <h4>Back up</h4>
        <div className="toolbar">
          <select value={db} onChange={(e) => setDb(e.target.value)}>
            <option value="">All databases</option>
            {dbs.map((d) => (
              <option key={d.name}>{d.name}</option>
            ))}
          </select>
          <button className="btn primary" disabled={!!busy} onClick={backup}>
            {busy === "backup" ? "Backing up…" : "Back up to a file…"}
          </button>
        </div>
      </div>
      <div className="db-card">
        <h4>Restore</h4>
        <p className="muted small">Runs the SQL in a .sql or .sql.gz file. Leave the database empty when the file creates its own databases (dumps made with “all databases” do).</p>
        <div className="toolbar">
          <select value={target} onChange={(e) => setTarget(e.target.value)}>
            <option value="">(the file decides)</option>
            {dbs.map((d) => (
              <option key={d.name}>{d.name}</option>
            ))}
          </select>
          <button className="btn danger" disabled={!!busy || ctx.readonly} title={ctx.readonly ? "Read-only mode is on" : ""} onClick={() => setConfirm(true)}>
            {busy === "restore" ? "Restoring…" : "Restore from a file…"}
          </button>
        </div>
      </div>
      {confirm && <Confirm title="Restore from a file?" text={`The statements in the file run as an administrator${target ? ` against ${target}` : ""} and can overwrite existing data.`} action="Choose file…" danger onYes={restore} onClose={() => setConfirm(false)} />}
    </div>
  );
}

type ToolsTab = "processes" | "variables" | "replication" | "backups";

/** What a Tools tab was opened with (e.g. straight to Back up for one database). */
export interface ToolsInitial {
  tab?: ToolsTab;
  db?: string;
  mode?: string;
}

export interface ToolsPanelProps {
  ctx: DbCtx;
  dbs: DbDatabase[];
  initial?: ToolsInitial;
}

export function ToolsPanel({ ctx, dbs, initial = {} }: ToolsPanelProps) {
  const [t, setT] = useState<ToolsTab>(initial.tab || "processes");
  const tabs: [ToolsTab, string][] = [["processes", "connections"], ["variables", ctx.engine === "postgres" ? "settings" : "variables"], ["replication", "replication"], ["backups", "backup & restore"]];
  return (
    <div className="db-tools">
      <div className="db-sub">
        <div className="seg">
          {tabs.map(([k, l]) => (
            <button key={k} className={t === k ? "on" : ""} onClick={() => setT(k)}>
              {l}
            </button>
          ))}
        </div>
      </div>
      {t === "processes" && <Processes ctx={ctx} />}
      {t === "variables" && <Variables ctx={ctx} />}
      {t === "replication" && <ReplicationPane ctx={ctx} />}
      {t === "backups" && <Backups ctx={ctx} dbs={dbs} initialDb={initial.db} mode={initial.mode} />}
    </div>
  );
}
