import { useEffect, useState } from "react";
import { api, errText, listen } from "../api.ts";
import { usePendingApprovals } from "../notifications.ts";
import type { PendingInfo } from "../types/core.ts";

export function AgentApproval({ request }: { request: PendingInfo }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function decide(approve: boolean) {
    setBusy(true);
    setError("");
    try {
      await api.agentDecide(request.id, approve);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="agent-approval-card" aria-label="Agent approval request">
      <strong>{request.summary}</strong>
      <span className="muted small">
        {request.client || "AI agent"} · {request.server} · Expires at {new Date(request.expiresAt * 1000).toLocaleTimeString()}
      </span>
      {request.detail && <pre tabIndex={0}>{request.detail}</pre>}
      {error && <span role="alert" className="error-box">{error}</span>}
      <div className="agent-approval-actions">
        <button className="btn sm" disabled={busy} onClick={() => void decide(false)}>Decline</button>
        <button className="btn primary sm" disabled={busy} onClick={() => void decide(true)}>Approve once</button>
      </div>
    </section>
  );
}

export function AgentApprovalBanner() {
  const [selected, setSelected] = useState("");
  const requests = usePendingApprovals().filter((request) => !request.inline || request.id === selected);
  useEffect(() => {
    const subscription = listen<string>("agent-approval-focus", ({ payload }) => setSelected(payload));
    void subscription.catch(() => {});
    return () => { void subscription.then((off) => off()).catch(() => {}); };
  }, []);
  if (!requests.length) return null;
  const request = requests.find((candidate) => candidate.id === selected) ?? requests[0];
  return (
    <aside className="agent-approval-banner" aria-label="Pending agent approvals">
      <div role="status">{requests.length === 1 ? "Approval required" : `${requests.length} approvals required`}</div>
      {requests.length > 1 && (
        <select aria-label="Select approval request" value={request.id} onChange={(event) => setSelected(event.target.value)}>
          {requests.map((item) => <option key={item.id} value={item.id}>{item.summary} · {item.server}</option>)}
        </select>
      )}
      <AgentApproval key={request.id} request={request} />
    </aside>
  );
}
