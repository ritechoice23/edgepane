import SiteLogs from "./SiteLogs.tsx";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errText } from "../../api.ts";
import { siteCandidates, workDir, envProblem, envSuggestions, resultLabel, samePairs, sameSpec, specProblem, summarize } from "../../lib/deploy.ts";
import { clearSecrets, registerSecrets } from "../../lib/siteOutput.ts";
import { normalizeSpec, sameNormalized, specStatus } from "../../lib/specNormal.ts";
import type { DeployInfo, DeploySpec, Detected, HistoryRow, Pair } from "../../types/deploy.ts";
import Environment from "./Environment.tsx";
import General, { RuntimeSettings } from "./General.tsx";
import Needs from "./Needs.tsx";
import History from "./History.tsx";
import RepoAccess from "./RepoAccess.tsx";
import Overview from "./Overview.tsx";
import Scripts from "./Scripts.tsx";
import { Group, Row, Notice, SUDO_HINT, adminRequired, type Ctx } from "./parts.tsx";
import { SiteTabs, type Tab } from "./SiteTabs.tsx";
import TrustDialog, { recordTrust } from "./TrustDialog.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { DeleteWebsite, Domains, WebServer, siteName, type Web } from "./Web.tsx";

export type { Tab } from "./SiteTabs.tsx";

/** What a new deploy starts as, worked out from the folder. */
export interface Initial {
  spec: DeploySpec;
  env: Pair[];
  detected: Detected;
  /** a sentence about the program already running there, shown in Settings */
  adoption: { note: string; warn: boolean };
  dirty: number;
  /** the program found there keeps its own supervisor */
  adopted: boolean;
  /** a connected GitHub account chosen for the repository */
  account?: string;
}

interface Props {
  ctx: Ctx;
  info: DeployInfo | null;
  initial: Initial | null;
  web: Web;
  tab: Tab;
  setTab: (t: Tab) => void;
  onDirty?: (dirty: boolean) => void;
  onRestart?: () => void;
  onRemove?: () => void;
  /** an existing deploy only */
  onDeploy?: () => void;
  onRollback?: (row: HistoryRow) => void;
  /** after a save that set a new deploy up */
  onCreated: (id: string, owner: string, deploy: boolean, account: string) => void;
  onReload: () => void;
}

