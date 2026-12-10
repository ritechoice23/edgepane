import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../../api.ts";
import { useToast } from "../../components/Toast.tsx";
import type { ReviewedChange } from "../../activity.ts";
import { describe, review, sectionLabel, summarizePackages } from "../../activity.ts";
import { ago, dateTime } from "../../lib/format.ts";
import type { FpInfo } from "../../types/security.ts";
import { now } from "./shared.tsx";
import type { ActivityProps } from "./shared.tsx";

type ChangeData = Awaited<ReturnType<typeof api.changes>> & { items: ReviewedChange[] };

const SINCE: [string, number][] = [["1 hour", 3600], ["6 hours", 21600], ["24 hours", 86400], ["7 days", 604800], ["Saved baseline", -1]];

export function Changes({ session, active }: Omit<ActivityProps, "elevated">) {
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
