import { useEffect, useMemo, useState } from "react";
import {
  ACTIONS, APP_SHORTCUTS, checkCombo, comboFromEvent, conflictFor, formatCombo, isCustom,
  recorder, resetAll, resetBinding, setBinding, useBindings,
} from "../shortcuts.ts";
import type { Action } from "../shortcuts.ts";

/** Keyboard Shortcuts: every global action with its key. Click a key to record a new one. */
export default function Shortcuts() {
  const keys = useBindings();
  const [q, setQ] = useState("");
  const [rec, setRec] = useState<string | null>(null); // action id being recorded
  const [note, setNote] = useState<{ id: string; text: string } | null>(null);

  // While recording, swallow every key so the global handler does not also fire.
  useEffect(() => {
    if (!rec) return;
    recorder.active = true;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") return setRec(null);
      if (e.key === "Backspace" || e.key === "Delete") {
        setBinding(rec, "");
        setNote(null);
        return setRec(null);
      }
      const combo = comboFromEvent(e);
      if (!combo) return; // only modifiers so far
      const bad = checkCombo(combo);
      if (bad) return setNote({ id: rec, text: bad });
      const other = conflictFor(combo, rec);
      if (other) return setNote({ id: rec, text: `Already used by “${other.label}”` });
      setBinding(rec, combo);
      setNote(null);
      setRec(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      recorder.active = false;
    };
  }, [rec]);

  const groups = useMemo(() => {
    const term = q.trim().toLowerCase();
    const out: [string, Action[]][] = [];
    for (const a of ACTIONS) {
      if (term && !`${a.label} ${a.group} ${formatCombo(keys[a.id])}`.toLowerCase().includes(term)) continue;
      let g = out.find((x) => x[0] === a.group);
      if (!g) out.push((g = [a.group, []]));
      g[1].push(a);
    }
    return out;
  }, [q, keys]);

  const anyCustom = ACTIONS.some((a) => isCustom(a.id));

  return (
    <div className="shortcuts">
      <div className="store-head">
        <div className="search-wrap">
          <input className="search" placeholder="Search shortcuts" value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
        <span className="sc-spacer" />
        <button className="btn" disabled={!anyCustom} onClick={() => (resetAll(), setNote(null))}>
          Reset all
        </button>
      </div>

      <div className="sc-body">
        <p className="sc-help">Click a key to change it, then press the new combination. Esc cancels, Backspace clears. Combinations need Ctrl, Alt or ⌘ so they never clash with typing.</p>

        {groups.map(([name, list]) => (
          <section key={name} className="sc-group">
            <h4>{name}</h4>
            {list.map((a) => (
              <div key={a.id} className="sc-row">
                <span className="sc-label">{a.label}</span>
                {note?.id === a.id && <span className="sc-note">{note.text}</span>}
                <button
                  className={`sc-key ${rec === a.id ? "rec" : ""} ${keys[a.id] ? "" : "none"}`}
                  onClick={() => (setNote(null), setRec(rec === a.id ? null : a.id))}
                  onBlur={() => rec === a.id && setRec(null)}
                >
                  {rec === a.id ? "Press keys…" : formatCombo(keys[a.id])}
                </button>
                <button className="sc-reset" disabled={!isCustom(a.id)} title="Restore default" onClick={() => (resetBinding(a.id), setNote(null))}>
                  ↺
                </button>
              </div>
            ))}
          </section>
        ))}

        {!q && (
          <section className="sc-group">
            <h4>Inside apps (fixed)</h4>
            {APP_SHORTCUTS.map(([app, list]) => (
              <div key={app} className="sc-app">
                <b>{app}</b>
                {list.map(([what, k]) => (
                  <div key={what} className="sc-row ro">
                    <span className="sc-label">{what}</span>
                    <kbd className="sc-key fixed">{k}</kbd>
                  </div>
                ))}
              </div>
            ))}
          </section>
        )}
        {groups.length === 0 && <div className="empty">No shortcut matches “{q}”.</div>}
      </div>
    </div>
  );
}
