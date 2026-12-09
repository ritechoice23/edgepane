import { useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import type { Prefs } from "../types/core.ts";
import type { AlertRules } from "../types/security.ts";

export interface AlertRulesDialogProps {
  /** connection id of the server */
  id: string;
  label: string;
  onClose: () => void;
}

const PCTS = [70, 80, 85, 90, 95];

/** Alert settings for one server: its own limits instead of the global ones, and services that must stay running. */
export default function AlertRulesDialog({ id, label, onClose }: AlertRulesDialogProps) {
  const toast = useToast();
  const [prefs, setPrefs] = useState<Prefs | null>(null);
  const [disk, setDisk] = useState("");
  const [mem, setMem] = useState("");
  const [load, setLoad] = useState("");
  const [watch, setWatch] = useState("");
  const [error, setError] = useState("");
  const [ready, setReady] = useState(false);

  useEffect(() => {
    Promise.all([api.prefsGet(), api.alertRulesGet(id)])
      .then(([p, r]) => {
        setPrefs(p);
        setDisk(r.diskPct == null ? "" : String(r.diskPct));
        setMem(r.memPct == null ? "" : String(r.memPct));
        setLoad(r.loadPerCpu == null ? "" : String(r.loadPerCpu));
        setWatch(r.watch.join("\n"));
        setReady(true);
      })
      .catch((e) => setError(errText(e)));
  }, [id]);

  const save = async () => {
    const loadN = load.trim() === "" ? null : parseFloat(load.replace(",", "."));
    if (loadN !== null && !(loadN >= 0.5 && loadN <= 50)) return setError("Load per CPU must be a number between 0.5 and 50, or empty to use the default.");
    const rules: AlertRules = {
      diskPct: disk ? Number(disk) : null,
      memPct: mem ? Number(mem) : null,
      loadPerCpu: loadN,
      watch: watch.split(/[\n,]/).map((s) => s.trim()).filter(Boolean),
    };
    try {
      await api.alertRulesSet(id, rules);
      toast("Alert rules saved. They apply from the next check.");
      onClose();
    } catch (e) {
      setError(errText(e));
    }
  };

  const pick = (value: string, set: (v: string) => void, def?: number) => (
    <select value={value} onChange={(e) => set(e.target.value)}>
      <option value="">Default{def != null ? ` (${def}%)` : ""}</option>
      {PCTS.map((p) => (
        <option key={p} value={p}>
          {p}%
        </option>
      ))}
    </select>
  );

  return (
    <Modal
      title={`Alert rules · ${label}`}
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ready} onClick={save}>
            Save
          </button>
        </>
      }
    >
      <p className="muted small">Limits that differ from the global ones in Settings → Monitoring, for this server only. “Default” follows the global setting.</p>
      <div className="form-grid">
        <label className="field">
          <span>Disk usage</span>
          {pick(disk, setDisk, prefs?.diskPct)}
        </label>
        <label className="field">
          <span>Memory usage</span>
          {pick(mem, setMem, prefs?.memPct)}
        </label>
        <label className="field">
          <span>Load per CPU</span>
          <input value={load} inputMode="decimal" placeholder={prefs ? `Default (${prefs.loadPerCpu})` : "Default"} onChange={(e) => setLoad(e.target.value)} />
        </label>
        <label className="field span2">
          <span>Services that must be running</span>
          <textarea rows={4} value={watch} spellCheck={false} placeholder={"nginx\nphp8.3-fpm\nmysql"} onChange={(e) => setWatch(e.target.value)} />
          <em>One per line. You are alerted as soon as one is not active. Use the service names shown in the Services app.</em>
        </label>
      </div>
      {error && <div className="error-box">{error}</div>}
    </Modal>
  );
}
