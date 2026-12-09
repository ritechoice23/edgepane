import { useCallback, useEffect, useState } from "react";
import type { DbReplication, DbReplHealth, DbReplItem, DbReplLog, DbReplOp, DbReplRole } from "../../types/db.ts";
import { api } from "../../api.ts";
import { useToast } from "../../components/Toast.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { fmtNum } from "../../lib/dbutil.ts";
import { chartPath, observe, observeError, storeFor } from "../../lib/replhistory.ts";
import type { ReplEvent, ReplSample } from "../../lib/replhistory.ts";
import { Confirm, errMsg } from "./ui.tsx";
import type { DbCtx } from "./ui.tsx";

const ROLE: Record<DbReplRole, string> = {
  standalone: "Standalone",
  primary: "Primary",
  replica: "Replica",
  both: "Replica and primary",
};

const HEALTH: Record<DbReplHealth, [string, string]> = {
  none: ["", "Not configured"],
  ok: ["ok", "Healthy"],
  warn: ["warn", "Needs attention"],
  error: ["bad", "Problem"],
};

export const fmtBytes = (n: number) => {
  if (n >= 1 << 30) return `${(n / (1 << 30)).toFixed(1)} GB`;
  if (n >= 1 << 20) return `${(n / (1 << 20)).toFixed(1)} MB`;
  if (n >= 1 << 10) return `${(n / (1 << 10)).toFixed(1)} KB`;
  return `${fmtNum(n)} bytes`;
};

const lag = (s: number | null) => (s == null ? "unknown" : s === 0 ? "none" : s >= 60 ? `${Math.round(s / 60)} min` : `${s} s`);

interface Pending {
  op: DbReplOp;
  arg: string;
  title: string;
  text: string;
  action: string;
  danger?: boolean;
}

