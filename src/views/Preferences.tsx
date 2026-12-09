import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { api, errText, open } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { bytes } from "../lib/format.ts";
import type { DataInfo, DataProbe, Prefs } from "../types/core.ts";

const Row = ({ name, help, children }: { name: string; help?: string; children?: ReactNode }) => (
  <div className="set-row">
    <div className="set-label">
      <div className="set-name">{name}</div>
      {help && <div className="set-help">{help}</div>}
    </div>
    <div className="set-control">{children}</div>
  </div>
);

const Toggle = ({ on, set }: { on: boolean; set: (v: boolean) => void }) => (
  <button className={`switch ${on ? "on" : ""}`} aria-pressed={on} onClick={() => set(!on)}>
    <i />
  </button>
);

const Pick = ({ value, options, set }: { value: number; options: [number, string][]; set: (v: number) => void }) => (
  <select value={value} onChange={(e) => set(Number(e.target.value))}>
    {!options.some(([v]) => v === value) && <option value={value}>{value}</option>}
    {options.map(([v, l]) => (
      <option key={v} value={v}>
        {l}
      </option>
    ))}
  </select>
);

/** section: "data" (where things are kept) or "monitoring" (background checks and alert limits). */
export interface PreferencesProps {
  section?: "data" | "monitoring";
}

