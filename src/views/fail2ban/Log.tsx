import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../../api.ts";
import { UiIcon } from "../../components/Icons.tsx";
import type { F2bEvent } from "../../types/security.ts";

const KIND: Record<F2bEvent["kind"], { text: string; tone: string }> = {
  ban: { text: "Banned", tone: "bad" },
  restore: { text: "Banned again", tone: "bad" },
  unban: { text: "Unbanned", tone: "ok" },
  found: { text: "Failed attempt", tone: "warn" },
};

export interface LogProps {
  serverId: string;
  active: boolean;
  /** addresses that are banned right now */
  bannedNow: Set<string>;
}

/** What Fail2ban has been doing: bans, unbans and (optionally) every failed attempt it noticed. */
export function Log({ serverId, active, bannedNow }: LogProps) {
  const [events, setEvents] = useState<F2bEvent[] | null>(null);
  const [error, setError] = useState("");
  const [all, setAll] = useState(false);
  const [q, setQ] = useState("");

  const load = useCallback(async () => {
    try {
      setEvents(await api.f2bLog(serverId));
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [serverId]);

  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const shown = useMemo(() => (events || []).filter((e) => (all || e.kind !== "found") && (!q || `${e.ip} ${e.jail}`.toLowerCase().includes(q.toLowerCase()))), [events, all, q]);
  const bans = (events || []).filter((e) => e.kind === "ban").length;
  const ips = new Set((events || []).filter((e) => e.kind === "ban").map((e) => e.ip)).size;

  return (
    <>
      <div className="fw-defaults">
        <div className="seg">
          <button className={!all ? "on" : ""} onClick={() => setAll(false)}>
            Bans and unbans
          </button>
          <button className={all ? "on" : ""} onClick={() => setAll(true)}>
            Everything
          </button>
        </div>
        <input className="search" placeholder="Filter by address or jail…" value={q} onChange={(e) => setQ(e.target.value)} />
        <span className="muted small grow">{events ? `${bans} ban${bans === 1 ? "" : "s"} from ${ips} address${ips === 1 ? "" : "es"} in the recent log` : ""}</span>
        <button className="btn" onClick={load} title="Reload the log">
          <UiIcon name="refresh" size={14} />
        </button>
      </div>
      {error && <div className="error-box pre">{error}</div>}
      {!events && !error && <div className="empty-state">Reading the Fail2ban log…</div>}
      {events && (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>When</th>
                <th>What</th>
                <th>Address</th>
                <th>Jail</th>
              </tr>
            </thead>
            <tbody>
              {shown.map((e, i) => (
                <tr key={`${e.time}${e.kind}${e.ip}${i}`}>
                  <td className="mono muted">{e.time}</td>
                  <td>
                    <span className={`pill ${KIND[e.kind].tone}`}>{KIND[e.kind].text}</span>
                  </td>
                  <td className="mono">
                    {e.ip}
                    {bannedNow.has(e.ip) && e.kind !== "found" && <span className="pill bad" style={{ marginLeft: 8 }}>banned now</span>}
                  </td>
                  <td className="muted">{e.jail}</td>
                </tr>
              ))}
              {shown.length === 0 && (
                <tr>
                  <td colSpan={4} className="empty">
                    {events.length ? "Nothing matches." : "Nothing in the log yet."}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}
