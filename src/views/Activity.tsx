import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import type { ReviewedChange } from "../activity.ts";
import { CATS, SOURCES, catColor, catLabel, describe, review, sectionLabel, summarizePackages } from "../activity.ts";
import { diffLines, diffStats, withContext } from "../lib/diff.ts";
import { ago, bytes, clock, dateTime, dayLabel } from "../lib/format.ts";
import type { AuditEntry, AuditQuery, Session, Snap } from "../types/core.ts";
import type { FpInfo } from "../types/security.ts";

export interface ActivityProps {
  session: Session;
  active: boolean;
  elevated: boolean;
}

type ChangeData = Awaited<ReturnType<typeof api.changes>> & { items: ReviewedChange[] };

const RANGES: [string, number][] = [["1 hour", 3600], ["24 hours", 86400], ["7 days", 604800], ["30 days", 2592000], ["All", 0]];
const now = () => Math.floor(Date.now() / 1000);

/** What a snapshot's file looks like on the server right now. */
const liveText = (id: string, snap: Snap, elevated: boolean): Promise<string> =>
  snap.kind === "cron" ? api.cronRead(id, snap.path) : snap.kind === "keys" ? api.sshKeysRead(id, snap.path) : api.readText(id, snap.path, elevated);

const snapTitle = (s: Snap): string => (s.kind === "cron" ? `Crontab (${s.path})` : s.kind === "keys" ? `SSH keys of ${s.path}` : s.path);

function DiffView({ a, b }: { a: string; b: string }) {
  const d = useMemo(() => diffLines(a, b), [a, b]);
  const { added, removed } = useMemo(() => diffStats(d), [d]);
  const rows = useMemo(() => withContext(d, 3), [d]);
  if (!added && !removed) return <div className="empty-note">These versions are identical.</div>;
  return (
    <>
      <div className="muted small">
        <span style={{ color: "var(--ok)" }}>+{added}</span> &nbsp; <span style={{ color: "var(--bad)" }}>−{removed}</span> lines
      </div>
      <div className="diff">
        {rows.map((l, i) =>
          l.t === "…" ? (
            <div key={i} className="gap">
              <b />
              {l.n} unchanged line{l.n === 1 ? "" : "s"}
            </div>
          ) : (
            <div key={i} className={l.t === "+" ? "add" : l.t === "-" ? "del" : ""}>
              <b>{l.t === " " ? "" : l.t}</b>
              <span>{l.s || " "}</span>
            </div>
          )
        )}
      </div>
    </>
  );
}

// ------------------------------------------------------------------ timeline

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

