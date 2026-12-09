import { useCallback, useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { UiIcon, BrandIcon } from "../components/Icons.tsx";
import { DOW, buildSched, describe, parseCron, serializeCron, validSched } from "./cron.ts";

const WHEN = [
  ["minute", "Every minute"],
  ["5min", "Every 5 minutes"],
  ["15min", "Every 15 minutes"],
  ["hour", "Every hour"],
  ["day", "Every day"],
  ["week", "Every week"],
  ["month", "Every month"],
  ["reboot", "When the server starts"],
  ["custom", "Custom schedule…"],
];

function JobForm({ initial, onClose, onSave }) {
  const [f, setF] = useState(
    initial
      ? { note: initial.note, cmd: initial.cmd, kind: "custom", custom: initial.sched, time: "02:00", dow: 1, dom: 1 }
      : { note: "", cmd: "", kind: "day", custom: "", time: "02:00", dow: 1, dom: 1 }
  );
  const set = (k, v) => setF((p) => ({ ...p, [k]: v }));
  const sched = buildSched(f);
  const ok = f.cmd.trim() && validSched(sched);
  const needsTime = ["day", "week", "month"].includes(f.kind);

  return (
    <Modal
      title={initial ? "Edit scheduled task" : "New scheduled task"}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={() => onSave({ note: f.note.trim(), cmd: f.cmd.trim(), sched })}>
            Save
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field span2">
          <span>Command</span>
          <input autoFocus className="mono" placeholder="/usr/local/bin/backup.sh" value={f.cmd} onChange={(e) => set("cmd", e.target.value)} />
          <em>Runs with a minimal environment. Use full paths, and add &gt;&gt; /var/log/job.log 2&gt;&amp;1 to keep output.</em>
        </label>
        <label className="field span2">
          <span>Name (optional)</span>
          <input placeholder="Nightly backup" value={f.note} onChange={(e) => set("note", e.target.value)} />
        </label>
        <label className="field">
          <span>Runs</span>
          <select value={f.kind} onChange={(e) => set("kind", e.target.value)}>
            {WHEN.map(([k, l]) => (
              <option key={k} value={k}>
                {l}
              </option>
            ))}
          </select>
        </label>
        {f.kind === "hour" && (
          <label className="field">
            <span>At minute</span>
            <input value={f.time.split(":")[1]} inputMode="numeric" onChange={(e) => set("time", `00:${String(Math.min(59, +e.target.value.replace(/\D/g, "") || 0)).padStart(2, "0")}`)} />
          </label>
        )}
        {needsTime && (
          <label className="field">
            <span>At time</span>
            <input type="time" value={f.time} onChange={(e) => set("time", e.target.value || "00:00")} />
          </label>
        )}
        {f.kind === "week" && (
          <label className="field">
            <span>On</span>
            <select value={f.dow} onChange={(e) => set("dow", +e.target.value)}>
              {DOW.map((d, i) => (
                <option key={d} value={i}>
                  {d}
                </option>
              ))}
            </select>
          </label>
        )}
        {f.kind === "month" && (
          <label className="field">
            <span>On day</span>
            <input value={f.dom} inputMode="numeric" onChange={(e) => set("dom", Math.min(31, Math.max(1, +e.target.value.replace(/\D/g, "") || 1)))} />
          </label>
        )}
        {f.kind === "custom" && (
          <label className="field span2">
            <span>Schedule (minute hour day month weekday)</span>
            <input className="mono" placeholder="*/10 * * * *" value={f.custom} onChange={(e) => set("custom", e.target.value)} />
            {f.custom && !validSched(sched) && <em>Needs five fields, or @daily, @hourly, @reboot…</em>}
          </label>
        )}
        <div className="field span2 sched-preview">
          <span>Preview</span>
          <b>{validSched(sched) ? describe(sched) : "—"}</b>
          <code>{sched}</code>
        </div>
      </div>
    </Modal>
  );
}

export default function Cron({ session }) {
  const toast = useToast();
  const id = session.id;
  const [scope, setScope] = useState("user");
  const [tab, setTab] = useState("jobs");
  const [items, setItems] = useState(null);
  const [info, setInfo] = useState(null);
  const [logs, setLogs] = useState("");
  const [error, setError] = useState("");
  const [form, setForm] = useState(null); // {index|null}
  const [raw, setRaw] = useState(null);
  const [del, setDel] = useState(null);

  const loadJobs = useCallback(async () => {
    try {
      setItems(parseCron(await api.cronRead(id, scope)));
      setError("");
    } catch (e) {
      setItems([]);
      setError(errText(e));
    }
  }, [id, scope]);

  const loadInfo = useCallback(() => api.cronInfo(id).then(setInfo).catch(() => {}), [id]);

  useEffect(() => {
    setItems(null);
    loadJobs();
  }, [loadJobs]);
  useEffect(() => {
    loadInfo();
  }, [loadInfo]);
  useEffect(() => {
    if (tab === "history") api.cronLogs(id).then(setLogs).catch((e) => setLogs(errText(e)));
  }, [tab, id]);

  const commit = async (next, okMsg) => {
    try {
      await api.cronWrite(id, scope, serializeCron(next));
      setItems(next);
      if (okMsg) toast(okMsg);
    } catch (e) {
      toast(errText(e), "error");
      loadJobs();
    }
  };

  const jobs = (items || []).map((it, i) => ({ it, i })).filter((x) => x.it.type === "job");

  const save = (v) => {
    const next = [...items];
    if (form.index === null) {
      next.push({ type: "job", sched: v.sched, cmd: v.cmd, note: v.note, off: false });
    } else {
      next[form.index] = { ...next[form.index], ...v };
    }
    setForm(null);
    commit(next, "Scheduled task saved");
  };

  const toggle = (i) => {
    const next = items.map((x, k) => (k === i ? { ...x, off: !x.off } : x));
    commit(next);
  };

  const svc = info?.service;
  const svcOk = info?.serviceState === "active";

  return (
    <div className="page cron">
      <div className="store-head">
        <div>
          <h2>Scheduled Tasks</h2>
          <span className="muted small">
            {svc ? (
              <>
                <i className={`dot ${svcOk ? "ok" : "bad"}`} style={{ display: "inline-block", marginRight: 6, boxShadow: "none" }} />
                {svc} is {info.serviceState}
                {info.serviceEnabled === "enabled" ? " and starts on boot" : ""}
              </>
            ) : info ? (
              "Cron is not installed. Install it from Packages."
            ) : (
              "Checking cron…"
            )}
          </span>
        </div>
        <div className="head-actions">
          {tab === "jobs" && (
            <>
              <button className="btn" disabled={items === null} onClick={() => setRaw(serializeCron(items))}>
                <UiIcon name="doc" size={13} /> Edit as text
              </button>
              <button className="btn primary" disabled={items === null} onClick={() => setForm({ index: null })}>
                <UiIcon name="plus" size={14} stroke={2.2} /> New task
              </button>
            </>
          )}
        </div>
      </div>

      <div className="cron-bar">
        <div className="seg">
          {[["jobs", "Tasks"], ["timers", "System timers"], ["history", "History"]].map(([k, l]) => (
            <button key={k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
              {l}
            </button>
          ))}
        </div>
        {tab === "jobs" && (
          <div className="seg">
            <button className={scope === "user" ? "on" : ""} onClick={() => setScope("user")}>
              {session.user}
            </button>
            {!session.isRoot && (
              <button className={scope === "root" ? "on" : ""} onClick={() => setScope("root")}>
                root
              </button>
            )}
          </div>
        )}
      </div>

      {error && <div className="error-box pre">{error}</div>}

      {tab === "jobs" && (
        <>
          {items === null && <div className="muted pad">Reading crontab…</div>}
          {items && jobs.length === 0 && !error && (
            <div className="empty-state">
              <BrandIcon id="cron" size={64} />
              <h3>No scheduled tasks</h3>
              <p className="muted">Run a script every night, clean up temp files, renew certificates — anything on a schedule.</p>
              <button className="btn primary" onClick={() => setForm({ index: null })}>
                New task
              </button>
            </div>
          )}
          <div className="cron-list">
            {jobs.map(({ it, i }) => (
              <div key={i} className={`cron-row ${it.off ? "off" : ""}`}>
                <button className={`switch ${it.off ? "" : "on"}`} onClick={() => toggle(i)} title={it.off ? "Turn on" : "Pause"}>
                  <i />
                </button>
                <div className="cron-main">
                  <div className="cron-when">
                    {describe(it.sched)} {it.note && <span className="cron-note">· {it.note}</span>}
                  </div>
                  <div className="cron-cmd" title={it.cmd}>
                    {it.cmd}
                  </div>
                </div>
                <code className="cron-sched">{it.sched}</code>
                <button className="tbtn" title="Edit" onClick={() => setForm({ index: i })}>
                  <UiIcon name="settings" size={14} />
                </button>
                <button className="tbtn danger" title="Delete" onClick={() => setDel(i)}>
                  <UiIcon name="trash" size={14} />
                </button>
              </div>
            ))}
          </div>
        </>
      )}

      {tab === "timers" && (
        <>
          <p className="muted small">systemd timers are the modern alternative to cron. Many system tasks (updates, log cleanup, certificates) run this way.</p>
          <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Timer</th>
                <th>Next run</th>
                <th>Last run</th>
                <th>Starts</th>
              </tr>
            </thead>
            <tbody>
              {(info?.timers || []).map((t) => (
                <tr key={t.unit}>
                  <td>
                    <b>{t.unit.replace(/\.timer$/, "")}</b>
                    <div className="muted small">{t.desc}</div>
                  </td>
                  <td>{t.next || "—"}</td>
                  <td>{t.last || "—"}</td>
                  <td className="mono">{t.runs}</td>
                </tr>
              ))}
              {info && info.timers.length === 0 && (
                <tr>
                  <td colSpan="4" className="muted">
                    No timers found.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
          </div>
          {info?.system?.length > 0 && (
            <>
              <h4 className="cron-h">Built-in cron folders</h4>
              <div className="cron-sys">
                {info.system.map((s) => (
                  <code key={s}>/etc/{s}</code>
                ))}
              </div>
            </>
          )}
        </>
      )}

      {tab === "history" && (
        <>
          <div className="cron-bar">
            <span className="muted small">Recent cron activity from the system log.</span>
            <button className="btn sm" onClick={() => api.cronLogs(id).then(setLogs).catch((e) => setLogs(errText(e)))}>
              Refresh
            </button>
          </div>
          <pre className="log term-log" style={{ maxHeight: 420 }}>
            {logs || "No cron entries in the log yet."}
          </pre>
        </>
      )}

      {form && <JobForm initial={form.index === null ? null : items[form.index]} onClose={() => setForm(null)} onSave={save} />}

      {raw !== null && (
        <Modal
          title={`crontab for ${scope === "root" ? "root" : session.user}`}
          form
          onClose={() => setRaw(null)}
          footer={
            <>
              <button className="btn" onClick={() => setRaw(null)}>
                Cancel
              </button>
              <button
                className="btn primary"
                onClick={async () => {
                  const text = raw;
                  setRaw(null);
                  await commit(parseCron(text), "Crontab saved");
                }}
              >
                Save
              </button>
            </>
          }
        >
          <textarea className="mono raw-area" spellCheck="false" value={raw} onChange={(e) => setRaw(e.target.value)} />
          <p className="muted small" style={{ margin: "8px 0 0" }}>
            The server checks the syntax when saving. The previous version is kept in ~/.edgepane-crontab.bak.
          </p>
        </Modal>
      )}

      {del !== null && (
        <Modal
          title="Delete this task?"
          form
          onClose={() => setDel(null)}
          footer={
            <>
              <button className="btn" onClick={() => setDel(null)}>
                Cancel
              </button>
              <button
                className="btn danger-fill"
                onClick={() => {
                  const next = items.filter((_, k) => k !== del);
                  setDel(null);
                  commit(next, "Task deleted");
                }}
              >
                Delete
              </button>
            </>
          }
        >
          <p>
            <b>{describe(items[del].sched)}</b>
            <br />
            <code>{items[del].cmd}</code>
          </p>
        </Modal>
      )}
    </div>
  );
}