/** One deploy as a window: tabs for what it is, what it did, how it builds and what it runs with. */
export default function Project({ ctx, info, initial, web, tab, setTab, onDirty, onRestart, onRemove, onDeploy, onRollback, onCreated, onReload }: Props) {
  const setup = !info;
  const saved = info?.spec ?? null;
  const savedJson = JSON.stringify(saved);
  const [draft, setDraft] = useState<DeploySpec>(() => saved ?? initial!.spec);
  const [env, setEnv] = useState<Pair[]>(() => initial?.env ?? []);
  const [savedEnv, setSavedEnv] = useState<Pair[] | null>(setup ? [] : null);
  const detected = initial?.detected ?? null;
  const [account, setAccount] = useState(initial?.account ?? "");

  const [baseline, setBaseline] = useState(saved);
  const [revision, setRevision] = useState(info?.revision);
  // The server cleans a spec when it saves it (a script loses its trailing newline), so edits are compared as the
  // server would keep them. A save the server cleaned is not a conflict: its copy is adopted below.
  const status = specStatus(draft, baseline, saved);
  const specDirty = !setup && status.dirty;
  const conflict = !setup && status.conflict;
  useEffect(() => {
    if (saved && (!specDirty || sameNormalized(draft, saved))) {
      setRevision(info?.revision);
      setBaseline(saved);
      setDraft(saved);
    }
  }, [savedJson, specDirty, info?.revision]);

  const specId = saved?.id;
  const owner = saved?.owner;
  const [envConflict, setEnvConflict] = useState(false);
  const [checkingEnv, setCheckingEnv] = useState(false);
  const [envFailed, setEnvFailed] = useState(false);
  // Async work below finishes after the person may have moved on: it reads the latest of these, not its own closure.
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  const ctxRef = useRef(ctx);
  ctxRef.current = ctx;
  const specIdRef = useRef(specId);
  specIdRef.current = specId;
  const envRef = useRef(env);
  envRef.current = env;
  const savedEnvRef = useRef(savedEnv);
  savedEnvRef.current = savedEnv;
  /** counts every request for the variables and every replacement of the list: an older answer is dropped */
  const envSeq = useRef(0);
  const envLoading = useRef(0);
  /** changes when the variable list is replaced, so Environment forgets which values it was showing */
  const [envEpoch, setEnvEpoch] = useState(0);
  // the values of the variables seen so far are masked in any output shown here, even after the list is cleared
  const seenValues = useRef(new Set<string>());
  const scope = ctx.id + ":" + (specId ?? "");
  useEffect(() => {
    for (const pair of [...(savedEnv ?? []), ...env]) if (pair.value) seenValues.current.add(pair.value);
    registerSecrets(scope, [...seenValues.current]);
  }, [savedEnv, env, scope]);
  useEffect(() => () => clearSecrets(scope), [scope]);

  /** Read the variables from the server. `force` is the person asking to discard what they typed. */
  const loadEnv = useCallback(async (force = false) => {
    if (!specId || !owner || (envLoading.current && !force)) return;
    const request = ++envSeq.current;
    envLoading.current = request;
    try {
      setEnvFailed(false);
      const e = await api.deployEnvGet(ctx.id, specId, owner);
      if (!alive.current || request !== envSeq.current) return;
      const have = savedEnvRef.current;
      if (!force && have !== null && !samePairs(envRef.current.filter((v) => v.name), have)) return; // typing wins over a late answer
      setEnvConflict(false);
      setSavedEnv(e);
      setEnv(e);
      setEnvEpoch((n) => n + 1);
    } catch (e) {
      if (!alive.current || request !== envSeq.current) return;
      ctx.toast(`Could not read the variables: ${errText(e)}`, "error");
      setEnvFailed(true);
    } finally {
      if (envLoading.current === request) envLoading.current = 0;
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ctx.id, specId, owner]);
  useEffect(() => {
    if (setup) return;
    if (tab === "environment" && savedEnv === null) void loadEnv();
    if (tab !== "environment" && savedEnv && samePairs(env, savedEnv)) {
      envSeq.current++;
      setEnv([]);
      setSavedEnv(null);
    }
  }, [tab, loadEnv, savedEnv, setup]);

  const envDirty = !setup && savedEnv !== null && !samePairs(env.filter((e) => e.name), savedEnv);
  const envIssue = envProblem(env.filter((e) => e.name || e.value));
  useEffect(() => {
    onDirty?.(specDirty || envDirty || !!envIssue || !!(initial && (!sameSpec(draft, initial.spec) || !samePairs(env, initial.env))));
    return () => onDirty?.(false);
  }, [onDirty, specDirty, envDirty, envIssue, initial, draft, env]);
  const routeChanged = saved && web.site && (saved.port !== draft.port || saved.publishDir !== draft.publishDir || saved.serve !== draft.serve || saved.appDir !== draft.appDir);
  const problem = setup ? specProblem(draft) ?? envIssue
    : tab === "environment" ? envIssue
    : conflict ? "Settings changed on the server. Revert to reload before editing."
    : specProblem(draft);
  const needsSudo = adminRequired(ctx);
  // starting a deploy or a restart runs as the site's account: it needs Sudo unless that is who is signed in
  const runBlocked = adminRequired(ctx, saved?.owner);
  const suggestions = useMemo(() => envSuggestions(detected, env), [detected, env]);

  const input = (withEnv: boolean) => ({ spec: normalizeSpec(draft), revision: setup ? undefined : revision ?? "", ...(withEnv ? { env: env.filter((e) => e.name) } : {}) });

  // The first deploy runs the repository's own commands: say which, and as whom, before the server is asked to trust them.
  const [trusting, setTrusting] = useState<{ action: string; then: () => void } | null>(null);
  const firstDeploy = !!info && info.history.length === 0;
  const deploy = () => {
    if (!onDeploy) return;
    if (!firstDeploy || !saved) return onDeploy();
    setTrusting({
      action: "Trust and deploy",
      then: () => {
        void recordTrust(ctx.id, saved).then(() => alive.current && onDeploy?.(), (e) => ctxRef.current.toast(errText(e), "error"));
      },
    });
  };

  const save = (andDeploy = false, trusted = false) => {
    if (problem) return ctx.toast(problem, "error");
    if (needsSudo) return ctx.toast(SUDO_HINT, "error");
    if (setup && andDeploy && !trusted) {
      return setTrusting({ action: "Trust, set up and deploy", then: () => save(true, true) });
    }
    if (routeChanged && !confirm("This change affects the serving address or folder. The existing web server configuration will still point to its previous destination. Save and update routing manually?")) return;
    if (saved && saved.supervisor !== draft.supervisor && !confirm("The previous process manager may still be running. Check it before starting the new one. Continue?")) return;
    if ((setup || !saved?.autoDeploy || saved.branch !== draft.branch) && draft.autoDeploy &&
      !confirm("Trust " + (draft.repo || draft.id) + " on " + (draft.branch || "the current branch") + "? New commits can execute build and release scripts as " + draft.owner + " without further approval.")) return;
    const created = { id: draft.id, owner: draft.owner };
    ctx.job(setup ? "Setting up deploys" : "Saving settings", (jid) => api.deploySave(ctx.id, jid, input(setup)), (ok) => {
      if (!ok) return;
      onReload();
      if (!setup) return;
      if (!andDeploy) return onCreated(created.id, created.owner, false, account);
      // the repository was confirmed in the dialog: record it, then let the first deploy start
      void recordTrust(ctx.id, created).then(
        () => onCreated(created.id, created.owner, true, account),
        (e) => {
          ctxRef.current.toast(`The site is set up, but trusting the repository failed: ${errText(e)}`, "error");
          onCreated(created.id, created.owner, false, account);
        },
      );
    });
  };
  const canRestart = saved?.supervisor === "pm2" || (saved?.supervisor === "systemd" && !saved.unit);
  const saveEnv = async () => {
    if (!saved || !savedEnv || envFailed || checkingEnv) return;
    if (runBlocked) return ctx.toast(SUDO_HINT, "error");
    const removed = savedEnv.filter(old => !env.some(next => next.name === old.name));
    if (removed.length && !confirm("Remove these environment variables? " + removed.map(v => v.name).join(", "))) return;
    const site = saved.id;
    const request = ++envSeq.current;
    setCheckingEnv(true);
    try {
      const remote = await api.deployEnvGet(ctx.id, site, saved.owner);
      // the person may have left this site, or reverted, while the server was asked: then nothing is written
      if (!alive.current || specIdRef.current !== site || request !== envSeq.current) return;
      if (!samePairs(remote, savedEnv)) {
        setEnvConflict(true);
        ctx.toast("Variables have changed on the server. Reload and compare your edits before saving.", "error");
        return;
      }
    } catch (e) {
      if (alive.current) ctx.toast(errText(e), "error");
      return;
    } finally {
      if (alive.current) setCheckingEnv(false);
    }
    const clean = env.filter((e) => e.name);
    if (envProblem(clean)) return ctx.toast(envProblem(clean)!, "error");
    ctxRef.current.job(canRestart ? "Saving variables and restarting" : "Saving variables", (jid) => api.deployEnvSet(ctx.id, jid, saved.id, saved.owner, saved.port, clean, savedEnv), (ok) => {
      if (ok && alive.current) {
        envSeq.current++;
        setSavedEnv(null);
        setEnv([]);
        setEnvEpoch((n) => n + 1);
      }
      if (ok) onReload();
    });
  };
  const revert = () => {
    if (tab === "environment") {
      if (envConflict) void loadEnv(true);
      else if (savedEnv) {
        envSeq.current++;
        setEnv(savedEnv);
        setEnvEpoch((n) => n + 1);
      }
    } else if (saved) { setDraft(saved); setBaseline(saved); setRevision(info?.revision); }
  };
  const showLog = async (at?: number) => {
    try {
      const t = await api.deployLog(ctx.id, draft.id, draft.owner, at);
      // the window has moved on while the log was fetched: its own latest state decides whether a job is running
      if (!alive.current) return;
      ctxRef.current.showLog(`Deployment output · ${draft.id}`, t.trim() ? t : "No log was kept for this deploy yet.");
    } catch (e) {
      if (alive.current) ctxRef.current.toast(errText(e), "error");
    }
  };

  const tabs: Tab[] = setup ? ["settings", "runtime", "scripts", "environment"]
    : ["overview", "domains", "history", "scripts", "environment", "runtime", "logs", "settings"];
  const current = tabs.includes(tab) ? tab : tabs[0];
  // Panels that hold something the person typed or something slow to get stay mounted, hidden, once they were opened.
  const [seen, setSeen] = useState<ReadonlySet<Tab>>(() => new Set());
  useEffect(() => {
    setSeen((prev) => (prev.has(current) ? prev : new Set(prev).add(current)));
  }, [current]);
  const keep = (t: Tab) => current === t || seen.has(t);
  const cleanDraft = useMemo(() => normalizeSpec(draft), [draft]);
  const cleanSaved = useMemo(() => saved && normalizeSpec(saved), [saved]);
  const changed = (...keys: (keyof DeploySpec)[]) => specDirty && keys.some(key => cleanDraft[key] !== cleanSaved?.[key]);
  const dotOn: Partial<Record<Tab, boolean>> = {
    settings: changed("logRetention", "branch", "appDir", "autoDeploy", "intervalMin", "autoRollback", "releases", "keepReleases", "shared"),
    runtime: changed("runtime", "version", "framework", "owner", "serve", "supervisor", "unit", "pm2Name", "port", "publishDir", "healthUrl"),
    scripts: specDirty && !sameSteps(cleanDraft, cleanSaved),
    environment: envDirty || !!envIssue,
  };
  const sum = info ? summarize(info) : null;
  const disabledSite = web.site && !web.site.enabled;
  const routeMismatch = web.site?.deploymentId && info?.spec &&
    !siteCandidates({ ...web.site, deploymentId: undefined }, [info]).length;

  return (
    <div className="dp-detail">
      <header className="dp-head">
        <div className="dp-title">
          <h2>{web.site ? siteName(web.site) : draft.id}</h2>
          {sum && <span className={`pill ${disabledSite ? "" : sum.tone}`}>{disabledSite ? "Website off" : !web.site && sum.label === "Live" ? "Deployed" : sum.label}</span>}
          {!setup && <>
            <span className="grow" />
            <button className="btn primary sm" disabled={ctx.busy || specDirty || envDirty || !!envIssue || saved?.owner === "root" || runBlocked} title={runBlocked ? SUDO_HINT : "Deploy saved configuration (Ctrl+Enter)"} onClick={deploy}>
              <UiIcon name="upload" size={13} /> Deploy
            </button>
          </>}
          {setup && <span className="pill">Not set up</span>}
        </div>
        <div className="muted small dp-sub">
          {web.site && !setup ? `${draft.id} · ` : ""}
          {setup ? `${draft.framework || "Project"} in ${draft.dir}` : info!.last ? `${resultLabel(info!.last.result)} · ${info!.subject || draft.dir}` : draft.dir}
        </div>
      </header>

      {routeMismatch && <Notice tone="warn" action={<button className="btn sm" onClick={() => setTab("runtime")}>Review routing</button>}>
        This domain points to a different port or folder than the saved deployment. Check the web server before going live.
      </Notice>}
      {saved?.owner === "root" && <Notice tone="bad">This legacy deployment runs as root. Reconfigure it under a non-root account before deploying. Existing scheduled tasks on the server require separate review.</Notice>}
      <SiteTabs tabs={tabs} current={current} select={setTab} dirty={dotOn}>
        {current === "logs" && info && <SiteLogs ctx={ctx} site={web.site} info={info} show={showLog} />}
        {current === "domains" && <Domains ctx={ctx} web={web} />}
        {keep("runtime") && <div hidden={current !== "runtime"}><div className="dp-form">
          {!setup && (web.site ? <WebServer ctx={ctx} web={web} /> : <Notice action={<button className="btn sm" onClick={() => setTab("domains")}>Domains</button>}>Connect a domain to configure web routing.</Notice>)}
          {saved?.serve === "process" && <Group title="Application process">
            <Row name={saved.unit || saved.id} help={[saved.supervisor, saved.port && "Port " + saved.port, info?.service].filter(Boolean).join(" · ")}>
              {saved.supervisor !== "none" && <button className="btn sm" disabled={ctx.busy || specDirty || envDirty || !!envIssue || runBlocked} title={runBlocked ? SUDO_HINT : undefined} onClick={onRestart}>Restart</button>}
            </Row>
          </Group>}
          <RuntimeSettings spec={draft} onChange={setDraft} setup={setup} detected={detected} adopted={initial?.adopted} needs={<Needs ctx={ctx} spec={draft} services={detected?.services ?? []} />} />
        </div></div>}
        {setup && current === "settings" && (
          <>
            <Notice tone="">
              <b>Found {detected?.framework || "your project"}.</b>{" "}
              {detected?.confidence === "low" ? "We are not sure, so check each setting. " : "Check the settings, then set it up. "}
              Nothing on the server changes until you do.
            </Notice>
            <Group title="Review deployment">
              <Row name="Project" help={workDir(draft)}><span>{draft.framework || draft.serve}</span></Row>
              <Row name="Execution account" help={draft.autoDeploy ? "Automatic deployment starts after the first successful release." : "Manual deployment only."}>
                <button className="dp-link" onClick={() => setTab("runtime")}>{draft.owner || "Choose account"}</button>
              </Row>
              <Row name="Repository scripts" help="Review the code and scripts before trusting this repository.">
                <button className="dp-link" onClick={() => setTab("scripts")}>Review scripts</button>
              </Row>
            </Group>
            {initial!.adoption.note && <Notice tone={initial!.adoption.warn ? "warn" : ""}>{initial!.adoption.note}</Notice>}
            {initial!.dirty > 0 && <Notice tone="warn">{initial!.dirty} tracked file{initial!.dirty === 1 ? " has" : "s have"} local changes. Deploys stop until they are committed or restored.</Notice>}
          </>
        )}
        {current === "overview" && info && <Overview onReload={onReload} ctx={ctx} info={info} web={web} onTab={setTab} onDeploy={deploy} onLog={() => void showLog()} />}
        {current === "history" && info && onRollback && <History ctx={ctx} info={info} onRollback={row => {
          if (specDirty || envDirty || envIssue) return ctx.toast("Save or revert changes before rolling back.", "error");
          onRollback(row);
        }} onLog={showLog} />}
        {current === "settings" && info && !info.runnerCurrent && (
          <Notice action={<button className="btn sm" disabled={ctx.busy || specDirty || !!problem || needsSudo} title={needsSudo ? SUDO_HINT : undefined} onClick={() => save()}>Update runner</button>}>
            Update the server's deployment scripts to enable retained logs, pause controls and readiness checks. Existing project settings are reapplied.
          </Notice>
        )}
        {current === "settings" && <General spec={draft} onChange={setDraft} setup={setup} access={<RepoAccess ctx={ctx} repo={draft.repo} site={draft.id} owner={draft.owner} setup={setup} account={account} onAccount={setAccount} />} />}
        {keep("scripts") && <div hidden={current !== "scripts"}><Scripts envPending={envDirty || checkingEnv || !!envIssue} ctx={ctx} spec={draft} saved={saved} detected={detected} onChange={setDraft} /></div>}
        {keep("environment") && <div hidden={current !== "environment"}>
          {envConflict && <Notice tone="warn" action={<button className="btn sm" onClick={() => {
            if (confirm("Discard local variable edits and load the server copy?")) void loadEnv(true);
          }}>Reload variables</button>}>Another session changed these variables. Review local edits before reloading.</Notice>}
          {envFailed && <Notice tone="bad" action={<button className="btn sm" onClick={() => void loadEnv(true)}>Retry</button>}>Could not load variables. Editing is unavailable until they load.</Notice>}
          {!envFailed && (
            <fieldset className="dp-env-fields" disabled={checkingEnv || ctx.busy}><Environment env={env} onChange={setEnv} suggestions={suggestions} loading={!setup && savedEnv === null} active={current === "environment"} resetKey={envEpoch} note={draft.port ? `PORT is set to ${draft.port} automatically.` : undefined} /></fieldset>
          )}
        </div>}
        {current === "settings" && onRemove && <div className="dp-form">
          <Group title="Danger zone">
            <Row name="Remove deployment setup" help="Removes deployment history, variables and managed service. Website files stay in place.">
              <button className="btn sm danger" disabled={ctx.busy} onClick={onRemove}>Remove setup</button>
            </Row>
            <DeleteWebsite ctx={ctx} web={web} />
          </Group>
        </div>}
      </SiteTabs>

      {setup && (
        <footer className="dp-bar">
          <span className={`small ${problem ? "dp-bad" : "muted"}`}>{problem ?? (needsSudo ? "Setting up needs administrator rights. Turn Sudo on in the top bar." : "Ready to set up.")}</span>
          <span className="grow" />
          <button className="btn" disabled={ctx.busy || !!problem || needsSudo} title={needsSudo ? SUDO_HINT : undefined} onClick={() => save(false)}>
            Set up
          </button>
          <button className="btn primary" disabled={ctx.busy || !!problem || needsSudo} title={needsSudo ? SUDO_HINT : undefined} onClick={() => save(true)}>
            Set up and deploy
          </button>
        </footer>
      )}
      {!setup && (current === "environment" ? envDirty || !!envIssue : specDirty) && (
        <footer className="dp-bar on">
          <span className={`small ${problem ? "dp-bad" : "muted"}`}>{problem ?? (current === "environment" ? specDirty ? "Save or revert settings before changing variables." : !info?.runnerCurrent ? "Update the runner in Settings first." : runBlocked ? "Saving variables needs administrator rights. Turn Sudo on in the top bar." : canRestart ? "The process restarts on save. Redeploy for build changes." : "Applies to the next deployment. External services use their own variables." : needsSudo ? "Saving needs administrator rights. Turn Sudo on in the top bar." : "Saves Runtime, Scripts and Settings together.")}</span>
          <span className="grow" />
          <button className="btn ghost" disabled={checkingEnv || ctx.busy} onClick={revert}>
            Revert
          </button>
          {current === "environment" ? (
            <button className="btn primary" disabled={ctx.busy || !!problem || !envDirty || checkingEnv || envConflict || !info?.runnerCurrent || specDirty || runBlocked} title={runBlocked ? SUDO_HINT : undefined} onClick={saveEnv}>
              {canRestart ? "Save and restart" : "Save variables"}
            </button>
          ) : (
            <button className="btn primary" disabled={ctx.busy || !!problem || !specDirty || needsSudo} title={needsSudo ? SUDO_HINT : undefined} onClick={() => save()}>
              Save changes
            </button>
          )}
        </footer>
      )}
      {trusting && <TrustDialog spec={draft} action={trusting.action} onCancel={() => setTrusting(null)} onConfirm={() => {
        const next = trusting.then;
        setTrusting(null);
        next();
      }} />}
    </div>
  );
}

function sameSteps(a: DeploySpec, b: DeploySpec | null) {
  return !!b && JSON.stringify([a.steps, a.disabledStages]) === JSON.stringify([b.steps, b.disabledStages]);
}