function Timeline({ session, active, elevated }: ActivityProps) {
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
    return () => (clearTimeout(t), clearInterval(i));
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
    const out: { label: string; items: AuditEntry[] }[] = [];
    for (const r of rows) {
      const label = dayLabel(r.ts);
      if (out[out.length - 1]?.label !== label) out.push({ label, items: [] });
      out[out.length - 1].items.push(r);
    }
    return out;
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
            {d.items.map((r, i) => {
              const snap = snapFor(r);
              return (
                <div key={`${r.ts}-${i}`} className="tl-row">
                  <span className="tl-time">{clock(r.ts)}</span>
                  <i className="tl-dot" style={{ background: catColor(r.category) }} title={catLabel(r.category)} />
                  <div className="tl-main">
                    <b>{r.action}</b>
                    {r.target && r.target !== r.action && <span className="muted"> · {r.target}</span>}
                    <div className="tl-sub">
                      {scope === "all" && <>{r.label} · </>}
                      {r.detail}
                    </div>
                  </div>
                  <div className="tl-tags">
                    {!r.ok && <span className="tag bad">failed</span>}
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

// ------------------------------------------------------------------- changes

const SINCE: [string, number][] = [["1 hour", 3600], ["6 hours", 21600], ["24 hours", 86400], ["7 days", 604800], ["Saved baseline", -1]];

function Changes({ session, active }: Omit<ActivityProps, "elevated">) {
  const toast = useToast();
  const [since, setSince] = useState(3600);
  const [data, setData] = useState<ChangeData | null>(null);
  const [info, setInfo] = useState<FpInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [only, setOnly] = useState(true);
  const [openPk, setOpenPk] = useState(false);
  const [err, setErr] = useState("");

  const run = useCallback(async () => {
    setBusy(true);
    try {
      const baseline = since === -1;
      const r = await api.changes(session.id, baseline ? null : now() - since, baseline);
      const audits = r.hasHistory ? await api.auditQuery({ server: session.key, since: r.from - 60, limit: 2000 }) : [];
      setData({ ...r, items: summarizePackages(review(r.changes, audits)) });
      setInfo(await api.fpInfo(session.key));
      setErr("");
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  }, [session.id, session.key, since]);

  useEffect(() => {
    if (active) run();
  }, [active, run]);

  const saveBaseline = async () => {
    try {
      await api.baselineSet(session.id);
      toast("Baseline saved. Future comparisons can start from this moment.");
      run();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const shown = (data?.items || []).filter((c) => !only || c.severity === "high" || (c.severity === "normal" && !c.via.length) || c.change === "summary");
  const outside = (data?.items || []).filter((c) => c.change !== "summary" && !c.via.length && c.severity !== "low").length;

  return (
    <>
      <div className="tabs-bar">
        <span className="muted small">Compare with</span>
        <div className="seg">
          {SINCE.map(([l, s]) => (
            <button key={l} className={since === s ? "on" : ""} onClick={() => setSince(s)}>
              {l}
            </button>
          ))}
        </div>
        <label className="switch-row small">
          <input type="checkbox" checked={only} onChange={(e) => setOnly(e.target.checked)} /> Hide routine changes
        </label>
        <span className="grow" />
        <button className="btn sm" onClick={saveBaseline}>
          Save baseline now
        </button>
        <button className="btn sm" disabled={busy} onClick={run}>
          {busy ? "Checking…" : "Check again"}
        </button>
      </div>
      <div className="obs-scroll">
        {err && <div className="error-box">{err}</div>}
        {data && !data.hasHistory && (
          <div className="warn-box">
            {since === -1 ? "No baseline saved yet. Save one when the server is in a state you trust." : "Not enough history yet. The server state is recorded every 30 minutes while you are connected, so check back soon."}
          </div>
        )}
        {data?.hasHistory && (
          <p className="muted small" style={{ marginTop: 0 }}>
            Compared with {dateTime(data.from)} {data.approx && "(the oldest record we have)"} · {data.changes.length} change{data.changes.length === 1 ? "" : "s"}
            {outside > 0 && (
              <>
                {" "}
                · <b style={{ color: "var(--bad)" }}>{outside} not made through EdgePane</b>
              </>
            )}
            {info?.baseline && since !== -1 && <> · baseline from {ago(info.baseline)}</>}
          </p>
        )}
        {data?.truncated && <div className="warn-box">Showing the first 3000 changes.</div>}
        {data?.hasHistory && shown.length === 0 && <div className="empty-note">Nothing noteworthy changed.</div>}
        {shown.length > 0 && (
          <div className="panel">
            {shown.map((c, i) =>
              c.change === "summary" ? (
                <div key={i}>
                  <div className="chg" style={{ cursor: "pointer" }} onClick={() => setOpenPk((v) => !v)}>
                    <i className="sev" />
                    <div>
                      Packages: {c.key}
                      <small>{openPk ? "Click to hide" : "Click to show"}</small>
                    </div>
                    <span className="tag">{c.via.length ? "you" : "routine"}</span>
                  </div>
                  {openPk &&
                    (c.items ?? []).map((p, k) => (
                      <div key={k} className="chg" style={{ paddingLeft: 30 }}>
                        <i className="sev" />
                        <div>{describe(p)}</div>
                        <span />
                      </div>
                    ))}
                </div>
              ) : (
                <div key={i} className="chg">
                  <i className={`sev ${c.severity}`} />
                  <div>
                    {describe(c)}
                    <small>
                      {sectionLabel(c.section)} ·{" "}
                      {c.via.length ? `Done in EdgePane: ${c.via[0].action} (${ago(c.via[0].ts)})` : "Not made through EdgePane"}
                    </small>
                  </div>
                  <span className={`tag ${c.via.length ? "ok" : c.severity === "high" ? "bad" : ""}`}>{c.via.length ? "you" : "outside"}</span>
                </div>
              )
            )}
          </div>
        )}
        <p className="muted small" style={{ marginTop: 12 }}>
          “Outside” means no matching action was recorded here. It could be a change made in a terminal, by another admin, by an update job or by a program on the server.
        </p>
      </div>
    </>
  );
}

// ------------------------------------------------------------------ versions

interface VersionView {
  loading?: boolean;
  error?: string;
  then?: string;
  now?: string;
}

function Versions({ session, active, elevated }: ActivityProps) {
  const toast = useToast();
  const [snaps, setSnaps] = useState<Snap[]>([]);
  const [sel, setSel] = useState<Snap | null>(null);
  const [view, setView] = useState<VersionView>({});
  const [confirm, setConfirm] = useState(false);

  const load = useCallback(() => api.snapList(session.key, null).then(setSnaps).catch((e) => toast(errText(e), "error")), [session.key, toast]);
  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const groups = useMemo(() => {
    const m = new Map<string, { title: string; items: Snap[] }>();
    for (const s of snaps) {
      const k = `${s.kind}:${s.path}`;
      let g = m.get(k);
      if (!g) {
        g = { title: snapTitle(s), items: [] };
        m.set(k, g);
      }
      g.items.push(s);
    }
    return [...m.values()];
  }, [snaps]);

  useEffect(() => {
    if (!sel) return;
    setView({ loading: true });
    (async () => {
      try {
        const [then, now_] = await Promise.all([api.snapRead(session.key, sel.id), liveText(session.id, sel, elevated)]);
        setView({ then, now: now_ });
      } catch (e) {
        setView({ error: errText(e) });
      }
    })();
  }, [sel, session, elevated]);

  const restore = async () => {
    if (!sel) return;
    try {
      await api.snapRestore(session.id, sel.id);
      toast("Version restored");
      setConfirm(false);
      load();
      setSel({ ...sel });
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  return (
    <div className="split">
      <div className="split-side">
        {groups.length === 0 && <div className="empty-note" style={{ padding: 14 }}>Edited files are saved here automatically, so you can compare and go back.</div>}
        {groups.map((g) => (
          <div key={g.title}>
            <div className="vfile">{g.title}</div>
            {g.items.map((s) => (
              <button key={s.id} className={`vrow ${sel?.id === s.id ? "on" : ""}`} onClick={() => setSel(s)}>
                {dateTime(s.ts)}
                <small>{s.reason}</small>
              </button>
            ))}
          </div>
        ))}
      </div>
      <div className="split-main">
        {!sel && <div className="empty-note">Pick a version on the left to see how it differs from the file today.</div>}
        {sel && (
          <>
            <div style={{ display: "flex", gap: 10, alignItems: "center" }}>
              <div className="grow">
                <b>{snapTitle(sel)}</b>
                <div className="muted small">
                  Version from {dateTime(sel.ts)} · {bytes(sel.bytes)} · compared with the file as it is now
                </div>
              </div>
              {confirm ? (
                <>
                  <span className="small">Replace the current file?</span>
                  <button className="btn" onClick={() => setConfirm(false)}>
                    No
                  </button>
                  <button className="btn danger-fill" onClick={restore}>
                    Restore
                  </button>
                </>
              ) : (
                <button className="btn" disabled={view.then == null} onClick={() => setConfirm(true)}>
                  Restore this version
                </button>
              )}
            </div>
            {view.loading && <div className="empty-note">Loading…</div>}
            {view.error && <div className="error-box">{view.error}</div>}
            {view.then != null && view.now != null && <DiffView a={view.then} b={view.now} />}
            <p className="muted small" style={{ margin: 0 }}>
              Restoring first saves the current file as a new version, so you can undo it.
            </p>
          </>
        )}
      </div>
    </div>
  );
}

type Tab = "timeline" | "changes" | "versions";
const TABS: [Tab, string][] = [["timeline", "Activity"], ["changes", "Detected changes"], ["versions", "File versions"]];

export default function Activity({ session, active, elevated }: ActivityProps) {
  const [tab, setTab] = useState<Tab>("timeline");
  return (
    <div className="obs">
      <div className="tabs-bar" style={{ paddingBlock: 8 }}>
        <div className="seg">
          {TABS.map(([k, l]) => (
            <button key={k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
              {l}
            </button>
          ))}
        </div>
      </div>
      {/* Tabs stay mounted so switching back is instant and keeps their filters. */}
      <div className="obs" style={{ display: tab === "timeline" ? "flex" : "none" }}>
        <Timeline session={session} active={active && tab === "timeline"} elevated={elevated} />
      </div>
      <div className="obs" style={{ display: tab === "changes" ? "flex" : "none" }}>
        <Changes session={session} active={active && tab === "changes"} />
      </div>
      <div className="obs" style={{ display: tab === "versions" ? "flex" : "none" }}>
        <Versions session={session} active={active && tab === "versions"} elevated={elevated} />
      </div>
    </div>
  );
}
