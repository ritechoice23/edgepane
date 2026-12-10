import { useState } from "react";
import type { ReactNode } from "react";
import { UiIcon } from "../components/Icons.tsx";
import { autoDescription, parseEnv } from "../lib/pm2.ts";
import type { AppSpec, Pm2Project, StartMode } from "../types/ops.ts";

const MODES: [StartMode, string][] = [
  ["auto", "Work it out from the folder"],
  ["npm", "Run an npm script"],
  ["script", "Run a file"],
  ["ecosystem", "Use a PM2 config file"],
];

const INTERPRETERS: [string, string][] = [
  ["", "Node.js"],
  ["bun", "Bun"],
  ["python3", "Python 3"],
  ["bash", "Bash"],
  ["none", "The file is a program"],
];

function Toggle({ label, hint, on, onChange, disabled }: { label: string; hint?: ReactNode; on: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  return (
    <div className="field">
      <span>{label}</span>
      <div className="app-toggle">
        <button type="button" className={`switch ${on ? "on" : ""}`} disabled={disabled} aria-pressed={on} aria-label={label} onClick={() => onChange(!on)}>
          <i />
        </button>
        {hint && <em>{hint}</em>}
      </div>
    </div>
  );
}

export interface AppSpecFormProps {
  spec: AppSpec;
  onChange: (s: AppSpec) => void;
  /** what the folder holds, when it is known */
  project?: Pm2Project | null;
  /** the caller asks for the name and port itself */
  hideNamePort?: boolean;
}

/** How a Node app is run under PM2. Used by the PM2 app (start from a folder) and by the Websites app (a new Node site). */
export default function AppSpecForm({ spec, onChange, project = null, hideNamePort }: AppSpecFormProps) {
  const [paste, setPaste] = useState<string | null>(null);
  const set = <K extends keyof AppSpec>(k: K, v: AppSpec[K]) => onChange({ ...spec, [k]: v });
  const canCluster = spec.mode === "script" || spec.mode === "auto";
  const canSaveConfig = spec.mode === "npm" || spec.mode === "script";

  const addEnv = () => set("env", [...spec.env, { name: "", value: "" }]);
  const setEnv = (i: number, k: "name" | "value", v: string) => set("env", spec.env.map((e, j) => (j === i ? { ...e, [k]: v } : e)));
  const importEnv = () => {
    const { vars } = parseEnv(paste || "");
    const merged = [...spec.env.filter((e) => e.name)];
    for (const v of vars) {
      const at = merged.findIndex((e) => e.name === v.name);
      if (at >= 0) merged[at] = v;
      else merged.push(v);
    }
    set("env", merged);
    setPaste(null);
  };

  return (
    <div className="form-grid">
      {!hideNamePort && (
        <>
          <label className="field">
            <span>App name</span>
            <input value={spec.name} spellCheck={false} placeholder="my-api" onChange={(e) => set("name", e.target.value)} />
            <em>How it is listed in PM2.</em>
          </label>
          <label className="field">
            <span>Port (optional)</span>
            <input value={spec.port ?? ""} inputMode="numeric" placeholder="3000" onChange={(e) => set("port", e.target.value ? Number(e.target.value.replace(/\D/g, "").slice(0, 5)) || null : null)} />
            <em>Passed to the app as PORT, and checked to be free.</em>
          </label>
        </>
      )}

      <label className="field span2">
        <span>How it starts</span>
        <select value={spec.mode} onChange={(e) => onChange({ ...spec, mode: e.target.value as StartMode, script: null, cluster: false, instances: null, ecosystem: false })}>
          {MODES.map(([m, t]) => (
            <option key={m} value={m}>
              {t}
            </option>
          ))}
        </select>
        {spec.mode === "auto" && <em>{autoDescription(project)}</em>}
      </label>

      {spec.mode === "npm" && (
        <label className="field span2">
          <span>npm script</span>
          <input value={spec.script ?? ""} list="app-npm-scripts" spellCheck={false} placeholder="start" onChange={(e) => set("script", e.target.value)} />
          <datalist id="app-npm-scripts">
            {(project?.scripts ?? []).map((s) => (
              <option key={s} value={s} />
            ))}
          </datalist>
          <em>Runs npm run {spec.script || "start"} in the app folder.</em>
        </label>
      )}

      {(spec.mode === "script" || spec.mode === "ecosystem") && (
        <label className="field span2">
          <span>{spec.mode === "script" ? "File to run" : "PM2 config file"}</span>
          <input value={spec.script ?? ""} spellCheck={false} placeholder={spec.mode === "script" ? project?.main || project?.entry || "server.js" : project?.ecosystem || "ecosystem.config.js"} onChange={(e) => set("script", e.target.value)} />
          <em>Relative to the app folder.</em>
        </label>
      )}

      {spec.mode === "script" && (
        <label className="field">
          <span>Runs with</span>
          <select value={spec.interpreter ?? ""} disabled={spec.cluster} onChange={(e) => set("interpreter", e.target.value || null)}>
            {INTERPRETERS.map(([v, t]) => (
              <option key={v} value={v}>
                {t}
              </option>
            ))}
          </select>
        </label>
      )}

      {canCluster && (
        <>
          <Toggle label="Cluster mode" on={spec.cluster} onChange={(v) => onChange({ ...spec, cluster: v, interpreter: v ? null : spec.interpreter, instances: v ? spec.instances : null })} hint="One worker per CPU core, so reloads have no downtime. Needs a Node file." />
          {spec.cluster && (
            <label className="field">
              <span>Workers</span>
              <input value={spec.instances ?? ""} inputMode="numeric" placeholder="one per CPU core" onChange={(e) => set("instances", e.target.value ? Number(e.target.value.replace(/\D/g, "").slice(0, 2)) || null : null)} />
            </label>
          )}
        </>
      )}

      <label className="field">
        <span>Restart if memory passes</span>
        <input value={spec.maxMemory ?? ""} spellCheck={false} placeholder="for example 300M or 1G" onChange={(e) => set("maxMemory", e.target.value || null)} />
      </label>
      <Toggle label="Restart if it crashes" on={spec.autorestart} onChange={(v) => set("autorestart", v)} />

      <Toggle label="Install dependencies first" on={spec.install} onChange={(v) => set("install", v)} hint="Uses the lock file: npm ci, yarn or pnpm." />
      <label className="field">
        <span>Build command (optional)</span>
        <input value={spec.build ?? ""} spellCheck={false} placeholder="npm run build" onChange={(e) => set("build", e.target.value)} />
      </label>

      <div className="field span2">
        <span>Environment variables</span>
        {spec.env.length === 0 && paste === null && <em>None set. Add what the app reads, such as NODE_ENV or a database address.</em>}
        <div className="app-env">
          {spec.env.map((e, i) => (
            <div key={i} className="app-env-row">
              <input className="mono" value={e.name} spellCheck={false} placeholder="NAME" onChange={(x) => setEnv(i, "name", x.target.value)} />
              <input className="mono" value={e.value} spellCheck={false} placeholder="value" onChange={(x) => setEnv(i, "value", x.target.value)} />
              <button type="button" className="icon-btn" aria-label={`Remove ${e.name || "variable"}`} onClick={() => set("env", spec.env.filter((_, j) => j !== i))}>
                <UiIcon name="close" size={13} />
              </button>
            </div>
          ))}
        </div>
        {paste !== null && (
          <>
            <textarea className="mono" rows={5} autoFocus spellCheck={false} placeholder={"NODE_ENV=production\nDATABASE_URL=postgres://…"} value={paste} onChange={(e) => setPaste(e.target.value)} />
            <div className="app-env-actions">
              <button type="button" className="btn sm primary" disabled={!paste.trim()} onClick={importEnv}>
                Add these
              </button>
              <button type="button" className="btn sm ghost" onClick={() => setPaste(null)}>
                Cancel
              </button>
            </div>
          </>
        )}
        {paste === null && (
          <div className="app-env-actions">
            <button type="button" className="btn sm" onClick={addEnv}>
              <UiIcon name="plus" size={12} stroke={2.2} /> Add variable
            </button>
            <button type="button" className="btn sm ghost" onClick={() => setPaste("")}>
              Paste a .env file
            </button>
          </div>
        )}
      </div>

      {canSaveConfig && (
        <div className="span2">
          <Toggle label="Also save these settings as ecosystem.config.cjs" on={spec.ecosystem} onChange={(v) => set("ecosystem", v)} hint={spec.env.length ? "The variables above are written into the file in plain text, so keep it out of Git." : "A PM2 config file in the app folder, so the settings travel with the code."} />
        </div>
      )}
    </div>
  );
}
