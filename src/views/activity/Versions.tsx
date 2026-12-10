import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../../api.ts";
import { useToast } from "../../components/Toast.tsx";
import { bytes, dateTime } from "../../lib/format.ts";
import type { Snap } from "../../types/core.ts";
import { liveText, snapTitle, DiffView } from "./shared.tsx";
import type { ActivityProps } from "./shared.tsx";

interface VersionView {
  loading?: boolean;
  error?: string;
  then?: string;
  now?: string;
}

export function Versions({ session, active, elevated }: ActivityProps) {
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
