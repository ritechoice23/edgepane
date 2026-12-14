import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, MouseEvent as ReactMouseEvent, ReactNode } from "react";
import { api, errText } from "../api.ts";
import ContextMenu from "../components/ContextMenu.tsx";
import type { ContextMenuItem } from "../components/ContextMenu.tsx";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { deployOf, explainFailure, failedStage, shortSha, slugify, summarize, withoutSite } from "../lib/deploy.ts";
import { ago } from "../lib/format.ts";
import { upstreamPort } from "../lib/pm2.ts";
import { openWebsiteWorkspace } from "../lib/related.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { DeployInfo, HistoryRow } from "../types/deploy.ts";
import type { Cert, NewSite, Site, Sites as SitesInfo } from "../types/manage.ts";
import AddHttps from "./AddHttps.tsx";
import Accounts from "./sites/Accounts.tsx";
import CloneSheet from "./sites/CloneSheet.tsx";
import type { CloneReq } from "./sites/CloneSheet.tsx";
import type { Target } from "./sites/inspect.ts";
import NewWebsite from "./sites/NewWebsite.tsx";
import type { Prefill } from "./sites/NewWebsite.tsx";
import type { Ctx } from "./sites/parts.tsx";
import Plain from "./sites/Plain.tsx";
import Project from "./sites/Project.tsx";
import type { Tab } from "./sites/Project.tsx";
import Setup from "./sites/Setup.tsx";
import { KIND_LABEL, siteName } from "./sites/Web.tsx";
import type { Web } from "./sites/Web.tsx";

/** What is selected in the list. */
type Sel =
  | { k: "site"; id: string }
  /** a project that has code on the server but no website yet */
  | { k: "deploy"; id: string }
  /** the review of what was found, before deploys are set up for a website */
  | { k: "setup"; siteId: string }
  /** the same, for a folder with no website */
  | { k: "folder"; target: Target };

interface Row {
  key: string;
  sel: Sel;
  name: string;
  sub: string;
  tone: "" | "ok" | "warn" | "bad";
  off: boolean;
}

const base = (p: string) => p.replace(/\/+$/, "").split("/").pop() || "";

