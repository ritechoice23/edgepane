import { useEffect, useRef, useState } from "react";
import { api, errText, listen, uid } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import type { Profile } from "../types/core.ts";
import type { FleetResult } from "../types/ops.ts";

/** A server to act on: one that is open (`id`), or a saved one (`profile`) that gets connected for the action. */
export interface FleetTarget {
  id?: string;
  profile?: Profile;
  label: string;
}

const tkey = (t: FleetTarget) => t.id || "p:" + t.profile?.id;

/** Run a command, or apply package updates, on the chosen servers at once. Shows what will run, asks, then lists each server's answer as it arrives. */
export default function ApplyDialog({ kind, targets, onClose }: { kind: "command" | "update"; targets: FleetTarget[]; onClose: () => void }) {
  const toast = useToast();
  const [command, setCommand] = useState("");
  const [sudo, setSudo] = useState(false);
  const [job, setJob] = useState("");
  const [results, setResults] = useState<FleetResult[]>([]);
  const [done, setDone] = useState(false);
  const [open, setOpen] = useState<string>("");
  const jobRef = useRef("");
  // saved servers connected just for this action, closed again when it ends
  const temp = useRef<string[]>([]);
  const ids = useRef<Record<string, string>>({});

  useEffect(() => {
    const subs = [
      listen<FleetResult>("fleet-result", (e) => e.payload.job === jobRef.current && setResults((r) => [...r, { ...e.payload, id: ids.current[e.payload.id] || e.payload.id }])),
      listen<{ job: string }>("fleet-done", (e) => {
        if (e.payload.job !== jobRef.current) return;
        temp.current.splice(0).forEach((c) => api.disconnect(c).catch(() => {}));
        setDone(true);
      }),
    ];
    return () => {
      jobRef.current = "";
      subs.forEach((s) => s.then((un) => un()));
      temp.current.splice(0).forEach((c) => api.disconnect(c).catch(() => {}));
    };
  }, []);

  const run = async () => {
    if (jobRef.current || !targets.length) return;
    const id = uid();
    jobRef.current = id;
    setJob(id);
    setResults([]);
    setDone(false);
    const failed: FleetResult[] = [];
    const conns: string[] = [];
    // saved servers that are not open yet are connected first, with what the vault holds
    await Promise.all(
      targets.map(async (t) => {
        if (t.id) {
          ids.current[t.id] = t.id;
          conns.push(t.id);
          return;
        }
        try {
          const c = await api.connectSaved(t.profile!.id);
          if (jobRef.current !== id) {
            await api.disconnect(c.id);
            return;
          }
          temp.current.push(c.id);
          ids.current[c.id] = tkey(t);
          conns.push(c.id);
        } catch (e) {
          const m = errText(e);
          const output = m === "VAULT_LOCKED" ? "The vault is locked. Open this server once, or unlock the vault, then try again." : m === "NO_SECRET" ? "No saved password for this server. Sign in to it once and save it." : m.startsWith("HOSTKEY_UNKNOWN") ? "This server has not been trusted yet. Sign in to it once first." : m;
          failed.push({ job: id, id: tkey(t), label: t.label, ok: false, code: null, output, secs: 0 });
        }
      })
    );
    if (jobRef.current !== id) return;
    setResults(failed);
    if (conns.length === 0) return setDone(true);
    try {
      await api.fleetApply(conns, kind, command, sudo, id);
    } catch (e) {
      toast(errText(e), "error");
      temp.current.splice(0).forEach((c) => api.disconnect(c).catch(() => {}));
      setDone(true);
    }
  };

  const running = !!job && !done;
  const title = kind === "command" ? "Run a command on several servers" : "Update packages on several servers";
  const result = (k: string) => results.find((r) => r.id === k);

  return (
    <Modal
      title={title}
      onClose={running ? undefined : onClose}
      form
      footer={
        <>
          <button className="btn ghost" disabled={running} onClick={onClose}>
            {done ? "Close" : "Cancel"}
          </button>
          {!job && (
            <button className="btn primary" disabled={!targets.length || (kind === "command" && !command.trim())} onClick={run}>
              {kind === "command" ? `Run on ${targets.length} ${targets.length === 1 ? "server" : "servers"}` : `Update ${targets.length} ${targets.length === 1 ? "server" : "servers"}`}
            </button>
          )}
        </>
      }
    >
      {!job && (
        <>
          {kind === "command" ? (
            <>
              <label className="field">
                <span>Command</span>
                <textarea rows={3} spellCheck={false} autoFocus value={command} placeholder="uptime" onChange={(e) => setCommand(e.target.value)} />
              </label>
              <label className="fl-sudo">
                <input type="checkbox" checked={sudo} onChange={(e) => setSudo(e.target.checked)} /> Run with administrator rights (sudo)
              </label>
            </>
          ) : (
            <p>Installs every available package update on each server, without asking. Services may restart, and a server may need a reboot afterwards (this does not reboot it).</p>
          )}
          <p className="muted small">It runs on these servers at the same time, and each answer is recorded in that server’s activity log:</p>
        </>
      )}
      <ul className="fl-targets">
        {targets.map((t) => {
          const r = result(tkey(t));
          return (
            <li key={tkey(t)}>
              <button className="fl-line" disabled={!r} onClick={() => setOpen(open === tkey(t) ? "" : tkey(t))}>
                <span>{t.label}</span>
                {job && !r && <span className="pill">working…</span>}
                {r && <span className={`pill ${r.ok ? "ok" : "bad"}`}>{r.ok ? `done in ${r.secs}s` : `failed${r.code !== null ? ` (${r.code})` : ""}`}</span>}
              </button>
              {r && open === tkey(t) && <pre className="fl-out">{r.output.trim() || "(no output)"}</pre>}
            </li>
          );
        })}
      </ul>
    </Modal>
  );
}
