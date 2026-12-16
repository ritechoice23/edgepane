import { useId, useRef, useState } from "react";
import { api } from "../../api.ts";
import { UiIcon } from "../../components/Icons.tsx";
import { STAGES, scriptChanges, workDir } from "../../lib/deploy.ts";
import { sameNormalized } from "../../lib/specNormal.ts";
import type { DeploySpec, Detected, StageKey } from "../../types/deploy.ts";
import { SUDO_HINT, adminRequired, type Ctx } from "./parts.tsx";

/** Stages worth running by hand: the ones that finish. `start` runs the app and `onFailure` only makes sense in a failure. */
const RUNNABLE: StageKey[] = ["beforeInstall", "install", "build", "release", "afterDeploy"];

interface Props {
  ctx: Ctx;
  spec: DeploySpec;
  saved: DeploySpec | null;
  envPending: boolean;
  detected?: Detected | null;
  onChange: (s: DeploySpec) => void;
}

function ScriptBox({ id, label, value, onChange }: { id: string; label: string; value: string; onChange: (text: string) => void }) {
  const gutter = useRef<HTMLDivElement>(null);
  const lines = value.split("\n").length;
  return (
    <div className="dp-script-box">
      <div className="dp-script-gutter" ref={gutter} aria-hidden="true">
        {Array.from({ length: lines }, (_, i) => i + 1).join("\n")}
      </div>
      <textarea
        id={id}
        className="dp-script-input"
        rows={Math.max(2, Math.min(14, lines))}
        value={value}
        wrap="off"
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        placeholder="Enter a shell command…"
        aria-label={label + " script"}
        aria-describedby={id + "-hint"}
        onScroll={event => {
          if (gutter.current) gutter.current.scrollTop = event.currentTarget.scrollTop;
        }}
        onChange={event => onChange(event.target.value)}
      />
    </div>
  );
}

/** The deploy as a list of scripts: edit each one, run it on its own, or run a single command in the folder. */
export default function Scripts({ ctx, spec, saved, detected, onChange, envPending }: Props) {
  const prefix = useId();
  const [cmd, setCmd] = useState("");
  const installed = !!saved;
  const dirty = installed && (envPending || !sameNormalized(spec, saved));
  // running a script or a command runs as the site's account: that needs Sudo unless that is who is signed in
  const blocked = adminRequired(ctx, spec.owner);
  const [open, setOpen] = useState<Partial<Record<StageKey, boolean>>>({});
  const set = (k: StageKey, v: string) => onChange({ ...spec, steps: { ...spec.steps, [k]: v } });
  const usable = (k: StageKey) => spec.serve !== "static" || k !== "start";

  const runStage = (k: StageKey, label: string) => {
    const file = STAGES.find((s) => s.key === k)!.file;
    ctx.job(`Running ${label.toLowerCase()}`, (jid) => api.deployStage(ctx.id, jid, spec.id, spec.owner, file));
  };
  const runCmd = () => {
    const c = cmd.trim();
    if (!c || ctx.busy || dirty || blocked) return;
    ctx.job(`Running a command`, (jid) => api.deployCommand(ctx.id, jid, spec.id, spec.owner, c));
  };

  return (
    <div className="dp-form">
      <h3 className="dp-lead">Deployment scripts</h3>
      <p className="dp-lead muted small">{spec.owner} · {workDir(spec)}</p>
      {dirty && <p className="dp-lead">Save or revert changes before running commands.</p>}
      <details className="set-help dp-lead">
        <summary>How scripts run</summary>
        Each stage is a shell script, run in the project folder as {spec.owner || "the owner"} with <span className="mono">sh -e</span>, so a failing line stops the stage. They see your variables and{" "}
        <span className="mono">EDGEPANE_SHA</span>, <span className="mono">EDGEPANE_PREV_SHA</span>, <span className="mono">EDGEPANE_BRANCH</span> and <span className="mono">EDGEPANE_STAGE</span>. Empty stages are skipped.
      </details>

      {STAGES.filter((s) => usable(s.key)).map((s, index) => {
        const editorId = prefix + s.key;
        const text = spec.steps[s.key];
        const base = saved?.steps[s.key] ?? detected?.steps[s.key] ?? "";
        const changed = text !== base;
        const expanded = open[s.key] ?? (!!text.trim() || changed);
        const disabled = spec.disabledStages?.includes(s.file) ?? false;
        const canRun = installed && RUNNABLE.includes(s.key);
        return (
          <section key={s.key} className="dp-stage">
            <div className="dp-stage-head">
              <button className="dp-link set-name" aria-expanded={expanded} onClick={() => setOpen(prev => ({ ...prev, [s.key]: !expanded }))}>
                {s.key !== "onFailure" && <span className="dp-step">{index + 1}</span>}{s.label} <UiIcon name="chevronDown" size={12} />
                {text.trim() === "" && <span className="pill">skipped</span>}
                {changed && <span className="pill warn">edited</span>}
              </button>
              <span className="grow" />
              {s.key !== "start" && (disabled || !!text.trim()) && (
                <button className="btn sm" aria-label={s.label + " enabled"} aria-pressed={!disabled}
                  disabled={ctx.busy} onClick={() => onChange({ ...spec, disabledStages: disabled
                    ? spec.disabledStages?.filter(name => name !== s.file)
                    : [...(spec.disabledStages ?? []), s.file] })}>
                  {disabled ? "Disabled" : "Enabled"}
                </button>
              )}
              {changed && (
                <button className="set-reset" onClick={() => set(s.key, base)}>
                  {saved ? "Revert" : "Reset to detected"}
                </button>
              )}
              {canRun && (
                <button className="btn sm" disabled={ctx.busy || dirty || disabled || !text.trim() || blocked} title={blocked ? SUDO_HINT : dirty ? "Save your changes first" : "Run this stage now on the current code"} onClick={() => runStage(s.key, s.label)}>
                  <UiIcon name="play" size={12} stroke={2} /> Run
                </button>
              )}
            </div>
            {expanded && <ScriptBox label={s.label} id={editorId} value={text} onChange={value => { setOpen(prev => ({ ...prev, [s.key]: true })); set(s.key, value); }} />}
            {expanded && changed && base && <details><summary>Compare changes</summary><pre className="log">{scriptChanges(base, text)}</pre></details>}
            <div id={editorId + "-hint"} className="set-help dim">{s.hint}</div>
          </section>
        );
      })}

      {installed && (
        <section className="dp-stage">
          <div className="dp-stage-head">
            <label htmlFor="dp-cmd" className="set-name">
              Run once
            </label>
            <button className="btn sm" onClick={() => ctx.openApp("terminal", { cwd: workDir(saved!) })}>Open terminal</button>
          </div>
          <div className="dp-cmd">
            <span className="mono dp-prompt">{spec.owner}$</span>
            <input
              id="dp-cmd"
              className="mono"
              value={cmd}
              placeholder="npm run check"
              spellCheck={false}
              onChange={(e) => setCmd(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && !e.ctrlKey && !e.metaKey && !e.nativeEvent.isComposing && runCmd()}
            />
            <button className="btn sm primary" disabled={ctx.busy || dirty || !cmd.trim() || blocked} title={blocked ? SUDO_HINT : undefined} onClick={runCmd}>
              Run
            </button>
          </div>
          <div className="set-help dim">Runs once, in {workDir(spec)}, with this site's variables. Commands that wait for typing do not work here; use Terminal for those.</div>
        </section>
      )}
    </div>
  );
}

