import { redactOutput } from "../lib/siteOutput.ts";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, MouseEvent as ReactMouseEvent, ReactNode } from "react";
import { api, errText } from "../api.ts";
import ContextMenu from "../components/ContextMenu.tsx";
import type { ContextMenuItem } from "../components/ContextMenu.tsx";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import { JobPanel, useJob } from "../components/Job.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { explainFailure, failedStage, isLocalUpstream, liveDir, previewName, shortSha, slugify } from "../lib/deploy.ts";
import { pushToken } from "../lib/gitPush.ts";
import { copyText } from "../lib/clipboard.ts";
import { ago } from "../lib/format.ts";
import { buildRows, busyReason, keepDraft, launchMatches, launchTarget, linkSites, listFocusTarget, needsSudoFor, pickSel, sectionOf, selKey, staleLink, viewOf } from "../lib/links.ts";
import type { Held, Row, Sel } from "../lib/links.ts";
import { upstreamPort } from "../lib/pm2.ts";
import { openWebsiteWorkspace } from "../lib/related.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { DeployInfo, HistoryRow } from "../types/deploy.ts";
import type { Cert, NewSite, Site, Sites as SitesInfo } from "../types/manage.ts";
import AddHttps from "./AddHttps.tsx";
import CloneSheet from "./sites/CloneSheet.tsx";
import type { CloneReq } from "./sites/CloneSheet.tsx";
import type { Target } from "./sites/inspect.ts";
import NewWebsite, { domainInput } from "./sites/NewWebsite.tsx";
import { domainDefaults, type DomainTarget } from "../lib/domainTarget.ts";
import { Notice } from "./sites/parts.tsx";
import type { Ctx } from "./sites/parts.tsx";
import Plain from "./sites/Plain.tsx";
import Project from "./sites/Project.tsx";
import type { Tab } from "./sites/Project.tsx";
import Setup from "./sites/Setup.tsx";
import TrustDialog, { recordTrust } from "./sites/TrustDialog.tsx";
import { KIND_LABEL, siteName } from "./sites/Web.tsx";
import type { Web } from "./sites/Web.tsx";

const AMBIGUOUS = "More than one website or project could be this one, so EdgePane will not make another website for it. Review the web server configuration first.";

/** A window shorter than this has no room for the output beside the page: the drawer starts collapsed. */
const SHORT_MAIN = 480;

const base = (p: string) => p.replace(/\/+$/, "").split("/").pop() || "";

