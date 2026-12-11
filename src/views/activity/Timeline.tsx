import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText, listen } from "../../api.ts";
import { useToast } from "../../components/Toast.tsx";
import Modal from "../../components/Modal.tsx";
import { CATS, SOURCES, catColor, catLabel } from "../../activity.ts";
import { bytes, clock, dateTime, dayLabel } from "../../lib/format.ts";
import type { AuditEntry, AuditQuery, Session, Snap } from "../../types/core.ts";
import { now, liveText, snapTitle, DiffView } from "./shared.tsx";
import type { ActivityProps } from "./shared.tsx";

const RANGES: [string, number][] = [["1 hour", 3600], ["24 hours", 86400], ["7 days", 604800], ["30 days", 2592000], ["All", 0]];

interface ReviewModalProps {
  session: Session;
  elevated: boolean;
  snap: Snap;
  snaps: Snap[];
  onClose: () => void;
  onRestored: () => void;
}

interface ReviewState {
  loading?: boolean;
  error?: string;
  before?: string;
  after?: string;
  live?: boolean;
}

function ReviewModal({ session, elevated, snap, snaps, onClose, onRestored }: ReviewModalProps) {
  const toast = useToast();
  const [state, setState] = useState<ReviewState>({ loading: true });
  const [confirm, setConfirm] = useState(false);

  useEffect(() => {
    (async () => {
      try {
        const before = await api.snapRead(session.key, snap.id);
        // The edit's result is the next saved version of this file, or the file as it is now.
        const next = snaps.filter((s) => s.kind === snap.kind && s.path === snap.path && s.ts > snap.ts).sort((x, y) => x.ts - y.ts)[0];
        const after = next ? await api.snapRead(session.key, next.id) : await liveText(session.id, snap, elevated);
        setState({ before, after, live: !next });
      } catch (e) {
        setState({ error: errText(e) });
      }
    })();
  }, [session, elevated, snap, snaps]);

  const restore = async () => {
    try {
      await api.snapRestore(session.id, snap.id);
      toast("Restored the earlier version");
      onRestored();
      onClose();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  return (
    <Modal
      wide
      title={`Change to ${snapTitle(snap)}`}
      onClose={onClose}
      footer={
        <>
          <span className="muted small grow">Earlier version saved {dateTime(snap.ts)} · {bytes(snap.bytes)}</span>
          {confirm ? (
            <>
              <span className="small">Put the earlier version back?</span>
              <button className="btn" onClick={() => setConfirm(false)}>
                No
              </button>
              <button className="btn danger-fill" onClick={restore}>
                Restore
              </button>
            </>
          ) : (
            <button className="btn" disabled={!state.before} onClick={() => setConfirm(true)}>
              Restore earlier version
            </button>
          )}
        </>
      }
    >
      {state.loading && <div className="empty-note">Loading…</div>}
      {state.error && <div className="error-box">{state.error}</div>}
      {state.before != null && state.after != null && (
        <>
          <p className="muted small" style={{ margin: "0 0 6px" }}>
            Showing what the edit changed{state.live ? ", compared with the file as it is now" : ""}.
          </p>
          <DiffView a={state.before} b={state.after} />
        </>
      )}
    </Modal>
  );
}

export function Timeline({ session, active, elevated }: ActivityProps) {
  const toast = useToast();
  const [range, setRange] = useState(86400);
  const [scope, setScope] = useState<"this" | "all">("this");
  const [category, setCategory] = useState("");
  const [source, setSource] = useState("");
  const [text, setText] = useState("");
  const [limit, setLimit] = useState(400);
  const [rows, setRows] = useState<AuditEntry[]>([]);
  const [snaps, setSnaps] = useState<Snap[]>([]);
  const [open, setOpen] = useState<Snap | null>(null);
  const [err, setErr] = useState("");

  const query = useMemo<AuditQuery>(
    () => ({ server: scope === "this" ? session.key : "", since: range ? now() - range : null, category, source, text, limit }),
    [scope, session.key, range, category, source, text, limit]
  );

  const load = useCallback(async () => {
    try {
      const [r, s] = await Promise.all([api.auditQuery(query), api.snapList(session.key, null)]);
      setRows(r);
      setSnaps(s);
      setErr("");
    } catch (e) {
      setErr(errText(e));
    }
  }, [query, session.key]);

  useEffect(() => {
    if (!active) return;
    const t = setTimeout(load, text ? 250 : 0);
    const i = setInterval(load, 15000);
    const activity = listen("agent-activity", () => void load());
    return () => {
      clearTimeout(t);
      clearInterval(i);
      void activity.then((off) => off()).catch(() => {});
    };
  }, [active, load, text]);

  const exportAs = async (fmt: "csv" | "jsonl") => {
    try {
      toast(`Saved to ${await api.auditExport(query, fmt)}`);
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const snapFor = (r: AuditEntry): Snap | null | undefined => (r.ok ? snaps.find((s) => s.path === r.target && Math.abs(s.ts - r.ts) <= 20) : null);

  const days = useMemo(() => {
    const days: { label: string; items: { latest: AuditEntry; history: AuditEntry[] }[] }[] = [];
    const requests = new Map<string, AuditEntry[]>();
    for (const row of rows) {
      const history = row.requestId ? requests.get(row.requestId) : undefined;
      if (history) {
        history.push(row);
        continue;
      }
      const label = dayLabel(row.ts);
      if (days.at(-1)?.label !== label) days.push({ label, items: [] });
      const events = [row];
      days.at(-1)?.items.push({ latest: row, history: events });
      if (row.requestId) requests.set(row.requestId, events);
    }
    return days;
  }, [rows]);

  return (
    <>
      <div className="tabs-bar">
        <div className="seg">
          {RANGES.map(([l, s]) => (
            <button key={l} className={range === s ? "on" : ""} onClick={() => setRange(s)}>
              {l}
            </button>
          ))}
        </div>
        <select value={scope} onChange={(e) => setScope(e.target.value === "all" ? "all" : "this")}>
          <option value="this">This server</option>
          <option value="all">All servers</option>
        </select>
        <select value={category} onChange={(e) => setCategory(e.target.value)}>
          <option value="">Everything</option>
          {Object.entries(CATS).map(([k, [l]]) => (
            <option key={k} value={k}>
              {l}
            </option>
          ))}
        </select>
        <select value={source} onChange={(e) => setSource(e.target.value)}>
          <option value="">Anyone</option>
          {Object.entries(SOURCES).map(([k, l]) => (
            <option key={k} value={k}>
              {l}
            </option>
          ))}
        </select>
        <input className="search" placeholder="Search…" value={text} onChange={(e) => setText(e.target.value)} />
        <span className="grow" />
        <button className="btn sm" onClick={() => exportAs("csv")}>
          Export CSV
        </button>
        <button className="btn sm" onClick={() => exportAs("jsonl")}>
          Export JSON
        </button>
      </div>
      <div className="obs-scroll">
        {err && <div className="error-box">{err}</div>}
        {!err && rows.length === 0 && <div className="empty-note">Nothing recorded for this filter yet. Actions you take in EdgePane show up here.</div>}
        {days.map((d) => (
          <div key={d.label}>
            <div className="tl-day">{d.label}</div>
            {d.items.map(({ latest: r, history }, i) => {
              const snap = snapFor(r);
              return (
                <div key={r.requestId ?? `${r.ts}-${i}`} className="tl-row">
                  <span className="tl-time">{clock(r.ts)}</span>
                  <i className="tl-dot" style={{ background: catColor(r.category) }} title={catLabel(r.category)} />
                  <div className="tl-main">
                    <b>{r.action}</b>
                    {r.target && r.target !== r.action && <span className="muted"> · {r.target}</span>}
                    <div className="tl-sub">
                      {scope === "all" && <>{r.label} · </>}
                      {r.detail}
                    </div>
                    {r.requestId && (
                      <details className="tl-sub">
                        <summary>{r.client || "AI agent"} · Request details</summary>
                        <ul>
                          {[...history].reverse().map((event, index) => (
                            <li key={index}>{clock(event.ts)} · {event.action}{event.detail && ` · ${event.detail}`}</li>
                          ))}
                        </ul>
                        <span>Request ID {r.requestId}</span>
                      </details>
                    )}
                  </div>
                  <div className="tl-tags">
                    {!r.ok && !r.requestId && <span className="tag bad">failed</span>}
                    {r.source !== "ui" && <span className={`tag ${r.source}`}>{SOURCES[r.source] || r.source}</span>}
                    {snap && (
                      <button className="btn sm" onClick={() => setOpen(snap)}>
                        Review change
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        ))}
        {rows.length >= limit && (
          <button className="btn full" style={{ marginTop: 12 }} onClick={() => setLimit(limit * 4)}>
            Show more
          </button>
        )}
      </div>
      {open && <ReviewModal session={session} elevated={elevated} snap={open} snaps={snaps} onClose={() => setOpen(null)} onRestored={load} />}
    </>
  );
}
