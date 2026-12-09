import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import type { AgentInfo, AgentOutcome, AgentTarget } from "../types/core.ts";

export interface AgentSetupProps {
  info: AgentInfo;
  onChanged?: () => void;
}

/** Installed AI agents on this computer, with one-click setup of the EdgePane tool server in each. */
export default function AgentSetup({ info, onChanged }: AgentSetupProps) {
  const toast = useToast();
  const [list, setList] = useState<AgentTarget[] | null>(null);
  const [busy, setBusy] = useState("");

  const load = useCallback(() => api.agentsDetect().then(setList).catch((e) => toast(errText(e), "error")), [toast]);
  useEffect(() => {
    load();
  }, [load, info?.token, info?.port, info?.url]);

  if (!list) return null;
  const installed = list.filter((a) => a.found);
  const todo = installed.filter((a) => !a.configured);

  const run = async (key: string, fn: () => Promise<AgentOutcome[]>) => {
    setBusy(key);
    try {
      const res = await fn();
      const bad = res.filter((r) => !r.ok);
      if (bad.length) toast(bad.map((r) => `${r.name}: ${r.message}`).join("\n"), "error");
      else if (res.length) toast(res.length === 1 ? `${res[0].name} is set up. Restart it if it was open.` : `Set up ${res.length} agents. Restart any that were open.`);
      else toast("No installed agents found.", "info");
      await load();
      onChanged?.();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy("");
    }
  };

  return (
    <div className="pref-sec">
      <h3>Agents on this computer</h3>
      <div className="pref-box">
        {installed.length === 0 && <div className="empty-note" style={{ padding: "10px 14px" }}>No supported agents found. Install Claude Code, Codex, OpenCode, Gemini CLI or Cursor and come back.</div>}
        {list.map((a) => (
          <div key={a.id} className="set-row">
            <div className="set-label">
              <div className="set-name">
                {a.name}{" "}
                <span className={`tag ${a.configured ? "ok" : a.stale ? "warn" : ""}`}>{a.configured ? "Set up" : a.stale ? "Needs update" : a.found ? "Not set up" : "Not installed"}</span>
              </div>
              <div className="set-help">{a.error || (a.found ? a.file : "Not found on this computer")}</div>
            </div>
            {a.found && (
              <div className="tl-tags">
                {a.configured || a.stale ? (
                  <button className="btn sm" disabled={!!busy} onClick={() => run(`rm:${a.id}`, () => api.agentsRemove([a.id]))}>
                    Remove
                  </button>
                ) : null}
                {!a.configured && (
                  <button className="btn primary sm" disabled={!!busy} onClick={() => run(`up:${a.id}`, () => api.agentsConfigure([a.id]))}>
                    {busy === `up:${a.id}` ? "Setting up…" : a.stale ? "Update" : "Set up"}
                  </button>
                )}
              </div>
            )}
          </div>
        ))}
        {todo.length > 1 && (
          <div className="pref-actions">
            <button className="btn primary" disabled={!!busy} onClick={() => run("all", () => api.agentsConfigure([]))}>
              {busy === "all" ? "Setting up…" : `Set up all ${todo.length} agents`}
            </button>
          </div>
        )}
      </div>
      <p className="muted small" style={{ marginTop: 8 }}>
        Adds an <code>edgepane</code> entry to each agent's own config file (with your access token) and leaves everything else in it alone. The agent server is switched on automatically.
      </p>
    </div>
  );
}