/** Everything about a website on one server: where it is served, what it runs, how it gets its code and how to go back. */
export default function Sites({ session, active, elevated, openApp, openSettings, setTitle, guard, siteId, newSite, deploy: launch, n }: AppViewProps) {
  const id = session.id;
  const toast = useToast();
  const [info, setInfo] = useState<SitesInfo | null>(null);
  const [deploys, setDeploys] = useState<DeployInfo[] | null>(null);
  const [certsFailed, setCertsFailed] = useState(false);
  const [certs, setCerts] = useState<Cert[]>([]);
  const [error, setError] = useState("");
  const [order, setOrder] = useState("server");
  const pinKey = "websites:pinned:" + session.label;
  const [pins, setPins] = useState<string[]>(() => {
    try {
      const data = JSON.parse(localStorage.getItem(pinKey) ?? "[]");
      return Array.isArray(data) ? data.filter(v => typeof v === "string") : [];
    } catch { return []; }
  });
  const togglePin = (key: string) => {
    const next = pins.includes(key) ? pins.filter(k => k !== key) : [...pins, key];
    setPins(next);
    try { localStorage.setItem(pinKey, JSON.stringify(next)); } catch { toast("Pins will only last for this session."); }
  };
  const [statusFilter, setStatusFilter] = useState("all");
  const [q, setQ] = useState("");
  const [sel, setSel] = useState<Sel | null>(siteId ? { k: "site", id: siteId } : null);
  const [dirty, setDirty] = useState(false);
  const [tab, setTab] = useState<Tab>("overview");
  const [mode, setMode] = useState<"normal" | "compact" | "expanded">("normal");
  const mainRef = useRef<HTMLElement>(null);
  /** the window (not the screen) is too short to show the output beside the page */
  const shortWindow = () => (mainRef.current?.clientHeight ?? Infinity) < SHORT_MAIN;
  const [jobSite, setJobSite] = useState("");
  const [stream, setStream] = useState(0);
  /** the list row that last had focus: the one Tab lands on */
  const [roving, setRoving] = useState<string | null>(null);
  const [out, setOut] = useState<{ title: string; text: string } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);
  const [rollback, setRollback] = useState<{ d: DeployInfo; row: HistoryRow } | null>(null);
  const [archives, setArchives] = useState<Awaited<ReturnType<typeof api.siteArchives>> | null>(null);
  const [restoring, setRestoring] = useState(false);
  const [deleteSite, setDeleteSite] = useState<Site | null>(null);
  const [confirmation, setConfirmation] = useState("");
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState("");
  const [removing, setRemoving] = useState<DeployInfo | null>(null);
  /** a project whose first deploy still needs the user to trust its commands */
  const [trusting, setTrusting] = useState<DeployInfo | null>(null);
  const [cloning, setCloning] = useState<Partial<CloneReq> | null>(null);
  const [securing, setSecuring] = useState<Site | null>(null);
  const [aliasSite, setAliasSite] = useState<Site | null>(null);
  const [aliasValue, setAliasValue] = useState("");
  const [aliasError, setAliasError] = useState("");
  const [savingAlias, setSavingAlias] = useState(false);
  const [adding, setAdding] = useState<DomainTarget | null | false>(false);
  const [toggling, setToggling] = useState<string | null>(null);
  const [loadedAt, setLoadedAt] = useState(0);
  /** where a finished job left something the user may want, when they were busy elsewhere */
  const [followUp, setFollowUp] = useState<{ text: string; sel: Sel; tab: Tab } | null>(null);
  const thenRef = useRef<((ok: boolean) => void) | null>(null);
  // the latest of these, for callbacks that outlive the render that made them (a job's end, a response, a confirm dialog)
  const dirtyRef = useRef(false);
  dirtyRef.current = dirty;
  const selRef = useRef<Sel | null>(null);
  selRef.current = sel;
  /** a job was started and the render that shows it has not happened yet */
  const jobLock = useRef(false);
  /** a direct change (switch, domain, delete, restore) is in flight */
  const opRef = useRef(false);
  const heldRef = useRef<Held | null>(null);
  const targetRef = useRef<{ sel: string; target: Target } | null>(null);

  const sites = useMemo(() => info?.sites ?? [], [info]);
  const list = useMemo(() => deploys ?? [], [deploys]);
  const webServers = useMemo(() => info?.servers.filter((s) => s.name !== "caddy") ?? [], [info]);
  const ready = !!info && !!deploys;

  // A slow scan must not leave the window empty: an answer is shown unless a newer one already was.
  const loads = useRef({ made: 0, applied: 0, inflight: 0 });
  const load = useCallback(async () => {
    const request = ++loads.current.made;
    loads.current.inflight++;
    try {
      const [d, i, c] = await Promise.all([api.deployStatus(id), api.sitesList(id), api.certsScan(id).then((r) => r.certs).catch(() => null)]);
      if (request > loads.current.applied) {
        loads.current.applied = request;
        setDeploys(d);
        setInfo(i);
        setCertsFailed(c === null);
        setCerts(c ?? []);
        setError("");
        setLoadedAt(Date.now());
      }
      return { d, s: i.sites };
    } catch (e) {
      if (request > loads.current.applied) setError(errText(e));
      return null;
    } finally {
      loads.current.inflight--;
    }
  }, [id]);

  const { job: rawJob, running, start, dismiss, panel } = useJob((ok) => {
    jobLock.current = false;
    void load();
    const t = thenRef.current;
    thenRef.current = null;
    t?.(ok);
  }, id);
  const job = useMemo(() => rawJob && { ...rawJob, text: redactOutput(rawJob.text) }, [rawJob]);

  useEffect(() => {
    setTitle("Websites");
  }, [setTitle]);

  useEffect(() => {
    if (!active) return;
    void load();
    // not while the last look is still going: on a big server it can take longer than the interval
    const t = setInterval(() => !document.hidden && loads.current.inflight === 0 && void load(), 15000);
    return () => clearInterval(t);
  }, [active, load]);

  // shrinking the window below what the output and the page can share collapses the output; the person can open it again
  const shown = !!(job || out);
  useEffect(() => {
    const el = mainRef.current;
    if (!el || !shown || typeof ResizeObserver === "undefined") return;
    let was = shortWindow();
    const watch = new ResizeObserver(() => {
      const now = shortWindow();
      if (now && !was) setMode("compact");
      was = now;
    });
    watch.observe(el);
    return () => watch.disconnect();
    // shortWindow only reads the element
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shown]);

  // closing the window, the workspace or the connection must not drop a draft without asking
  useEffect(() => {
    guard(() => !dirtyRef.current || confirm("Discard unsaved website changes?"));
  }, [guard]);

  // a search hit or another window's link to one website
  useEffect(() => {
    if (!siteId || (dirty && !confirm("Discard unsaved changes to open the selected website?"))) return;
    setSel({ k: "site", id: siteId });
    setTab("overview");
    setQ("");
  }, [siteId, n]);

  // the Node apps window asks for a domain in front of an app that already runs
  useEffect(() => {
    if (!newSite) return;
    if (dirty) return void toast("Save or discard your unsaved changes, then add the domain again.", "error");
    setAdding({ name: newSite.name || (newSite.port ? `app-${newSite.port}` : "app"), port: newSite.port, kind: "proxy" });
  }, [newSite, n]);

  // a link to one deploy, or to a folder to set deploys up for
  useEffect(() => {
    if (!launch || !ready || (dirty && !confirm("Discard unsaved changes to open another deployment?"))) return;
    const matches = launchMatches(list, launch);
    if (matches.length > 1) {
      setQ(launch.root ?? "");
      toast("Several deployments use this folder. Select the project to open.");
      return;
    }
    const d = matches[0] ?? null;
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
  const links = useMemo(() => linkSites(sites, list), [sites, list]);
  const rows: Row[] = useMemo(
    () => buildRows(sites, list, { query: q, filter: statusFilter, order, pins, siteName, kindLabel: (k) => KIND_LABEL[k] ?? k }),
    [sites, list, q, statusFilter, order, pins],
  );

  // ---- what the detail pane shows
  const view = useMemo(() => viewOf(sel, sites, list), [sel, sites, list]);
  const groups = useMemo(() => {
    const out: { id: string; title: string; rows: Row[] }[] = [];
    rows.forEach((r, i) => {
      const sec = sectionOf(rows, i);
      if (sec || !out.length) out.push({ id: sec || "websites", title: sec === "projects" ? "Projects without a website" : "Websites", rows: [] });
      out[out.length - 1].rows.push(r);
    });
    return out;
  }, [rows]);
  const tabStop = [roving, view?.key].find((k) => k && rows.some((r) => r.key === k)) ?? rows[0]?.key;

  // with nothing chosen, show the first one
  useEffect(() => {
    if (sel || !rows.length) return;
    setSel(rows[0].sel);
    setTab("overview");
  }, [rows, sel]);

  // once they are looking at it, a pointer to what a job made has done its work
  useEffect(() => {
    if (followUp && selKey(sel) === selKey(followUp.sel)) setFollowUp(null);
  }, [sel, followUp]);

  // while the user is editing, the project stays what it was when they started, whatever one read of the server says
  const wanted = view?.mode === "view" ? view.deploy : null;
  const kept = keepDraft({ sel: selKey(sel), current: wanted, held: heldRef.current, dirty });
  heldRef.current = kept.held;
  const current = kept.shown;

  const busy = running || !!error || savingAlias || deleting || restoring || !!toggling;
  const latest = useRef({ error: "", running: false, changing: false });
  latest.current = { error, running, changing: savingAlias || deleting || restoring || !!toggling };
  /** True (after saying why) when a change cannot start now. Reads the latest state, so a callback from an older render is refused too. */
  const guardBusy = (): boolean => {
    const why = busyReason({ error: latest.current.error, running: latest.current.running || jobLock.current, changing: latest.current.changing || opRef.current });
    if (why) toast(why, "error");
    return !!why;
  };

  /** Run a job in the output drawer. False when it was refused, so a sheet that asked for it can stay open. */
  const startJob = (title: string, begin: (jobId: string) => Promise<unknown>, then?: (ok: boolean) => void, retryable = false, at?: { key: string; subject: string }): boolean => {
    if (guardBusy()) return false;
    jobLock.current = true;
    setJobSite(at?.key ?? view?.key ?? "");
    thenRef.current = then ?? null;
    setMode(shortWindow() ? "compact" : "normal");
    setStream((x) => x + 1);
    setOut(null);
    start((at?.subject ?? (view?.site ? siteName(view.site) : current?.id || session.label)) + " · " + title, begin, undefined, retryable).catch(() => { jobLock.current = false; });
    return true;
  };

  const ctx: Ctx = {
    id,
    session,
    elevated,
    openApp,
    toast,
    busy,
    job: (title, begin, then, retryable = false) => void startJob(title, begin, then, retryable),
    showLog: (title, text) => {
      if (running) return toast("Wait for the current task to finish before opening a saved log.");
      setMode(shortWindow() ? "compact" : "normal");
      setStream(n => n + 1);
      dismiss();
      setOut({ title, text: redactOutput(text) });
    },
    openAccounts: () => openSettings("connections"),
  };

  const domainFor = (d: DeployInfo): DomainTarget => {
    const s = d.spec!;
    if (s.serve === "process" || s.serve === "container") return { deploymentId: d.id, name: d.id, port: s.port ?? undefined, kind: "proxy" };
    return { deploymentId: d.id, name: d.id, root: liveDir(s), subdir: s.publishDir || undefined, kind: s.serve === "php-fpm" ? "php" : "static" };
  };

  /** Go to what a finished job made. If the user has moved on, or has edits to keep, say where it is instead of taking the view away. */
  const arrive = (to: Sel, to_tab: Tab, text: string, started: string, draftIsTheJob = false) => {
    if (selKey(selRef.current) === started && (draftIsTheJob || !dirtyRef.current)) {
      setSel(to);
      setTab(to_tab);
      setFollowUp(null);
      return;
    }
    setFollowUp({ text, sel: to, tab: to_tab });
    toast(text);
  };

  const toggle = async (s: Site) => {
    if (guardBusy()) return;
    opRef.current = true;
    setToggling(s.id);
    try {
      toast(await api.siteToggle(id, s.server, s.name, !s.enabled));
    } catch (e) {
      toast(errText(e), "error");
    }
    opRef.current = false;
    setToggling(null);
    void load();
  };
  const secure = (s: Site) => (s.ssl ? openApp("certificates") : setSecuring(s));

  const showArchives = async () => {
    try { setArchives(await api.siteArchives(id)); }
    catch (e) { toast(errText(e), "error"); }
  };
  const restoreSite = async (archive: string, original: string) => {
    if (restoring || guardBusy() || !confirm("Restore " + original + " and reload the web server if previously enabled?")) return;
    opRef.current = true;
    setRestoring(true);
    try {
      await api.siteRestore(id, archive);
      await load();
      setArchives(null);
      toast("Website configuration restored");
    } catch (e) { toast(errText(e), "error"); }
    finally { opRef.current = false; setRestoring(false); }
  };

  const askDelete = (site: Site) => {
    setDeleteError("");
    setConfirmation("");
    setDeleteSite(site);
  };
  const confirmDelete = async () => {
    if (!deleteSite || deleting || confirmation !== siteName(deleteSite) || guardBusy()) return;
    opRef.current = true;
    setDeleting(true);
    try {
      const backup = await api.siteDelete(id, deleteSite.file, deleteSite.domains, deleteSite.siblings);
      setDeleteSite(null);
      toast(`Website deleted. Configuration archived at ${backup}`);
      await load();
      setSel(null);
      setTab("overview");
    } catch (e) {
      setDeleteError(errText(e));
    } finally {
      opRef.current = false;
      setDeleting(false);
    }
  };

  const alias = info && domainInput(aliasValue, info);
  const canAddAlias = alias?.valid && !alias.duplicate && !busy;
  const addAlias = async () => {
    if (!aliasSite || !alias || !canAddAlias || guardBusy()) return;
    opRef.current = true;
    setSavingAlias(true);
    try {
      await api.siteAddDomain(id, aliasSite.file, aliasSite.domains[0], alias.domain);
      setAliasSite(null);
      toast(`${alias.domain} added to ${siteName(aliasSite)}`);
      await load();
    } catch (e) {
      setAliasError(errText(e));
    } finally {
      opRef.current = false;
      setSavingAlias(false);
    }
  };

  const changeDomain = async (site: Site, domain: string, action: "primary" | "remove") => {
    if (guardBusy()) return;
    const message = action === "remove"
      ? "Remove " + domain + " from " + siteName(site) + "? DNS and certificates will stay unchanged."
      : "Make " + domain + " primary? The previous address will stay connected. This does not create a redirect.";
    if (!confirm(message)) return;
    opRef.current = true;
    setSavingAlias(true);
    try {
      await api.siteAddDomain(id, site.file, site.domains[0], domain, action);
      await load();
      toast(action === "remove" ? "Domain removed" : "Primary domain changed");
    } catch (e) {
      toast(errText(e), "error");
    } finally { opRef.current = false; setSavingAlias(false); }
  };

  const webFor = (site: Site | null, d: DeployInfo | null, ambiguous = false): Web => ({
    site,
    certs,
    canHost: webServers.length > 0,
    toggling: !!site && toggling === site.id,
    onDelete: askDelete,
    onToggle: (s) => void toggle(s),
    onSecure: secure,
    onCertificate: setSecuring,
    changeDomain,
    onChanged: () => void load(),
    onFreeAddress: (ip, allowIp) => {
      if (ambiguous) return toast(AMBIGUOUS, "error");
      if (!d?.spec || !info) return toast("This project's settings could not be read. Refresh, then try again.", "error");
      const t = domainFor(d);
      const domain = previewName(d.id, ip);
      if (!domain) return toast("A free address cannot be made from this server's address. Add a domain instead.", "error");
      const { name, preferred, servers } = domainDefaults(t, info);
      const server = preferred ?? servers[0];
      if (!server) return toast("Install Nginx or Apache first: a free address needs a web server to serve it.", "error");
      const proxy = t.kind === "proxy";
      create({ name, domain, server, kind: t.kind, deploymentId: t.deploymentId, port: proxy ? t.port ?? null : null, root: proxy ? null : t.root, subdir: proxy ? null : t.subdir || null, allowIp });
    },
    onDomain: () => {
      if (site?.certbot) {
        toast("This website's certificate is managed by Certbot. Add the address with Certbot (certbot --expand), then it appears here.", "error");
      } else if (site) {
        setAliasValue("");
        setAliasError("");
        setAliasSite(site);
      } else if (ambiguous) toast(AMBIGUOUS, "error");
      else if (d?.spec) setAdding(domainFor(d));
      else toast("This project's settings could not be read. Refresh, then try again.", "error");
    },
  });

  const deployNow = (d: DeployInfo) => {
    if (dirty) return toast("Save or revert changes before deploying.", "error");
    if (!d.spec) return toast("This project's settings could not be read, so it cannot be deployed.", "error");
    if (d.spec.owner === "root") return toast("Check the deployment account in Runtime.", "error");
    if (d.spec.branch && d.branch && d.spec.branch !== d.branch) return toast("The checked-out branch differs from Settings.", "error");
    // the server refuses a first deploy until the user has seen the commands; ask here too, not only in the project tab
    if (d.trusted === false) return setTrusting(d);
    ctx.job(`Deploying ${d.id}`, (jid) => api.deployRun(id, jid, d.id, d.spec!.owner));
  };
  const restart = (d: DeployInfo) => {
    if (!d.spec) return toast("This project's settings could not be read, so it cannot be restarted.", "error");
    ctx.job(`Restarting ${d.id}`, (jid) => api.deployRestart(id, jid, d.id, d.spec!.owner));
  };

  const onCreated = async (newId: string, owner: string, andDeploy: boolean, account: string) => {
    const started = selKey(selRef.current);
    // the server needs the token before its first fetch, so it goes first
    let accessReady = true;
    if (account) {
      try {
        await pushToken(id, account, newId, owner);
      } catch (e) {
        accessReady = false;
        toast(`The site is set up, but it could not be given access to the repository: ${errText(e)}`, "error");
      }
    }
    const looked = load();
    const deployed = andDeploy && accessReady && startJob(`Deploying ${newId}`, (jid) => api.deployRun(id, jid, newId, owner), undefined, false, { key: `d:${newId}`, subject: newId });
    const r = await looked;
    const to = r ? pickSel(newId, r.s, r.d) : ({ k: "deploy", id: newId } as Sel);
    // what made the view unsaved is the draft that was just saved, so only a move to another selection counts
    arrive(to, "overview", `${newId} is set up on the server. Open it to deploy.`, started, true);
    // the help for a failed first deploy belongs to the project's own row, which is not the setup view the job started from
    if (deployed && r) setJobSite(viewOf(to, r.s, r.d)?.key ?? `d:${newId}`);
  };

  const go = (r: CloneReq) => {
    const started = selKey(selRef.current);
    const name = base(r.dir);
    const ok = startJob("Getting the code", (jid) => api.deployClone(id, jid, r.repo, r.branch, r.dir, r.owner, r.account, r.isolated), (ok) => {
      if (!ok) return;
      arrive({ k: "folder", target: { root: r.dir, name, port: null, owner: r.owner, repo: r.repo, account: r.account ?? undefined, appDir: r.appDir } }, "settings", `The code for ${name} is on the server. Open it to set up deploys.`, started);
    });
    if (ok) setCloning(null);
  };

  const create = (site: NewSite) => {
    const started = selKey(selRef.current);
    const ok = startJob(`Creating ${site.name}`, (jid) => api.siteCreate(id, jid, site), (ok) => {
      if (!ok) return;
      void load().then((r) => {
        const s = r?.s.find((x) => x.server === site.server && (x.name === site.name || x.name === site.name + ".conf"));
        if (s) arrive({ k: "site", id: s.id }, "overview", `${site.domain || site.name} is ready. Open it to see the website.`, started);
      });
    });
    if (ok) setAdding(false);
  };

  const confirmRollback = () => {
    const { d, row } = rollback!;
    if (!startJob(`Rolling ${d.id} back to ${shortSha(row.sha)}`, (jid) => api.deployRollback(id, jid, d.id, d.spec!.owner, row.sha))) return;
    setRollback(null);
    setTab("overview");
  };
  const confirmRemove = () => {
    const d = removing!;
    if (!startJob(`Removing the deploy setup of ${d.id}`, (jid) => api.deployRemove(id, jid, d.id), (ok) => {
      if (ok) setTab("overview");
    })) return;
    setRemoving(null);
  };

  const choose = (s: Sel) => {
    if (JSON.stringify(sel) === JSON.stringify(s)) return true;
    if (dirty && !confirm("Discard unsaved website changes? Cancel to keep editing.")) return false;
    setSel(s);
    setTab("overview");
    return true;
  };

  const setUp = (s: Site) => {
    if (!choose({ k: "setup", siteId: s.id })) return;
    setTab("settings");
  };

  const rowMenu = (e: ReactMouseEvent, r: Row) => {
    e.preventDefault();
    if (error) return;
    if (!choose(r.sel)) return;
    const s = r.sel.k === "site" ? sites.find((x) => x.id === (r.sel as { id: string }).id) ?? null : null;
    const link = s ? links.of(s) : null;
    const d = link ? link.deploy : r.sel.k === "deploy" ? list.find((x) => x.id === (r.sel as { id: string }).id) ?? null : null;
    const dir = s?.root ?? d?.spec?.dir;
    // a removed setup leaves its id in the website's configuration, so it needs its own way back in
    const canSetUp = !!s && !d && link!.candidates.length === 0 && (!s.deploymentId || staleLink(s, list));
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: pins.includes(r.key) ? "Unpin" : "Pin to top", run: () => togglePin(r.key) },
        { sep: true },
        d && { label: "Deploy now", hint: "Ctrl+Enter", disabled: busy || dirty || !d.spec || d.spec.owner === "root", run: () => deployNow(d) },
        d && { label: "Restart", disabled: busy || dirty || !d.spec || d.spec.supervisor === "none" || d.spec.serve !== "process", run: () => restart(d) },
        d && { sep: true },
        s && { label: "Open the config", run: () => openApp("editor", { path: s.file }) },
        s && { label: "Open the config beside its logs", run: () => openWebsiteWorkspace(s, openApp) },
        s && { sep: true },
        !!dir && { label: "Open the folder in Files", run: () => openApp("files", { startPath: dir }) },
        !!dir && { label: "Open a terminal here", run: () => openApp("terminal", { cwd: dir }) },
        s?.canToggle && { sep: true },
        s?.canToggle && { label: s.enabled ? "Turn off" : "Turn on", disabled: busy, run: () => void toggle(s) },
        s?.enabled && { label: s.ssl ? "Certificates…" : "Add HTTPS…", disabled: busy, run: () => secure(s) },
        (s && !d) || d ? { sep: true } : null,
        canSetUp && { label: "Set up deploys…", run: () => setUp(s!) },
        d && { label: "Remove deploy setup…", danger: true, disabled: busy, run: () => setRemoving(d) },
        s && { label: "Delete website", danger: true, disabled: busy, run: () => askDelete(s) },
      ],
    });
  };

  // ---- keyboard: the list moves with the arrows, Ctrl+Enter deploys and Ctrl+N brings in a project
  const onListKey = (e: ReactKeyboardEvent) => {
    // focus moves; Enter (or a click) on the focused row is what opens it, so a key press never throws away a draft
    const at = rows.findIndex((r) => r.key === (roving ?? view?.key));
    const to = listFocusTarget(e.key, at, rows.length);
    if (to === null) return;
    e.preventDefault();
    const next = rows[to];
    setRoving(next.key);
    document.getElementById(`dp-item-${next.key}`)?.focus();
  };
  const onKey = (e: ReactKeyboardEvent) => {
    if (e.defaultPrevented || e.nativeEvent.isComposing || (e.target as HTMLElement).closest("input, textarea, select, [contenteditable], [role=dialog]")) return;
    if (error || archives || deleteSite || removing || rollback || securing || cloning || aliasSite || adding !== false) return;
    const mod = e.ctrlKey || e.metaKey;
    // only where the user is working with the list or with the Deploy button: a stray Ctrl+Enter elsewhere must not start a deploy
    if (mod && e.key === "Enter" && current && (e.target as HTMLElement).closest(".dp-list, .dp-toolbar, button[title*='Ctrl+Enter']")) {
      e.preventDefault();
      if (dirty) return void toast("Save or discard your unsaved changes before deploying.", "error");
      if (current.spec && needsSudoFor(current.spec.owner, session.user, elevated, session.isRoot) && !confirm(`Deploying as ${current.spec.owner} needs administrator rights, and Sudo is off in the top bar. Try anyway?`)) return;
      deployNow(current);
    }
    if (!busy && !dirty && mod && e.key.toLowerCase() === "n") {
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

  // ---- what the user should know about the selection that the pane itself does not say
  const notices: ReactNode[] = [];
  if (info?.unreadable?.length) notices.push(<Notice key="unreadable" tone="warn">{info.unreadable.length} web server configuration {info.unreadable.length === 1 ? "file" : "files"} could not be read, so {info.unreadable.length === 1 ? "a website" : "some websites"} may be missing here. Turn on administrator access, then refresh. Creating, restoring and adding addresses are paused until then.</Notice>);
  if (kept.stale) notices.push(<Notice key="changed" tone="warn">This project changed on the server while you were editing it. Your edits are kept here: save or discard them, then refresh to see the new state.</Notice>);
  if (view?.mode === "view" && current && view.users > 1) notices.push(<Notice key="shared">{view.users} websites use {current.id}. Changes to the project apply to all of them; showing {view.site ? siteName(view.site) : current.id}.</Notice>);
  if (view?.mode === "view" && view.site && !current && staleLink(view.site, list)) notices.push(
    <Notice key="gone" tone="warn" action={<button className="btn sm" disabled={busy} onClick={() => setUp(view.site!)}>Set up deploys…</button>}>
      This website still names the deployment <b className="mono">{view.site.deploymentId}</b>, which is no longer on the server. Set deploys up again to link them.
    </Notice>,
  );
  if (view?.mode === "view" && view.ambiguous && current && !view.site) notices.push(<Notice key="ambiguous" tone="warn">{AMBIGUOUS}</Notice>);
  if (followUp) notices.push(
    <Notice key="follow" action={<span className="dp-actions">
      <button className="btn sm" onClick={() => { if (choose(followUp.sel)) { setTab(followUp.tab); setFollowUp(null); } }}>Open</button>
      <button className="btn sm ghost" onClick={() => setFollowUp(null)}>Dismiss</button>
    </span>}>{followUp.text}</Notice>,
  );

  const help = job?.done && job.code !== 0 ? explainFailure(job.text, job.code) : null;
  const stage = job?.done && job.code !== 0 ? failedStage(job.text) : null;
  const trouble = rows.filter((r) => r.tone === "bad" || r.tone === "warn").length;
  const live = sites.filter((s) => s.enabled).length;

  // what a setup looks at. Once the user has edited it, it stays what it was: a re-read of the server must not restart the inspection and drop the draft.
  let setupTarget: Target | null = null;
  if (view?.mode === "setup") {
    const s = view.site;
    const key = selKey(sel);
    const held = targetRef.current;
    if (dirty && held && held.sel === key) setupTarget = held.target;
    else if (sel?.k === "folder") setupTarget = sel.target;
    else if (s) {
      // a website whose setup was removed still names it: setting up again under that name links the two again
      const name = s.deploymentId && staleLink(s, list) ? s.deploymentId : slugify(s.domains[0] || s.name);
      // only a program on this server itself can be what listens on the port; a remote upstream is somebody else's
      setupTarget = { root: s.root ?? "", name, port: isLocalUpstream(s.upstream) ? upstreamPort(s.upstream) : null };
    }
    targetRef.current = setupTarget ? { sel: key, target: setupTarget } : null;
  } else targetRef.current = null;

  // ------------------------------------------------------------------------------ the detail pane
  let detail: ReactNode;
  if (error && !ready) {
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
  } else if (setupTarget) {
    const target = setupTarget;
    detail = <Setup onDirty={setDirty} key={view!.key} ctx={ctx} target={target} taken={list.map((d) => d.id)} tab={tab} setTab={setTab} web={webFor(view!.site, null)} onCreated={onCreated} onReload={() => void load()} onClone={(dir) => setCloning({ dir, owner: target.owner })} />;
  } else if (current && !current.spec) {
    detail = <div className="empty-state"><h3>Cannot read deployment settings for {current.id}</h3>
      <p>Check the saved configuration and permissions, then refresh.</p>
      <button className="btn" onClick={() => void load()}>Refresh</button>
    </div>;
  } else if (view && current) {
    detail = <Project onDirty={setDirty} key={current.id} ctx={ctx} info={current} initial={null} onRemove={() => setRemoving(current)} onRestart={() => restart(current)} web={webFor(view.site, current, view.ambiguous)} tab={tab} setTab={setTab} onDeploy={() => deployNow(current)} onRollback={(row) => setRollback({ d: current, row })} onCreated={onCreated} onReload={() => void load()} />;
  } else if (view?.site) {
    const site = view.site;
    detail = <Plain tab={tab} setTab={setTab} key={view.key} ctx={ctx} web={webFor(site, null)} matches={links.of(site).candidates.map(d => d.id)} review={id => { setSel({ k: "deploy", id }); setTab("overview"); }} onSetUp={() => setUp(site)} />;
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
        <h3>{q || statusFilter !== "all" ? "No matching websites" : "No websites yet"}</h3>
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



  return (
    <div className="dp" onKeyDown={onKey}>
      <div className="dp-toolbar" role="toolbar" aria-label="Websites">
        <button className="btn sm primary" onClick={newMenu} aria-haspopup="menu" disabled={busy || dirty} title="A website from a repository, or a blank one (Ctrl+N)">
          <UiIcon name="plus" size={13} stroke={2.2} /> New website
          <UiIcon name="chevronDown" size={11} />
        </button>
        <span className="grow" />
        <button className="btn sm ghost" disabled={running} onClick={showArchives}>Deleted websites</button>
        <button className="btn sm ghost" onClick={() => openSettings("connections")} title="Open Connections to connect GitHub, so you can pick private repositories and let servers fetch them">
          <UiIcon name="git" size={13} /> GitHub
        </button>
        <button className="btn sm ghost" onClick={() => void load()} title="Look again" aria-label="Refresh">
          <UiIcon name="refresh" size={13} />
        </button>
      </div>

      <div className="dp-body">
        <nav className="dp-side" aria-label="Websites">
          <div className="dp-search">
            <input className="dp-find" type="search" placeholder="Search websites" aria-label="Search websites" value={q} onChange={(e) => setQ(e.target.value)} />
            <select aria-label="Filter websites" value={statusFilter} onChange={e => setStatusFilter(e.target.value)}>
              <option value="all">All websites</option>
              <option value="attention">Needs attention</option>
              <option value="off">Disabled</option>
              <option value="unlinked">Unlinked projects</option>
            </select>
            <select aria-label="Sort websites" value={order} onChange={e => setOrder(e.target.value)}>
              <option value="server">Server order</option>
              <option value="name">Name A to Z</option>
              <option value="attention">Issues first</option>
            </select>
          </div>
          <div onKeyDown={onListKey} className="dp-list">
            {groups.map((g) => (
              <div key={g.id} className="dp-group" role="group" aria-labelledby={`dp-section-${g.id}`}>
                <div className="dp-section" id={`dp-section-${g.id}`}>{g.title}</div>
                {g.rows.map((r) => {
                  const on = r.key === view?.key;
                  return (
                    <button key={r.key} id={`dp-item-${r.key}`} aria-current={on ? "true" : undefined} tabIndex={r.key === tabStop ? 0 : -1} className={`dp-item ${on ? "on" : ""} ${r.off ? "off" : ""}`} onFocus={() => setRoving(r.key)} onClick={() => choose(r.sel)} onContextMenu={(e) => rowMenu(e, r)}>
                      <span className={`dot ${r.tone}`} />
                      <span className="dp-item-main">
                        <span className="dp-item-name">{r.name}{pins.includes(r.key) && <small> (pinned)</small>}</span>
                        <span className="dp-item-sub">{r.sub}</span>
                      </span>
                    </button>
                  );
                })}
              </div>
            ))}
            {ready && rows.length === 0 && <div className="dp-side-empty">{q || statusFilter !== "all" ? "No matching websites." : "No websites yet. Use New website to deploy a project or make a blank one."}</div>}
          </div>
        </nav>

        <main className="dp-main" ref={mainRef}>
          {certsFailed && !error && <div className="dp-notice warn" role="status">Certificate scan failed. Coverage and expiry are unknown. <button className="btn sm" onClick={() => void load()}>Retry</button></div>}
          {error && ready && <div className="dp-notice warn" role="alert">Refresh failed. Showing the last known state. {error}</div>}
          {notices}
          <div className="dp-pane">{detail}</div>
          {(job || out) && (
            <section className={`dp-drawer dp-output-${mode}`} aria-label="Output">
              {help && (
                <div className="dp-help" role="alert">
                  <span className="dp-help-text">
                    <b>{help.title}.</b> {help.detail}
                    {stage && <span className="muted"> It stopped at {stage}.</span>}
                  </span>
                  {help.go && jobSite === view?.key && (
                    <button className="btn sm" onClick={() => setTab(help.go!)}>
                      Open {help.go}
                    </button>
                  )}
                </div>
              )}
              <JobPanel key={stream} {...panel}
                job={job ?? { ...out!, done: true, code: 0 }}
                onDismiss={job ? dismiss : () => setOut(null)}
                output={{
                  mode, resize: setMode, archived: !job,
                  copy: text => void copyText(text).then(ok => ok ? toast("Output copied") : toast("Could not copy output", "error")),
                }}
              />
            </section>
          )}
        </main>
      </div>

      <footer className="dp-status" role="status">
        <span>{ready ? `${sites.length} website${sites.length === 1 ? "" : "s"} · ${live} enabled${trouble ? ` · ${trouble} need${trouble === 1 ? "s" : ""} attention` : ""}` : "Looking…"}</span>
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
      {securing && (
        <AddHttps
          id={id}
          site={securing}
          certs={certs}
          onClose={() => setSecuring(null)}
          onStart={(req) => {
            const name = securing.name;
            if (startJob(`Adding HTTPS to ${name}`, (jid) => api.siteHttps(id, jid, req))) setSecuring(null);
          }}
        />
      )}
      {aliasSite && alias && (
        <Modal title="Add domain" form onClose={savingAlias ? undefined : () => setAliasSite(null)}
          footer={<>
            <button className="btn" disabled={savingAlias} onClick={() => setAliasSite(null)}>Cancel</button>
            <button className="btn primary" disabled={!canAddAlias} onClick={addAlias}>{savingAlias ? "Adding…" : "Add domain"}</button>
          </>}>
          <p className="dp-lead">Serve the same website at another address. <strong>{siteName(aliasSite)}</strong> stays primary.</p>
          <label className="field">
            <span>Domain</span>
            <input autoFocus autoCapitalize="off" spellCheck={false} placeholder="www.example.com" disabled={savingAlias}
              value={aliasValue} onChange={e => { setAliasValue(e.target.value); setAliasError(""); }}
              onKeyDown={e => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); void addAlias(); } }} />
            {alias.duplicate ? <em role="alert">This domain is already configured on this server.</em>
              : aliasValue && !alias.valid ? <em>Enter a hostname without a protocol, port or path.</em> : null}
          </label>
          <p className="muted small">Point the domain’s DNS to this server. Adding it here does not issue a certificate or change DNS.</p>
          {!aliasSite.enabled && <p className="muted small">The site will stay disabled.</p>}
          {aliasError && <p className="dp-bad" role="alert">{aliasError}</p>}
        </Modal>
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

      {archives && <Modal title="Deleted websites" onClose={restoring ? undefined : () => setArchives(null)}
        footer={<button className="btn" disabled={restoring} onClick={() => setArchives(null)}>Close</button>}>
        {!archives.length && <p>No restorable configurations found.</p>}
        {archives.map(entry => <div className="set-row" key={entry.archive}>
          <div><b>{entry.domains.join(", ") || entry.original}</b><div className="set-help">{entry.original}{entry.members && entry.members.length > 1 ? ` · one of ${entry.members.length} files this website was kept in (restore each)` : ""}</div></div>
          <button className="btn sm" disabled={restoring} onClick={() => restoreSite(entry.archive, entry.original)}>Restore</button>
        </div>)}
      </Modal>}
      {deleteSite && (
        <Modal title={`Delete ${siteName(deleteSite)}?`} onClose={deleting ? undefined : () => setDeleteSite(null)}
          footer={<>
            <button className="btn ghost" disabled={deleting} onClick={() => setDeleteSite(null)}>Cancel</button>
            <button className="btn danger" disabled={busy || confirmation !== siteName(deleteSite)} onClick={confirmDelete}>
              {deleting ? "Deleting…" : "Delete website"}
            </button>
          </>}>
          <p>This removes all routes in <strong className="mono">{deleteSite.file}</strong> and archives the configuration on the server.</p>
          {!!deleteSite.siblings?.length && <p className="dp-notice warn">This website is kept in {deleteSite.siblings.length + 1} files (for example one for HTTP and one for HTTPS). All of them are archived together: <span className="mono">{[deleteSite.file, ...deleteSite.siblings].join(", ")}</span></p>}
          {!!deleteSite.domains.length && <p>Addresses affected<br /><strong>{deleteSite.domains.join(", ")}</strong></p>}
          {links.of(deleteSite).candidates.some((d) => d.spec?.autoDeploy) && <p className="dp-notice warn">Automatic deployment is enabled. Disable it in Settings first if you want to stop code updates.</p>}
          {deleteSite.root && <p>Retained folder <strong className="mono">{deleteSite.root}</strong></p>}
          <p>Application files, databases, certificates and DNS records stay in place. Running processes and automatic deployments can continue.</p>
          <label>Type <b>{siteName(deleteSite)}</b> to confirm
            <input autoFocus autoComplete="off" spellCheck={false} disabled={deleting} value={confirmation} onChange={e => setConfirmation(e.target.value)} />
          </label>
          {deleteError && <p className="dp-bad" role="alert">{deleteError}</p>}
        </Modal>
      )}

      {trusting?.spec && (
        <TrustDialog spec={trusting.spec} action="Trust and deploy" onCancel={() => setTrusting(null)} onConfirm={() => {
          const d = trusting;
          setTrusting(null);
          void recordTrust(id, d.spec!).then(
            () => ctx.job(`Deploying ${d.id}`, (jid) => api.deployRun(id, jid, d.id, d.spec!.owner)),
            (e) => toast(errText(e), "error"),
          );
        }} />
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
