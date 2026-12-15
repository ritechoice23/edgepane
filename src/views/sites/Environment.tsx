import { useEffect, useState } from "react";
import { UiIcon } from "../../components/Icons.tsx";
import { envProblem, parseDotenv } from "../../lib/deploy.ts";
import { hideAll, isRevealed, removeReveal, renameReveal, toggleReveal, type Revealed } from "../../lib/envReveal.ts";
import type { Pair } from "../../types/deploy.ts";
import { Notice } from "./parts.tsx";

interface Props {
  env: Pair[];
  onChange: (e: Pair[]) => void;
  /** names the project documents that are not set yet */
  suggestions: Pair[];
  /** variables the saved deploy sets for the app itself (PORT) */
  note?: string;
  loading?: boolean;
  /** the tab is in front. Values are hidden again when it is not. */
  active?: boolean;
  /** changes when the list was replaced (loaded, saved, reverted): shown values and the paste box are forgotten */
  resetKey?: string | number;
}

/** The variables the app runs with. Values are hidden until asked for, since they are usually secrets. */
export default function Environment({ env, onChange, suggestions, note, loading, active = true, resetKey }: Props) {
  const [shown, setShown] = useState<Revealed>(hideAll);
  const [paste, setPaste] = useState<string | null>(null);
  useEffect(() => {
    // the window loses focus: nothing secret stays on screen, shown or pasted (an empty paste box stays open)
    const hide = () => {
      setShown(hideAll);
      setPaste((text) => (text ? null : text));
    };
    window.addEventListener("blur", hide);
    return () => window.removeEventListener("blur", hide);
  }, []);
  useEffect(() => {
    setShown(hideAll);
    setPaste(null);
  }, [resetKey]);
  useEffect(() => {
    if (!active) setShown(hideAll);
  }, [active]);
  const problem = envProblem(env.filter((e) => e.name !== "" || e.value !== ""));

  const edit = (i: number, p: Partial<Pair>) => {
    if (p.name !== undefined) setShown((s) => renameReveal(s, { name: env[i].name, index: i }, p.name!));
    onChange(env.map((e, j) => (j === i ? { ...e, ...p } : e)));
  };
  const add = (p: Pair = { name: "", value: "" }) => onChange([...env, p]);
  const incomingKeys = [...new Set(parseDotenv(paste ?? "").map(v => v.name))];
  const replacements = incomingKeys.filter(key => env.some(v => v.name === key));
  const additions = incomingKeys.filter(key => !replacements.includes(key));
  const merge = () => {
    const incoming = parseDotenv(paste ?? "");
    const by = new Map(env.map((e) => [e.name, e.value]));
    for (const e of incoming) by.set(e.name, e.value);
    onChange([...by].map(([name, value]) => ({ name, value })));
    setShown(hideAll);
    setPaste(null);
  };

  if (loading) return <p className="hint dp-pad">Reading the variables…</p>;

  return (
    <div className="dp-form">
      <h3 className="dp-lead">Environment variables</h3>
      <p className="set-help dp-lead">
        Deployment scripts and managed start commands read these variables from a private server file. Redeploy for build changes. External services may have separate settings.
        {note ? ` ${note}` : ""}
      </p>

      {suggestions.length > 0 && (
        <div className="dp-suggest" role="group" aria-label="Suggested variables">
          <span className="muted small">Found in the project:</span>
          {suggestions.map((s) => (
            <button key={s.name} className="tag" onClick={() => add(s)} title={s.value ? `Add ${s.name}=${s.value}` : `Add ${s.name}`}>
              + {s.name}
            </button>
          ))}
        </div>
      )}

      <div className="dp-env" role="group" aria-label="Environment variables">
        {env.length === 0 && <div className="empty dp-empty">No variables yet.</div>}
        {env.map((e, i) => {
          const label = e.name || `variable ${i + 1}`;
          const open = isRevealed(shown, e.name, i);
          return (
            <div className="dp-env-row" role="group" aria-label={label} key={i}>
              <input className="mono" aria-label={`Name of variable ${i + 1}`} value={e.name} placeholder="NAME" spellCheck={false} onChange={(ev) => edit(i, { name: ev.target.value.trim() })} />
              <input className="mono" aria-label={`Value of ${label}`} type={open ? "text" : "password"} autoComplete="off" value={e.value} placeholder="value" spellCheck={false} onChange={(ev) => edit(i, { value: ev.target.value })} />
              <button className="btn sm ghost icon" aria-label={`${open ? "Hide" : "Show"} value of ${label}`} title={open ? "Hide value" : "Show value"} onClick={() => setShown(toggleReveal(shown, e.name, i))}>
                <UiIcon name="eye" size={14} />
              </button>
              <button className="btn sm ghost icon" aria-label={`Remove ${label}`} title="Remove" onClick={() => { setShown(removeReveal(shown, e.name)); onChange(env.filter((_, j) => j !== i)); }}>
                <UiIcon name="close" size={14} />
              </button>
            </div>
          );
        })}
      </div>

      {problem && <Notice tone="warn">{problem}</Notice>}

      <div className="dp-env-actions">
        <button className="btn sm" onClick={() => add()}>
          <UiIcon name="plus" size={12} stroke={2.2} /> Add variable
        </button>
        <button className="btn sm ghost" onClick={() => setPaste(paste === null ? "" : null)}>
          Paste from a .env file…
        </button>
      </div>

      {paste !== null && (
        <div className="dp-paste">
          <textarea className="dp-code" rows={7} autoFocus value={paste} spellCheck={false} placeholder={"APP_ENV=production\nDATABASE_URL=postgres://…"} onChange={(e) => setPaste(e.target.value)} />
          {additions.length > 0 && <p className="small">Adding {additions.join(", ")}</p>}
          {replacements.length > 0 && <p className="small">Replacing {replacements.join(", ")}</p>}
          <div className="dp-env-actions">
            <button className="btn sm primary" disabled={!parseDotenv(paste).length} onClick={merge}>
              Add {parseDotenv(paste).length || ""} variable{parseDotenv(paste).length === 1 ? "" : "s"}
            </button>
            <button className="btn sm ghost" onClick={() => setPaste(null)}>
              Cancel
            </button>
            <span className="muted small">Variables with the same name are replaced.</span>
          </div>
        </div>
      )}
    </div>
  );
}
