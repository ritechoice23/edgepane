import SiteLogs from "./SiteLogs.tsx";
import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../../api.ts";
import { siteCandidates, workDir, envProblem, envSuggestions, resultLabel, samePairs, sameSpec, specProblem, summarize } from "../../lib/deploy.ts";
import type { DeployInfo, DeploySpec, Detected, HistoryRow, Pair } from "../../types/deploy.ts";
import Environment from "./Environment.tsx";
import General, { RuntimeSettings } from "./General.tsx";
import Needs from "./Needs.tsx";
import History from "./History.tsx";
import RepoAccess from "./RepoAccess.tsx";
import Overview from "./Overview.tsx";
import Scripts from "./Scripts.tsx";
import { Group, Row, Notice, type Ctx } from "./parts.tsx";
import { SiteTabs, type Tab } from "./SiteTabs.tsx";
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
  onDeploy: () => void;
  onRollback: (row: HistoryRow) => void;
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
  const specDirty = !setup && !sameSpec(draft, baseline);
  const conflict = specDirty && !sameSpec(saved!, baseline) && !sameSpec(draft, saved);
  useEffect(() => {
    if (saved && (!specDirty || sameSpec(draft, saved))) {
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
  const loadEnv = useCallback(async () => {
    if (!specId || !owner) return;
    try {
      setEnvFailed(false);
      const e = await api.deployEnvGet(ctx.id, specId, owner);
      setEnvConflict(false);
      setSavedEnv(e);
      setEnv(e);
    } catch (e) {
      ctx.toast(`Could not read the variables: ${errText(e)}`, "error");
      setEnvFailed(true);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ctx.id, specId, owner]);
  useEffect(() => {
    if (setup) return;
    if (tab === "environment" && savedEnv === null) void loadEnv();
    if (tab !== "environment" && savedEnv && samePairs(env, savedEnv)) {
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
  const needsSudo = !ctx.elevated && !ctx.session.isRoot;
  const suggestions = useMemo(() => envSuggestions(detected, env), [detected, env]);

  const input = (withEnv: boolean) => ({ spec: draft, revision: setup ? undefined : revision ?? "", ...(withEnv ? { env: env.filter((e) => e.name) } : {}) });

  const save = (deploy = false) => {
    if (problem) return ctx.toast(problem, "error");
    if (routeChanged && !confirm("This change affects the serving address or folder. The existing web server configuration will still point to its previous destination. Save and update routing manually?")) return;
    if (saved && saved.supervisor !== draft.supervisor && !confirm("The previous process manager may still be running. Check it before starting the new one. Continue?")) return;
    if ((setup || !saved?.autoDeploy || saved.branch !== draft.branch) && draft.autoDeploy &&
      !confirm("Trust " + (draft.repo || draft.id) + " on " + (draft.branch || "the current branch") + "? New commits can execute build and release scripts as " + draft.owner + " without further approval.")) return;
    ctx.job(setup ? "Setting up deploys" : "Saving settings", (jid) => api.deploySave(ctx.id, jid, input(setup)), (ok) => {
      if (!ok) return;
      onReload();
      if (setup) onCreated(draft.id, draft.owner, deploy, account);
    });
  };
  const canRestart = saved?.supervisor === "pm2" || (saved?.supervisor === "systemd" && !saved.unit);
  const saveEnv = async () => {
    if (!savedEnv || envFailed || checkingEnv) return;
    const removed = savedEnv.filter(old => !env.some(next => next.name === old.name));
    if (removed.length && !confirm("Remove these environment variables? " + removed.map(v => v.name).join(", "))) return;
    setCheckingEnv(true);
    try {
      const remote = await api.deployEnvGet(ctx.id, saved!.id, saved!.owner);
      if (!samePairs(remote, savedEnv)) {
        setEnvConflict(true);
        ctx.toast("Variables have changed on the server. Reload and compare your edits before saving.", "error");
        return;
      }
    } catch (e) {
      ctx.toast(errText(e), "error");
      return;
    } finally { setCheckingEnv(false); }
    const clean = env.filter((e) => e.name);
    if (envProblem(clean)) return ctx.toast(envProblem(clean)!, "error");
    ctx.job(canRestart ? "Saving variables and restarting" : "Saving variables", (jid) => api.deployEnvSet(ctx.id, jid, draft.id, draft.owner, saved!.port, clean, savedEnv), (ok) => {
      if (ok) {
        setSavedEnv(null);
        setEnv([]);
        onReload();
      }
    });
  };
  const revert = () => {
    if (tab === "environment") {
      if (envConflict) void loadEnv();
      else if (savedEnv) setEnv(savedEnv);
    } else if (saved) { setDraft(saved); setBaseline(saved); setRevision(info?.revision); }
  };
  const showLog = async (at?: number) => {
    try {
      const t = await api.deployLog(ctx.id, draft.id, draft.owner, at);
      ctx.showLog(`Deployment output · ${draft.id}`, t.trim() ? t : "No log was kept for this deploy yet.");
    } catch (e) {
      ctx.toast(errText(e), "error");
    }
  };

  const tabs: Tab[] = setup ? ["settings", "runtime", "scripts", "environment"]
    : ["overview", "domains", "history", "scripts", "environment", "runtime", "logs", "settings"];
  const current = tabs.includes(tab) ? tab : tabs[0];
  const changed = (...keys: (keyof DeploySpec)[]) => specDirty && keys.some(key => draft[key] !== saved?.[key]);
  const dotOn: Partial<Record<Tab, boolean>> = {
    settings: changed("logRetention", "branch", "appDir", "autoDeploy", "intervalMin", "autoRollback"),
    runtime: changed("runtime", "version", "framework", "owner", "serve", "supervisor", "unit", "pm2Name", "port", "publishDir", "healthUrl"),
    scripts: specDirty && !sameSteps(draft, saved),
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
            <button className="btn primary sm" disabled={ctx.busy || specDirty || envDirty || !!envIssue || saved?.owner === "root"} title="Deploy saved configuration (Ctrl+Enter)" onClick={onDeploy}>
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
        {current === "runtime" && <div className="dp-form">
          {!setup && (web.site ? <WebServer ctx={ctx} web={web} /> : <Notice action={<button className="btn sm" onClick={() => setTab("domains")}>Domains</button>}>Connect a domain to configure web routing.</Notice>)}
          {saved?.serve === "process" && <Group title="Application process">
            <Row name={saved.unit || saved.id} help={[saved.supervisor, saved.port && "Port " + saved.port, info?.service].filter(Boolean).join(" · ")}>
              {saved.supervisor !== "none" && <button className="btn sm" disabled={ctx.busy || specDirty || envDirty || !!envIssue} onClick={onRestart}>Restart</button>}
            </Row>
          </Group>}
          <RuntimeSettings spec={draft} onChange={setDraft} setup={setup} detected={detected} adopted={initial?.adopted} needs={<Needs ctx={ctx} spec={draft} services={detected?.services ?? []} />} />
        </div>}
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
        {current === "overview" && info && <Overview onReload={onReload} ctx={ctx} info={info} web={web} onTab={setTab} onDeploy={onDeploy} onLog={() => void showLog()} />}
        {current === "history" && info && <History ctx={ctx} info={info} onRollback={onRollback} onLog={showLog} />}
        {current === "settings" && info && !info.runnerCurrent && (
          <Notice action={<button className="btn sm" disabled={ctx.busy || specDirty || !!problem} onClick={() => save()}>Update runner</button>}>
            Update the server's deployment scripts to enable retained logs, pause controls and readiness checks. Existing project settings are reapplied.
          </Notice>
        )}
        {current === "settings" && <General spec={draft} onChange={setDraft} setup={setup} access={<RepoAccess ctx={ctx} repo={draft.repo} site={draft.id} owner={draft.owner} setup={setup} account={account} onAccount={setAccount} />} />}
        {current === "scripts" && <Scripts envPending={envDirty || checkingEnv || !!envIssue} ctx={ctx} spec={draft} saved={saved} detected={detected} onChange={setDraft} />}
        {current === "environment" && envConflict && <Notice tone="warn" action={<button className="btn sm" onClick={() => {
          if (confirm("Discard local variable edits and load the server copy?")) void loadEnv();
        }}>Reload variables</button>}>Another session changed these variables. Review local edits before reloading.</Notice>}
        {current === "environment" && envFailed && <Notice tone="bad" action={<button className="btn sm" onClick={() => void loadEnv()}>Retry</button>}>Could not load variables. Editing is unavailable until they load.</Notice>}
        {current === "environment" && !envFailed && (
          <fieldset className="dp-env-fields" disabled={checkingEnv || ctx.busy}><Environment env={env} onChange={setEnv} suggestions={suggestions} loading={!setup && savedEnv === null} note={draft.port ? `PORT is set to ${draft.port} automatically.` : undefined} /></fieldset>
        )}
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
          <button className="btn" disabled={ctx.busy || !!problem} onClick={() => save(false)}>
            Set up
          </button>
          <button className="btn primary" disabled={ctx.busy || !!problem} onClick={() => save(true)}>
            Set up and deploy
          </button>
        </footer>
      )}
      {!setup && (current === "environment" ? envDirty || !!envIssue : specDirty) && (
        <footer className="dp-bar on">
          <span className={`small ${problem ? "dp-bad" : "muted"}`}>{problem ?? (current === "environment" ? specDirty ? "Save or revert settings before changing variables." : !info?.runnerCurrent ? "Update the runner in Settings first." : canRestart ? "The process restarts on save. Redeploy for build changes." : "Applies to the next deployment. External services use their own variables." : needsSudo ? "Saving needs administrator rights. Turn Sudo on in the top bar." : "Saves Runtime, Scripts and Settings together.")}</span>
          <span className="grow" />
          <button className="btn ghost" disabled={checkingEnv || ctx.busy} onClick={revert}>
            Revert
          </button>
          {current === "environment" ? (
            <button className="btn primary" disabled={ctx.busy || !!problem || !envDirty || checkingEnv || envConflict || !info?.runnerCurrent || specDirty} onClick={saveEnv}>
              {canRestart ? "Save and restart" : "Save variables"}
            </button>
          ) : (
            <button className="btn primary" disabled={ctx.busy || !!problem || !specDirty} onClick={() => save()}>
              Save changes
            </button>
          )}
        </footer>
      )}
    </div>
  );
}

function sameSteps(a: DeploySpec, b: DeploySpec | null) {
  return !!b && JSON.stringify([a.steps, a.disabledStages]) === JSON.stringify([b.steps, b.disabledStages]);
}