export default function Preferences({ section = "data" }: PreferencesProps) {
  const toast = useToast();
  const [data, setData] = useState<DataInfo | null>(null);
  const [prefs, setPrefs] = useState<Prefs | null>(null);
  const [pending, setPending] = useState<string | null>(null); // folder waiting for the "move existing data?" answer
  const [move, setMove] = useState(true);
  const [probe, setProbe] = useState<DataProbe | null>(null); // what is in the folder waiting to be used
  const [busy, setBusy] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  const load = useCallback(async () => {
    try {
      const [d, p] = await Promise.all([api.dataDirGet(), api.prefsGet()]);
      setData(d);
      setPrefs(p);
    } catch (e) {
      toast(errText(e), "error");
    }
  }, [toast]);

  useEffect(() => {
    load();
  }, [load]);

  // Preferences save as you change them (debounced) so there is no Save button to forget.
  const change = (patch: Partial<Prefs>) => {
    const next: Prefs = { ...prefs!, ...patch };
    setPrefs(next);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => api.prefsSet(next).then(setPrefs).catch((e) => toast(errText(e), "error")), 400);
  };
  useEffect(() => () => clearTimeout(timer.current), []);

  const choose = async () => {
    const dir = await open({ directory: true, multiple: false, title: "Choose where EdgePane keeps its data" }).catch(() => null);
    if (!dir) return;
    const probe = await api.dataDirProbe(dir).catch(() => null);
    // A folder that is already an EdgePane folder (for example copied from another computer) is opened as it is.
    setMove(!probe?.existing);
    setPending(dir);
    setProbe(probe);
  };

  const apply = async (path: string, moveExisting: boolean) => {
    setBusy(true);
    try {
      const d = await api.dataDirSet(path, moveExisting);
      setData(d);
      setPrefs(await api.prefsGet());
      toast(`Data folder: ${d.path}`);
      setPending(null);
      window.dispatchEvent(new CustomEvent("edgepane:data-changed"));
      window.dispatchEvent(new CustomEvent("edgepane:vault-changed"));
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };

  if (!data || !prefs) return <div className="center muted">Loading…</div>;

  return (
    <div className="obs-scroll" style={{ height: "100%" }}>
      {section === "data" && (
      <>
      <div className="pref-sec">
        <h3>Data folder</h3>
        <div className="pref-box">
          <div className="pref-path">
            {data.path}
            <small>
              {bytes(data.bytes)} in {data.files} file{data.files === 1 ? "" : "s"} · {data.custom ? "custom location" : "default location"}
            </small>
          </div>
          <div className="pref-actions">
            <button className="btn primary" onClick={choose}>
              Choose folder…
            </button>
            <button className="btn" onClick={() => navigator.clipboard?.writeText(data.path).then(() => toast("Path copied"))}>
              Copy path
            </button>
            {data.custom && (
              <button className="btn ghost" disabled={busy} onClick={() => apply("", true)}>
                Use default ({data.defaultPath})
              </button>
            )}
          </div>
        </div>
        <p className="muted small" style={{ marginTop: 8 }}>
          Kept here: your saved servers, saved logins (encrypted), the activity log, previous versions of files you edited, and saved baselines for spotting changes. Server health, logs and system history stay on the server. Your server list is plain JSON. Saved passwords and keys are stored encrypted (vault.edgevault) and need your master password. To back up or move to another computer, copy this whole folder, then open it there with “Choose folder…”.
        </p>
      </div>

      </>
      )}

      {section === "monitoring" && (
      <>
      <div className="pref-sec">
        <h3>Watching</h3>
        <div className="pref-box">
          <Row name="Watch connected servers for problems" help="Checks CPU, memory, disk and services while you are connected, to raise alerts and draw live charts. Nothing is saved to this computer.">
            <Toggle on={prefs.sampling} set={(v) => change({ sampling: v })} />
          </Row>
          <Row name="Check every">
            <Pick value={prefs.sampleSecs} set={(v) => change({ sampleSecs: v })} options={[[15, "15 seconds"], [30, "30 seconds"], [60, "1 minute"], [300, "5 minutes"]]} />
          </Row>
          <Row name="Notify me when something needs attention" help="Shows a message and a badge on the bell.">
            <Toggle on={prefs.notify} set={(v) => change({ notify: v })} />
          </Row>
        </div>
      </div>

      <div className="pref-sec">
        <h3>Alert thresholds</h3>
        <div className="pref-box">
          <Row name="Disk usage" help="Alert when the main disk is this full.">
            <Pick value={prefs.diskPct} set={(v) => change({ diskPct: v })} options={[[80, "80%"], [85, "85%"], [90, "90%"], [95, "95%"]]} />
          </Row>
          <Row name="Memory usage">
            <Pick value={prefs.memPct} set={(v) => change({ memPct: v })} options={[[80, "80%"], [88, "88%"], [92, "92%"], [97, "97%"]]} />
          </Row>
          <Row name="Load per CPU" help="1 means every CPU is fully busy. Sustained values above 2 usually mean the server is struggling.">
            <input
              className="num-in"
              inputMode="decimal"
              value={prefs.loadPerCpu}
              onChange={(e) => {
                const v = parseFloat(e.target.value.replace(",", "."));
                change({ loadPerCpu: Number.isFinite(v) ? v : prefs.loadPerCpu });
              }}
            />
          </Row>
        </div>
      </div>

      </>
      )}

      {section === "data" && (
      <div className="pref-sec">
        <h3>Retention</h3>
        <div className="pref-box">
          <Row name="Keep the activity log for">
            <Pick value={prefs.auditDays} set={(v) => change({ auditDays: v })} options={[[30, "30 days"], [90, "90 days"], [180, "6 months"], [365, "1 year"], [0, "Forever"]]} />
          </Row>
          <Row name="Previous versions kept per file">
            <Pick value={prefs.snapshotKeep} set={(v) => change({ snapshotKeep: v })} options={[[10, "10"], [30, "30"], [100, "100"]]} />
          </Row>
        </div>
      </div>
      )}

      {pending && (
        <Modal
          title={probe?.existing ? "Open this data folder?" : "Change data folder?"}
          onClose={() => !busy && setPending(null)}
          footer={
            <>
              <button className="btn" disabled={busy} onClick={() => setPending(null)}>
                Cancel
              </button>
              <button className="btn primary" disabled={busy} onClick={() => apply(pending, move)}>
                {busy ? "Working…" : "Use this folder"}
              </button>
            </>
          }
        >
          <p className="mono" style={{ wordBreak: "break-all" }}>
            {pending}
          </p>
          {probe?.existing ? (
            <p>
              This is an EdgePane data folder{probe.servers ? ` with ${probe.servers} saved server${probe.servers === 1 ? "" : "s"}` : ""}
              {probe.hasVault ? " and a saved-logins vault" : ""}. Its servers, history and settings will be used as they are; nothing is moved or merged.
              {probe.hasVault ? " You will be asked for its master password the first time you use a saved login." : ""}
            </p>
          ) : (
            <>
              <p className="muted small">If this folder already contains other files, EdgePane creates an “EdgePane” folder inside it so nothing gets mixed up.</p>
              <label className="switch-row" style={{ marginTop: 6 }}>
                <input type="checkbox" checked={move} onChange={(e) => setMove(e.target.checked)} />
                Move your servers, saved logins, activity log and file versions to the new folder
              </label>
            </>
          )}
        </Modal>
      )}
    </div>
  );
}
