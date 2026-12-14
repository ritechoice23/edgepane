import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, ReactNode } from "react";
import { api, errText } from "../api.ts";
import ContextMenu from "../components/ContextMenu.tsx";
import type { ContextMenuItem } from "../components/ContextMenu.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { explainFailure, failedStage, shortSha, slugify, summarize } from "../lib/deploy.ts";
import { ago } from "../lib/format.ts";
import { upstreamPort } from "../lib/pm2.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { DeployInfo, HistoryRow } from "../types/deploy.ts";
import type { Site } from "../types/manage.ts";
import Accounts from "./deploys/Accounts.tsx";
import CloneSheet from "./deploys/CloneSheet.tsx";
import type { CloneReq } from "./deploys/CloneSheet.tsx";
import { inspectTarget } from "./deploys/inspect.ts";
import type { Found, Target } from "./deploys/inspect.ts";
import Project from "./deploys/Project.tsx";
import type { Tab } from "./deploys/Project.tsx";
import type { Ctx } from "./deploys/parts.tsx";

/** What is selected in the list: a deploy, or a place to set one up. */
type Sel = { k: "deploy"; id: string } | { k: "site"; siteId: string } | { k: "folder"; target: Target };

const keyOf = (s: Sel | null) => (!s ? "" : s.k === "deploy" ? `d:${s.id}` : s.k === "site" ? `s:${s.siteId}` : `f:${s.target.root}`);

const siteName = (s: Site) => s.domains[0] || s.name;

/** The websites no deploy covers yet. */
function uncovered(sites: Site[], deploys: DeployInfo[]): Site[] {
  const dirs = deploys.map((d) => d.spec?.dir).filter((x): x is string => !!x);
  const ids = new Set(deploys.map((d) => d.id));
  return sites.filter((s) => {
    if (!s.root && !s.upstream) return false;
    if (ids.has(slugify(s.name))) return false;
    return !dirs.some((d) => s.root === d || s.root?.startsWith(`${d}/`));
  });
}

