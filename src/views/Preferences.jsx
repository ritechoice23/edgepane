import { useCallback, useEffect, useRef, useState } from "react";
import { api, errText, open } from "../api.js";
import { useToast } from "../components/Toast.jsx";
import Modal from "../components/Modal.jsx";
import { bytes } from "../lib/format.js";

const Row = ({ name, help, children }) => (
  <div className="set-row">
    <div className="set-label">
      <div className="set-name">{name}</div>
      {help && <div className="set-help">{help}</div>}
    </div>
    <div className="set-control">{children}</div>
  </div>
);

const Toggle = ({ on, set }) => (
  <button className={`switch ${on ? "on" : ""}`} aria-pressed={on} onClick={() => set(!on)}>
    <i />
  </button>
);

const Pick = ({ value, options, set }) => (
  <select value={value} onChange={(e) => set(Number(e.target.value))}>
    {!options.some(([v]) => v === value) && <option value={value}>{value}</option>}
    {options.map(([v, l]) => (
      <option key={v} value={v}>
        {l}
      </option>
    ))}
  </select>
);

export default function Preferences() {
  const toast = useToast();
  const [data, setData] = useState(null);
  const [prefs, setPrefs] = useState(null);
  const [pending, setPending] = useState(null); // folder waiting for the "move existing data?" answer
  const [move, setMove] = useState(true);
  const [busy, setBusy] = useState(false);
  const timer = useRef(null);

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
  const change = (patch) => {
    const next = { ...prefs, ...patch };
    setPrefs(next);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => api.prefsSet(next).then(setPrefs).catch((e) => toast(errText(e), "error")), 400);
  };
  useEffect(() => () => clearTimeout(timer.current), []);

  const choose = async () => {
    const dir = await open({ directory: true, multiple: false, title: "Choose where Edge Desktop keeps its data" }).catch(() => null);
    if (dir) (setMove(true), setPending(dir));
  };

  const apply = async (path, moveExisting) => {
    setBusy(true);
    try {
      const d = await api.dataDirSet(path, moveExisting);
      setData(d);
      setPrefs(await api.prefsGet());
      toast(`Data folder: ${d.path}`);
      setPending(null);
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };

  if (!data || !prefs) return <div className="center muted">Loading…</div>;

  return (
    <div className="obs-scroll" style={{ height: "100%" }}>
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
          The activity log, previous versions of edited files, performance history and change snapshots are stored here as plain JSON files you can back up or sync. Passwords and keys are never saved.
        </p>
      </div>

      <div className="pref-sec">
        <h3>Recording</h3>
        <div className="pref-box">
          <Row name="Record server health in the background" help="Samples CPU, memory, disk and network while you are connected, for charts and alerts.">
            <Toggle on={prefs.sampling} set={(v) => change({ sampling: v })} />
          </Row>
          <Row name="Sample every">
            <Pick value={prefs.sampleSecs} set={(v) => change({ sampleSecs: v })} options={[[15, "15 seconds"], [30, "30 seconds"], [60, "1 minute"], [300, "5 minutes"]]} />
          </Row>
          <Row name="Notify me when something needs attention" help="Shows a message and a badge on the bell. Alerts are always saved in the activity log.">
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

      <div className="pref-sec">
        <h3>Retention</h3>
        <div className="pref-box">
          <Row name="Keep the activity log for">
            <Pick value={prefs.auditDays} set={(v) => change({ auditDays: v })} options={[[30, "30 days"], [90, "90 days"], [180, "6 months"], [365, "1 year"], [0, "Forever"]]} />
          </Row>
          <Row name="Keep performance history for">
            <Pick value={prefs.historyDays} set={(v) => change({ historyDays: v })} options={[[7, "7 days"], [14, "14 days"], [30, "30 days"], [90, "90 days"]]} />
          </Row>
          <Row name="Previous versions kept per file">
            <Pick value={prefs.snapshotKeep} set={(v) => change({ snapshotKeep: v })} options={[[10, "10"], [30, "30"], [100, "100"]]} />
          </Row>
        </div>
      </div>

      {pending && (
        <Modal
          title="Change data folder?"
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
          <p className="muted small">If this folder already contains other files, Edge Desktop creates an “EdgeDesktop” folder inside it so nothing gets mixed up.</p>
          <label className="switch-row" style={{ marginTop: 6 }}>
            <input type="checkbox" checked={move} onChange={(e) => setMove(e.target.checked)} />
            Move the existing history and logs to the new folder
          </label>
        </Modal>
      )}
    </div>
  );
}
