import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { fmtMem, fmtUptime, groupProcs, sitesOnPorts, startupState, tone } from "../lib/pm2.ts";
import type { Pm2Group } from "../lib/pm2.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { Site } from "../types/manage.ts";
import type { Pm2Listing, Pm2Status } from "../types/ops.ts";
import { StartDialog, RedeployDialog, ScaleDialog, LogsDialog, DetailsDialog } from "./pm2/Dialogs.tsx";

interface Confirm {
  title: string;
  body: ReactNode;
  label: string;
  run: () => Promise<unknown>;
}

const verbs: Record<string, string> = { start: "started", stop: "stopped", restart: "restarted", reload: "reloaded", delete: "deleted" };

/** Node apps run by PM2: what is on the server, control over it, and a way to start more. */
export default function Pm2({ session, active, openApp, pm2Name, n }: AppViewProps) {
  const id = session.id;
  const toast = useToast();
  const [status, setStatus] = useState<Pm2Status | null>(null);
  const [statusErr, setStatusErr] = useState("");
  const [user, setUser] = useState(pm2Name ? session.user : "");
  const [listing, setListing] = useState<Pm2Listing | null>(null);
  const [error, setError] = useState("");
  const [sites, setSites] = useState<Site[]>([]);
  const [filter, setFilter] = useState(pm2Name ?? "");
  const [exactName, setExactName] = useState(pm2Name);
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

  // A search hit opens this window on one app: show just it.
  useEffect(() => {
    if (!pm2Name) return;
    setUser(session.user);
    setExactName(pm2Name);
    setFilter(pm2Name);
    setDetails(null);
    setLogs(null);
  }, [pm2Name, n, session.user]);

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

  const { job, running, start, dismiss, panel } = useJob(() => {
    void loadStatus();
    void loadListing();
    void loadSites();
  }, id);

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
  const shown = groups.filter((g) => exactName ? g.name === exactName : !filter || `${g.name} ${g.cwd} ${g.ports.join(" ")}`.toLowerCase().includes(filter.toLowerCase()));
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
        <JobPanel {...panel} />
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
        <input className="dk-search" placeholder="Search apps" value={filter} onChange={(e) => { setExactName(undefined); setFilter(e.target.value); }} />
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

      <JobPanel {...panel} />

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
                    <button key={s.id} className="pill ok pm-site" title="Open this website in Websites" onClick={() => openApp("websites", { siteId: s.id })}>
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
