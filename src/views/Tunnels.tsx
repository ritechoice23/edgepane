import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import { UiIcon } from "../components/Icons.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import type { AppViewProps } from "../os/registry.tsx";
import type { Tunnel } from "../types/core.ts";

/** Common services people reach through a tunnel; picking one fills in the remote port. */
const PRESETS: [string, number][] = [
  ["PostgreSQL", 5432],
  ["MySQL / MariaDB", 3306],
  ["Redis", 6379],
  ["MongoDB", 27017],
  ["Web (HTTP)", 80],
];

interface Form {
  id?: string;
  name: string;
  localPort: string;
  remoteHost: string;
  remotePort: string;
  auto: boolean;
}

const blank = (): Form => ({ name: "", localPort: "", remoteHost: "127.0.0.1", remotePort: "", auto: false });

/** Local port forwards: reach a service that only listens on the server (a database, an admin panel) from this computer. */
export default function Tunnels({ session, active }: AppViewProps) {
  const toast = useToast();
  const [list, setList] = useState<Tunnel[]>([]);
  const [running, setRunning] = useState<Record<string, number>>({});
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState("");
  const [form, setForm] = useState<Form | null>(null);
  const [formError, setFormError] = useState("");

  const load = useCallback(async () => {
    try {
      const [l, r] = await Promise.all([api.tunnelsList(session.key), api.tunnelState(session.id)]);
      setList(l);
      setRunning(Object.fromEntries(r.map((x) => [x.id, x.port])));
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setLoaded(true);
    }
  }, [session.key, session.id, toast]);

  useEffect(() => {
    if (!active) return;
    load();
    // tunnels can start by themselves (auto-start) or come back after a reconnect
    const t = setInterval(() => api.tunnelState(session.id).then((r) => setRunning(Object.fromEntries(r.map((x) => [x.id, x.port])))).catch(() => {}), 4000);
    return () => clearInterval(t);
  }, [active, load, session.id]);

  const toggle = async (t: Tunnel) => {
    setBusy(t.id);
    try {
      if (running[t.id] !== undefined) {
        await api.tunnelStop(session.id, t.id);
        toast(`Stopped ${t.name}`);
      } else {
        const port = await api.tunnelStart(session.id, t.id);
        toast(`${t.name} is open on 127.0.0.1:${port}`);
      }
      await load();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy("");
    }
  };

  const remove = async (t: Tunnel) => {
    try {
      await api.tunnelDelete(t.id);
      await load();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const setAuto = async (t: Tunnel, auto: boolean) => {
    try {
      await api.tunnelSave({ ...t, auto });
      await load();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const copy = (port: number) => {
    navigator.clipboard?.writeText(`127.0.0.1:${port}`).then(() => toast(`Copied 127.0.0.1:${port}`), () => toast("Could not copy.", "error"));
  };

  const edit = (t: Tunnel) => {
    setFormError("");
    setForm({ id: t.id, name: t.name, localPort: t.localPort ? String(t.localPort) : "", remoteHost: t.remoteHost, remotePort: String(t.remotePort), auto: t.auto });
  };

  const save = async () => {
    if (!form) return;
    const num = (s: string) => (s.trim() === "" ? 0 : Number(s));
    const localPort = num(form.localPort);
    const remotePort = num(form.remotePort);
    if (!Number.isInteger(localPort) || localPort < 0 || localPort > 65535) return setFormError("The local port must be a whole number up to 65535, or empty to pick a free one.");
    if (!Number.isInteger(remotePort) || remotePort < 1 || remotePort > 65535) return setFormError("Enter the remote port (1 to 65535).");
    try {
      await api.tunnelSave({ id: form.id, server: session.key, name: form.name, localPort, remoteHost: form.remoteHost, remotePort, auto: form.auto });
      setForm(null);
      await load();
    } catch (e) {
      setFormError(errText(e));
    }
  };

  const up = Object.keys(running).length;

  return (
    <div className="page svc-page">
      <div className="chips">
        <div className={`chip ${up ? "ok" : ""}`}>
          <b>{up}</b> open
        </div>
        <div className="chip">
          <b>{list.length}</b> saved
        </div>
      </div>

      <div className="toolbar">
        <span className="muted small">Reach a service that only listens on {session.label} from this computer. Tunnels are only reachable from this computer.</span>
        <span className="grow" />
        <button
          className="btn primary"
          onClick={() => {
            setFormError("");
            setForm(blank());
          }}
        >
          <UiIcon name="plus" size={14} /> Add tunnel
        </button>
      </div>

      <div className="svc-list">
        {list.map((t) => {
          const port = running[t.id];
          const on = port !== undefined;
          return (
            <div key={t.id} className="svc">
              <span className={`dot ${on ? "ok" : ""}`} title={on ? "Open" : "Stopped"} />
              <div className="svc-main">
                <div className="svc-name">{t.name}</div>
                <div className="svc-desc mono">
                  {on ? `127.0.0.1:${port}` : t.localPort ? `127.0.0.1:${t.localPort}` : "127.0.0.1:(free port)"} → {t.remoteHost}:{t.remotePort}
                </div>
              </div>
              <span className={`pill ${on ? "ok" : ""}`}>{on ? "open" : "stopped"}</span>
              <label className="switch-row" title="Open this tunnel whenever the server connects">
                <span className="muted small">Auto</span>
                <button className={`switch ${t.auto ? "on" : ""}`} onClick={() => setAuto(t, !t.auto)} aria-label="Open automatically">
                  <i />
                </button>
              </label>
              <div className="svc-actions">
                {on && (
                  <button className="tbtn" title="Copy the local address" onClick={() => copy(port)}>
                    <UiIcon name="doc" size={14} />
                  </button>
                )}
                <button className={`tbtn ${on ? "danger" : "ok"}`} disabled={busy === t.id} title={on ? "Close" : "Open"} onClick={() => toggle(t)}>
                  <UiIcon name={on ? "stop" : "play"} size={12} />
                </button>
                <button className="tbtn" title="Edit" onClick={() => edit(t)}>
                  <UiIcon name="edit" size={14} />
                </button>
                <button className="tbtn danger" title="Delete" onClick={() => remove(t)}>
                  <UiIcon name="trash" size={14} />
                </button>
              </div>
            </div>
          );
        })}
        {loaded && list.length === 0 && <div className="empty-state">No tunnels yet. Add one to reach a database or admin panel that only listens on the server.</div>}
        {!loaded && <div className="empty-state">Loading…</div>}
      </div>

      {form && (
        <Modal
          title={form.id ? "Edit tunnel" : "Add tunnel"}
          onClose={() => setForm(null)}
          form
          footer={
            <>
              <button className="btn ghost" onClick={() => setForm(null)}>
                Cancel
              </button>
              <button className="btn primary" onClick={save} disabled={!form.name.trim() || !form.remotePort.trim()}>
                Save
              </button>
            </>
          }
        >
          <div className="form-grid">
            <div className="field span2">
              <span>Quick fill</span>
              <div className="seg">
                {PRESETS.map(([label, port]) => (
                  <button key={label} type="button" onClick={() => setForm({ ...form, name: form.name || label, remotePort: String(port), localPort: form.localPort || (port < 1024 ? "" : String(port + 10000 > 65535 ? port : port + 10000)) })}>
                    {label}
                  </button>
                ))}
              </div>
            </div>
            <label className="field span2">
              <span>Name</span>
              <input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} placeholder="Production database" autoFocus />
            </label>
            <label className="field">
              <span>Remote address</span>
              <input value={form.remoteHost} onChange={(e) => setForm({ ...form, remoteHost: e.target.value })} spellCheck={false} />
              <em>As the server sees it. 127.0.0.1 means the server itself.</em>
            </label>
            <label className="field">
              <span>Remote port</span>
              <input value={form.remotePort} inputMode="numeric" onChange={(e) => setForm({ ...form, remotePort: e.target.value })} placeholder="5432" />
            </label>
            <label className="field">
              <span>Local port</span>
              <input value={form.localPort} inputMode="numeric" onChange={(e) => setForm({ ...form, localPort: e.target.value })} placeholder="auto" />
              <em>1024 or higher. Empty picks a free port.</em>
            </label>
            <label className="field check-field">
              <span>Open automatically</span>
              <button type="button" className={`switch ${form.auto ? "on" : ""}`} onClick={() => setForm({ ...form, auto: !form.auto })} aria-pressed={form.auto}>
                <i />
              </button>
            </label>
          </div>
          {formError && <div className="error-box">{formError}</div>}
        </Modal>
      )}
    </div>
  );
}
