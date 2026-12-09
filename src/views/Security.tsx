import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import { exposure, isDbPort, serviceName } from "./firewall.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { Session } from "../types/core.ts";
import type { FwStatus, Listening, LoginReview } from "../types/security.ts";

type ExposureState = "open" | "limited" | "blocked" | "local" | "off";
type SecurityTab = "exposure" | "logins";

const RISKY = new Set(["21", "23", "111", "139", "445", "2049", "2375", "3389", "5900", "6379", "9200", "11211", "27017"]);

const STATE: Record<ExposureState, [string, string]> = {
  open: ["Reachable from anywhere", "open"],
  limited: ["Limited to some addresses", "limited"],
  blocked: ["Blocked by the firewall", "blocked"],
  local: ["This server only", "local"],
  off: ["No firewall: reachable", "off"],
};
const ORDER: Record<ExposureState, number> = { open: 0, off: 0, limited: 1, blocked: 2, local: 3 };

function note(l: Listening, ex: { state: ExposureState }) {
  const reachable = ex.state === "open" || ex.state === "off";
  if (!reachable) return "";
  if (isDbPort(l.port)) return "A database should rarely be reachable from the internet.";
  if (RISKY.has(String(l.port))) return "Rarely meant to be public. Check that you want this open.";
  return "";
}

export interface ExposureProps {
  session: Session;
  active: boolean;
  openApp: AppViewProps["openApp"];
}

