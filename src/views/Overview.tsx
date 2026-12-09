import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import Chart from "../components/Chart.tsx";
import type { ChartRow } from "../components/Chart.tsx";
import { useAlerts } from "../useAlerts.ts";
import { bytes, duration, pctClass, rate } from "../lib/format.ts";
import { describe, review } from "../activity.ts";
import type { ReviewedChange } from "../activity.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { Overview as OverviewData } from "../types/security.ts";
import AlertRulesDialog from "./AlertRules.tsx";

/** The "changed in the last hour" card: detected changes already attributed to in-app actions. */
interface RecentChanges {
  hasHistory: boolean;
  items: ReviewedChange[];
}

const RANGES: [string, number][] = [["1h", 3600], ["6h", 21600], ["24h", 86400], ["7d", 604800]];
const CPU = [{ key: "cpu", color: "var(--m-user)", label: "CPU" }];
const MEM = [{ key: "mem", color: "var(--m-nice)", label: "Memory" }, { key: "swap", color: "var(--m-cache)", label: "Swap" }];
const DISK = [{ key: "disk", color: "var(--m-virt)", label: "Disk" }];
const NET = [{ key: "rx", color: "var(--m-user)", label: "In" }, { key: "tx", color: "var(--m-sys)", label: "Out" }];
const LOAD = [{ key: "load", color: "var(--m-cache)", label: "Load" }];

const lastOf = (rows: ChartRow[], k: "cpu" | "rx" | "tx"): number | null => {
  for (let i = rows.length - 1; i >= 0; i--) {
    const v = rows[i][k];
    if (typeof v === "number") return v;
  }
  return null;
};

function Meter({ pct }: { pct: number }) {
  return (
    <div className={`meter ${pctClass(pct)}`}>
      <i style={{ width: `${Math.min(100, pct)}%` }} />
    </div>
  );
}

