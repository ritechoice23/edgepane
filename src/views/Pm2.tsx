import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { cleanSpec, defaultSpec, fmtMem, fmtUptime, fromProject, groupProcs, sitesOnPorts, specProblem, startupState, tone } from "../lib/pm2.ts";
import type { Pm2Group } from "../lib/pm2.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { Site } from "../types/manage.ts";
import type { AppSpec, Pm2Listing, Pm2Project, Pm2Proc, Pm2Status } from "../types/ops.ts";
import AppSpecForm from "./AppSpecForm.tsx";

interface Confirm {
  title: string;
  body: ReactNode;
  label: string;
  run: () => Promise<unknown>;
}

const verbs: Record<string, string> = { start: "started", stop: "stopped", restart: "restarted", reload: "reloaded", delete: "deleted" };

/** Node apps run by PM2: what is on the server, control over it, and a way to start more. */
export default function Pm2({ session, active, openApp }: AppViewProps) {
  const id = session.id;
  const toast = useToast();
  const [status, setStatus] = useState<Pm2Status | null>(null);
  const [statusErr, setStatusErr] = useState("");
  const [user, setUser] = useState("");
  const [listing, setListing] = useState<Pm2Listing | null>(null);
  const [error, setError] = useState("");
  const [sites, setSites] = useState<Site[]>([]);
  const [filter, setFilter] = useState("");
  const [busy, setBusy] = useState("");
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const [logs, setLogs] = useState<Pm2Group | null>(null);
  const [details, setDetails] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const [redeploying, setRedeploying] = useState<Pm2Group | null>(null);
  const [scaling, setScaling] = useState<Pm2Group | null>(null);
  const [installing, setInstalling] = useState(false);
  const userRef = useRef(user);
  userRef.current = user;

  const loadStatus = useCallback(async () => {
    try {
      const s = await api.pm2Status(id);
      setStatus(s);
      setStatusErr("");
      // start with this account's apps, unless only another account has any
      setUser((cur) => cur || (s.daemons.find((d) => d.user === s.user)?.running ? s.user : s.daemons.find((d) => d.running)?.user || s.user));
    } catch (e) {
      setStatusErr(errText(e));
    }
  }, [id]);

  const loadListing = useCallback(async () => {
    const u = userRef.current;
    if (!u) return;
    try {
      const l = await api.pm2List(id, u);
      if (userRef.current === u) {
        setListing(l);
        setError("");
      }
    } catch (e) {
      if (userRef.current === u) setError(errText(e));
    }
  }, [id]);

  const loadSites = useCallback(() => api.sitesList(id).then((s) => setSites(s.sites)).catch(() => setSites([])), [id]);

  const { job, running, start, dismiss } = useJob(() => {
    void loadStatus();
    void loadListing();
    void loadSites();
  });

  useEffect(() => {
    if (active) void loadStatus();
  }, [active, loadStatus]);

  useEffect(() => {
    setListing(null);
  }, [user]);

  const ready = !!user && !!status;
  useEffect(() => {
    if (!active || !ready) return;
    void loadListing();
    const t = setInterval(loadListing, 8000);
    return () => clearInterval(t);
  }, [active, ready, user, loadListing]);

  useEffect(() => {
    if (active && ready) void loadSites();
  }, [active, ready, loadSites]);

  const groups = useMemo(() => groupProcs(listing?.procs ?? []), [listing]);
  const shown = groups.filter((g) => !filter || `${g.name} ${g.cwd} ${g.ports.join(" ")}`.toLowerCase().includes(filter.toLowerCase()));
  const online = groups.filter((g) => g.status === "online").length;
  const trouble = groups.filter((g) => tone(g.status) === "bad" || g.status === "waiting restart").length;
  const siteOf = (g: Pm2Group) => sitesOnPorts(g.ports, sites);
  const me = status?.user ?? "";

  const run = async (key: string, fn: () => Promise<unknown>, done: string) => {
    setBusy(key);
    try {
      await fn();
      toast(done);
      await loadListing();
    } catch (e) {
      toast(errText(e), "error");
      await loadListing();
    } finally {
      setBusy("");
    }
  };

  const act = (g: Pm2Group, action: string) => run(g.name, () => api.pm2Action(id, user, g.ids, action), `${g.name}: ${verbs[action]}`);

  const askStop = (g: Pm2Group) =>
    setConfirm({ title: `Stop ${g.name}?`, body: <p>The app stops serving until you start it again. PM2 keeps it in the list.</p>, label: "Stop", run: () => act(g, "stop") });

  const askDelete = (g: Pm2Group) =>
    setConfirm({
      title: `Delete ${g.name} from PM2?`,
      body: (
        <>
          <p>PM2 stops the app and forgets it. Its files in {g.cwd} are not touched.</p>
          {siteOf(g).length > 0 && <p>The website {siteOf(g).map((s) => s.domains[0] || s.name).join(", ")} forwards to this app and will show an error until something else listens on its port.</p>}
          <p className="muted small">Save the list afterwards so a reboot does not bring it back.</p>
        </>
      ),
      label: "Delete",
      run: () => act(g, "delete"),
    });

  const toggleStartup = (enable: boolean) =>
    setConfirm({
      title: enable ? "Start PM2 at boot?" : "Stop starting PM2 at boot?",
      body: enable ? (
        <p>This adds a system service (pm2-{user}) that starts PM2 and the apps in its saved list whenever the server boots. It needs administrator rights, and it saves the apps running now.</p>
      ) : (
        <p>The service pm2-{user} is removed. The apps keep running now, but are not started again after a reboot.</p>
      ),
      label: enable ? "Turn on" : "Turn off",
      run: () => run("startup", () => api.pm2Startup(id, user, enable), enable ? "PM2 will start at boot" : "PM2 will not start at boot"),
    });

  const save = () => run("save", () => api.pm2Save(id, user), "Process list saved");
  const resurrect = () => run("resurrect", () => api.pm2Resurrect(id, user), "Saved apps brought back");

  const addDomain = (g: Pm2Group) => {
    if (!g.ports.length) return toast("No listening port was found for this app. Open the Websites app to set one by hand.", "error");
    openApp("websites", { newSite: { name: g.name, port: g.ports[0] } });
  };

  // ------------------------------------------------------------- not usable yet
  if (statusErr)
    return (
      <div className="page svc-page">
        <div className="empty-state">
          <UiIcon name="shield" size={28} />
          <h3>Could not look for Node apps</h3>
          <p>{statusErr}</p>
          <button className="btn" onClick={() => void loadStatus()}>
            Try again
          </button>
        </div>
      </div>
    );
  if (!status || !user) return <div className="page svc-page"><p className="hint">Looking for Node apps on this server…</p></div>;

  const daemons = status.daemons;
  const picker = daemons.length > 1 || status.allUsers;
  const noPm2 = listing && !listing.pm2;
  const needsNode = !!noPm2 && user === me && !status.node;

  const header = (
    <div className="toolbar">
      {picker && (
        <label className="pm-user" title="PM2 keeps a separate list of apps for every account">
          <span className="muted small">Account</span>
          <select value={user} onChange={(e) => setUser(e.target.value)}>
            {daemons.map((d) => (
              <option key={d.user} value={d.user}>
                {d.user}
                {d.user === me ? " (you)" : ""}
                {d.running ? "" : " · not running"}
              </option>
            ))}
          </select>
        </label>
      )}
      {!picker && <span className="muted small">Account {user}</span>}
      {!status.allUsers && daemons.length === 1 && <span className="muted small" title="Other accounts that run PM2 are listed when this account can use sudo">· only your own apps are shown</span>}
      <span className="grow" />
      {listing?.pm2 && <span className="muted small">PM2 {listing.pm2} · Node {listing.node || "?"}</span>}
    </div>
  );

  if (noPm2)
    return (
      <div className="page svc-page">
        {header}
        <JobPanel job={job} onDismiss={dismiss} />
        <div className="empty-state">
          <BrandIcon id="nodejs" size={56} />
          {user === me ? (
            <>
              <h3>{needsNode ? "Node.js and PM2 are not installed" : "PM2 is not installed"}</h3>
              <p>
                PM2 keeps Node apps running, restarts them when they crash and brings them back after a reboot.
                {needsNode ? " Node.js is not on this server yet, so it is installed first with the server's package manager." : ""}
              </p>
              <button className="btn primary" disabled={running} onClick={() => setInstalling(true)}>
                {needsNode ? "Install Node.js and PM2" : "Install PM2"}
              </button>
            </>
          ) : (
            <>
              <h3>PM2 was not found for {user}</h3>
              <p>This account has a PM2 folder, but no Node.js with PM2 could be found in its usual places (the system, nvm, Volta or its own npm folder).</p>
            </>
          )}
        </div>
        {installing && (
          <Modal
            title={needsNode ? "Install Node.js and PM2?" : "Install PM2?"}
            onClose={() => setInstalling(false)}
            footer={
              <>
                <button className="btn ghost" onClick={() => setInstalling(false)}>
                  Cancel
                </button>
                <button
                  className="btn primary"
                  onClick={() => {
                    setInstalling(false);
                    void start("Installing PM2", (jid) => api.pm2Install(id, jid, needsNode));
                  }}
                >
                  Install
                </button>
              </>
            }
          >
            {needsNode ? <p>Node.js and npm are installed from the server's package manager (they need administrator rights), then PM2 with npm. The Node.js version is the one your distribution ships.</p> : <p>PM2 is installed with npm, for the Node.js this account already uses.</p>}
          </Modal>
        )}
      </div>
    );

  if (!listing) return <div className="page svc-page">{header}{error ? <div className="error-box">{error}</div> : <p className="hint">Reading PM2…</p>}</div>;

  const boot = startupState(listing.startup);

  return (
    <div className="page svc-page pm">
      <div className="chips">
        <div className={`chip ${online ? "ok" : ""}`}>
          <b>{online}</b> online
        </div>
        <div className="chip">
          <b>{groups.length - online}</b> not running
        </div>
        <div className={`chip ${trouble ? "bad" : ""}`}>
          <b>{trouble}</b> need attention
        </div>
        <span className="grow" />
        {boot !== "unknown" && (
          <span className={`pill ${boot === "on" ? "ok" : "warn"}`} title={boot === "on" ? "A system service starts PM2 when the server boots" : "After a reboot PM2 and its apps stay off"}>
            {boot === "on" ? "Starts at boot" : "Does not start at boot"}
          </span>
        )}
      </div>

      {header}

      {error && <div className="error-box">{error}</div>}

      {!listing.running && listing.saved && listing.saved.length > 0 && (
        <div className="pm-banner">
          <span>
            PM2 is not running for {user}. {listing.saved.length} app{listing.saved.length === 1 ? " is" : "s are"} in its saved list: {listing.saved.join(", ")}.
          </span>
          <span className="grow" />
          <button className="btn sm primary" disabled={busy === "resurrect"} onClick={resurrect}>
            Bring them back
          </button>
        </div>
      )}
      {listing.running && listing.unsaved && (
        <div className="pm-banner">
          <span>{listing.saved ? "What runs now differs from the saved list, so a reboot would not bring the apps back as they are." : "Nothing is saved yet, so a reboot would not bring these apps back."}</span>
          <span className="grow" />
          <button className="btn sm primary" disabled={busy === "save"} onClick={save}>
            Save the list
          </button>
        </div>
      )}
      {boot === "off" && groups.length > 0 && (
        <div className="pm-banner">
          <span>PM2 is not set to start when the server boots, so these apps stay off after a reboot.</span>
          <span className="grow" />
          <button className="btn sm" disabled={busy === "startup"} onClick={() => toggleStartup(true)}>
            Turn on
          </button>
        </div>
      )}

      <div className="toolbar">
        <input className="dk-search" placeholder="Search apps" value={filter} onChange={(e) => setFilter(e.target.value)} />
        <span className="grow" />
        {boot === "on" && (
          <button className="btn sm ghost" disabled={busy === "startup"} onClick={() => toggleStartup(false)} title="Stop starting PM2 when the server boots">
            Turn off start at boot
          </button>
        )}
        <button className="btn sm" disabled={!listing.running || busy === "save"} onClick={save} title="Remember the apps running now, so a reboot brings them back">
          Save list
        </button>
        <button className="btn sm primary" disabled={running} onClick={() => setStarting(true)}>
          <UiIcon name="plus" size={13} stroke={2.2} /> Start an app
        </button>
      </div>

      <JobPanel job={job} onDismiss={dismiss} />

      <div className="svc-list">
        {shown.length === 0 && (
          <div className="empty">
            {groups.length ? "No app matches." : listing.running ? "PM2 is running, but it has no apps. Start one from a folder on this server, or create a Node site in Websites." : "No apps yet. Start one from a folder on this server, or create a Node site in Websites."}
          </div>
        )}
        {shown.map((g) => {
          const web = siteOf(g);
          const up = g.status === "online";
          // some workers may be down while others serve: the controls then stay the running ones
          const live = g.procs.some((p) => p.status === "online" || p.status === "waiting restart" || p.status === "launching");
          const first = g.procs[0];
          return (
            <div key={g.name} className="svc">
              <span className={`dot ${tone(g.status)}`} title={g.status} />
              <div className="svc-main">
                <div className="svc-name">
                  {g.name}
                  {g.mode === "cluster" && <span className="pill">cluster ×{g.count}</span>}
                  {g.status !== "online" && <span className={`pill ${tone(g.status)}`}>{g.status}</span>}
                  {g.ports.map((p) => (
                    <span key={p} className="pill mono" title="Listening on this port">
                      :{p}
                    </span>
                  ))}
                  {web.map((s) => (
                    <button key={s.id} className="pill ok pm-site" title="Open this website in Websites" onClick={() => openApp("websites")}>
                      {s.domains[0] || s.name}
                    </button>
                  ))}
                </div>
                <div className="svc-desc mono" title={first.script}>
                  {first.script || g.cwd}
                </div>
                <div className="svc-desc">
                  {up ? `up ${fmtUptime(g.uptime)}` : g.status}
                  {g.restarts ? ` · ${g.restarts} restart${g.restarts === 1 ? "" : "s"}` : ""}
                  {first.git ? ` · ${first.git}` : ""}
                </div>
              </div>
              {up && (
                <div className="dk-use" title="CPU and memory now">
                  <span>{g.cpu.toFixed(0)}% CPU</span>
                  <span>{fmtMem(g.mem)}</span>
                </div>
              )}
              <div className="svc-actions">
                <button className="btn sm ghost" onClick={() => setLogs(g)}>
                  Logs
                </button>
                <button className="btn sm ghost" onClick={() => setDetails(g.name)}>
                  Details
                </button>
                {first.git && (
                  <button className="btn sm ghost" disabled={running} onClick={() => setRedeploying(g)} title="Pull the latest code, rebuild and reload">
                    Redeploy
                  </button>
                )}
                {live ? (
                  <>
                    <button className="btn sm" disabled={busy === g.name} onClick={() => act(g, g.mode === "cluster" ? "reload" : "restart")} title={g.mode === "cluster" ? "Reload one worker at a time, without downtime" : "Restart"}>
                      {g.mode === "cluster" ? "Reload" : "Restart"}
                    </button>
                    <button className="btn sm" disabled={busy === g.name} onClick={() => askStop(g)}>
                      Stop
                    </button>
                  </>
                ) : (
                  <>
                    <button className="btn sm primary" disabled={busy === g.name} onClick={() => act(g, "start")}>
                      Start
                    </button>
                    <button className="btn sm ghost" disabled={busy === g.name} onClick={() => askDelete(g)}>
                      Delete
                    </button>
                  </>
                )}
              </div>
            </div>
          );
        })}
      </div>

      {starting && (
        <StartDialog
          id={id}
          user={user}
          onClose={() => setStarting(false)}
          onStart={(dir, spec) => {
            setStarting(false);
            void start(`Starting ${spec.name}`, (jid) => api.pm2Start(id, jid, user, dir, spec));
          }}
        />
      )}

      {redeploying && (
        <RedeployDialog
          group={redeploying}
          onClose={() => setRedeploying(null)}
          onGo={(install, build) => {
            const g = redeploying;
            setRedeploying(null);
            void start(`Redeploying ${g.name}`, (jid) => api.pm2Redeploy(id, jid, user, g.ids, install, build));
          }}
        />
      )}

      {scaling && (
        <ScaleDialog
          group={scaling}
          onClose={() => setScaling(null)}
          onGo={(n) => {
            const g = scaling;
            setScaling(null);
            void run(g.name, () => api.pm2Scale(id, user, g.name, n), `${g.name}: now ${n} worker${n === 1 ? "" : "s"}`);
          }}
        />
      )}

      {logs && <LogsDialog id={id} user={user} group={logs} onClose={() => setLogs(null)} />}

      {details && (
        <DetailsDialog
          group={groups.find((g) => g.name === details)}
          sites={sites}
          onClose={() => setDetails(null)}
          onFiles={(g) => (setDetails(null), openApp("files", { startPath: g.cwd }))}
          onTerminal={(g) => (setDetails(null), openApp("terminal", { cwd: g.cwd }))}
          onDomain={(g) => (setDetails(null), addDomain(g))}
          onScale={(g) => (setDetails(null), setScaling(g))}
          onFlush={(g) => run(g.name, () => api.pm2Flush(id, user, g.ids), `${g.name}: logs emptied`)}
          onDelete={(g) => (setDetails(null), askDelete(g))}
        />
      )}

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

// ------------------------------------------------------------------ dialogs

/** Start an app that is already on the server. */
function StartDialog({ id, user, onClose, onStart }: { id: string; user: string; onClose: () => void; onStart: (dir: string, spec: AppSpec) => void }) {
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

function RedeployDialog({ group, onClose, onGo }: { group: Pm2Group; onClose: () => void; onGo: (install: boolean, build: string | null) => void }) {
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

function ScaleDialog({ group, onClose, onGo }: { group: Pm2Group; onClose: () => void; onGo: (n: number) => void }) {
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

function LogsDialog({ id, user, group, onClose }: { id: string; user: string; group: Pm2Group; onClose: () => void }) {
  const [pick, setPick] = useState(group.procs[0].id);
  const [stream, setStream] = useState<"out" | "err">("out");
  const [text, setText] = useState("Loading…");
  const [tail, setTail] = useState(300);
  const [follow, setFollow] = useState(true);
  const box = useRef<HTMLPreElement>(null);
  const proc: Pm2Proc = group.procs.find((p) => p.id === pick) ?? group.procs[0];
  const path = stream === "out" ? proc.outLog : proc.errLog;

  useEffect(() => {
    let stop = false;
    if (!path) {
      setText("(this app has no log file of this kind)");
      return;
    }
    const load = () =>
      api
        .pm2Logs(id, user, proc.id, path, tail)
        .then((t) => {
          if (stop) return;
          setText(t.trim() || "(no output yet)");
          requestAnimationFrame(() => box.current && (box.current.scrollTop = box.current.scrollHeight));
        })
        .catch((e) => !stop && setText(errText(e)));
    void load();
    const t = follow ? setInterval(load, 3000) : undefined;
    return () => {
      stop = true;
      if (t) clearInterval(t);
    };
  }, [id, user, proc.id, path, tail, follow]);

  return (
    <Modal
      title={`Logs · ${group.name}`}
      onClose={onClose}
      wide
      footer={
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
          <label className="dk-opt">
            <input type="checkbox" checked={follow} onChange={(e) => setFollow(e.target.checked)} /> Keep updating
          </label>
          <select className="dk-tail" value={tail} onChange={(e) => setTail(Number(e.target.value))} aria-label="Lines">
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

function DetailsDialog({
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