/** Deploy any project from Git onto this server: set it up, watch it deploy, go back when it breaks. */
export default function Deploys({ session, active, elevated, openApp, setTitle, deploy: launch, n }: AppViewProps) {
  const id = session.id;
  const toast = useToast();
  const [deploys, setDeploys] = useState<DeployInfo[] | null>(null);
  const [sites, setSites] = useState<Site[]>([]);
  const [error, setError] = useState("");
  const [sel, setSel] = useState<Sel | null>(null);
  const [tab, setTab] = useState<Tab>("overview");
  const [out, setOut] = useState<{ title: string; text: string } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);
  const [rollback, setRollback] = useState<{ d: DeployInfo; row: HistoryRow } | null>(null);
  const [removing, setRemoving] = useState<DeployInfo | null>(null);
  const [cloning, setCloning] = useState<Partial<CloneReq> | null>(null);
  const [accountsOpen, setAccountsOpen] = useState(false);
  const [loadedAt, setLoadedAt] = useState(0);
  const thenRef = useRef<((ok: boolean) => void) | null>(null);
  const selRef = useRef(sel);
  selRef.current = sel;

  const load = useCallback(async () => {
    try {
      const [d, s] = await Promise.all([api.deployStatus(id), api.sitesList(id).then((x) => x.sites).catch(() => [] as Site[])]);
      setDeploys(d);
      setSites(s);
      setError("");
      setLoadedAt(Date.now());
      return d;
    } catch (e) {
      setError(errText(e));
      return null;
    }
  }, [id]);

  const { job, running, start, dismiss, panel } = useJob((ok) => {
    void load();
    const t = thenRef.current;
    thenRef.current = null;
    t?.(ok);
  }, id);

  useEffect(() => {
    setTitle("Deployments");
  }, [setTitle]);

  useEffect(() => {
    if (!active) return;
    void load();
    const t = setInterval(() => !document.hidden && void load(), 15000);
    return () => clearInterval(t);
  }, [active, load]);

  // opened from a website's Deploy button, a search hit or a notification
  useEffect(() => {
    if (!launch || !deploys) return;
    const d = deploys.find((x) => (launch.id && x.id === launch.id) || (launch.root && x.spec?.dir === launch.root));
    if (d) {
      setSel({ k: "deploy", id: d.id });
      setTab("overview");
    } else if (launch.siteId) setSel({ k: "site", siteId: launch.siteId });
    else if (launch.root) setSel({ k: "folder", target: { root: launch.root, name: launch.name ?? "", port: launch.port ?? null, repo: launch.repo } });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [n, deploys === null]);

  // with nothing chosen, show the first deploy
  useEffect(() => {
    if (sel || !deploys?.length) return;
    setSel({ k: "deploy", id: deploys[0].id });
    setTab("overview");
  }, [deploys, sel]);

  const current = sel?.k === "deploy" ? deploys?.find((d) => d.id === sel.id) ?? null : null;
  const todo = useMemo(() => uncovered(sites, deploys ?? []), [sites, deploys]);

  const ctx: Ctx = {
    id,
    session,
    elevated,
    openApp,
    toast,
    busy: running,
    job: (title, begin, then) => {
      thenRef.current = then ?? null;
      setOut(null);
      void start(title, begin);
    },
    showLog: (title, text) => {
      dismiss();
      setOut({ title, text });
    },
    openAccounts: () => setAccountsOpen(true),
  };

  const deployNow = (d: { id: string; spec: { owner: string } | null }) => d.spec && ctx.job(`Deploying ${d.id}`, (jid) => api.deployRun(id, jid, d.id, d.spec!.owner));
  const restart = (d: DeployInfo) => d.spec && ctx.job(`Restarting ${d.id}`, (jid) => api.deployRestart(id, jid, d.id, d.spec!.owner));

  const onCreated = async (newId: string, owner: string, andDeploy: boolean, account: string) => {
    // the server needs the token before its first fetch, so it goes first
    if (account) {
      try {
        await api.gitTokenPush(id, account, newId, owner);
      } catch (e) {
        toast(`The site is set up, but it could not be given access to the repository: ${errText(e)}`, "error");
      }
    }
    void load().then(() => {
      setSel({ k: "deploy", id: newId });
      setTab("overview");
    });
    if (andDeploy) ctx.job(`Deploying ${newId}`, (jid) => api.deployRun(id, jid, newId, owner));
  };

  const go = (r: CloneReq) => {
    setCloning(null);
    const name = r.dir.split("/").pop() || "";
    ctx.job("Getting the code", (jid) => api.deployClone(id, jid, r.repo, r.branch, r.dir, r.owner, r.account), (ok) => ok && setSel({ k: "folder", target: { root: r.dir, name, port: null, owner: r.owner, repo: r.repo, account: r.account ?? undefined } }));
  };

  const confirmRollback = () => {
    const { d, row } = rollback!;
    setRollback(null);
    setTab("overview");
    ctx.job(`Rolling ${d.id} back to ${shortSha(row.sha)}`, (jid) => api.deployRollback(id, jid, d.id, d.spec!.owner, row.sha));
  };
  const confirmRemove = () => {
    const d = removing!;
    setRemoving(null);
    ctx.job(`Removing the deploy setup of ${d.id}`, (jid) => api.deployRemove(id, jid, d.id), (ok) => {
      if (ok) setSel(null);
    });
  };

  const rowMenu = (e: React.MouseEvent, d: DeployInfo) => {
    e.preventDefault();
    setSel({ k: "deploy", id: d.id });
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: "Deploy now", hint: "Ctrl+Enter", disabled: running || !d.spec, run: () => deployNow(d) },
        { label: "Restart", disabled: running || !d.spec || d.spec.supervisor === "none", run: () => restart(d) },
        { sep: true },
        { label: "Open the folder in Files", disabled: !d.spec, run: () => d.spec && openApp("files", { startPath: d.spec.dir }) },
        { label: "Open a terminal here", disabled: !d.spec, run: () => d.spec && openApp("terminal", { cwd: d.spec.dir }) },
        { sep: true },
        { label: "Remove deploy setup…", danger: true, disabled: running, run: () => setRemoving(d) },
      ],
    });
  };

  // ---- keyboard: the list moves with the arrows, and Ctrl+Enter deploys
  const order: Sel[] = useMemo(() => [...(deploys ?? []).map((d): Sel => ({ k: "deploy", id: d.id })), ...todo.map((s): Sel => ({ k: "site", siteId: s.id }))], [deploys, todo]);
  const onListKey = (e: ReactKeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const i = order.findIndex((o) => keyOf(o) === keyOf(sel));
    const next = order[Math.max(0, Math.min(order.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))];
    if (!next) return;
    setSel(next);
    if (next.k === "deploy") setTab("overview");
    requestAnimationFrame(() => document.getElementById(`dp-item-${keyOf(next)}`)?.focus());
  };
  const onKey = (e: ReactKeyboardEvent) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && current && !running) {
      e.preventDefault();
      deployNow(current);
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") {
      e.preventDefault();
      setCloning({});
    }
  };

  const help = job?.done && job.code !== 0 ? explainFailure(job.text) : null;
  const stage = job?.done && job.code !== 0 ? failedStage(job.text) : null;
  const trouble = (deploys ?? []).filter((d) => ["bad", "warn"].includes(summarize(d).tone)).length;

  // ------------------------------------------------------------------------------ the detail pane
  let detail: ReactNode;
  if (error) {
    detail = (
      <div className="empty-state">
        <UiIcon name="git" size={28} />
        <h3>Could not read the deployments</h3>
        <p>{error}</p>
        <button className="btn" onClick={() => void load()}>
          Try again
        </button>
      </div>
    );
  } else if (!deploys) {
    detail = <p className="hint dp-pad">Looking for deployments on this server…</p>;
  } else if (current) {
    detail = <Project key={current.id} ctx={ctx} info={current} initial={null} sites={sites} tab={tab} setTab={setTab} onDeploy={() => deployNow(current)} onRollback={(row) => setRollback({ d: current, row })} onCreated={onCreated} onReload={() => void load()} />;
  } else if (sel && sel.k !== "deploy") {
    const target: Target =
      sel.k === "folder"
        ? sel.target
        : (() => {
            const s = sites.find((x) => x.id === sel.siteId);
            return { root: s?.root ?? "", name: s ? slugify(s.domains[0] || s.name) : "", port: s ? upstreamPort(s.upstream) : null };
          })();
    detail = <Setup key={keyOf(sel)} ctx={ctx} target={target} taken={(deploys ?? []).map((d) => d.id)} tab={tab} setTab={setTab} sites={sites} onCreated={onCreated} onReload={() => void load()} onClone={(dir) => setCloning({ dir, owner: target.owner })} />;
  } else {
    detail = (
      <div className="empty-state">
        <UiIcon name="git" size={30} />
        <h3>Deploy a project from Git</h3>
        <p>Pick a website on the left to set up deploys for it, or get a project onto this server from its repository. Every kind of project works: static sites, PHP, Node, Python, Ruby, Go, containers and more.</p>
        <button className="btn primary" onClick={() => setCloning({})}>
          Get the code from a repository…
        </button>
      </div>
    );
  }

  const canDeploy = !!current?.spec && !running;

  return (
    <div className="dp" onKeyDown={onKey}>
      <div className="dp-toolbar" role="toolbar" aria-label="Deployments">
        <button className="btn sm" onClick={() => setCloning({})} title="Get a project from a repository (Ctrl+N)">
          <UiIcon name="plus" size={13} stroke={2.2} /> New
        </button>
        <span className="dp-sep" />
        <button className="btn sm primary" disabled={!canDeploy} onClick={() => current && deployNow(current)} title="Fetch, build and restart (Ctrl+Enter)">
          <UiIcon name="upload" size={13} stroke={2} /> Deploy
        </button>
        <button className="btn sm" disabled={!canDeploy || current?.spec?.supervisor === "none" || current?.spec?.serve !== "process"} onClick={() => current && restart(current)} title="Restart without deploying">
          <UiIcon name="refresh" size={13} /> Restart
        </button>
        <button className="btn sm" disabled={!current?.history.length} onClick={() => setTab("history")} title="Go back to an earlier version">
          <UiIcon name="history" size={13} /> Roll back…
        </button>
        <span className="grow" />
        <button className="btn sm ghost" onClick={() => setAccountsOpen(true)} title="Connect GitHub to pick private repositories and let servers fetch them">
          <UiIcon name="git" size={13} /> GitHub
        </button>
        <button className="btn sm ghost" onClick={() => void load()} title="Look again" aria-label="Refresh">
          <UiIcon name="refresh" size={13} />
        </button>
      </div>

      <div className="dp-body">
        <nav className="dp-side" aria-label="Projects">
          <div role="listbox" aria-label="Projects" onKeyDown={onListKey} className="dp-list">
            {deploys && deploys.length > 0 && <div className="dp-section">Deployments</div>}
            {(deploys ?? []).map((d) => {
              const sm = summarize(d);
              const key = `d:${d.id}`;
              const on = keyOf(sel) === key;
              return (
                <button key={d.id} id={`dp-item-${key}`} role="option" aria-selected={on} tabIndex={on || (!sel && d === deploys![0]) ? 0 : -1} className={`dp-item ${on ? "on" : ""}`} onClick={() => { setSel({ k: "deploy", id: d.id }); setTab("overview"); }} onContextMenu={(e) => rowMenu(e, d)}>
                  <span className={`dot ${sm.tone}`} title={sm.label} />
                  <span className="dp-item-main">
                    <span className="dp-item-name">{d.id}</span>
                    <span className="dp-item-sub">
                      {sm.tone === "bad" || sm.tone === "warn" ? sm.label : d.head ? `${d.branch || d.spec?.branch || "main"} · ${shortSha(d.head)}` : sm.label}
                      {d.last && sm.tone === "ok" ? ` · ${ago(d.last.at)}` : ""}
                    </span>
                  </span>
                </button>
              );
            })}
            {todo.length > 0 && <div className="dp-section">Websites without deploys</div>}
            {todo.map((s) => {
              const key = `s:${s.id}`;
              const on = keyOf(sel) === key;
              return (
                <button key={s.id} id={`dp-item-${key}`} role="option" aria-selected={on} tabIndex={on ? 0 : -1} className={`dp-item ${on ? "on" : ""}`} onClick={() => { setSel({ k: "site", siteId: s.id }); setTab("settings"); }}>
                  <span className="dot" />
                  <span className="dp-item-main">
                    <span className="dp-item-name">{siteName(s)}</span>
                    <span className="dp-item-sub">{s.upstream ? `App on :${upstreamPort(s.upstream) ?? "?"}` : s.root ?? "Site"} · set up…</span>
                  </span>
                </button>
              );
            })}
            {deploys && deploys.length === 0 && todo.length === 0 && <div className="dp-side-empty">No websites or deployments yet. Use New to get a project onto this server.</div>}
          </div>
        </nav>

        <main className="dp-main">
          <div className="dp-pane">{detail}</div>
          {(job || out) && (
            <section className="dp-drawer" aria-label="Output">
              {job ? (
                <>
                  {help && (
                    <div className="dp-help" role="alert">
                      <span className="dp-help-text"><b>{help.title}.</b> {help.detail}
                      {stage && <span className="muted"> It stopped at {stage}.</span>}</span>
                      {help.go && (
                        <button className="btn sm" onClick={() => setTab(help.go!)}>
                          Open {help.go}
                        </button>
                      )}
                    </div>
                  )}
                  <JobPanel {...panel} />
                </>
              ) : (
                <div className="job">
                  <div className="job-head">
                    <b>{out!.title}</b>
                    <span className="grow" />
                    <button className="btn sm ghost" onClick={() => setOut(null)}>
                      Close
                    </button>
                  </div>
                  <pre className="log term-log">{out!.text}</pre>
                </div>
              )}
            </section>
          )}
        </main>
      </div>

      <footer className="dp-status" role="status">
        <span>{deploys ? `${deploys.length} deployment${deploys.length === 1 ? "" : "s"}${trouble ? ` · ${trouble} need${trouble === 1 ? "s" : ""} attention` : ""}` : "Looking…"}</span>
        {running && (
          <span className="dp-busy">
            <i className="spin" /> {job?.title}
          </span>
        )}
        <span className="grow" />
        {loadedAt > 0 && <span className="muted">Checked {ago(loadedAt / 1000)}</span>}
      </footer>

      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => setMenu(null)} />}
      {cloning && <CloneSheet me={session.user} initial={cloning} onClose={() => setCloning(null)} onGo={go} />}
      {accountsOpen && <Accounts toast={toast} onClose={() => setAccountsOpen(false)} />}

      {rollback && (
        <Modal
          title={`Roll back to ${shortSha(rollback.row.sha)}?`}
          onClose={() => setRollback(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setRollback(null)}>
                Cancel
              </button>
              <button className="btn primary" onClick={confirmRollback}>
                Roll back
              </button>
            </>
          }
        >
          <p>
            {rollback.d.id} goes back to <b className="mono">{shortSha(rollback.row.sha)}</b>
            {rollback.row.subject ? `: ${rollback.row.subject}` : ""}. It is built and restarted from that version.
          </p>
          <p className="muted small">Automatic deploys pause until you deploy the latest version, so the commit you left does not come straight back.</p>
        </Modal>
      )}

      {removing && (
        <Modal
          title={`Remove the deploy setup of ${removing.id}?`}
          onClose={() => setRemoving(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setRemoving(null)}>
                Cancel
              </button>
              <button className="btn danger" onClick={confirmRemove}>
                Remove
              </button>
            </>
          }
        >
          <p>The saved settings, history, variables, the automatic check and the service EdgePane created for it are removed.</p>
          <p className="muted small">The code, the website and its web server settings stay as they are. An existing service or PM2 app that EdgePane only restarted is not touched.</p>
        </Modal>
      )}
    </div>
  );
}