export default function Overview({ session, active, openApp }: AppViewProps) {
  const id = session.id;
  const alerts = useAlerts(id);
  const [ov, setOv] = useState<OverviewData | null>(null);
  const [err, setErr] = useState("");
  const [range, setRange] = useState(3600);
  const [rows, setRows] = useState<ChartRow[]>([]);
  const [recent, setRecent] = useState<RecentChanges | null>(null);
  const [rules, setRules] = useState(false);

  const load = useCallback(async () => {
    try {
      setOv(await api.overview(id));
      setErr("");
    } catch (e) {
      setErr(errText(e));
    }
  }, [id]);

  const loadHistory = useCallback(() => api.historyQuery(session.key, range, 160).then((r) => setRows(r.map((p) => ({ ...p })))).catch(() => {}), [session.key, range]);

  // Health refreshes while the window is visible; history follows the chosen range.
  useEffect(() => {
    if (!active) return;
    load();
    const t = setInterval(load, 30000);
    return () => clearInterval(t);
  }, [active, load]);
  useEffect(() => {
    if (!active) return;
    loadHistory();
    const t = setInterval(loadHistory, 30000);
    return () => clearInterval(t);
  }, [active, loadHistory]);

  // "What changed in the last hour", compared against the saved server state.
  useEffect(() => {
    if (!active || recent) return;
    const since = Math.floor(Date.now() / 1000) - 3600;
    api
      .changes(id, since, false)
      .then(async (r) => {
        const audits = await api.auditQuery({ server: session.key, since: r.from, limit: 300 });
        setRecent({ ...r, items: review(r.changes, audits).filter((c) => c.severity !== "low" || !c.via.length) });
      })
      .catch(() => setRecent({ hasHistory: false, items: [] }));
  }, [active, recent, id, session.key]);

  const cpuNow = lastOf(rows, "cpu");
  const memPct = ov && ov.memTotal ? (ov.memUsed / ov.memTotal) * 100 : null;
  const rootDisk = ov?.disks?.find((d) => d.mount === "/") || ov?.disks?.[0];
  const cpus = ov?.cpus || 1;
  const load1 = ov?.load ? parseFloat(ov.load[0]) : null;
  const attention = useMemo(() => {
    const list: string[] = [];
    if (ov?.reboot) list.push("A restart is needed to finish updates");
    if (ov?.updates && ov.updates > 0) list.push(`${ov.updates} package update${ov.updates === 1 ? "" : "s"} available`);
    if (ov?.sshFailures != null && ov.sshFailures >= 20) list.push(`${ov.sshFailures} failed SSH logins in the last 24 hours`);
    return list;
  }, [ov]);

  return (
    <div className="obs">
      <div className="tabs-bar">
        <b>{ov?.host || session.label}</b>
        <span className="muted small">{ov?.os}</span>
        <span className="grow" />
        <div className="seg">
          {RANGES.map(([l, s]) => (
            <button key={l} className={range === s ? "on" : ""} onClick={() => setRange(s)}>
              {l}
            </button>
          ))}
        </div>
        <button className="btn sm" onClick={() => setRules(true)} title="Alert limits and services to watch for this server">
          Alert rules
        </button>
        <button className="btn sm" onClick={() => (load(), loadHistory())}>
          Refresh
        </button>
      </div>
      {rules && <AlertRulesDialog id={id} label={session.label} onClose={() => setRules(false)} />}
      <div className="obs-scroll">
        {err && <div className="error-box">{err}</div>}

        {(alerts.length > 0 || attention.length > 0) && (
          <div className="alert-strip">
            {alerts.map((a) => (
              <div key={a.id} className={`alert ${a.severity === "crit" ? "crit" : ""}`}>
                <b>{a.severity === "crit" ? "Needs attention" : "Warning"}</b>
                <span className="grow">{a.message}</span>
                {a.kind === "services" && (
                  <button className="btn sm" onClick={() => openApp("services")}>
                    Open Services
                  </button>
                )}
              </div>
            ))}
            {attention.map((t) => (
              <div key={t} className="alert">
                <span className="grow">{t}</span>
                <button className="btn sm" onClick={() => openApp(t.includes("SSH") ? "security" : "updates")}>
                  {t.includes("SSH") ? "Review" : "Open"}
                </button>
              </div>
            ))}
          </div>
        )}

        <div className="cards">
          <div className="card">
            <div className="card-h">
              <h4>CPU</h4>
              <span className="muted small">{cpus} core{cpus === 1 ? "" : "s"}</span>
            </div>
            <div className={`big ${cpuNow != null ? pctClass(cpuNow, 70, 90) : ""}`}>{cpuNow != null ? `${Math.round(cpuNow)}%` : "–"}</div>
            <Chart rows={rows} series={CPU} max={100} fmt={(v) => `${v}%`} />
          </div>

          <div className="card">
            <div className="card-h">
              <h4>Memory</h4>
              <span className="muted small">{ov ? `${bytes(ov.memUsed)} of ${bytes(ov.memTotal)}` : ""}</span>
            </div>
            <div className={`big ${memPct != null ? pctClass(memPct, 80, 92) : ""}`}>{memPct != null ? `${Math.round(memPct)}%` : "–"}</div>
            <Chart rows={rows} series={MEM} max={100} fmt={(v) => `${v}%`} />
          </div>

          <div className="card">
            <div className="card-h">
              <h4>Load</h4>
              <span className="muted small">1 / 5 / 15 min</span>
            </div>
            <div className={`big ${load1 != null ? pctClass((load1 / cpus) * 100, 100, 200) : ""}`}>{load1 != null ? load1.toFixed(2) : "–"}</div>
            <Chart rows={rows} series={LOAD} fmt={(v) => v.toFixed(2)} />
          </div>

          <div className="card">
            <div className="card-h">
              <h4>Network</h4>
              <span className="muted small">all interfaces</span>
            </div>
            <div className="stat-row" style={{ marginBottom: 4 }}>
              <div>
                <small>In</small>
                <b>{rate(lastOf(rows, "rx") ?? 0)}</b>
              </div>
              <div>
                <small>Out</small>
                <b>{rate(lastOf(rows, "tx") ?? 0)}</b>
              </div>
            </div>
            <Chart rows={rows} series={NET} fmt={rate} />
          </div>

          <div className="card">
            <div className="card-h">
              <h4>Storage</h4>
              {rootDisk && <span className="muted small">{bytes(rootDisk.used)} of {bytes(rootDisk.size)} on /</span>}
            </div>
            {(ov?.disks || []).slice(0, 4).map((d) => (
              <div key={d.mount} style={{ marginBottom: 6 }}>
                <div className="stat-row" style={{ justifyContent: "space-between" }}>
                  <span className="mono">{d.mount}</span>
                  <span className="muted small">{d.pct}%</span>
                </div>
                <Meter pct={d.pct} />
              </div>
            ))}
            <Chart rows={rows} series={DISK} max={100} h={60} fmt={(v) => `${v}%`} />
          </div>

          <div className="card">
            <div className="card-h">
              <h4>This server</h4>
            </div>
            <dl className="kv">
              <dt>System</dt>
              <dd title={ov?.os ?? undefined}>{ov?.os || "–"}</dd>
              <dt>Kernel</dt>
              <dd>{ov?.kernel || "–"}</dd>
              <dt>Uptime</dt>
              <dd>{ov?.upsecs != null ? duration(ov.upsecs) : "–"}</dd>
              <dt>Updates</dt>
              <dd>{ov?.updates == null ? "unknown" : ov.updates === 0 ? "up to date" : `${ov.updates} available`}</dd>
              <dt>Open ports</dt>
              <dd>{ov?.ports ?? "–"}</dd>
              <dt>Failed SSH logins (24h)</dt>
              <dd>{ov?.sshFailures ?? "–"}</dd>
            </dl>
          </div>

          <div className="card">
            <div className="card-h">
              <h4>Failed services</h4>
              <button className="btn sm ghost" onClick={() => openApp("services")}>
                Open
              </button>
            </div>
            {ov && ov.failed.length === 0 && <div className="empty-note">Everything that should be running is running.</div>}
            <ul className="list-tight">
              {(ov?.failed || []).map((u) => (
                <li key={u}>
                  <span className="pill bad">failed</span>
                  <span className="x">{u}</span>
                </li>
              ))}
            </ul>
          </div>

          <div className="card">
            <div className="card-h">
              <h4>Changed in the last hour</h4>
              <button className="btn sm ghost" onClick={() => openApp("activity")}>
                Details
              </button>
            </div>
            {!recent && <div className="empty-note">Checking…</div>}
            {recent && !recent.hasHistory && <div className="empty-note">Not enough history yet. The server state is saved every 30 minutes while you are connected.</div>}
            {recent?.hasHistory && recent.items.length === 0 && <div className="empty-note">No changes detected.</div>}
            <ul className="list-tight">
              {(recent?.items || []).slice(0, 6).map((c, i) => (
                <li key={i}>
                  <span className={`tag ${c.severity === "high" && !c.via.length ? "bad" : ""}`}>{c.via.length ? "you" : "outside"}</span>
                  <span className="x" title={describe(c)}>
                    {describe(c)}
                  </span>
                </li>
              ))}
            </ul>
          </div>

          <div className="card wide">
            <div className="card-h">
              <h4>Recent errors</h4>
              <button className="btn sm ghost" onClick={() => openApp("logs")}>
                Open logs
              </button>
            </div>
            {ov && ov.errors.length === 0 && <div className="empty-note">No errors logged in the last 6 hours.</div>}
            <ul className="list-tight">
              {(ov?.errors || []).map((l, i) => (
                <li key={i}>
                  <span className="x mono" title={l}>
                    {l}
                  </span>
                </li>
              ))}
            </ul>
          </div>
        </div>
      </div>
    </div>
  );
}
