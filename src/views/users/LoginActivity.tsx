import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../../api.ts";
import Modal from "../../components/Modal.tsx";
import { useToast } from "../../components/Toast.tsx";
import { validAddr } from "../firewall.ts";
import type { Session } from "../../types/core.ts";
import type { Activity as ActivityData } from "../../types/security.ts";

async function blockAddress(id: string, ip: string) {
  const fw = await api.fwStatus(id);
  if (fw.backend === "none") throw new Error("No firewall is installed. Open the Firewall app to install one.");
  await api.fwAdd(id, fw.backend, fw.zone, { action: "deny", direction: "in", proto: "", port: "", from: ip, comment: "Blocked after failed logins" });
}

export interface LoginActivityProps {
  session: Session;
  active: boolean;
}

export function LoginActivity({ session, active }: LoginActivityProps) {
  const toast = useToast();
  const id = session.id;
  const [data, setData] = useState<ActivityData | null>(null);
  const [error, setError] = useState("");
  const [block, setBlock] = useState<string | null>(null);
  const load = useCallback(async () => {
    try {
      setData(await api.loginActivity(id));
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);
  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const attackers = useMemo(() => {
    const m = new Map<string, { host: string; count: number; users: Set<string>; last: string }>();
    for (const f of data?.failed || []) {
      const e = m.get(f.host) || { host: f.host, count: 0, users: new Set<string>(), last: f.when };
      e.count++;
      e.users.add(f.user);
      m.set(f.host, e);
    }
    return [...m.values()].filter((e) => e.host).sort((a, b) => b.count - a.count).slice(0, 12);
  }, [data]);

  if (!data) return <div className="empty-state">{error || "Reading sign-in history…"}</div>;
  const now = data.recent.filter((r) => r.active);
  return (
    <div className="usr-activity">
      {error && <div className="error-box">{error}</div>}
      <div className="set-group">
        <h4>Signed in now</h4>
        <div className="set-card">
          {now.length === 0 && <div className="set-row muted">No one else is signed in.</div>}
          {now.map((r, i) => (
            <div key={i} className="set-row">
              <div>
                <div className="set-name">
                  <span className="dot ok" /> {r.user}
                </div>
                <div className="set-help">
                  {r.tty}
                  {r.host && ` · from ${r.host}`} · since {r.when}
                </div>
              </div>
            </div>
          ))}
        </div>
      </div>

      <div className="set-group">
        <h4>Failed sign-in attempts</h4>
        <div className="set-card">
          {attackers.length === 0 && <div className="set-row muted">No failed attempts recorded. That is good news, or this server does not keep a record.</div>}
          {attackers.map((a) => (
            <div key={a.host} className="set-row">
              <div>
                <div className="set-name mono">{a.host}</div>
                <div className="set-help">
                  {a.count} attempt{a.count === 1 ? "" : "s"} · tried {[...a.users].slice(0, 4).join(", ")}
                  {a.users.size > 4 && ` and ${a.users.size - 4} more`}
                </div>
              </div>
              <button className="btn sm danger" disabled={!validAddr(a.host)} onClick={() => setBlock(a.host)}>
                Block address…
              </button>
            </div>
          ))}
        </div>
      </div>

      <div className="set-group">
        <h4>Recent sign-ins</h4>
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>User</th>
                <th>From</th>
                <th>Terminal</th>
                <th>When</th>
              </tr>
            </thead>
            <tbody>
              {data.recent.slice(0, 40).map((r, i) => (
                <tr key={i}>
                  <td>
                    <b>{r.user}</b>
                  </td>
                  <td className="mono muted">{r.host || "local"}</td>
                  <td className="muted">{r.tty}</td>
                  <td>
                    {r.when} {r.active && <span className="pill ok">active</span>}
                  </td>
                </tr>
              ))}
              {data.recent.length === 0 && (
                <tr>
                  <td colSpan={4} className="empty">
                    No sign-ins recorded.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>

      {block && (
        <Modal
          title={`Block ${block}?`}
          onClose={() => setBlock(null)}
          footer={
            <>
              <button className="btn" onClick={() => setBlock(null)}>
                Cancel
              </button>
              <button
                className="btn danger-fill"
                onClick={async () => {
                  const ip = block;
                  setBlock(null);
                  try {
                    await blockAddress(id, ip);
                    toast(`Blocked ${ip}. See it in Firewall.`);
                  } catch (e) {
                    toast(errText(e), "error");
                  }
                }}
              >
                Block address
              </button>
            </>
          }
        >
          <p className="muted">Adds a firewall rule that drops all incoming traffic from this address. Make sure it is not your own address, or you will lose access.</p>
        </Modal>
      )}
    </div>
  );
}
