import { useMemo, useState } from "react";
import { getKv, listKv, removeKv, setKv } from "../../lib/confmodel.ts";
import type { KvEntry } from "../../lib/confmodel.ts";
import { fieldsOf, isOn } from "../settingsSchema.ts";
import type { Field, Preset, Target } from "../settingsSchema.ts";
import type { ConfStyle } from "../../types/manage.ts";
import { CommitInput, Row, numeric } from "./shared.tsx";
import type { SetText } from "./shared.tsx";

/** What every control of the key/value form shares. */
interface KvCtx {
  text: string;
  setText: SetText;
  style: ConfStyle;
}

// ───────────────────────── ini / key=value ─────────────────────────

function KvField({ f, ctx }: { f: Field; ctx: KvCtx }) {
  const { text, setText, style } = ctx;
  const sec = f.section;
  const raw = getKv(text, style, sec, f.key);
  const set = (v: string) => setText(v === "" ? removeKv(text, style, sec, f.key) : setKv(text, style, sec, f.key, v));
  const shown = raw;
  if (f.type === "toggle") {
    const on = isOn(f, shown);
    return (
      <Row f={f}>
        <button className={`switch ${on ? "on" : ""}`} aria-pressed={on} onClick={() => set(on ? f.off : f.on)}>
          <i />
        </button>
      </Row>
    );
  }
  if (f.type === "select") {
    const cur = shown ?? f.def;
    return (
      <Row f={f}>
        <select value={cur} onChange={(e) => set(e.target.value)}>
          {!f.options.some(([v]) => v === cur) && <option value={cur}>{cur}</option>}
          {f.options.map(([v, l]) => (
            <option key={v} value={v}>
              {l}
            </option>
          ))}
        </select>
      </Row>
    );
  }
  return (
    <Row f={f}>
      <div className="set-input">
        <CommitInput
          value={shown ?? ""}
          placeholder={(f.type === "text" && f.placeholder) || f.def || ""}
          inputMode={f.type === "number" ? "numeric" : undefined}
          filter={f.type === "number" ? numeric : undefined}
          onCommit={set}
        />
        {f.type === "number" && f.unit && <span className="muted small">{f.unit}</span>}
      </div>
    </Row>
  );
}

export function KvForm({ text, setText, style, target, path }: { text: string; setText: SetText; style: ConfStyle; target?: Target; path: string }) {
  const ctx: KvCtx = { text, setText, style };
  const fields = target ? fieldsOf(target) : [];
  const get = (k: string): string | boolean | undefined => {
    const f = fields.find((x) => x.key === k);
    return f ? getKv(text, style, f.section, f.key) ?? f.def : undefined;
  };
  const applyPreset = (p: Preset) => {
    let t = text;
    for (const f of fields) if (p.values[f.key] !== undefined) t = setKv(t, style, f.section, f.key, p.values[f.key]);
    setText(t);
  };

  // everything in the file that the schema does not cover (or, with no schema, everything)
  const covered = new Set(fields.map((f) => `${f.section ?? ""}\u0000${style === "space" ? f.key.toLowerCase() : f.key}`));
  const rest = listKv(text, style).filter((e) => {
    const k = style === "space" ? e.key.toLowerCase() : e.key;
    return !covered.has(`${e.section ?? ""}\u0000${k}`) && !covered.has(`\u0000${k}`);
  });
  const bySection: { name: string | null; items: KvEntry[] }[] = [];
  rest.forEach((e) => {
    let g = bySection.find((x) => x.name === e.section);
    if (!g) bySection.push((g = { name: e.section, items: [] }));
    g.items.push(e);
  });
  const [nk, setNk] = useState({ section: "", key: "", value: "" });
  const sections = useMemo(() => [...new Set(listKv(text, style).map((e) => e.section).filter((s): s is string => s !== null))], [text, style]);

  return (
    <div className="cf-body">
      {target?.danger && <div className="warn-box">{target.danger}</div>}
      {target && target.presets.length > 0 && (
        <div className="preset-row">
          <span className="muted small">Presets</span>
          <div className="seg">
            {target.presets.map((p) => (
              <button key={p.label} title={p.desc} onClick={() => applyPreset(p)}>
                {p.label}
              </button>
            ))}
          </div>
        </div>
      )}
      {target?.groups.map((g) => {
        const fs = g.fields.filter((f) => !f.when || Object.entries(f.when).every(([k, list]) => {
          const cur = get(k);
          return typeof cur === "string" && list.includes(cur);
        }));
        return (
          <section key={g.group} className="set-group">
            <h4>{g.group}</h4>
            <div className="set-card">
              {fs.map((f) => (
                <KvField key={f.key + (f.section || "")} f={f} ctx={ctx} />
              ))}
            </div>
          </section>
        );
      })}

      {bySection.map((g) => (
        <section key={g.name ?? "_"} className="set-group">
          <h4>{g.name ?? (target ? "Other settings" : "Settings")}</h4>
          <div className="set-card">
            {g.items.map((e, i) => (
              <div key={e.key + i} className="set-row">
                <div className="set-label">
                  <div className="set-name mono">{e.key}</div>
                </div>
                <div className="set-control cf-line">
                  <CommitInput className="wide" value={e.value} onCommit={(v) => setText(setKv(text, style, g.name, e.key, v))} />
                  <button className="cf-x" title="Remove this setting" onClick={() => setText(removeKv(text, style, g.name, e.key))}>
                    ×
                  </button>
                </div>
              </div>
            ))}
          </div>
        </section>
      ))}

      <section className="set-group">
        <h4>Add a setting</h4>
        <div className="cf-custom">
          {style !== "space" && !path.endsWith(".env") && (
            <input list="cf-sections" placeholder="Section" value={nk.section} onChange={(e) => setNk({ ...nk, section: e.target.value })} spellCheck={false} />
          )}
          <datalist id="cf-sections">
            {sections.map((s) => (
              <option key={s} value={s} />
            ))}
          </datalist>
          <input placeholder="Name" value={nk.key} onChange={(e) => setNk({ ...nk, key: e.target.value })} spellCheck={false} />
          <input placeholder="Value" value={nk.value} onChange={(e) => setNk({ ...nk, value: e.target.value })} spellCheck={false} />
          <button
            className="btn sm primary"
            disabled={!/^[A-Za-z_][\w.-]*$/.test(nk.key.trim()) || !!(nk.section.trim() && !/^[\w. -]+$/.test(nk.section.trim()))}
            onClick={() => {
              setText(setKv(text, style, nk.section.trim() || (style === "space" ? undefined : null), nk.key.trim(), nk.value.trim()));
              setNk({ section: "", key: "", value: "" });
            }}
          >
            Add
          </button>
        </div>
      </section>
    </div>
  );
}
