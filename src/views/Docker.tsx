import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import { JobPanel, useJob } from "../components/Job.tsx";
import { UiIcon } from "../components/Icons.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import type { AppViewProps } from "../os/registry.tsx";
import type { CleanupItem, DockerContainer, DockerImage, DockerInspect, DockerStat, DockerStatus, DockerStorage, DockerSwarm } from "../types/ops.ts";

type Tab = "containers" | "compose" | "images" | "storage" | "swarm";

const dotOf = (c: DockerContainer) => (c.state === "running" ? (c.health === "unhealthy" ? "bad" : "ok") : c.state === "restarting" ? "bad" : c.state === "paused" ? "warn" : "");

/** Containers, Compose projects, images and volumes on a server that runs Docker (or Podman). */
export default function Docker({ session, active, openApp }: AppViewProps) {
  const id = session.id;
  const toast = useToast();
  const [status, setStatus] = useState<DockerStatus | null>(null);
  const [tab, setTab] = useState<Tab>("containers");
  const [containers, setContainers] = useState<DockerContainer[]>([]);
  const [stats, setStats] = useState<Record<string, DockerStat>>({});
  const [images, setImages] = useState<DockerImage[]>([]);
  const [storage, setStorage] = useState<DockerStorage | null>(null);
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState("");
  const [logs, setLogs] = useState<string | null>(null);
  const [details, setDetails] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<{ title: string; body: ReactNode; label: string; run: () => Promise<unknown> } | null>(null);
  const [cleanup, setCleanup] = useState<"containers" | "images" | "volumes" | null>(null);
  const [pull, setPull] = useState("");
  const [swarm, setSwarm] = useState<DockerSwarm | null>(null);
  const [building, setBuilding] = useState(false);
  const [registries, setRegistries] = useState(false);
  const [svcLogs, setSvcLogs] = useState<string | null>(null);
  const [scaling, setScaling] = useState<{ name: string; n: string } | null>(null);

  const ready = !!status?.installed && !status.denied && !status.error;

  const loadStatus = useCallback(async () => {
    try {
      setStatus(await api.dockerStatus(id));
    } catch (e) {
      setStatus({ installed: true, bin: "", version: "", denied: false, error: errText(e), sudo: false, compose: false });
    }
  }, [id]);

  const loadContainers = useCallback(() => api.dockerContainers(id).then(setContainers).catch((e) => toast(errText(e), "error")), [id, toast]);
  const loadImages = useCallback(() => api.dockerImages(id).then(setImages).catch((e) => toast(errText(e), "error")), [id, toast]);
  const loadSwarm = useCallback(() => api.dockerSwarm(id).then(setSwarm).catch(() => setSwarm(null)), [id]);
  const loadStorage = useCallback(() => api.dockerStorage(id).then(setStorage).catch((e) => toast(errText(e), "error")), [id, toast]);

  const { job, running, start, dismiss } = useJob(() => {
    void loadContainers();
    void loadImages();
  });

  useEffect(() => {
    if (active) void loadStatus();
  }, [active, loadStatus]);

  // the containers refresh by themselves while this window is in front
  useEffect(() => {
    if (!active || !ready) return;
    void loadContainers();
    const t = setInterval(loadContainers, 5000);
    return () => clearInterval(t);
  }, [active, ready, loadContainers]);

  const anyRunning = containers.some((c) => c.state === "running");
  useEffect(() => {
    if (!active || !ready || tab !== "containers" || !anyRunning) return;
    let stop = false;
    const tick = () =>
      api
        .dockerStats(id)
        .then((l) => !stop && setStats(Object.fromEntries(l.map((s) => [s.name, s]))))
        .catch(() => {});
    tick();
    const t = setInterval(tick, 8000);
    return () => {
      stop = true;
      clearInterval(t);
    };
  }, [active, ready, tab, anyRunning, id]);

  useEffect(() => {
    if (!active || !ready) return;
    if (tab === "images") void loadImages();
    if (tab === "storage") void loadStorage();
    if (tab === "swarm") void loadSwarm();
  }, [active, ready, tab, loadImages, loadStorage, loadSwarm]);

  // the Swarm tab only exists on a server that belongs to a swarm
  useEffect(() => {
    if (active && ready) void loadSwarm();
  }, [active, ready, loadSwarm]);

  const editCompose = async (project: string) => {
    try {
      const { files } = await api.dockerComposeFiles(id, project);
      if (!files.length) return toast("This project has no compose file path on record.", "error");
      openApp("editor", { path: files[0] });
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const svc = async (name: string, action: string, replicas: number | null, done: string) => {
    try {
      await api.dockerServiceAction(id, name, action, replicas);
      toast(`${name}: ${done}`);
      await loadSwarm();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const act = async (c: DockerContainer, action: string, done: string) => {
    setBusy(c.name);
    try {
      await api.dockerAction(id, c.name, action);
      toast(`${c.name}: ${done}`);
      await loadContainers();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy("");
    }
  };

  const shell = async (c: DockerContainer) => {
    try {
      openApp("terminal", { cmd: await api.dockerExecCmd(id, c.name) });
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const projects = useMemo(() => {
    const m = new Map<string, DockerContainer[]>();
    for (const c of containers) if (c.project) m.set(c.project, [...(m.get(c.project) || []), c]);
    return [...m.entries()].sort((a, b) => a[0].localeCompare(b[0]));
  }, [containers]);

  const shown = containers.filter((c) => !filter || `${c.name} ${c.image} ${c.project || ""}`.toLowerCase().includes(filter.toLowerCase()));
  const upCount = containers.filter((c) => c.state === "running").length;

  const compose = (project: string, action: string, label: string) => {
    const go = () => start(`${label}: ${project}`, (run) => api.dockerCompose(id, project, action, run));
    if (action === "up" || action === "pull" || action === "start" || action === "validate") return go();
    const list = (projects.find((p) => p[0] === project)?.[1] || []).map((c) => c.name).join(", ");
    setConfirm({
      title: `${label} project “${project}”?`,
      body: action === "down" ? <p>This stops and removes the containers of this project ({list}). Volumes and images are kept, so <b>docker compose up</b> brings it back.</p> : <p>This {action === "stop" ? "stops" : "restarts"} every container of this project ({list}), so the services are unavailable for a moment.</p>,
      label,
      run: async () => go(),
    });
  };

  // ---- not usable yet
  if (!status) return <div className="page svc-page"><p className="hint">Looking for Docker on this server…</p></div>;
  if (!status.installed)
    return (
      <div className="page svc-page">
        <div className="empty-state">
          <UiIcon name="services" size={28} />
          <h3>Docker is not installed on this server</h3>
          <p>Install it from the Software app, or follow the install guide for your Linux version at docs.docker.com/engine/install. Podman works too.</p>
          <button className="btn" onClick={() => void loadStatus()}>
            Check again
          </button>
        </div>
      </div>
    );
  if (status.denied || status.error)
    return (
      <div className="page svc-page">
        <div className="empty-state">
          <UiIcon name="shield" size={28} />
          <h3>{status.denied ? "This user cannot use Docker" : "Docker is not answering"}</h3>
          <p>{status.denied ? `Add ${session.user} to the docker group (sudo usermod -aG docker ${session.user}) and sign in again, or sign in as an administrator.` : status.error}</p>
          <button className="btn" onClick={() => void loadStatus()}>
            Check again
          </button>
        </div>
      </div>
    );

  return (
    <div className="page svc-page">
      <div className="chips">
        <div className={`chip ${upCount ? "ok" : ""}`}>
          <b>{upCount}</b> running
        </div>
        <div className="chip">
          <b>{containers.length - upCount}</b> stopped
        </div>
        <div className={`chip ${containers.some((c) => c.state === "restarting" || c.health === "unhealthy") ? "bad" : ""}`}>
          <b>{containers.filter((c) => c.state === "restarting" || c.health === "unhealthy").length}</b> need attention
        </div>
        <span className="grow" />
        <span className="muted small">{status.version}</span>
      </div>

      <div className="toolbar">
        <div className="seg">
          {(["containers", "compose", "images", "storage", ...(swarm?.active ? ["swarm"] : [])] as Tab[]).map((t) => (
            <button key={t} className={tab === t ? "on" : ""} onClick={() => setTab(t)}>
              {t === "storage" ? "Volumes & networks" : t}
            </button>
          ))}
        </div>
        {tab === "containers" && <input className="dk-search" placeholder="Search containers" value={filter} onChange={(e) => setFilter(e.target.value)} />}
        <span className="grow" />
        {tab === "containers" && (
          <button className="btn sm" onClick={() => setCleanup("containers")}>
            Remove stopped…
          </button>
        )}
        {tab === "images" && (
          <>
            <button className="btn sm" onClick={() => setRegistries(true)}>
              Registries…
            </button>
            <button className="btn sm" onClick={() => setBuilding(true)}>
              Build image…
            </button>
            <button className="btn sm" onClick={() => setCleanup("images")}>
              Remove unused…
            </button>
          </>
        )}
        {tab === "storage" && (
          <button className="btn sm" onClick={() => setCleanup("volumes")}>
            Remove unused volumes…
          </button>
        )}
      </div>

      <JobPanel job={job} onDismiss={dismiss} />

      {tab === "containers" && (
        <div className="svc-list">
          {shown.length === 0 && <div className="empty">{containers.length ? "No container matches." : "No containers on this server."}</div>}
          {shown.map((c) => {
            const s = stats[c.name];
            const up = c.state === "running";
            return (
              <div key={c.id || c.name} className="svc">
                <span className={`dot ${dotOf(c)}`} title={c.status} />
                <div className="svc-main">
                  <div className="svc-name">
                    {c.name} {c.project && <span className="pill">{c.project}</span>}
                    {c.health === "unhealthy" && <span className="pill bad">unhealthy</span>}
                    {c.state === "restarting" && <span className="pill bad">restarting</span>}
                  </div>
                  <div className="svc-desc mono">{c.image}</div>
                  <div className="svc-desc">
                    {c.status}
                    {c.ports ? ` · ${c.ports}` : ""}
                  </div>
                </div>
                {up && s && (
                  <div className="dk-use" title="CPU and memory now">
                    <span>{s.cpu.toFixed(1)}% CPU</span>
                    <span>{s.memUsage}</span>
                  </div>
                )}
                <div className="svc-actions">
                  <button className="btn sm ghost" onClick={() => setLogs(c.name)}>
                    Logs
                  </button>
                  <button className="btn sm ghost" onClick={() => setDetails(c.name)}>
                    Details
                  </button>
                  {up && (
                    <button className="btn sm ghost" onClick={() => shell(c)} title="Open a shell inside this container in the Terminal">
                      Shell
                    </button>
                  )}
                  {up || c.state === "restarting" ? (
                    <>
                      <button className="btn sm" disabled={busy === c.name} onClick={() => act(c, "restart", "restarted")}>
                        Restart
                      </button>
                      <button className="btn sm" disabled={busy === c.name} onClick={() => setConfirm({ title: `Stop ${c.name}?`, body: <p>The service it runs becomes unavailable until you start it again.</p>, label: "Stop", run: () => act(c, "stop", "stopped") })}>
                        Stop
                      </button>
                    </>
                  ) : (
                    <>
                      <button className="btn sm primary" disabled={busy === c.name} onClick={() => act(c, "start", "started")}>
                        Start
                      </button>
                      <button className="btn sm ghost" disabled={busy === c.name} onClick={() => setConfirm({ title: `Remove ${c.name}?`, body: <p>The container is deleted. Its image and named volumes stay. Anything written only inside the container is lost.</p>, label: "Remove", run: () => act(c, "remove", "removed") })}>
                        Remove
                      </button>
                    </>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {tab === "compose" && (
        <div className="svc-list">
          {!status.compose && <div className="empty">Docker Compose is not installed on this server, so projects cannot be controlled from here.</div>}
          {status.compose && projects.length === 0 && <div className="empty">No Compose projects found. Containers started with “docker compose up” appear here as a project.</div>}
          {projects.map(([name, list]) => {
            const up = list.filter((c) => c.state === "running").length;
            return (
              <div key={name} className="svc">
                <span className={`dot ${up === list.length ? "ok" : up ? "warn" : ""}`} />
                <div className="svc-main">
                  <div className="svc-name">{name}</div>
                  <div className="svc-desc">
                    {up} of {list.length} running · {list.map((c) => c.name).join(", ")}
                  </div>
                </div>
                <div className="svc-actions">
                  <button className="btn sm ghost" onClick={() => editCompose(name)} title="Open the compose file in the editor">
                    Edit file
                  </button>
                  <button className="btn sm ghost" disabled={running || !status.compose} onClick={() => compose(name, "validate", "Check")} title="docker compose config: checks the file for mistakes">
                    Check
                  </button>
                  <button className="btn sm primary" disabled={running || !status.compose} onClick={() => compose(name, "up", "Start")} title="docker compose up -d">
                    Up
                  </button>
                  <button className="btn sm" disabled={running || !status.compose} onClick={() => compose(name, "pull", "Pull images")}>
                    Pull
                  </button>
                  <button className="btn sm" disabled={running || !status.compose} onClick={() => compose(name, "restart", "Restart")}>
                    Restart
                  </button>
                  <button className="btn sm" disabled={running || !status.compose} onClick={() => compose(name, "stop", "Stop")}>
                    Stop
                  </button>
                  <button className="btn sm ghost" disabled={running || !status.compose} onClick={() => compose(name, "down", "Take down")}>
                    Down
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {tab === "images" && (
        <>
          <form
            className="dk-pull"
            onSubmit={(e) => {
              e.preventDefault();
              const img = pull.trim();
              if (img) start(`Pulling ${img}`, (run) => api.dockerPull(id, img, run)).then(() => setPull(""));
            }}
          >
            <input value={pull} placeholder="Image to download, for example nginx:1.27" spellCheck={false} onChange={(e) => setPull(e.target.value)} />
            <button className="btn primary" disabled={running || !pull.trim()}>
              Pull
            </button>
          </form>
          <div className="svc-list">
            {images.length === 0 && <div className="empty">No images on this server.</div>}
            {images.map((i) => (
              <div key={i.id + i.repo + i.tag} className="svc">
                <div className="svc-main">
                  <div className="svc-name mono">{i.dangling ? "(untagged)" : `${i.repo}:${i.tag}`}</div>
                  <div className="svc-desc">
                    {i.id} · {i.size} · {i.created}
                  </div>
                </div>
                <div className="svc-actions">
                  <button
                    className="btn sm ghost"
                    onClick={() =>
                      setConfirm({
                        title: "Remove this image?",
                        body: <p>{i.dangling ? i.id : `${i.repo}:${i.tag}`} is deleted from the server. It fails if a container still uses it. It can be pulled again later.</p>,
                        label: "Remove",
                        run: async () => {
                          await api.dockerImageRemove(id, i.dangling ? i.id : `${i.repo}:${i.tag}`);
                          await loadImages();
                        },
                      })
                    }
                  >
                    Remove
                  </button>
                </div>
              </div>
            ))}
          </div>
        </>
      )}

      {tab === "storage" && (
        <div className="dk-storage">
          <h3>Volumes</h3>
          <div className="svc-list">
            {storage && storage.volumes.length === 0 && <div className="empty">No volumes.</div>}
            {storage?.volumes.map((v) => (
              <div key={v.name} className="svc">
                <div className="svc-main">
                  <div className="svc-name mono">{v.name}</div>
                  <div className="svc-desc">{v.driver}</div>
                </div>
                <span className={`pill ${v.unused ? "warn" : "ok"}`}>{v.unused ? "unused" : "in use"}</span>
              </div>
            ))}
          </div>
          <h3>Networks</h3>
          <div className="svc-list">
            {storage?.networks.map((n) => (
              <div key={n.id + n.name} className="svc">
                <div className="svc-main">
                  <div className="svc-name">{n.name}</div>
                  <div className="svc-desc">
                    {n.driver} · {n.scope}
                  </div>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {tab === "swarm" && swarm && (
        <div className="dk-storage">
          <h3>Services</h3>
          <div className="svc-list">
            {swarm.services.length === 0 && <div className="empty">{swarm.manager ? "No services in this swarm." : "This server is a worker in a swarm. Open the manager to see its services."}</div>}
            {swarm.services.map((s) => (
              <div key={s.id} className="svc">
                <span className={`dot ${s.replicas.split("/")[0] === s.replicas.split("/")[1] ? "ok" : "warn"}`} />
                <div className="svc-main">
                  <div className="svc-name">{s.name} <span className="pill">{s.mode}</span></div>
                  <div className="svc-desc mono">{s.image}</div>
                  <div className="svc-desc">{s.replicas} running{s.ports ? ` · ${s.ports}` : ""}</div>
                </div>
                <div className="svc-actions">
                  <button className="btn sm ghost" onClick={() => setSvcLogs(s.name)}>
                    Logs
                  </button>
                  {s.mode.startsWith("replicated") && (
                    <button className="btn sm" onClick={() => setScaling({ name: s.name, n: s.replicas.split("/")[1] || "1" })}>
                      Scale
                    </button>
                  )}
                  <button className="btn sm" onClick={() => setConfirm({ title: `Restart ${s.name}?`, body: <p>A rolling update replaces its tasks one by one with the same image.</p>, label: "Restart", run: () => svc(s.name, "restart", null, "restarting") })}>
                    Restart
                  </button>
                  <button className="btn sm ghost" onClick={() => setConfirm({ title: `Remove ${s.name}?`, body: <p>The service and all its tasks are removed from the swarm. Its image and volumes stay.</p>, label: "Remove", run: () => svc(s.name, "remove", null, "removed") })}>
                    Remove
                  </button>
                </div>
              </div>
            ))}
          </div>
          {swarm.nodes.length > 0 && (
            <>
              <h3>Nodes</h3>
              <div className="svc-list">
                {swarm.nodes.map((n) => (
                  <div key={n.id} className="svc">
                    <span className={`dot ${n.status === "Ready" && n.availability === "Active" ? "ok" : "warn"}`} />
                    <div className="svc-main">
                      <div className="svc-name">{n.name}</div>
                      <div className="svc-desc">
                        {n.role} · {n.status} · {n.availability}
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            </>
          )}
        </div>
      )}

      {scaling && (
        <Modal
          title={`Scale ${scaling.name}`}
          onClose={() => setScaling(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setScaling(null)}>
                Cancel
              </button>
              <button
                className="btn primary"
                onClick={async () => {
                  const s = scaling;
                  setScaling(null);
                  await svc(s.name, "scale", Number(s.n), "scaled");
                }}
              >
                Scale
              </button>
            </>
          }
        >
          <label className="field">
            <span>Number of replicas</span>
            <input type="number" min={0} max={1000} value={scaling.n} onChange={(e) => setScaling({ ...scaling, n: e.target.value })} />
          </label>
        </Modal>
      )}
      {svcLogs && <LogsDialog id={id} name={svcLogs} service onClose={() => setSvcLogs(null)} />}
      {building && <BuildDialog onClose={() => setBuilding(false)} onBuild={(ctx, tag, df) => (setBuilding(false), void start(`Building ${tag || ctx}`, (run) => api.dockerBuild(id, ctx, tag, df, run)))} />}
      {registries && <RegistriesDialog id={id} onClose={() => setRegistries(false)} />}
      {logs && <LogsDialog id={id} name={logs} onClose={() => setLogs(null)} />}
      {details && <DetailsDialog id={id} name={details} onClose={() => setDetails(null)} />}
      {cleanup && <CleanupDialog id={id} kind={cleanup} onClose={() => setCleanup(null)} onDone={() => void Promise.all([loadContainers(), loadImages(), loadStorage()])} />}
      {confirm && (
        <Modal
          title={confirm.title}
          onClose={() => setConfirm(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setConfirm(null)}>
                Cancel
              </button>
              <button
                className="btn danger"
                onClick={async () => {
                  const c = confirm;
                  setConfirm(null);
                  try {
                    await c.run();
                  } catch (e) {
                    toast(errText(e), "error");
                  }
                }}
              >
                {confirm.label}
              </button>
            </>
          }
        >
          {confirm.body}
        </Modal>
      )}
    </div>
  );
}

function LogsDialog({ id, name, service, onClose }: { id: string; name: string; service?: boolean; onClose: () => void }) {
  const [text, setText] = useState("Loading…");
  const [tail, setTail] = useState(300);
  const [follow, setFollow] = useState(true);
  const box = useRef<HTMLPreElement>(null);

  useEffect(() => {
    let stop = false;
    const load = () =>
      (service ? api.dockerServiceLogs(id, name, tail) : api.dockerLogs(id, name, tail))
        .then((t) => {
          if (stop) return;
          setText(t.trim() || "(no output yet)");
          requestAnimationFrame(() => box.current && (box.current.scrollTop = box.current.scrollHeight));
        })
        .catch((e) => !stop && setText(errText(e)));
    load();
    const t = follow ? setInterval(load, 3000) : undefined;
    return () => {
      stop = true;
      if (t) clearInterval(t);
    };
  }, [id, name, service, tail, follow]);

  return (
    <Modal
      title={`Logs · ${name}`}
      onClose={onClose}
      wide
      footer={
        <>
          <label className="dk-opt">
            <input type="checkbox" checked={follow} onChange={(e) => setFollow(e.target.checked)} /> Keep updating
          </label>
          <select className="dk-tail" value={tail} onChange={(e) => setTail(Number(e.target.value))}>
            {[100, 300, 1000, 2000].map((n) => (
              <option key={n} value={n}>
                last {n} lines
              </option>
            ))}
          </select>
          <span className="grow" />
          <button className="btn" onClick={onClose}>
            Close
          </button>
        </>
      }
    >
      <pre ref={box} className="dk-log">
        {text}
      </pre>
    </Modal>
  );
}

function DetailsDialog({ id, name, onClose }: { id: string; name: string; onClose: () => void }) {
  const [d, setD] = useState<DockerInspect | null>(null);
  const [err, setErr] = useState("");
  useEffect(() => {
    api.dockerInspect(id, name).then(setD).catch((e) => setErr(errText(e)));
  }, [id, name]);

  const row = (k: string, v: ReactNode) => (
    <div className="dk-kv">
      <span>{k}</span>
      <div>{v}</div>
    </div>
  );
  return (
    <Modal title={`Details · ${name}`} onClose={onClose} wide footer={<button className="btn" onClick={onClose}>Close</button>}>
      {err && <div className="error-box">{err}</div>}
      {!d && !err && <p className="hint">Reading details…</p>}
      {d && (
        <div className="dk-details">
          {row("Image", <span className="mono">{d.image}</span>)}
          {row("Command", <span className="mono">{d.command || "(image default)"}</span>)}
          {row("Created", d.created)}
          {row("Started", d.started)}
          {row("Restart policy", `${d.restartPolicy || "no"}${d.restartCount ? ` · restarted ${d.restartCount} times` : ""}`)}
          {row("Ports", d.ports.length ? d.ports.map((p) => <div key={p} className="mono">{p}</div>) : "none")}
          {row("Networks", d.networks.join(", ") || "none")}
          {row("Mounts", d.mounts.length ? d.mounts.map((m) => <div key={m.dest} className="mono">{m.source} → {m.dest} <span className="muted">({m.kind}{m.rw ? "" : ", read-only"})</span></div>) : "none")}
          {row("Environment", d.env.length ? d.env.map((e) => <div key={e} className="mono">{e}</div>) : "none")}
          <p className="muted small">Values of variables that look like passwords, keys or tokens are hidden.</p>
        </div>
      )}
    </Modal>
  );
}

const KIND_TEXT = {
  containers: { title: "Remove stopped containers", warn: "These containers are deleted. Their images and named volumes stay." },
  images: { title: "Remove unused images", warn: "These untagged images are deleted from the server. Anything you need can be pulled again." },
  volumes: { title: "Remove unused volumes", warn: "No container uses these volumes. Removing one deletes its data for good and cannot be undone." },
} as const;

/** Shows exactly what a cleanup will remove, and removes only what is still unused when you confirm. */
function CleanupDialog({ id, kind, onClose, onDone }: { id: string; kind: "containers" | "images" | "volumes"; onClose: () => void; onDone: () => void }) {
  const toast = useToast();
  const [items, setItems] = useState<CleanupItem[] | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    api
      .dockerCleanupPreview(id, kind)
      .then((l) => {
        setItems(l);
        // volumes hold data: nothing is ticked until you choose
        setPicked(kind === "volumes" ? new Set() : new Set(l.map((i) => i.name)));
      })
      .catch((e) => (toast(errText(e), "error"), setItems([])));
  }, [id, kind, toast]);

  const go = async () => {
    setBusy(true);
    try {
      const n = await api.dockerCleanup(id, kind, [...picked]);
      toast(n ? `Removed ${n}.` : "Nothing was removed: those items are in use now.");
      onDone();
      onClose();
    } catch (e) {
      toast(errText(e), "error");
      setBusy(false);
    }
  };

  const t = KIND_TEXT[kind];
  return (
    <Modal
      title={t.title}
      onClose={onClose}
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn danger" disabled={busy || picked.size === 0} onClick={go}>
            {busy ? "Removing…" : `Remove ${picked.size}`}
          </button>
        </>
      }
    >
      {items === null ? (
        <p className="hint">Looking for what can go…</p>
      ) : items.length === 0 ? (
        <p>Nothing to remove.</p>
      ) : (
        <>
          <p>{t.warn}</p>
          <ul className="dk-clean">
            {items.map((i) => (
              <li key={i.name}>
                <label>
                  <input type="checkbox" checked={picked.has(i.name)} onChange={(e) => setPicked((s) => (e.target.checked ? new Set(s).add(i.name) : new Set([...s].filter((x) => x !== i.name))))} />
                  <span className="mono">{i.name}</span>
                  <span className="muted small">{i.detail}</span>
                </label>
              </li>
            ))}
          </ul>
        </>
      )}
    </Modal>
  );
}

/** Build an image from a Dockerfile in a folder on the server. */
function BuildDialog({ onClose, onBuild }: { onClose: () => void; onBuild: (context: string, tag: string, dockerfile: string) => void }) {
  const [ctx, setCtx] = useState("");
  const [tag, setTag] = useState("");
  const [df, setDf] = useState("");
  return (
    <Modal
      title="Build an image"
      onClose={onClose}
      form
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ctx.trim()} onClick={() => onBuild(ctx.trim(), tag.trim(), df.trim())}>
            Build
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field span2">
          <span>Folder on the server (the build context)</span>
          <input value={ctx} spellCheck={false} placeholder="/srv/app" autoFocus onChange={(e) => setCtx(e.target.value)} />
        </label>
        <label className="field">
          <span>Image name (optional)</span>
          <input value={tag} spellCheck={false} placeholder="myapp:1.0" onChange={(e) => setTag(e.target.value)} />
        </label>
        <label className="field">
          <span>Dockerfile (optional)</span>
          <input value={df} spellCheck={false} placeholder="Dockerfile" onChange={(e) => setDf(e.target.value)} />
        </label>
      </div>
      <p className="muted small">The build runs on the server with the files in that folder. Its output shows while it works.</p>
    </Modal>
  );
}

/** The registries this server is logged in to, and a login form. The password is sent once and not kept. */
function RegistriesDialog({ id, onClose }: { id: string; onClose: () => void }) {
  const toast = useToast();
  const [list, setList] = useState<string[] | null>(null);
  const [registry, setRegistry] = useState("");
  const [user, setUser] = useState("");
  const [pass, setPass] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const load = useCallback(() => api.dockerRegistries(id).then(setList).catch(() => setList([])), [id]);
  useEffect(() => void load(), [load]);

  const login = async () => {
    setBusy(true);
    setError("");
    try {
      toast(await api.dockerLogin(id, registry, user, pass));
      setPass("");
      await load();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const logout = async (r: string) => {
    try {
      await api.dockerLogout(id, r);
      await load();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  return (
    <Modal title="Registries" onClose={onClose} form footer={<button className="btn" onClick={onClose}>Close</button>}>
      <h4 className="dk-h">Logged in</h4>
      {list === null ? (
        <p className="hint">Reading…</p>
      ) : list.length === 0 ? (
        <p className="muted">Not logged in to any registry. Public images do not need it.</p>
      ) : (
        <ul className="dk-clean">
          {list.map((r) => (
            <li key={r} className="dk-reg">
              <span className="mono">{r}</span>
              <button className="btn sm ghost" onClick={() => logout(r)}>
                Log out
              </button>
            </li>
          ))}
        </ul>
      )}
      <h4 className="dk-h">Log in</h4>
      <div className="form-grid">
        <label className="field span2">
          <span>Registry (empty for Docker Hub)</span>
          <input value={registry} spellCheck={false} placeholder="ghcr.io" onChange={(e) => setRegistry(e.target.value)} />
        </label>
        <label className="field">
          <span>User name</span>
          <input value={user} autoComplete="off" onChange={(e) => setUser(e.target.value)} />
        </label>
        <label className="field">
          <span>Password or access token</span>
          <input type="password" value={pass} autoComplete="new-password" onChange={(e) => setPass(e.target.value)} />
        </label>
      </div>
      {error && <div className="error-box">{error}</div>}
      <div className="dk-login">
        <button className="btn primary" disabled={busy || !user.trim() || !pass} onClick={login}>
          {busy ? "Logging in…" : "Log in"}
        </button>
      </div>
      <p className="muted small">The password goes straight to the server and is not stored by EdgePane. The server keeps the login in its Docker config, so use an access token with the fewest rights needed.</p>
    </Modal>
  );
}