/** Everything about a website on one server: where it is served, what it runs, how it gets its code and how to go back. */
export default function Sites({ session, active, elevated, openApp, setTitle, siteId, newSite, deploy: launch, n }: AppViewProps) {
  const id = session.id;
  const toast = useToast();
  const [info, setInfo] = useState<SitesInfo | null>(null);
  const [deploys, setDeploys] = useState<DeployInfo[] | null>(null);
  const [certs, setCerts] = useState<Cert[]>([]);
  const [error, setError] = useState("");
  const [q, setQ] = useState("");
  const [sel, setSel] = useState<Sel | null>(siteId ? { k: "site", id: siteId } : null);
  const [tab, setTab] = useState<Tab>("overview");
  const [out, setOut] = useState<{ title: string; text: string } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);
  const [rollback, setRollback] = useState<{ d: DeployInfo; row: HistoryRow } | null>(null);
  const [removing, setRemoving] = useState<DeployInfo | null>(null);
  const [cloning, setCloning] = useState<Partial<CloneReq> | null>(null);
  const [accountsOpen, setAccountsOpen] = useState(false);
  const [securing, setSecuring] = useState<Site | null>(null);
  const [adding, setAdding] = useState<Prefill | null | false>(false);
  const [toggling, setToggling] = useState<string | null>(null);
  const [loadedAt, setLoadedAt] = useState(0);
  const thenRef = useRef<((ok: boolean) => void) | null>(null);

  const sites = useMemo(() => info?.sites ?? [], [info]);
  const list = useMemo(() => deploys ?? [], [deploys]);
  const webServers = useMemo(() => info?.servers.filter((s) => s.name !== "caddy") ?? [], [info]);
  const ready = !!info && !!deploys;

  const load = useCallback(async () => {
    try {
      const [d, i, c] = await Promise.all([api.deployStatus(id), api.sitesList(id), api.certsScan(id).then((r) => r.certs).catch(() => [] as Cert[])]);
      setDeploys(d);
      setInfo(i);
      setCerts(c);
      setError("");
      setLoadedAt(Date.now());
      return { d, s: i.sites };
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
    setTitle("Websites");
  }, [setTitle]);

  useEffect(() => {
    if (!active) return;
    void load();
    const t = setInterval(() => !document.hidden && void load(), 15000);
    return () => clearInterval(t);
  }, [active, load]);

  // a search hit or another window's link to one website
  useEffect(() => {
    if (!siteId) return;
    setSel({ k: "site", id: siteId });
    setTab("overview");
    setQ("");
  }, [siteId, n]);

  // the Node apps window asks for a domain in front of an app that already runs
  useEffect(() => {
    if (newSite) setAdding({ name: newSite.name, port: newSite.port, kind: "proxy" });
  }, [newSite, n]);

  // a link to one deploy, or to a folder to set deploys up for
  useEffect(() => {
    if (!launch || !ready) return;
    const d = list.find((x) => (launch.id && x.id === launch.id) || (launch.root && x.spec?.dir === launch.root));
    if (d) {
      setSel({ k: "deploy", id: d.id });
      setTab("overview");
    } else if (launch.siteId) {
      setSel({ k: "setup", siteId: launch.siteId });
      setTab("settings");
    } else if (launch.root) {
      setSel({ k: "folder", target: { root: launch.root, name: launch.name ?? "", port: launch.port ?? null, repo: launch.repo } });
      setTab("settings");
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [n, ready]);

  // ---- what each row of the list stands for
  const orphans = useMemo(() => withoutSite(list, sites), [list, sites]);
  const rows: Row[] = useMemo(() => {
    const t = q.trim().toLowerCase();
    const out: Row[] = [];
    for (const s of sites) {
      if (t && !(s.name + s.domains.join(" ") + (s.root || "")).toLowerCase().includes(t)) continue;
      const d = deployOf(s, list);
      const sm = d ? summarize(d) : null;
      let sub: string;
      let tone: Row["tone"] = "ok";
      if (d && sm) {
        tone = sm.tone;
        sub = sm.tone === "bad" || sm.tone === "warn" ? sm.label : d.head ? `${d.branch || d.spec?.branch || "main"} · ${shortSha(d.head)}${d.last && sm.tone === "ok" ? ` · ${ago(d.last.at)}` : ""}` : sm.label;
      } else {
        sub = `${KIND_LABEL[s.kind] ?? s.kind}${s.ssl ? " · HTTPS" : ""}`;
      }
      out.push({ key: `w:${s.id}`, sel: { k: "site", id: s.id }, name: siteName(s), sub: s.enabled ? sub : `Off · ${sub}`, tone: s.enabled ? tone : "", off: !s.enabled });
    }
    for (const d of orphans) {
      if (t && !d.id.toLowerCase().includes(t)) continue;
      const sm = summarize(d);
      out.push({ key: `d:${d.id}`, sel: { k: "deploy", id: d.id }, name: d.id, sub: `No domain yet · ${sm.label}`, tone: sm.tone, off: false });
    }
    return out;
  }, [sites, list, orphans, q]);

  // ---- what the detail pane shows
  const view = useMemo(() => {
    if (!sel) return null;
    if (sel.k === "folder") return { mode: "setup" as const, site: null, deploy: null, key: `f:${sel.target.root}` };
    if (sel.k === "setup") return { mode: "setup" as const, site: sites.find((s) => s.id === sel.siteId) ?? null, deploy: null, key: `w:${sel.siteId}` };
    if (sel.k === "site") {
      const site = sites.find((s) => s.id === sel.id) ?? null;
      return { mode: "view" as const, site, deploy: site ? deployOf(site, list) : null, key: `w:${sel.id}` };
    }
    const deploy = list.find((d) => d.id === sel.id) ?? null;
    const site = deploy ? sites.find((s) => deployOf(s, [deploy])) ?? null : null;
    return { mode: "view" as const, site, deploy, key: site ? `w:${site.id}` : `d:${sel.id}` };
  }, [sel, sites, list]);

  // with nothing chosen, show the first one
  useEffect(() => {
    if (sel || !rows.length) return;
    setSel(rows[0].sel);
    setTab("overview");
  }, [rows, sel]);

  const current = view?.mode === "view" ? view.deploy : null;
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

  const domainFor = (d: DeployInfo): Prefill => {
    const s = d.spec!;
    if (s.serve === "process" || s.serve === "container") return { name: d.id, port: s.port ?? undefined, kind: "proxy" };
    return { name: d.id, root: s.dir, subdir: s.publishDir || undefined, kind: s.serve === "php-fpm" ? "php" : "static" };
  };

  const toggle = async (s: Site) => {
    setToggling(s.id);
    try {
      toast(await api.siteToggle(id, s.server, s.name, !s.enabled));
    } catch (e) {
      toast(errText(e), "error");
    }
    setToggling(null);
    void load();
  };
  const secure = (s: Site) => (s.ssl ? openApp("certificates") : setSecuring(s));

  const webFor = (site: Site | null, d: DeployInfo | null): Web => ({
    site,
    certs,
    canHost: webServers.length > 0,
    toggling: !!site && toggling === site.id,
    onToggle: (s) => void toggle(s),
    onSecure: secure,
    onDomain: () => d?.spec && setAdding(domainFor(d)),
  });

  const deployNow = (d: { id: string; spec: { owner: string } | null }) => d.spec && ctx.job(`Deploying ${d.id}`, (jid) => api.deployRun(id, jid, d.id, d.spec!.owner));
  const restart = (d: DeployInfo) => d.spec && ctx.job(`Restarting ${d.id}`, (jid) => api.deployRestart(id, jid, d.id, d.spec!.owner));

  /** The row that stands for a deploy: its website when it has one. */
  const pick = (deployId: string, s: Site[], d: DeployInfo[]): Sel => {
    const dep = d.find((x) => x.id === deployId);
    const site = dep && s.find((x) => deployOf(x, [dep]));
    return site ? { k: "site", id: site.id } : { k: "deploy", id: deployId };
  };

  const onCreated = async (newId: string, owner: string, andDeploy: boolean, account: string) => {
    // the server needs the token before its first fetch, so it goes first
    if (account) {
      try {
        await api.gitTokenPush(id, account, newId, owner);
      } catch (e) {
        toast(`The site is set up, but it could not be given access to the repository: ${errText(e)}`, "error");
      }
    }
    void load().then((r) => {
      if (r) setSel(pick(newId, r.s, r.d));
      setTab("overview");
    });
    if (andDeploy) ctx.job(`Deploying ${newId}`, (jid) => api.deployRun(id, jid, newId, owner));
  };

  const go = (r: CloneReq) => {
    setCloning(null);
    const name = base(r.dir);
    ctx.job("Getting the code", (jid) => api.deployClone(id, jid, r.repo, r.branch, r.dir, r.owner, r.account), (ok) => {
      if (!ok) return;
      setSel({ k: "folder", target: { root: r.dir, name, port: null, owner: r.owner, repo: r.repo, account: r.account ?? undefined } });
      setTab("settings");
    });
  };

  const create = (site: NewSite) => {
    setAdding(false);
    ctx.job(`Creating ${site.name}`, (jid) => api.siteCreate(id, jid, site), (ok) => {
      if (!ok) return;
      void load().then((r) => {
        const s = r?.s.find((x) => x.name === site.name);
        if (s) {
          setSel({ k: "site", id: s.id });
          setTab("overview");
        }
      });
    });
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
      if (ok) setTab("overview");
    });
  };

  const choose = (s: Sel) => {
    setSel(s);
    setTab("overview");
  };

  const setUp = (s: Site) => {
    setSel({ k: "setup", siteId: s.id });
    setTab("settings");
  };

  const rowMenu = (e: ReactMouseEvent, r: Row) => {
    e.preventDefault();
    choose(r.sel);
    const s = r.sel.k === "site" ? sites.find((x) => x.id === (r.sel as { id: string }).id) ?? null : null;
    const d = s ? deployOf(s, list) : r.sel.k === "deploy" ? list.find((x) => x.id === (r.sel as { id: string }).id) ?? null : null;
    const dir = s?.root ?? d?.spec?.dir;
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: [
        d && { label: "Deploy now", hint: "Ctrl+Enter", disabled: running || !d.spec, run: () => deployNow(d) },
        d && { label: "Restart", disabled: running || !d.spec || d.spec.supervisor === "none" || d.spec.serve !== "process", run: () => restart(d) },
        d && { sep: true },
        s && { label: "Open the config", run: () => openApp("editor", { path: s.file }) },
        s && { label: "Open the config beside its logs", run: () => openWebsiteWorkspace(s, openApp) },
        s && { sep: true },
        !!dir && { label: "Open the folder in Files", run: () => openApp("files", { startPath: dir }) },
        !!dir && { label: "Open a terminal here", run: () => openApp("terminal", { cwd: dir }) },
        s?.canToggle && { sep: true },
        s?.canToggle && { label: s.enabled ? "Turn off" : "Turn on", disabled: toggling === s.id, run: () => void toggle(s) },
        s?.enabled && { label: s.ssl ? "Certificates…" : "Add HTTPS…", disabled: running, run: () => secure(s) },
        (s && !d) || d ? { sep: true } : null,
        s && !d && { label: "Set up deploys…", run: () => setUp(s) },
        d && { label: "Remove deploy setup…", danger: true, disabled: running, run: () => setRemoving(d) },
      ],
    });
  };

  // ---- keyboard: the list moves with the arrows, Ctrl+Enter deploys and Ctrl+N brings in a project
  const onListKey = (e: ReactKeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const i = rows.findIndex((r) => r.key === view?.key);
    const next = rows[Math.max(0, Math.min(rows.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))];
    if (!next) return;
    choose(next.sel);
    requestAnimationFrame(() => document.getElementById(`dp-item-${next.key}`)?.focus());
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

  const newMenu = (e: ReactMouseEvent<HTMLButtonElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    setMenu({
      x: r.left,
      y: r.bottom + 2,
      items: [
        { label: "Website from a repository…", hint: "Ctrl+N", run: () => setCloning({}) },
        { label: "Blank website…", disabled: webServers.length === 0, run: () => setAdding(null) },
      ],
    });
  };

  const help = job?.done && job.code !== 0 ? explainFailure(job.text) : null;
  const stage = job?.done && job.code !== 0 ? failedStage(job.text) : null;
  const trouble = rows.filter((r) => r.tone === "bad" || r.tone === "warn").length;
  const live = sites.filter((s) => s.enabled).length;

  // ------------------------------------------------------------------------------ the detail pane
  let detail: ReactNode;
  if (error) {
    detail = (
      <div className="empty-state">
        <UiIcon name="websites" size={28} />
        <h3>Could not read the websites</h3>
        <p>{error}</p>
        <button className="btn" onClick={() => void load()}>
          Try again
        </button>
      </div>
    );
  } else if (!ready) {
    detail = <p className="hint dp-pad">Looking for websites on this server…</p>;
  } else if (view?.mode === "setup") {
    const s = view.site;
    const target: Target = sel?.k === "folder" ? sel.target : { root: s?.root ?? "", name: s ? slugify(s.domains[0] || s.name) : "", port: s ? upstreamPort(s.upstream) : null };
    detail = <Setup key={view.key} ctx={ctx} target={target} taken={list.map((d) => d.id)} tab={tab} setTab={setTab} web={webFor(s, null)} onCreated={onCreated} onReload={() => void load()} onClone={(dir) => setCloning({ dir, owner: target.owner })} />;
  } else if (view && current) {
    detail = <Project key={current.id} ctx={ctx} info={current} initial={null} web={webFor(view.site, current)} tab={tab} setTab={setTab} onDeploy={() => deployNow(current)} onRollback={(row) => setRollback({ d: current, row })} onCreated={onCreated} onReload={() => void load()} />;
  } else if (view?.site) {
    const site = view.site;
    detail = <Plain key={view.key} ctx={ctx} web={webFor(site, null)} onSetUp={() => setUp(site)} />;
  } else if (sel) {
    detail = (
      <div className="empty-state">
        <UiIcon name="websites" size={28} />
        <h3>That website is no longer here</h3>
        <p>It may have been removed or renamed. Pick another one on the left.</p>
      </div>
    );
  } else if (webServers.length === 0) {
    detail = (
      <div className="empty-state">
        <BrandIcon id="nginx" size={64} />
        <h3>No web server yet</h3>
        <p className="muted">Install Nginx or Apache and your websites will show up here. You can still get a project onto this server from its repository.</p>
        <span className="dp-actions">
          <button className="btn primary" onClick={() => openApp("software")}>
            Open Packages
          </button>
          <button className="btn" onClick={() => setCloning({})}>
            Get the code from a repository…
          </button>
        </span>
      </div>
    );
  } else {
    detail = (
      <div className="empty-state">
        <UiIcon name="websites" size={44} stroke={1.3} />
        <h3>{q ? "No matching websites" : "No websites yet"}</h3>
        <p className="muted">{q ? "Try a different search." : "Deploy a project from its Git repository. Every kind works: static sites, PHP, Node, Python, Ruby, Go, containers and more. Or start with a blank website."}</p>
        {!q && (
          <span className="dp-actions">
            <button className="btn primary" onClick={() => setCloning({})}>
              Website from a repository…
            </button>
            <button className="btn" onClick={() => setAdding(null)}>
              Blank website…
            </button>
          </span>
        )}
      </div>
    );
  }

  const canDeploy = !!current?.spec && !running;

  return (
    <div className="dp" onKeyDown={onKey}>
      <div className="dp-toolbar" role="toolbar" aria-label="Websites">
        <button className="btn sm primary" onClick={newMenu} aria-haspopup="menu" title="A website from a repository, or a blank one (Ctrl+N)">
          <UiIcon name="plus" size={13} stroke={2.2} /> New website
          <UiIcon name="chevronDown" size={11} />
        </button>
        <span className="dp-sep" />
        <button className="btn sm" disabled={!canDeploy} onClick={() => current && deployNow(current)} title="Fetch, build and restart (Ctrl+Enter)">
          <UiIcon name="upload" size={13} stroke={2} /> Deploy
        </button>
        <button className="btn sm" disabled={!canDeploy || current?.spec?.supervisor === "none" || current?.spec?.serve !== "process"} onClick={() => current && restart(current)} title="Restart without deploying">
          <UiIcon name="refresh" size={13} /> Restart
        </button>
        <button className="btn sm" disabled={!current?.history.length} onClick={() => setTab("history")} title="Go back to an earlier version">
          <UiIcon name="history" size={13} /> Roll back…
        </button>
        <span className="grow" />
        <input className="dp-find" type="search" placeholder="Search websites" aria-label="Search websites" value={q} onChange={(e) => setQ(e.target.value)} />
        <button className="btn sm ghost" onClick={() => setAccountsOpen(true)} title="Connect GitHub to pick private repositories and let servers fetch them">
          <UiIcon name="git" size={13} /> GitHub
        </button>
        <button className="btn sm ghost" onClick={() => void load()} title="Look again" aria-label="Refresh">
          <UiIcon name="refresh" size={13} />
        </button>
      </div>

      <div className="dp-body">
        <nav className="dp-side" aria-label="Websites">
          <div role="listbox" aria-label="Websites" onKeyDown={onListKey} className="dp-list">
            {rows.map((r, i) => {
              const on = r.key === view?.key;
              const first = r.key.startsWith("d:") && (i === 0 || rows[i - 1].key.startsWith("w:"));
              const section = i === 0 && r.key.startsWith("w:") ? "Websites" : first ? "Projects without a website" : "";
              return (
                <div key={r.key} className="dp-row">
                  {section && <div className="dp-section">{section}</div>}
                  <button id={`dp-item-${r.key}`} role="option" aria-selected={on} tabIndex={on || (!view && i === 0) ? 0 : -1} className={`dp-item ${on ? "on" : ""} ${r.off ? "off" : ""}`} onClick={() => choose(r.sel)} onContextMenu={(e) => rowMenu(e, r)}>
                    <span className={`dot ${r.tone}`} />
                    <span className="dp-item-main">
                      <span className="dp-item-name">{r.name}</span>
                      <span className="dp-item-sub">{r.sub}</span>
                    </span>
                  </button>
                </div>
              );
            })}
            {ready && rows.length === 0 && <div className="dp-side-empty">{q ? "No matching websites." : "No websites yet. Use New website to deploy a project or make a blank one."}</div>}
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
                      <span className="dp-help-text">
                        <b>{help.title}.</b> {help.detail}
                        {stage && <span className="muted"> It stopped at {stage}.</span>}
                      </span>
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
        <span>{ready ? `${sites.length} website${sites.length === 1 ? "" : "s"} · ${live} live${trouble ? ` · ${trouble} need${trouble === 1 ? "s" : ""} attention` : ""}` : "Looking…"}</span>
        {webServers.map((s) => (
          <span key={s.name} className="dp-busy">
            <i className={`dot ${s.state === "active" ? "ok" : "bad"}`} /> {s.name === "nginx" ? "Nginx" : "Apache"} {s.state}
          </span>
        ))}
        {running && (
          <span className="dp-busy">
            <i className="spin" /> {job?.title}
          </span>
        )}
        <span className="grow" />
        {loadedAt > 0 && <span className="muted">Checked {ago(loadedAt / 1000)}</span>}
      </footer>

      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => setMenu(null)} />}
      {cloning && <CloneSheet id={id} sudo={elevated || session.isRoot} me={session.user} initial={cloning} onClose={() => setCloning(null)} onGo={go} />}
      {accountsOpen && <Accounts toast={toast} onClose={() => setAccountsOpen(false)} />}
      {securing && (
        <AddHttps
          id={id}
          site={securing}
          certs={certs}
          onClose={() => setSecuring(null)}
          onStart={(req) => {
            const name = securing.name;
            setSecuring(null);
            ctx.job(`Adding HTTPS to ${name}`, (jid) => api.siteHttps(id, jid, req));
          }}
        />
      )}
      {adding !== false && info && <NewWebsite info={info} initial={adding} onClose={() => setAdding(false)} onCreate={create} />}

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
