import { useEffect, useState } from "react";
import { UiIcon } from "../../components/Icons.tsx";
import { envProblem, parseDotenv } from "../../lib/deploy.ts";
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
}

/** The variables the app runs with. Values are hidden until asked for, since they are usually secrets. */
export default function Environment({ env, onChange, suggestions, note, loading }: Props) {
  const [shown, setShown] = useState<Record<number, boolean>>({});
  useEffect(() => {
    const hide = () => setShown({});
    window.addEventListener("blur", hide);
    return () => window.removeEventListener("blur", hide);
  }, []);
  const [paste, setPaste] = useState<string | null>(null);
  const problem = envProblem(env.filter((e) => e.name !== "" || e.value !== ""));

  const edit = (i: number, p: Partial<Pair>) => onChange(env.map((e, j) => (j === i ? { ...e, ...p } : e)));
  const add = (p: Pair = { name: "", value: "" }) => onChange([...env, p]);
  const incomingKeys = [...new Set(parseDotenv(paste ?? "").map(v => v.name))];
  const replacements = incomingKeys.filter(key => env.some(v => v.name === key));
  const additions = incomingKeys.filter(key => !replacements.includes(key));
  const merge = () => {
    const incoming = parseDotenv(paste ?? "");
    const by = new Map(env.map((e) => [e.name, e.value]));
    for (const e of incoming) by.set(e.name, e.value);
    onChange([...by].map(([name, value]) => ({ name, value })));
    setShown({});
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

      <div className="dp-env" role="table" aria-label="Environment variables">
        {env.length === 0 && <div className="empty dp-empty">No variables yet.</div>}
        {env.map((e, i) => (
          <div className="dp-env-row" role="row" key={i}>
            <input className="mono" role="cell" aria-label="Name" value={e.name} placeholder="NAME" spellCheck={false} onChange={(ev) => edit(i, { name: ev.target.value.trim() })} />
            <input className="mono" role="cell" aria-label={`Value of ${e.name || "variable"}`} type={shown[i] ? "text" : "password"} autoComplete="off" value={e.value} placeholder="value" spellCheck={false} onChange={(ev) => edit(i, { value: ev.target.value })} />
            <button className="btn sm ghost icon" aria-label={shown[i] ? "Hide value" : "Show value"} title={shown[i] ? "Hide value" : "Show value"} onClick={() => setShown({ ...shown, [i]: !shown[i] })}>
              <UiIcon name="eye" size={14} />
            </button>
            <button className="btn sm ghost icon" aria-label={`Remove ${e.name || "variable"}`} title="Remove" onClick={() => { setShown({}); onChange(env.filter((_, j) => j !== i)); }}>
              <UiIcon name="close" size={14} />
            </button>
          </div>
        ))}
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
