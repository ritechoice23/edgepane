import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../../api.ts";
import { envProblem, envSuggestions, resultLabel, samePairs, sameSpec, specProblem, summarize } from "../../lib/deploy.ts";
import type { DeployInfo, DeploySpec, Detected, HistoryRow, Pair } from "../../types/deploy.ts";
import Environment from "./Environment.tsx";
import General from "./General.tsx";
import Needs from "./Needs.tsx";
import History from "./History.tsx";
import RepoAccess from "./RepoAccess.tsx";
import Overview from "./Overview.tsx";
import Scripts from "./Scripts.tsx";
import { Notice, type Ctx } from "./parts.tsx";
import { siteName, type Web } from "./Web.tsx";

export type Tab = "overview" | "history" | "scripts" | "environment" | "settings";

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
  onDeploy: () => void;
  onRollback: (row: HistoryRow) => void;
  /** after a save that set a new deploy up */
  onCreated: (id: string, owner: string, deploy: boolean, account: string) => void;
  onReload: () => void;
}

/** One deploy as a window: tabs for what it is, what it did, how it builds and what it runs with. */
export default function Project({ ctx, info, initial, web, tab, setTab, onDeploy, onRollback, onCreated, onReload }: Props) {
  const setup = !info;
  const saved = info?.spec ?? null;
  const savedJson = JSON.stringify(saved);
  const [draft, setDraft] = useState<DeploySpec>(() => saved ?? initial!.spec);
  const [env, setEnv] = useState<Pair[]>(() => initial?.env ?? []);
  const [savedEnv, setSavedEnv] = useState<Pair[] | null>(setup ? [] : null);
  const detected = initial?.detected ?? null;
  const [account, setAccount] = useState(initial?.account ?? "");

  // The server's copy changed (a save finished): take it, unless nothing was edited.
  useEffect(() => {
    if (saved) setDraft(saved);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [savedJson]);

  const specId = saved?.id;
  const owner = saved?.owner;
  const loadEnv = useCallback(async () => {
    if (!specId || !owner) return;
    try {
      const e = await api.deployEnvGet(ctx.id, specId, owner);
      setSavedEnv(e);
      setEnv(e);
    } catch (e) {
      ctx.toast(`Could not read the variables: ${errText(e)}`, "error");
      setSavedEnv([]);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ctx.id, specId, owner]);
  useEffect(() => {
    void loadEnv();
  }, [loadEnv]);

  const specDirty = !setup && !sameSpec(draft, saved);
  const envDirty = !setup && savedEnv !== null && !samePairs(env.filter((e) => e.name), savedEnv);
  const problem = specProblem(draft) ?? envProblem(env.filter((e) => e.name || e.value));
  const needsSudo = !ctx.elevated && !ctx.session.isRoot;
  const suggestions = useMemo(() => envSuggestions(detected, env), [detected, env]);

  const input = (withEnv: boolean) => ({ spec: draft, ...(withEnv ? { env: env.filter((e) => e.name) } : {}) });

  const save = (deploy = false) => {
    if (problem) return ctx.toast(problem, "error");
    ctx.job(setup ? "Setting up deploys" : "Saving settings", (jid) => api.deploySave(ctx.id, jid, input(setup)), (ok) => {
      if (!ok) return;
      onReload();
      if (setup) onCreated(draft.id, draft.owner, deploy, account);
    });
  };
  const saveEnv = () => {
    const clean = env.filter((e) => e.name);
    if (envProblem(clean)) return ctx.toast(envProblem(clean)!, "error");
    ctx.job("Saving variables and restarting", (jid) => api.deployEnvSet(ctx.id, jid, draft.id, draft.owner, draft.port, clean), (ok) => ok && onReload());
  };
  const revert = () => {
    if (saved) setDraft(saved);
    if (savedEnv) setEnv(savedEnv);
  };
  const showLog = async () => {
    try {
      const t = await api.deployLog(ctx.id, draft.id, draft.owner);
      ctx.showLog(`Log of the last deploy of ${draft.id}`, t.trim() ? t : "No log was kept for this deploy yet.");
    } catch (e) {
      ctx.toast(errText(e), "error");
    }
  };

  const tabs: [Tab, string][] = setup
    ? [["settings", "Settings"], ["scripts", "Scripts"], ["environment", "Environment"]]
    : [["overview", "Overview"], ["history", "History"], ["scripts", "Scripts"], ["environment", "Environment"], ["settings", "Settings"]];
  const current = tabs.some(([t]) => t === tab) ? tab : tabs[0][0];
  const otherDirty = specDirty && JSON.stringify({ ...draft, steps: null }) !== JSON.stringify({ ...saved, steps: null });
  const dotOn: Partial<Record<Tab, boolean>> = { settings: otherDirty, scripts: specDirty && !sameSteps(draft, saved), environment: envDirty };
  const sum = info ? summarize(info) : null;

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    const i = tabs.findIndex(([t]) => t === current);
    const n = tabs[(i + (e.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length][0];
    setTab(n);
    e.preventDefault();
    requestAnimationFrame(() => document.getElementById(`dp-tab-${n}`)?.focus());
  };

  return (
    <div className="dp-detail">
      <header className="dp-head">
        <div className="dp-title">
          <h2>{web.site ? siteName(web.site) : draft.id}</h2>
          {sum && <span className={`pill ${sum.tone}`}>{sum.label}</span>}
          {setup && <span className="pill">Not set up</span>}
        </div>
        <div className="muted small dp-sub">
          {web.site && !setup ? `${draft.id} · ` : ""}
          {setup ? `${draft.framework || "Project"} in ${draft.dir}` : info!.last ? `${resultLabel(info!.last.result)} · ${info!.subject || draft.dir}` : draft.dir}
        </div>
      </header>

      <div className="dp-tabs" role="tablist" aria-label="Sections" onKeyDown={onKey}>
        {tabs.map(([t, label]) => (
          <button key={t} id={`dp-tab-${t}`} role="tab" aria-selected={current === t} aria-controls="dp-panel" tabIndex={current === t ? 0 : -1} className={current === t ? "on" : ""} onClick={() => setTab(t)}>
            {label}
            {dotOn[t] && <i className="dp-dirty" title="Unsaved changes" />}
          </button>
        ))}
      </div>

      <div className="dp-scroll" id="dp-panel" role="tabpanel" aria-labelledby={`dp-tab-${current}`}>
        {setup && current === "settings" && (
          <>
            <Notice tone="">
              <b>Found {detected?.framework || "your project"}.</b>{" "}
              {detected?.confidence === "low" ? "We are not sure, so check each setting. " : "Check the settings, then set it up. "}
              Nothing on the server changes until you do.
            </Notice>
            {initial!.adoption.note && <Notice tone={initial!.adoption.warn ? "warn" : ""}>{initial!.adoption.note}</Notice>}
            {initial!.dirty > 0 && <Notice tone="warn">{initial!.dirty} tracked file{initial!.dirty === 1 ? " has" : "s have"} local changes. Deploys stop until they are committed or restored.</Notice>}
          </>
        )}
        {current === "overview" && info && <Overview ctx={ctx} info={info} web={web} onTab={setTab} onDeploy={onDeploy} onLog={() => void showLog()} />}
        {current === "history" && info && <History ctx={ctx} info={info} onRollback={onRollback} onLog={() => void showLog()} />}
        {current === "settings" && <General spec={draft} onChange={setDraft} setup={setup} detected={detected} adopted={initial?.adopted} needs={<Needs ctx={ctx} spec={draft} services={detected?.services ?? []} />} access={<RepoAccess ctx={ctx} repo={draft.repo} site={draft.id} owner={draft.owner} setup={setup} account={account} onAccount={setAccount} />} />}
        {current === "scripts" && <Scripts ctx={ctx} spec={draft} saved={saved} detected={detected} onChange={setDraft} />}
        {current === "environment" && (
          <Environment env={env} onChange={setEnv} suggestions={suggestions} loading={!setup && savedEnv === null} note={draft.port ? `PORT is set to ${draft.port} automatically.` : undefined} />
        )}
      </div>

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
      {!setup && (specDirty || (current === "environment" && envDirty)) && (
        <footer className="dp-bar on">
          <span className={`small ${problem ? "dp-bad" : "muted"}`}>{problem ?? (current === "environment" ? "The app restarts when you save." : needsSudo ? "Saving needs administrator rights. Turn Sudo on in the top bar." : "You have unsaved changes.")}</span>
          <span className="grow" />
          <button className="btn ghost" onClick={revert}>
            Revert
          </button>
          {current === "environment" ? (
            <button className="btn primary" disabled={ctx.busy || !!problem || !envDirty} onClick={saveEnv}>
              Save and restart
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
  return !!b && JSON.stringify(a.steps) === JSON.stringify(b.steps);
}