interface SetupProps {
  ctx: Ctx;
  target: Target;
  taken: string[];
  tab: Tab;
  setTab: (t: Tab) => void;
  sites: Site[];
  onCreated: (id: string, owner: string, deploy: boolean, account: string) => void;
  onReload: () => void;
  onClone: (dir: string) => void;
}

/** Looks at a folder, then offers the settings it found. Nothing on the server changes while this is open. */
function Setup({ ctx, target, taken, tab, setTab, sites, onCreated, onReload, onClone }: SetupProps) {
  const [found, setFound] = useState<Found | null>(null);
  const [err, setErr] = useState("");
  const [again, setAgain] = useState(0);
  useEffect(() => {
    let live = true;
    setFound(null);
    setErr("");
    inspectTarget(ctx.id, target, ctx.session.user, taken)
      .then((f) => live && setFound(f))
      .catch((e) => live && setErr(errText(e)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ctx.id, target.root, target.port, again]);

  if (err)
    return (
      <div className="empty-state">
        <UiIcon name="git" size={28} />
        <h3>Could not look at the folder</h3>
        <p>{err}</p>
        <button className="btn" onClick={() => setAgain(again + 1)}>
          Try again
        </button>
      </div>
    );
  if (!found) return <p className="hint dp-pad">Looking at the project…</p>;
  if (found.kind === "stop")
    return (
      <div className="empty-state">
        <UiIcon name="git" size={28} />
        <h3>{found.title}</h3>
        <p>{found.text}</p>
        <span className="dp-actions">
          {found.clone && (
            <button className="btn primary" onClick={() => onClone(found.dir)}>
              Get the code…
            </button>
          )}
          <button className="btn" onClick={() => setAgain(again + 1)}>
            Look again
          </button>
        </span>
      </div>
    );
  return (
    <Project
      ctx={ctx}
      info={null}
      initial={found.initial}
      sites={sites}
      tab={tab === "overview" || tab === "history" ? "settings" : tab}
      setTab={setTab}
      onDeploy={() => {}}
      onRollback={() => {}}
      onCreated={onCreated}
      onReload={onReload}
    />
  );
}
