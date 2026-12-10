import { useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../../api.ts";
import { UiIcon } from "../../components/Icons.tsx";
import LogsModal from "../../components/LogsModal.tsx";
import Modal from "../../components/Modal.tsx";
import { cleanSpec, defaultSpec, fmtMem, fmtUptime, fromProject, sitesOnPorts, specProblem, tone } from "../../lib/pm2.ts";
import type { Pm2Group } from "../../lib/pm2.ts";
import type { Site } from "../../types/manage.ts";
import type { AppSpec, Pm2Project, Pm2Proc } from "../../types/ops.ts";
import AppSpecForm from "../AppSpecForm.tsx";

/** Start an app that is already on the server. */
export function StartDialog({ id, user, onClose, onStart }: { id: string; user: string; onClose: () => void; onStart: (dir: string, spec: AppSpec) => void }) {
  const [dir, setDir] = useState("");
  const [project, setProject] = useState<Pm2Project | null>(null);
  const [looking, setLooking] = useState(false);
  const [lookErr, setLookErr] = useState("");
  const [spec, setSpec] = useState<AppSpec>(defaultSpec());
  const looked = useRef("");

  const look = async () => {
    const d = dir.trim().replace(/\/+$/, "");
    if (!d.startsWith("/") || looked.current === d) return;
    looked.current = d;
    setLooking(true);
    setLookErr("");
    try {
      const p = await api.pm2Project(id, user, d);
      setProject(p);
      if (p.exists) setSpec((s) => fromProject(p, s));
    } catch (e) {
      setProject(null);
      setLookErr(errText(e));
    } finally {
      setLooking(false);
    }
  };

  const clean = cleanSpec(spec);
  const problem = !dir.trim().startsWith("/") ? "Enter the full path of the app's folder." : project && !project.exists ? "That folder does not exist on the server." : specProblem(clean);

  return (
    <Modal
      title="Start an app"
      onClose={onClose}
      form
      wide
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!!problem || looking} title={problem || ""} onClick={() => onStart(dir.trim().replace(/\/+$/, ""), clean)}>
            Start
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field span2">
          <span>App folder on the server</span>
          <input autoFocus value={dir} spellCheck={false} placeholder="/var/www/my-app" onChange={(e) => setDir(e.target.value)} onBlur={() => void look()} onKeyDown={(e) => e.key === "Enter" && void look()} />
          {looking && <em>Looking in the folder…</em>}
          {!looking && project?.exists && <em>Found {project.hasPackage ? "package.json" : "the folder"}{project.git ? ", a Git repository" : ""}{project.installed ? ", dependencies already installed" : ""}.</em>}
          {!looking && project && !project.exists && <em className="pm-bad">That folder does not exist on the server.</em>}
          {lookErr && <em className="pm-bad">{lookErr}</em>}
        </label>
      </div>
      <p className="muted small" style={{ marginTop: 10 }}>The app runs as {user}. For a new website with its own domain, use New website in the Websites app instead.</p>
      <AppSpecForm spec={spec} onChange={setSpec} project={project?.exists ? project : null} />
      {problem && dir.trim() && <p className="muted small">{problem}</p>}
    </Modal>
  );
}

export function RedeployDialog({ group, onClose, onGo }: { group: Pm2Group; onClose: () => void; onGo: (install: boolean, build: string | null) => void }) {
  const [install, setInstall] = useState(true);
  const [build, setBuild] = useState("");
  return (
    <Modal
      title={`Redeploy ${group.name}`}
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={/[\r\n]/.test(build)} onClick={() => onGo(install, build.trim() || null)}>
            Redeploy
          </button>
        </>
      }
    >
      <p>Pulls the latest code in {group.cwd}, then reloads the app. If the pull does not apply cleanly nothing is changed and the app keeps running.</p>
      <div className="form-grid">
        <div className="field">
          <span>Install dependencies</span>
          <div className="app-toggle">
            <button type="button" className={`switch ${install ? "on" : ""}`} aria-pressed={install} aria-label="Install dependencies" onClick={() => setInstall(!install)}>
              <i />
            </button>
          </div>
        </div>
        <label className="field">
          <span>Build command (optional)</span>
          <input value={build} spellCheck={false} placeholder="npm run build" onChange={(e) => setBuild(e.target.value)} />
        </label>
      </div>
    </Modal>
  );
}

export function ScaleDialog({ group, onClose, onGo }: { group: Pm2Group; onClose: () => void; onGo: (n: number) => void }) {
  const [n, setN] = useState(String(group.count));
  const v = Number(n);
  const ok = Number.isInteger(v) && v >= 1 && v <= 64;
  return (
    <Modal
      title={`Workers for ${group.name}`}
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok || v === group.count} onClick={() => onGo(v)}>
            Apply
          </button>
        </>
      }
    >
      <label className="field">
        <span>Number of workers</span>
        <input autoFocus value={n} inputMode="numeric" onChange={(e) => setN(e.target.value.replace(/\D/g, ""))} />
        <em>Now {group.count}. PM2 adds or removes workers without restarting the others.</em>
      </label>
    </Modal>
  );
}

