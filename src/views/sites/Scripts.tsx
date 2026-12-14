import { useState } from "react";
import { api } from "../../api.ts";
import { UiIcon } from "../../components/Icons.tsx";
import { STAGES, workDir } from "../../lib/deploy.ts";
import type { DeploySpec, Detected, StageKey } from "../../types/deploy.ts";
import type { Ctx } from "./parts.tsx";

/** Stages worth running by hand: the ones that finish. `start` runs the app and `onFailure` only makes sense in a failure. */
const RUNNABLE: StageKey[] = ["beforeInstall", "install", "build", "release", "afterDeploy"];

interface Props {
  ctx: Ctx;
  spec: DeploySpec;
  saved: DeploySpec | null;
  detected?: Detected | null;
  onChange: (s: DeploySpec) => void;
}

const rows = (t: string) => Math.max(3, Math.min(14, t.split("\n").length + 1));

/** The deploy as a list of scripts: edit each one, run it on its own, or run a single command in the folder. */
export default function Scripts({ ctx, spec, saved, detected, onChange }: Props) {
  const [cmd, setCmd] = useState("");
  const installed = !!saved;
  const dirty = installed && JSON.stringify(saved!.steps) !== JSON.stringify(spec.steps);
  const set = (k: StageKey, v: string) => onChange({ ...spec, steps: { ...spec.steps, [k]: v } });
  const usable = (k: StageKey) => spec.serve !== "static" || k !== "start";

  const runStage = (k: StageKey, label: string) => {
    const file = STAGES.find((s) => s.key === k)!.file;
    ctx.job(`Running ${label.toLowerCase()}`, (jid) => api.deployStage(ctx.id, jid, spec.id, spec.owner, file));
  };
  const runCmd = () => {
    const c = cmd.trim();
    if (!c || ctx.busy) return;
    ctx.job(`Running a command`, (jid) => api.deployCommand(ctx.id, jid, spec.id, spec.owner, c));
  };

  return (
    <div className="dp-form">
      <p className="set-help dp-lead">
        Each stage is a shell script, run in the project folder as {spec.owner || "the owner"} with <span className="mono">sh -e</span>, so a failing line stops the stage. They see your variables and{" "}
        <span className="mono">EDGEPANE_SHA</span>, <span className="mono">EDGEPANE_PREV_SHA</span>, <span className="mono">EDGEPANE_BRANCH</span> and <span className="mono">EDGEPANE_STAGE</span>. Empty stages are skipped.
      </p>

      {STAGES.filter((s) => usable(s.key)).map((s) => {
        const text = spec.steps[s.key];
        const base = saved?.steps[s.key] ?? detected?.steps[s.key] ?? "";
        const changed = text !== base;
        const canRun = installed && RUNNABLE.includes(s.key);
        return (
          <section key={s.key} className="dp-stage">
            <div className="dp-stage-head">
              <label htmlFor={`st-${s.key}`} className="set-name">
                {s.label}
                {text.trim() === "" && <span className="pill">skipped</span>}
                {changed && <span className="pill warn">edited</span>}
              </label>
              <span className="grow" />
              {changed && (
                <button className="set-reset" onClick={() => set(s.key, base)}>
                  {saved ? "Revert" : "Reset to detected"}
                </button>
              )}
              {canRun && (
                <button className="btn sm" disabled={ctx.busy || dirty} title={dirty ? "Save your changes first" : "Run this stage now on the current code"} onClick={() => runStage(s.key, s.label)}>
                  <UiIcon name="play" size={12} stroke={2} /> Run
                </button>
              )}
            </div>
            <textarea id={`st-${s.key}`} className="dp-code" rows={rows(text)} value={text} spellCheck={false} placeholder={`# ${s.hint}`} onChange={(e) => set(s.key, e.target.value)} />
            <div className="set-help dim">{s.hint}</div>
          </section>
        );
      })}

      {installed && (
        <section className="dp-stage">
          <div className="dp-stage-head">
            <label htmlFor="dp-cmd" className="set-name">
              Run a command
            </label>
          </div>
          <div className="dp-cmd">
            <span className="mono dp-prompt">{spec.owner}$</span>
            <input
              id="dp-cmd"
              className="mono"
              value={cmd}
              placeholder="php artisan tinker, npm run seed, python manage.py createsuperuser…"
              spellCheck={false}
              onChange={(e) => setCmd(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && runCmd()}
            />
            <button className="btn sm primary" disabled={ctx.busy || !cmd.trim()} onClick={runCmd}>
              Run
            </button>
          </div>
          <div className="set-help dim">Runs once, in {workDir(spec)}, with this site's variables. Commands that wait for typing do not work here; use Terminal for those.</div>
        </section>
      )}
    </div>
  );
}

