import { useCallback, useEffect, useState } from "react";
import { api, errText, save } from "../api.ts";
import { JobPanel, useJob } from "../components/Job.tsx";
import { UiIcon } from "../components/Icons.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { ago, bytes, pad2 } from "../lib/format.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { BackupDb, BackupDiscovered, BackupItem, BackupJob, BackupView } from "../types/ops.ts";

const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

const blank = (): BackupJob => ({ id: "", name: "", paths: [], databases: [], volumes: [], dest: "/var/backups/edgepane", keep: 7, schedule: { kind: "daily", hour: 2, minute: 30, weekday: 0 } });

const scheduleText = (s: BackupJob["schedule"]) =>
  s.kind === "off" ? "Only when you press Run" : s.kind === "hourly" ? `Every hour at :${pad2(s.minute)}` : s.kind === "daily" ? `Every day at ${pad2(s.hour)}:${pad2(s.minute)}` : `Every ${DAYS[s.weekday]} at ${pad2(s.hour)}:${pad2(s.minute)}`;

const dbKey = (d: BackupDb) => `${d.engine}:${d.name}`;

/** Back up site folders and databases on the server, on a schedule or by hand, keep the last few, and restore from them. */
export default function Backups({ session, active, guard }: AppViewProps) {
  const id = session.id;
  const toast = useToast();
  const [jobs, setJobs] = useState<BackupView[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [editing, setEditing] = useState<BackupJob | null>(null);
  const [restoring, setRestoring] = useState<BackupView | null>(null);
  const [removing, setRemoving] = useState<BackupView | null>(null);

  const load = useCallback(async () => {
    try {
      setJobs(await api.backupJobs(id));
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setLoaded(true);
    }
  }, [id, toast]);

  const { job, running, start, dismiss } = useJob(() => void load());
  useEffect(() => {
    guard(() => {
      if (running) toast(`Wait for the backup or restore on ${session.label} to finish.`, "error");
      return !running;
    });
  }, [guard, running, session.label, toast]);

  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const run = (j: BackupView) => start(`Backing up ${j.name}`, (run) => api.backupRun(id, j.id, run));

  const del = async (j: BackupView) => {
    try {
      await api.backupDelete(id, j.id);
      toast(`Removed “${j.name}”. Backups already made were kept on the server.`);
      setRemoving(null);
      load();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  return (
    <div className="page svc-page">
      <div className="chips">
        <div className="chip">
          <b>{jobs.length}</b> {jobs.length === 1 ? "backup" : "backups"}
        </div>
        <div className={`chip ${jobs.some((j) => j.status && !j.status.ok) ? "bad" : ""}`}>
          <b>{jobs.filter((j) => j.status && !j.status.ok).length}</b> failing
        </div>
      </div>
      <div className="toolbar">
        <span className="muted small">Backups are made on {session.label} and kept in a folder there. Copy important ones to another place too.</span>
        <span className="grow" />
        <button className="btn primary" onClick={() => setEditing(blank())}>
          <UiIcon name="plus" size={14} /> New backup
        </button>
      </div>

      <JobPanel job={job} onDismiss={dismiss} />

      <div className="svc-list">
        {loaded && jobs.length === 0 && <div className="empty">No backups yet. Choose New backup to protect a website folder or a database.</div>}
        {jobs.map((j) => (
          <div key={j.id} className="svc bk">
            <span className={`dot ${j.status ? (j.status.ok ? "ok" : "bad") : ""}`} title={j.status ? (j.status.ok ? "Last run worked" : "Last run failed") : "Never run"} />
            <div className="svc-main">
              <div className="svc-name">{j.name}</div>
              <div className="svc-desc">
                {[...j.paths.map((p) => p), ...j.databases.map((d) => `${d.name} (${d.engine === "postgres" ? "PostgreSQL" : "MySQL"})`), ...(j.volumes || []).map((v) => `volume ${v}`)].join(" · ")}
              </div>
              <div className="svc-desc">
                {scheduleText(j.schedule)}
                {j.schedule.kind !== "off" && !j.scheduled && <span className="pill bad"> schedule missing on the server, save to reinstall</span>} · keeps {j.keep}
              </div>
              <div className="svc-desc">
                {j.status ? (j.status.ok ? `Last backup ${ago(j.status.at)} ago · ${bytes(j.status.bytes)} · ${j.status.secs}s` : `Failed ${ago(j.status.at)} ago: ${j.status.message}`) : "Not run yet"}
              </div>
            </div>
            <div className="svc-actions">
              <button className="btn sm primary" disabled={running} onClick={() => run(j)}>
                Run now
              </button>
              <button className="btn sm" disabled={running} onClick={() => setRestoring(j)}>
                Restore
              </button>
              <button className="btn sm ghost" onClick={() => setEditing({ id: j.id, name: j.name, paths: j.paths, databases: j.databases, volumes: j.volumes || [], dest: j.dest, keep: j.keep, schedule: j.schedule })}>
                Edit
              </button>
              <button className="btn sm ghost" disabled={running} onClick={() => setRemoving(j)}>
                Delete
              </button>
            </div>
          </div>
        ))}
      </div>

      {editing && <EditBackup id={id} initial={editing} onClose={() => setEditing(null)} onSaved={() => (setEditing(null), load())} />}
      {restoring && (
        <RestoreBackup
          id={id}
          server={session.label}
          job={restoring}
          onClose={() => setRestoring(null)}
          onStart={(title, begin) => {
            setRestoring(null);
            start(title, begin);
          }}
        />
      )}
      {removing && (
        <Modal
          title="Delete this backup job?"
          onClose={() => setRemoving(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setRemoving(null)}>
                Cancel
              </button>
              <button className="btn danger" onClick={() => del(removing)}>
                Delete job
              </button>
            </>
          }
        >
          <p>
            “{removing.name}” will stop running and its schedule is removed from the server. The backups already made stay in <span className="mono">{removing.dest}/{removing.id}</span> until you delete them.
          </p>
        </Modal>
      )}
    </div>
  );
}

function EditBackup({ id, initial, onClose, onSaved }: { id: string; initial: BackupJob; onClose: () => void; onSaved: () => void }) {
  const toast = useToast();
  const [f, setF] = useState<BackupJob>(initial);
  const [pathsText, setPathsText] = useState(initial.paths.join("\n"));
  const [found, setFound] = useState<BackupDiscovered | null>(null);
  const [vols, setVols] = useState<string[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api.backupDiscover(id).then(setFound).catch(() => setFound({ paths: [], databases: [], hasCron: true }));
    // Docker volumes, when Docker is there
    api.dockerStorage(id).then((s) => setVols(s.volumes.map((v) => v.name))).catch(() => {});
  }, [id]);

  const paths = pathsText.split("\n").map((p) => p.trim()).filter(Boolean);
  const addPath = (p: string) => !paths.includes(p) && setPathsText([...paths, p].join("\n"));
  const hasDb = (d: BackupDb) => f.databases.some((x) => dbKey(x) === dbKey(d));
  const toggleDb = (d: BackupDb) => setF({ ...f, databases: hasDb(d) ? f.databases.filter((x) => dbKey(x) !== dbKey(d)) : [...f.databases, d] });
  const sched = (patch: Partial<BackupJob["schedule"]>) => setF({ ...f, schedule: { ...f.schedule, ...patch } });
  // databases already in the job but not found now (or found list not loaded) stay visible
  const dbList = [...(found?.databases || []), ...f.databases.filter((d) => !(found?.databases || []).some((x) => dbKey(x) === dbKey(d)))];

  const submit = async () => {
    setBusy(true);
    setError("");
    try {
      await api.backupSave(id, { ...f, paths, keep: Number(f.keep) || 7 });
      toast(f.schedule.kind === "off" ? "Backup saved." : "Backup saved and scheduled on the server.");
      onSaved();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      title={initial.id ? "Edit backup" : "New backup"}
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={busy} onClick={submit}>
            {busy ? "Saving…" : "Save"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field span2">
          <span>Name</span>
          <input value={f.name} placeholder="Shop website" onChange={(e) => setF({ ...f, name: e.target.value })} />
        </label>
        <label className="field span2">
          <span>Folders to back up</span>
          <textarea rows={3} spellCheck={false} value={pathsText} placeholder={"/var/www/shop\n/etc/nginx"} onChange={(e) => setPathsText(e.target.value)} />
          {found && found.paths.length > 0 && (
            <div className="bk-suggest">
              {found.paths.map((p) => (
                <button key={p} type="button" className={`pill ${paths.includes(p) ? "ok" : ""}`} onClick={() => addPath(p)} title="Add this folder">
                  + {p}
                </button>
              ))}
            </div>
          )}
        </label>
        <div className="field span2">
          <span>Databases</span>
          {!found ? (
            <em>Looking for databases…</em>
          ) : dbList.length === 0 ? (
            <em>No MySQL, MariaDB or PostgreSQL databases were found on this server.</em>
          ) : (
            <div className="bk-dbs">
              {dbList.map((d) => (
                <label key={dbKey(d)}>
                  <input type="checkbox" checked={hasDb(d)} onChange={() => toggleDb(d)} />
                  {d.name} <span className="muted small">{d.engine === "postgres" ? "PostgreSQL" : "MySQL"}</span>
                </label>
              ))}
            </div>
          )}
        </div>
        {(vols.length > 0 || f.volumes.length > 0) && (
          <div className="field span2">
            <span>Docker volumes</span>
            <div className="bk-dbs">
              {[...new Set([...vols, ...f.volumes])].map((v) => (
                <label key={v}>
                  <input type="checkbox" checked={f.volumes.includes(v)} onChange={() => setF({ ...f, volumes: f.volumes.includes(v) ? f.volumes.filter((x) => x !== v) : [...f.volumes, v] })} />
                  <span className="mono">{v}</span>
                </label>
              ))}
            </div>
            <span className="muted small">For a consistent copy of a database volume, stop its container first or back up the database itself.</span>
          </div>
        )}
        <label className="field">
          <span>When</span>
          <select value={f.schedule.kind} onChange={(e) => sched({ kind: e.target.value as BackupJob["schedule"]["kind"] })}>
            <option value="off">Only when I press Run</option>
            <option value="hourly">Every hour</option>
            <option value="daily">Every day</option>
            <option value="weekly">Every week</option>
          </select>
        </label>
        {f.schedule.kind !== "off" && (
          <div className="field">
            <span>At</span>
            <div className="bk-time">
              {f.schedule.kind === "weekly" && (
                <select value={f.schedule.weekday} onChange={(e) => sched({ weekday: Number(e.target.value) })}>
                  {DAYS.map((d, i) => (
                    <option key={d} value={i}>
                      {d}
                    </option>
                  ))}
                </select>
              )}
              {f.schedule.kind !== "hourly" && (
                <select value={f.schedule.hour} onChange={(e) => sched({ hour: Number(e.target.value) })}>
                  {Array.from({ length: 24 }, (_, h) => (
                    <option key={h} value={h}>
                      {pad2(h)}
                    </option>
                  ))}
                </select>
              )}
              <select value={f.schedule.minute} onChange={(e) => sched({ minute: Number(e.target.value) })}>
                {[0, 15, 30, 45].map((m) => (
                  <option key={m} value={m}>
                    :{pad2(m)}
                  </option>
                ))}
              </select>
            </div>
          </div>
        )}
        <label className="field">
          <span>Keep the last</span>
          <input type="number" min={1} max={60} value={f.keep} onChange={(e) => setF({ ...f, keep: Number(e.target.value) })} />
        </label>
        <label className="field">
          <span>Stored in (on the server)</span>
          <input value={f.dest} spellCheck={false} onChange={(e) => setF({ ...f, dest: e.target.value })} />
        </label>
      </div>
      {found && !found.hasCron && f.schedule.kind !== "off" && <div className="error-box">cron is not installed on this server, so a schedule cannot be set. Install cron from the Software app first.</div>}
      {f.schedule.kind !== "off" && <p className="muted small">A schedule installs a small script and a cron entry on the server, so backups also run while EdgePane is closed. Both are removed if you delete the backup.</p>}
      {error && <div className="error-box">{error}</div>}
    </Modal>
  );
}

function RestoreBackup({ id, server, job, onClose, onStart }: { id: string; server: string; job: BackupView; onClose: () => void; onStart: (title: string, begin: (run: string) => Promise<unknown>) => void }) {
  const toast = useToast();
  const [items, setItems] = useState<BackupItem[] | null>(null);
  const [stamp, setStamp] = useState("");
  const [files, setFiles] = useState(job.paths.length > 0);
  const [dbs, setDbs] = useState<BackupDb[]>([]);
  const [volumes, setVolumes] = useState<string[]>([]);
  const [original, setOriginal] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [loadError, setLoadError] = useState("");
  const selectBackup = (value: string) => {
    setStamp(value);
    setOriginal(false);
    setDbs([]);
    setVolumes([]);
    setFiles(true);
  };

  const load = useCallback(() => {
    setLoadError("");
    setItems(null);
    api
      .backupList(id, job.id)
      .then((l) => {
        setItems(l);
        setStamp((s) => (l.some((x) => x.stamp === s) ? s : l[0]?.stamp || ""));
      })
      .catch((e) => setLoadError(errText(e)))
      .finally(() => setDeleting(false));
  }, [id, job.id]);
  useEffect(load, [load]);

  const item = items?.find((x) => x.stamp === stamp);
  const hasFiles = !!item?.files.includes("files.tar.gz");
  const dbOf = (d: BackupDb) => item?.files.includes(`db-${d.engine}-${d.name}.sql.gz`);
  const when = (s: string) => `${s.slice(0, 4)}-${s.slice(4, 6)}-${s.slice(6, 8)} ${s.slice(9, 11)}:${s.slice(11, 13)}`;
  const volOf = (v: string) => item?.files.includes(`vol-${v}.tar.gz`);
  const nothing = !(files && hasFiles) && dbs.length === 0 && volumes.length === 0;
  const overwrite = original && ((files && hasFiles) || volumes.length > 0);
  const destructive = overwrite || dbs.length > 0;

  const go = () => {
    if (!item || nothing || deleting) return;
    const affected = [
      ...(overwrite && files && hasFiles ? job.paths : []),
      ...(overwrite ? volumes.map((v) => `Docker volume ${v}`) : []),
      ...dbs.map((d) => `${d.engine} database ${d.name}`),
    ];
    if (destructive && !confirm(`Overwrite current data on ${server} with the backup from ${when(stamp)}?\n\n${affected.join("\n")}\n\nThis cannot be undone.`)) return;
    onStart(`Restoring ${job.name} (${when(stamp)})`, (run) => api.backupRestore(id, job.id, stamp, { files: files && hasFiles, databases: dbs, volumes, toOriginal: overwrite }, run));
  };

  const download = async (name: string) => {
    const p = await save({ defaultPath: `${job.name}-${stamp}-${name}` });
    if (!p) return;
    try {
      await api.backupDownload(id, job.id, stamp, name, p);
      toast("Saved to this computer.");
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const remove = async () => {
    if (!item || deleting || !confirm(`Permanently delete the ${job.name} backup from ${when(stamp)} on ${server}?`)) return;
    setDeleting(true);
    try {
      await api.backupRemove(id, job.id, stamp);
      selectBackup("");
      load();
    } catch (e) {
      setDeleting(false);
      toast(errText(e), "error");
    }
  };

  return (
    <Modal
      title={`Restore · ${job.name}`}
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className={`btn ${destructive ? "danger" : "primary"}`} disabled={!item || nothing || deleting} onClick={go}>
            {destructive ? "Review overwrite" : "Restore"}
          </button>
        </>
      }
    >
      {loadError ? (
        <div className="error-box">{loadError} <button className="btn sm" onClick={load}>Retry</button></div>
      ) : items === null ? (
        <p className="hint">Reading the backups on the server…</p>
      ) : items.length === 0 ? (
        <p className="hint">There are no backups yet. Run the backup first.</p>
      ) : (
        <>
          <label className="field">
            <span>Backup</span>
            <select value={stamp} disabled={deleting} onChange={(e) => selectBackup(e.target.value)}>
              {items.map((x) => (
                <option key={x.stamp} value={x.stamp}>
                  {when(x.stamp)} · {bytes(x.kb * 1024)}
                </option>
              ))}
            </select>
          </label>
          <div className="bk-restore">
            {hasFiles && (
              <label>
                <input type="checkbox" checked={files} onChange={(e) => setFiles(e.target.checked)} /> Folders ({job.paths.join(", ")})
              </label>
            )}
            {(files && hasFiles || volumes.length > 0) && (
              <div className="bk-sub">
                <label>
                  <input type="radio" checked={!original} onChange={() => setOriginal(false)} /> Restore folders and volumes into a new directory under /tmp
                </label>
                <label>
                  <input type="radio" checked={original} onChange={() => setOriginal(true)} /> Overwrite the selected folders and volumes
                </label>
              </div>
            )}
            {(job.volumes || []).filter(volOf).map((v) => (
              <label key={v}>
                <input type="checkbox" checked={volumes.includes(v)} onChange={(e) => setVolumes(e.target.checked ? [...volumes, v] : volumes.filter((x) => x !== v))} /> Docker volume {v} <span className="muted small">{original ? "replaces its current data" : "goes to a new folder under /tmp"}</span>
              </label>
            ))}
            {job.databases.filter(dbOf).map((d) => (
              <label key={dbKey(d)}>
                <input type="checkbox" checked={dbs.some((x) => dbKey(x) === dbKey(d))} onChange={(e) => setDbs(e.target.checked ? [...dbs, d] : dbs.filter((x) => dbKey(x) !== dbKey(d)))} /> Database {d.name} <span className="muted small">replaces its current data</span>
              </label>
            ))}
          </div>
          {destructive && <div className="error-box">This restore will overwrite current data on {server}. Take a fresh backup first if you may need today’s data.</div>}
          <div className="bk-files">
            <span className="muted small">Download to this computer</span>
            {item?.files.filter((n) => n !== "manifest.txt").map((n) => (
              <button key={n} className="pill" onClick={() => download(n)} title="Save this file to this computer">
                ↓ {n}
              </button>
            ))}
            <span className="grow" />
            <button className="btn sm ghost" disabled={deleting} onClick={remove} title="Delete this one backup from the server">
              Delete this backup
            </button>
          </div>
        </>
      )}
    </Modal>
  );
}