export function ReplicationPane({ ctx }: { ctx: DbCtx }) {
  const toast = useToast();
  const [info, setInfo] = useState<DbReplication | null>(null);
  const [error, setError] = useState("");
  const [auto, setAuto] = useState(true);
  const [thread, setThread] = useState("");
  const [pending, setPending] = useState<Pending | null>(null);
  const [busy, setBusy] = useState(false);
  const [view, setView] = useState<"status" | "activity">("status");
  const [log, setLog] = useState<DbReplLog | null>(null);
  const [logError, setLogError] = useState("");
  const key = `${ctx.id}:${ctx.engine}`;

  const load = useCallback(() => {
    api
      .dbReplication(ctx.id, ctx.engine)
      .then((r) => {
        observe(key, r);
        setInfo(r);
        setError("");
      })
      .catch((e) => {
        observeError(key, errMsg(e));
        setError(errMsg(e));
      });
  }, [ctx.id, ctx.engine, key]);

  const loadLog = useCallback(() => {
    api
      .dbReplicationLog(ctx.id, ctx.engine)
      .then((l) => {
        setLog(l);
        setLogError("");
      })
      .catch((e) => setLogError(errMsg(e)));
  }, [ctx.id, ctx.engine]);

  // the server log is read over SSH, so it is fetched when Activity is open and less often than the status
  useEffect(() => {
    if (view !== "activity") return;
    loadLog();
    if (!auto) return;
    const t = setInterval(loadLog, 30000);
    return () => clearInterval(t);
  }, [view, loadLog, auto]);

  useEffect(() => {
    load();
    if (!auto) return;
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  }, [load, auto]);

  const run = async (p: Pending) => {
    setBusy(true);
    try {
      await api.dbReplicationOp(ctx.id, ctx.engine, p.op, p.arg);
      toast(p.action === "Drop slot" ? "Slot dropped" : "Done");
    } catch (e) {
      toast(errMsg(e), "error");
    } finally {
      setBusy(false);
      load();
    }
  };

  const mysql = ctx.engine === "mysql";
  const threadLabel = thread === "io" ? "the IO thread" : thread === "sql" ? "the SQL thread" : "replication";
  const blocked = ctx.readonly || busy;
  const blockedTip = ctx.readonly ? "Read-only mode is on" : "";
  const [hc, hl] = info ? HEALTH[info.health] : ["", ""];
  const store = storeFor(key);
  const up = info?.upstream;

  return (
    <div className="db-pane">
      <div className="toolbar">
        <div className="seg">
          <button className={view === "status" ? "on" : ""} onClick={() => setView("status")}>
            status
          </button>
          <button className={view === "activity" ? "on" : ""} onClick={() => setView("activity")}>
            activity
          </button>
        </div>
        <button
          className="btn sm"
          onClick={() => {
            load();
            if (view === "activity") loadLog();
          }}
        >
          <UiIcon name="refresh" size={13} /> Refresh
        </button>
        <label className="db-inline">
          <input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} /> Every 5 seconds
        </label>
        {info && (
          <>
            <span className={`pill ${hc}`}>{hl}</span>
            <span className="muted small">{ROLE[info.role]}</span>
          </>
        )}
      </div>
      {error && <div className="error-box pre">{error}</div>}
      {!info && !error && <div className="empty-state">Reading…</div>}

      {view === "status" && (
        <>
      {info && !info.configured && (
        <div className="db-card">
          <h4>Replication is not set up on this server</h4>
          {info.hints.map((h) => (
            <p key={h} className="muted small">
              {h}
            </p>
          ))}
        </div>
      )}

      {info && info.issues.length > 0 && (
        <div className="db-card">
          <h4>Attention</h4>
          {info.issues.map((i, k) => (
            <div key={k} className="small" style={{ marginBottom: 4 }}>
              <span className={`pill ${i.level === "error" ? "bad" : "warn"}`}>{i.level === "error" ? "problem" : "warning"}</span> {i.text}
            </div>
          ))}
        </div>
      )}

      {up && (
        <div className="db-card">
          <h4>Follows</h4>
          <table className="table">
            <tbody>
              <tr>
                <td className="muted">Source</td>
                <td className="mono">
                  {up.host || "(unknown)"}
                  {up.port ? `:${up.port}` : ""}
                </td>
              </tr>
              <tr>
                <td className="muted">State</td>
                <td>{up.state}{up.paused ? " · replay paused" : ""}</td>
              </tr>
              <tr>
                <td className="muted">Behind</td>
                <td>{lag(up.lagSecs)}</td>
              </tr>
              {up.position && (
                <tr>
                  <td className="muted">Position</td>
                  <td className="mono small">{up.position}</td>
                </tr>
              )}
            </tbody>
          </table>
          <div className="toolbar" style={{ marginTop: 10 }}>
            {mysql ? (
              <>
                <select value={thread} onChange={(e) => setThread(e.target.value)} disabled={blocked}>
                  <option value="">Both threads</option>
                  <option value="io">IO thread only</option>
                  <option value="sql">SQL thread only</option>
                </select>
                <button className="btn" disabled={blocked} title={blockedTip} onClick={() => run({ op: "start", arg: thread, title: "", text: "", action: "Start" })}>
                  Start
                </button>
                <button
                  className="btn danger"
                  disabled={blocked}
                  title={blockedTip}
                  onClick={() =>
                    setPending({
                      op: "stop",
                      arg: thread,
                      title: `Stop ${threadLabel}?`,
                      text: "The replica stops following its source until you start it again. It falls behind meanwhile, but nothing is lost.",
                      action: "Stop",
                      danger: true,
                    })
                  }
                >
                  Stop
                </button>
              </>
            ) : up.paused ? (
              <button className="btn" disabled={blocked} title={blockedTip} onClick={() => run({ op: "resume", arg: "", title: "", text: "", action: "Resume" })}>
                Resume replay
              </button>
            ) : (
              <button
                className="btn"
                disabled={blocked}
                title={blockedTip}
                onClick={() =>
                  setPending({
                    op: "pause",
                    arg: "",
                    title: "Pause WAL replay?",
                    text: "The standby keeps receiving changes but stops applying them, so reads on it go stale until you resume. Useful before inspecting data after a mistake.",
                    action: "Pause",
                  })
                }
              >
                Pause replay
              </button>
            )}
          </div>
        </div>
      )}

      {info && info.downstream.length > 0 && (
        <div className="db-card">
          <h4>Replicas of this server</h4>
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Host</th>
                  <th>State</th>
                  {!mysql && <th>Mode</th>}
                  {!mysql && <th>Behind</th>}
                  {!mysql && <th>Bytes behind</th>}
                </tr>
              </thead>
              <tbody>
                {info.downstream.map((d, i) => (
                  <tr key={i}>
                    <td>{d.name}</td>
                    <td className="mono small">{d.host}</td>
                    <td className="small">{d.state}</td>
                    {!mysql && <td className="small">{d.sync}</td>}
                    {!mysql && <td>{lag(d.lagSecs)}</td>}
                    {!mysql && <td>{d.lagBytes == null ? "" : fmtBytes(d.lagBytes)}</td>}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {info && info.slots.length > 0 && (
        <div className="db-card">
          <h4>Replication slots</h4>
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Slot</th>
                  <th>Type</th>
                  <th>In use</th>
                  <th>WAL held back</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {info.slots.map((s) => (
                  <tr key={s.name}>
                    <td className="mono">{s.name}</td>
                    <td className="small">{s.kind}</td>
                    <td>{s.active ? "yes" : "no"}</td>
                    <td>{fmtBytes(s.retainedBytes)}</td>
                    <td className="actions">
                      {!s.active && (
                        <button
                          className="btn sm danger"
                          disabled={blocked}
                          title={blockedTip}
                          onClick={() =>
                            setPending({
                              op: "drop_slot",
                              arg: s.name,
                              title: `Drop slot ${s.name}?`,
                              text: "Anything that still needs this slot (a standby or subscriber that is offline) will not be able to catch up and will have to be rebuilt.",
                              action: "Drop slot",
                              danger: true,
                            })
                          }
                        >
                          Drop
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {info && (info.publications.length > 0 || info.subscriptions.length > 0) && (
        <div className="db-card">
          <h4>Logical replication</h4>
          {info.publications.length > 0 && <p className="small">Publications: <span className="mono">{info.publications.join(", ")}</span></p>}
          {info.subscriptions.length > 0 && <p className="small">Subscriptions: <span className="mono">{info.subscriptions.join(", ")}</span></p>}
        </div>
      )}

      {info && info.config.length > 0 && (
        <div className="db-card">
          <h4>Configuration</h4>
          <table className="table">
            <tbody>
              {info.config.map((c) => (
                <tr key={c.name}>
                  <td className="mono small">{c.name}</td>
                  <td className="mono small">{c.value === "" ? "(empty)" : c.value}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

        </>
      )}

      {view === "activity" && info && <ActivityView info={info} samples={store.samples} events={store.events} log={log} logError={logError} />}

      {pending && <Confirm title={pending.title} text={pending.text} action={pending.action} danger={pending.danger} onYes={() => run(pending)} onClose={() => setPending(null)} />}
    </div>
  );
}

// ---------------------------------------------------------------- activity

const bytesOrCount = (n: number, unit: DbReplItem["unit"]) => (unit === "bytes" ? fmtBytes(n) : unit === "tables" ? `${fmtNum(n)}` : fmtNum(n));

function Progress({ item }: { item: DbReplItem }) {
  const known = item.done != null && item.total != null && item.total > 0;
  return (
    <div style={{ marginBottom: 12 }}>
      <div className="small">
        <b>{item.label}</b>
        {item.detail && <span className="muted"> · {item.detail}</span>}
      </div>
      {known && (
        <div className="repl-prog">
          <progress className="repl-bar" value={Math.min(item.done!, item.total!)} max={item.total!} />
          <span className="muted small">
            {bytesOrCount(item.done!, item.unit)} of {bytesOrCount(item.total!, item.unit)}
            {item.unit === "tables" ? " tables" : ""}
          </span>
        </div>
      )}
    </div>
  );
}

function Chart({ samples, pick, title, fmt }: { samples: ReplSample[]; pick: "lag" | "backlog"; title: string; fmt: (n: number) => string }) {
  const W = 420;
  const H = 60;
  const c = chartPath(samples, pick, W, H);
  const last = [...samples].reverse().find((s) => s[pick] != null);
  return (
    <div style={{ flex: "1 1 260px", minWidth: 240 }}>
      <div className="small">
        <b>{title}</b>
        <span className="muted"> · {last ? `now ${fmt(last[pick]!)}` : "no data"}{c.points ? `, highest ${fmt(c.max)}` : ""}</span>
      </div>
      <svg viewBox={`0 0 ${W} ${H}`} className="repl-chart" preserveAspectRatio="none" role="img" aria-label={title}>
        <line x1="0" y1={H} x2={W} y2={H} stroke="currentColor" opacity="0.2" />
        {c.d && <path d={c.d} fill="none" stroke="var(--accent)" strokeWidth="1.8" vectorEffect="non-scaling-stroke" />}
      </svg>
    </div>
  );
}

const clock = (t: number) => new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
const levelPill = (l: ReplEvent["level"] | "info" | "warn" | "error") => (l === "error" ? "bad" : l === "warn" ? "warn" : l === "ok" ? "ok" : "");

interface ActivityProps {
  info: DbReplication;
  samples: ReplSample[];
  events: ReplEvent[];
  log: DbReplLog | null;
  logError: string;
}

function ActivityView({ info, samples, events, log, logError }: ActivityProps) {
  const items = info.activity.items;
  const first = samples[0];
  const mins = first ? Math.max(1, Math.round((samples[samples.length - 1].t - first.t) / 60000)) : 0;
  const recent = [...events].reverse().slice(0, 60);
  const lines = log ? [...log.lines].reverse() : [];
  return (
    <>
      <div className="db-card">
        <h4>Right now</h4>
        {items.length === 0 ? <p className="muted small">{info.configured ? "Nothing in progress. The server is idle as far as replication goes." : "Replication is not set up on this server."}</p> : items.map((i, k) => <Progress key={k} item={i} />)}
      </div>

      <div className="db-card">
        <h4>History</h4>
        <div style={{ display: "flex", gap: 24, flexWrap: "wrap" }}>
          <Chart samples={samples} pick="lag" title="Behind (seconds)" fmt={(n) => `${fmtNum(n)} s`} />
          <Chart samples={samples} pick="backlog" title="Waiting to be applied" fmt={fmtBytes} />
        </div>
        <p className="muted small" style={{ marginTop: 8 }}>
          Recorded only while this tab is open{mins ? ` (about ${mins} min so far)` : ""}. Gaps in the line are times it was closed.
        </p>
      </div>

      <div className="db-card">
        <h4>Seen by EdgePane</h4>
        {recent.length === 0 ? (
          <p className="muted small">Nothing yet.</p>
        ) : (
          <table className="table">
            <tbody>
              {recent.map((e, i) => (
                <tr key={i}>
                  <td className="muted small" style={{ whiteSpace: "nowrap" }}>
                    {clock(e.t)}
                  </td>
                  <td>
                    <span className={`pill ${levelPill(e.level)}`}>{e.level === "ok" ? "ok" : e.level}</span>
                  </td>
                  <td className="small">{e.text}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <p className="muted small" style={{ marginTop: 8 }}>
          Changes noticed between looks while this tab was open.
        </p>
      </div>

      <div className="db-card">
        <h4>From the server log</h4>
        {logError && <div className="error-box pre">{logError}</div>}
        {!log && !logError && <p className="muted small">Reading the log…</p>}
        {log && lines.length === 0 && <p className="muted small">{log.note}</p>}
        {lines.length > 0 && (
          <div className="table-wrap" style={{ maxHeight: 320, overflow: "auto" }}>
            <table className="table">
              <tbody>
                {lines.map((l, i) => (
                  <tr key={i}>
                    <td className="muted small mono" style={{ whiteSpace: "nowrap" }}>
                      {l.time.replace("T", " ")}
                    </td>
                    <td>
                      <span className={`pill ${levelPill(l.level)}`}>{l.level}</span>
                    </td>
                    <td className="small mono">{l.text}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        <p className="muted small" style={{ marginTop: 8 }}>
          Replication lines from the database's own log, with the server's clock. Reading it needs root or passwordless sudo.
        </p>
      </div>
    </>
  );
}