export function LogsDialog({ id, user, group, onClose }: { id: string; user: string; group: Pm2Group; onClose: () => void }) {
  const [pick, setPick] = useState(group.procs[0].id);
  const [stream, setStream] = useState<"out" | "err">("out");
  const proc: Pm2Proc = group.procs.find((p) => p.id === pick) ?? group.procs[0];
  const path = stream === "out" ? proc.outLog : proc.errLog;

  return (
    <LogsModal
      title={`Logs · ${group.name}`}
      load={(tail) => (path ? api.pm2Logs(id, user, proc.id, path, tail) : Promise.resolve("(this app has no log file of this kind)"))}
      deps={[id, user, proc.id, path]}
      leading={
        <>
          <div className="seg">
            <button className={stream === "out" ? "on" : ""} onClick={() => setStream("out")}>
              Output
            </button>
            <button className={stream === "err" ? "on" : ""} onClick={() => setStream("err")}>
              Errors
            </button>
          </div>
          {group.count > 1 && (
            <select className="dk-tail" value={pick} onChange={(e) => setPick(Number(e.target.value))} aria-label="Worker">
              {group.procs.map((p) => (
                <option key={p.id} value={p.id}>
                  worker {p.id}
                </option>
              ))}
            </select>
          )}
        </>
      }
      onClose={onClose}
    />
  );
}

export function DetailsDialog({
  group,
  sites,
  onClose,
  onFiles,
  onTerminal,
  onDomain,
  onScale,
  onFlush,
  onDelete,
}: {
  group?: Pm2Group;
  sites: Site[];
  onClose: () => void;
  onFiles: (g: Pm2Group) => void;
  onTerminal: (g: Pm2Group) => void;
  onDomain: (g: Pm2Group) => void;
  onScale: (g: Pm2Group) => void;
  onFlush: (g: Pm2Group) => void;
  onDelete: (g: Pm2Group) => void;
}) {
  const [envFilter, setEnvFilter] = useState("");
  if (!group) {
    return (
      <Modal title="Details" onClose={onClose} footer={<button className="btn" onClick={onClose}>Close</button>}>
        <p>This app is no longer in PM2.</p>
      </Modal>
    );
  }
  const p = group.procs[0];
  const web = sitesOnPorts(group.ports, sites);
  const row = (k: string, v: ReactNode) => (
    <div className="dk-kv">
      <span>{k}</span>
      <div>{v}</div>
    </div>
  );
  const env = p.env.filter((e) => !envFilter || e.name.toLowerCase().includes(envFilter.toLowerCase()));
  return (
    <Modal
      title={`Details · ${group.name}`}
      onClose={onClose}
      wide
      footer={
        <>
          <button className="btn sm" onClick={() => onFiles(group)}>
            <UiIcon name="folder" size={13} /> Files
          </button>
          <button className="btn sm" onClick={() => onTerminal(group)}>
            <UiIcon name="terminal" size={13} /> Terminal
          </button>
          <button className="btn sm" onClick={() => onDomain(group)} title={group.ports.length ? "Put a domain in front of this app" : "No listening port was found"}>
            <UiIcon name="websites" size={13} /> Add a domain
          </button>
          {group.mode === "cluster" && (
            <button className="btn sm" onClick={() => onScale(group)}>
              Workers…
            </button>
          )}
          <button className="btn sm ghost" onClick={() => onFlush(group)} title="Empty the log files">
            Empty logs
          </button>
          <span className="grow" />
          <button className="btn sm danger" onClick={() => onDelete(group)}>
            Delete
          </button>
          <button className="btn" onClick={onClose}>
            Close
          </button>
        </>
      }
    >
      <div className="dk-details">
        {row("Status", <span className={`pill ${tone(group.status)}`}>{group.status}</span>)}
        {row("Running for", fmtUptime(group.uptime))}
        {row("Restarts", `${group.restarts}${p.unstable ? ` · ${p.unstable} counted as crashes` : ""}`)}
        {row("CPU and memory", `${group.cpu.toFixed(1)}% · ${fmtMem(group.mem)}${p.maxMemory ? ` · restarts above ${fmtMem(p.maxMemory)}` : ""}`)}
        {row("Mode", group.mode === "cluster" ? `cluster, ${group.count} worker${group.count === 1 ? "" : "s"}` : "single process")}
        {row("Runs", <span className="mono">{p.script}{p.args ? ` ${p.args}` : ""}</span>)}
        {row("Folder", <span className="mono">{p.cwd}</span>)}
        {row("Interpreter", `${p.interpreter || "none"}${p.nodeVersion ? ` · Node ${p.nodeVersion}` : ""}${p.nodeArgs ? ` · ${p.nodeArgs}` : ""}`)}
        {p.git && row("Git", p.git)}
        {row("Restarts", `${p.autorestart ? "when it crashes" : "never by itself"}${p.watch ? ", and when files change" : ""}`)}
        {row("Listens on", group.ports.length ? group.ports.map((x) => <span key={x} className="mono pm-port">:{x}</span>) : "nothing found")}
        {row("Websites", web.length ? web.map((s) => <div key={s.id}>{s.domains.join(", ") || s.name}</div>) : "none point at it")}
        {row("Logs", <><div className="mono">{p.outLog}</div><div className="mono">{p.errLog}</div></>)}
        <div className="dk-kv">
          <span>Environment</span>
          <div>
            {p.env.length === 0 ? (
              "none"
            ) : (
              <>
                <input className="pm-envfilter" placeholder={`Filter ${p.env.length} variables`} value={envFilter} onChange={(e) => setEnvFilter(e.target.value)} />
                <div className="pm-env">
                  {env.map((e) => (
                    <div key={e.name} className="mono">
                      {e.name}={e.value}
                    </div>
                  ))}
                  {env.length === 0 && <span className="muted">No variable matches.</span>}
                </div>
              </>
            )}
          </div>
        </div>
        <p className="muted small">Values of variables that look like passwords, keys or tokens are hidden. PM2 keeps the whole environment the app was started with.</p>
      </div>
    </Modal>
  );
}
