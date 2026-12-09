import { useCallback, useEffect, useRef, useState } from "react";
import { api, errText, listen } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import { ago } from "../lib/format.ts";
import type { AgentInfo, AgentLevel, AuditEntry, PendingInfo } from "../types/core.ts";
import AgentSetup from "./AgentSetup.tsx";

/** Unsaved edits of the agent access settings; the port stays text while it is being typed. */
interface AgentDraft {
  enabled: boolean;
  port: string | number;
  level: AgentLevel;
}

export interface AgentsProps {
  active: boolean;
}

const LEVELS: [AgentLevel, string, string][] = [
  ["read", "Look only", "Agents can read health, logs, services, files and the activity log. They cannot change anything."],
  ["ask", "Ask me first", "Every change an agent wants to make waits here for your approval."],
  ["allow", "Allow safe changes", "Service restarts and file edits run directly (file edits keep the old version). Commands still ask first."],
];

export default function Agents({ active }: AgentsProps) {
  const toast = useToast();
  const [info, setInfo] = useState<AgentInfo | null>(null);
  const [draft, setDraft] = useState<AgentDraft | null>(null);
  const [pending, setPending] = useState<PendingInfo[]>([]);
  const [recent, setRecent] = useState<AuditEntry[]>([]);
  const [show, setShow] = useState(false);
  const [busy, setBusy] = useState(false);

  const shown = useRef<AgentInfo | null>(null);
  const load = useCallback(async () => {
    try {
      const i = await api.agentGet();
      const prev = shown.current;
      shown.current = i;
      setInfo(i);
      // Follow the server unless the user has unsaved edits.
      setDraft((d) => (!d || !prev || (d.enabled === prev.enabled && Number(d.port) === prev.port && d.level === prev.level) ? { enabled: i.enabled, port: i.port, level: i.level } : d));
    } catch (e) {
      toast(errText(e), "error");
    }
  }, [toast]);

  useEffect(() => {
    load();
  }, [load]);

  useEffect(() => {
    let off: (() => void) | undefined;
    listen<PendingInfo[]>("agent-approval", (e) => setPending(e.payload)).then((f) => (off = f)).catch(() => {});
    api.agentPending().then(setPending).catch(() => {});
    return () => off?.();
  }, []);

  useEffect(() => {
    if (!active) return;
    const tick = () => api.auditQuery({ source: "agent", limit: 30 }).then(setRecent).catch(() => {});
    tick();
    const t = setInterval(tick, 8000);
    return () => clearInterval(t);
  }, [active]);

  if (!info || !draft) return <div className="center muted">Loading…</div>;

  const dirty = draft.enabled !== info.enabled || Number(draft.port) !== info.port || draft.level !== info.level;
  const save = async (patch: Partial<AgentDraft> = {}) => {
    setBusy(true);
    try {
      const next = { ...draft, ...patch };
      const i = await api.agentSet(next.enabled, Number(next.port), next.level);
      setInfo(i);
      setDraft({ enabled: i.enabled, port: i.port, level: i.level });
      if (i.error) toast(i.error, "error");
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };

  const decide = (id: string, approve: boolean) => api.agentDecide(id, approve).catch((e) => toast(errText(e), "error"));
  const rotate = async () => {
    try {
      // Agents we set up keep working: they get the new token straight away.
      const ours = (await api.agentsDetect().catch(() => [])).filter((a) => a.configured).map((a) => a.id);
      setInfo(await api.agentRotateToken());
      if (ours.length) await api.agentsConfigure(ours);
      toast(ours.length ? "New token created and applied to the agents you had set up." : "New token created. Update any agent that used the old one.");
    } catch (e) {
      toast(errText(e), "error");
    }
  };
  const copy = (t: string, msg: string) => navigator.clipboard?.writeText(t).then(() => toast(msg));
  const command = `claude mcp add --transport http edgepane ${info.url} --header "Authorization: Bearer ${info.token}"`;

  return (
    <div className="obs-scroll" style={{ height: "100%" }}>
      {pending.length > 0 && (
        <div className="pref-sec">
          <h3>Waiting for your approval</h3>
          <div className="pref-box">
            {pending.map((p) => (
              <div key={p.id} className="approval">
                <div>
                  <b>An AI agent wants to {p.summary}</b>
                  <span className="muted small"> · {ago(p.since)}</span>
                  {p.detail && <code>{p.detail}</code>}
                </div>
                <div className="tl-tags">
                  <button className="btn" onClick={() => decide(p.id, false)}>
                    Decline
                  </button>
                  <button className="btn primary" onClick={() => decide(p.id, true)}>
                    Approve
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      <AgentSetup info={info} onChanged={load} />

      <div className="pref-sec">
        <h3>
          Agent access{" "}
          <span className={`pill ${info.running ? "ok" : info.error ? "bad" : ""}`} style={{ marginLeft: 6, verticalAlign: "middle" }}>
            {info.running ? "listening" : info.error ? "error" : "off"}
          </span>
        </h3>
        <div className="pref-box">
          <div className="set-row">
            <div className="set-label">
              <div className="set-name">Let AI agents connect</div>
              <div className="set-help">Starts a local tool server that apps such as Claude Code can use to look at, and with your permission operate, the servers connected here. Only this computer can reach it.</div>
            </div>
            <button className={`switch ${draft.enabled ? "on" : ""}`} aria-pressed={draft.enabled} onClick={() => setDraft({ ...draft, enabled: !draft.enabled })}>
              <i />
            </button>
          </div>
          <div className="set-row" style={{ alignItems: "flex-start" }}>
            <div className="set-label">
              <div className="set-name">What agents may do</div>
            </div>
            <div style={{ display: "flex", flexDirection: "column", gap: 8, maxWidth: 380 }}>
              {LEVELS.map(([v, name, help]) => (
                <label key={v} className="switch-row" style={{ alignItems: "flex-start" }}>
                  <input type="radio" name="level" checked={draft.level === v} onChange={() => setDraft({ ...draft, level: v })} style={{ marginTop: 3 }} />
                  <span>
                    <b>{name}</b>
                    <span className="muted small" style={{ display: "block" }}>
                      {help}
                    </span>
                  </span>
                </label>
              ))}
            </div>
          </div>
          <div className="set-row">
            <div className="set-label">
              <div className="set-name">Port</div>
            </div>
            <input className="num-in" inputMode="numeric" value={draft.port} onChange={(e) => setDraft({ ...draft, port: e.target.value.replace(/\D/g, "") })} />
          </div>
          {(dirty || info.error) && (
            <div className="pref-actions">
              <button className="btn primary" disabled={busy} onClick={() => save()}>
                {busy ? "Applying…" : "Apply"}
              </button>
              {info.error && <span className="small" style={{ color: "var(--bad)" }}>{info.error}</span>}
            </div>
          )}
        </div>
        <p className="muted small" style={{ marginTop: 8 }}>
          Running a command always asks first, whatever you choose above. Private keys, <code>/etc/shadow</code> and <code>.env</code> files are never readable by agents. Everything an agent does appears in Activity.
        </p>
      </div>

      {info.enabled && (
        <div className="pref-sec">
          <h3>Connect another agent by hand</h3>
          <div className="pref-box">
            <div className="pref-path">
              {info.url}
              <small>Send the token as a Bearer token in the Authorization header.</small>
            </div>
            <div className="pref-path">
              <div className="token">{show ? info.token : "•".repeat(32)}</div>
            </div>
            <div className="pref-actions">
              <button className="btn" onClick={() => setShow(!show)}>
                {show ? "Hide token" : "Show token"}
              </button>
              <button className="btn" onClick={() => copy(info.token, "Token copied")}>
                Copy token
              </button>
              <button className="btn" onClick={() => copy(command, "Command copied")}>
                Copy Claude Code command
              </button>
              <button className="btn danger" onClick={rotate}>
                New token
              </button>
            </div>
          </div>
        </div>
      )}

      <div className="pref-sec">
        <h3>Recent agent activity</h3>
        <div className="pref-box">
          {recent.length === 0 && <div className="empty-note" style={{ padding: "10px 14px" }}>Nothing yet.</div>}
          {recent.map((r, i) => (
            <div key={i} className="set-row" style={{ padding: "7px 14px" }}>
              <div style={{ minWidth: 0 }}>
                <b style={{ fontWeight: 550 }}>{r.action}</b>
                {r.target && <span className="muted"> · {r.target}</span>}
                <div className="muted small">{r.label} · {ago(r.ts)}{r.detail ? ` · ${r.detail}` : ""}</div>
              </div>
              {!r.ok && <span className="tag bad">failed</span>}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