function Exposure({ session, active, openApp }: ExposureProps) {
  const [fw, setFw] = useState<FwStatus | null>(null);
  const [err, setErr] = useState("");
  const load = useCallback(() => api.fwStatus(session.id).then((f) => (setFw(f), setErr(""))).catch((e) => setErr(errText(e))), [session.id]);
  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const rows = useMemo(() => {
    if (!fw) return [];
    const seen = new Set<string>();
    return fw.listening
      .map((l) => ({ l, ex: exposure(l, fw) }))
      .filter(({ l }) => {
        const k = `${l.proto}/${l.port}/${l.local}`; // IPv4 and IPv6 listeners are one service
        return seen.has(k) ? false : (seen.add(k), true);
      })
      .sort((a, b) => ORDER[a.ex.state] - ORDER[b.ex.state] || a.l.port - b.l.port);
  }, [fw]);

  const count = (s: ExposureState) => rows.filter((r) => r.ex.state === s).length;
  const reachable = count("open") + count("off");

  return (
    <div className="obs-scroll">
      {err && <div className="error-box">{err}</div>}
      {fw && !fw.active && (
        <div className="warn-box row">
          <span>No firewall is active, so every service that listens on the network can be reached from outside.</span>
          <button className="btn sm" onClick={() => openApp("firewall")}>
            Open Firewall
          </button>
        </div>
      )}
      {fw && (
        <div className="chips">
          <div className={`chip ${reachable ? "bad" : "ok"}`}>
            <b>{reachable}</b> reachable from anywhere
          </div>
          <div className="chip">
            <b>{count("limited")}</b> limited
          </div>
          <div className="chip">
            <b>{count("blocked")}</b> blocked
          </div>
          <div className="chip">
            <b>{count("local")}</b> local only
          </div>
        </div>
      )}
      <div className="table-wrap" style={{ flex: "none" }}>
        <table className="table">
          <thead>
            <tr>
              <th>Port</th>
              <th>Service</th>
              <th>Program</th>
              <th>Who can reach it</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {rows.map(({ l, ex }) => {
              const [label, cls] = STATE[ex.state] || [ex.state, ""];
              return (
                <tr key={`${l.proto}${l.port}${l.local}`}>
                  <td className="mono">
                    {l.port}/{l.proto}
                  </td>
                  <td>{serviceName(l.port, l.proto) || <span className="muted">–</span>}</td>
                  <td className="mono">{l.process || "–"}</td>
                  <td>
                    <span className={`sec-state ${cls}`}>{label}</span>
                    {ex.byDefault && <span className="muted small"> (default policy)</span>}
                  </td>
                  <td className="muted small">{note(l, ex)}</td>
                </tr>
              );
            })}
            {fw && rows.length === 0 && (
              <tr>
                <td colSpan={5} className="muted">
                  Nothing is listening on the network.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}

export interface LoginsProps {
  session: Session;
  active: boolean;
}

function Logins({ session, active }: LoginsProps) {
  const [r, setR] = useState<LoginReview | null>(null);
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const load = useCallback(async () => {
    setBusy(true);
    try {
      setR(await api.loginReview(session.id));
      setErr("");
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  }, [session.id]);
  useEffect(() => {
    if (active && !r) load();
  }, [active, r, load]);

  return (
    <div className="obs-scroll">
      <div className="toolbar">
        <span className="muted small">SSH sign-ins over the last 7 days</span>
        <span className="grow" />
        <button className="btn sm" onClick={load} disabled={busy}>
          {busy ? "Reading…" : "Refresh"}
        </button>
      </div>
      {err && <div className="error-box">{err}</div>}
      {r && (
        <>
          <div className="chips">
            <div className={`chip ${r.failedTotal > 50 ? "bad" : ""}`}>
              <b>{r.failedTotal}</b> failed attempts
            </div>
            <div className="chip">
              <b>{r.failed.length}</b> addresses
            </div>
            <div className={`chip ${r.newSources ? "bad" : "ok"}`}>
              <b>{r.newSources}</b> new sign-in sources
            </div>
          </div>
          {r.firstRun && <p className="muted small">First review: sign-in sources seen so far are now treated as known. New ones will be flagged next time.</p>}

          <h3>Successful sign-ins</h3>
          <div className="table-wrap" style={{ flex: "none", marginBottom: 14 }}>
            <table className="table">
              <thead>
                <tr>
                  <th>When</th>
                  <th>User</th>
                  <th>From</th>
                  <th>Method</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {r.accepted.map((a, i) => (
                  <tr key={i}>
                    <td className="mono">{a.when.replace("T", " ")}</td>
                    <td>{a.user}</td>
                    <td className="mono">{a.ip}</td>
                    <td>{a.method}</td>
                    <td>{a.isNew && <span className="tag warn">new source</span>}</td>
                  </tr>
                ))}
                {r.accepted.length === 0 && (
                  <tr>
                    <td colSpan={5} className="muted">
                      No sign-ins in the logs we can read. If this looks wrong, enable Sudo so the logs can be read.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>

          <h3>Failed attempts</h3>
          <div className="table-wrap" style={{ flex: "none" }}>
            <table className="table">
              <thead>
                <tr>
                  <th>Address</th>
                  <th>Attempts</th>
                  <th>Names tried</th>
                  <th>Last</th>
                </tr>
              </thead>
              <tbody>
                {r.failed.map((f) => (
                  <tr key={f.ip}>
                    <td className="mono">{f.ip}</td>
                    <td>
                      <b>{f.count}</b>
                    </td>
                    <td className="muted">{f.users.join(", ")}</td>
                    <td className="mono">{f.last.replace("T", " ")}</td>
                  </tr>
                ))}
                {r.failed.length === 0 && (
                  <tr>
                    <td colSpan={4} className="muted">
                      No failed attempts.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        </>
      )}
    </div>
  );
}

export interface SecurityProps extends Pick<AppViewProps, "session" | "active" | "openApp"> {}

const TABS: ReadonlyArray<readonly [SecurityTab, string]> = [["exposure", "Exposure"], ["logins", "Sign-ins"]];

export default function Security({ session, active, openApp }: SecurityProps) {
  const [tab, setTab] = useState<SecurityTab>("exposure");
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
      <div className="obs" style={{ display: tab === "exposure" ? "flex" : "none" }}>
        <Exposure session={session} active={active && tab === "exposure"} openApp={openApp} />
      </div>
      <div className="obs" style={{ display: tab === "logins" ? "flex" : "none" }}>
        <Logins session={session} active={active && tab === "logins"} />
      </div>
    </div>
  );
}
