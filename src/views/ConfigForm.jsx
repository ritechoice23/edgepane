import { useEffect, useMemo, useState } from "react";
import { UiIcon } from "../components/Icons.jsx";
import { addBlock, addDirective, blocks, dirs, getKv, joinArgs, listKv, parseTree, removeKv, removeNode, removeNodes, setBlockArgs, setDirective, setKv } from "../lib/confmodel.js";
import { APACHE, NGINX, schemaFor } from "../lib/webSchema.js";
import { fieldsOf, isOn } from "./settingsSchema.js";

// The Form view of a config file. It never holds its own copy of the data: every control reads from
// the parsed text and writes by editing that text, so Form and Text always agree.

/** Text input that commits on blur / Enter, so typing never reshuffles the file mid-word. */
function CommitInput({ value, onCommit, filter, className, ...rest }) {
  const [v, setV] = useState(value);
  useEffect(() => setV(value), [value]);
  const done = () => v !== value && onCommit(v.trim());
  return (
    <input
      {...rest}
      className={className}
      value={v}
      spellCheck={false}
      onChange={(e) => setV(filter ? filter(e.target.value) : e.target.value)}
      onBlur={done}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") setV(value);
      }}
    />
  );
}

function Tags({ values, onChange, placeholder }) {
  const [draft, setDraft] = useState("");
  const add = () => {
    const parts = draft.split(/[\s,]+/).filter(Boolean);
    if (parts.length) onChange([...values, ...parts.filter((p) => !values.includes(p))]);
    setDraft("");
  };
  return (
    <div className="cf-tags">
      {values.map((t) => (
        <span key={t} className="cf-tag">
          {t}
          <button title="Remove" onClick={() => onChange(values.filter((x) => x !== t))}>
            ×
          </button>
        </span>
      ))}
      <input
        value={draft}
        placeholder={values.length ? "" : placeholder}
        spellCheck={false}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={add}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === "," || e.key === " ") {
            e.preventDefault();
            add();
          } else if (e.key === "Backspace" && !draft && values.length) onChange(values.slice(0, -1));
        }}
      />
    </div>
  );
}

/** One labelled row: name + help on the left, the control on the right. */
function Row({ f, edited, children, stack }) {
  return (
    <div className={`set-row ${edited ? "edited" : ""} ${stack ? "stack" : ""}`}>
      <div className="set-label">
        <div className="set-name">{f.label}</div>
        {f.help && <div className="set-help">{f.help}</div>}
      </div>
      <div className="set-control">{children}</div>
    </div>
  );
}

const numeric = (s) => s.replace(/[^\d]/g, "");

// ───────────────────────── nginx / Apache ─────────────────────────

function FieldControl({ f, ctx, block }) {
  const { text, setText, syntax } = ctx;
  const nodes = dirs(block, f.key, syntax);
  const node = nodes[0];
  const [adding, setAdding] = useState(false);

  const setOne = (raw) => {
    if (raw === "") return setText(removeNodes(text, nodes));
    setText(node ? setDirective(text, node, syntax, raw) : addDirective(text, block, syntax, f.key, raw));
  };

  if (f.type === "toggle") {
    const on = node ? isOn(f, node.args[0]) : !!f.def;
    return (
      <Row f={f}>
        <button className={`switch ${on ? "on" : ""}`} aria-pressed={on} onClick={() => setOne(on ? f.off : f.on)}>
          <i />
        </button>
      </Row>
    );
  }
  if (f.type === "select") {
    const cur = node?.raw || f.def || "";
    const opts = f.options.some(([v]) => v === cur) || !cur ? f.options : [[cur, cur], ...f.options];
    return (
      <Row f={f}>
        <select value={cur} onChange={(e) => setOne(e.target.value)}>
          {opts.map(([v, l]) => (
            <option key={v} value={v}>
              {l}
            </option>
          ))}
        </select>
      </Row>
    );
  }
  if (f.type === "tags") {
    const values = node ? node.args : [];
    return (
      <Row f={f} stack>
        <Tags values={values} placeholder={f.placeholder} onChange={(vals) => setOne(joinArgs(vals))} />
      </Row>
    );
  }
  if (f.type === "multi") {
    return (
      <Row f={f} stack>
        <div className="cf-multi">
          {nodes.map((n, i) => (
            <div key={i} className="cf-line">
              <CommitInput
                value={n.raw}
                placeholder={f.placeholder}
                onCommit={(raw) => setText(raw === "" ? removeNode(text, n) : setDirective(text, n, syntax, raw))}
              />
              <button className="cf-x" title="Remove" onClick={() => setText(removeNode(text, n))}>
                ×
              </button>
            </div>
          ))}
          {adding || nodes.length === 0 ? (
            <div className="cf-line">
              <CommitInput
                autoFocus={adding}
                value=""
                placeholder={f.placeholder}
                onCommit={(raw) => {
                  setAdding(false);
                  if (raw) setText(addDirective(text, block, syntax, f.key, raw));
                }}
              />
            </div>
          ) : (
            <button className="btn sm ghost cf-add" onClick={() => setAdding(true)}>
              <UiIcon name="plus" size={12} stroke={2.2} /> Add
            </button>
          )}
        </div>
      </Row>
    );
  }
  // text / number
  return (
    <Row f={f}>
      <div className="set-input wide">
        <CommitInput
          value={node?.raw ?? ""}
          placeholder={f.placeholder || ""}
          inputMode={f.type === "number" ? "numeric" : undefined}
          filter={f.type === "number" ? numeric : undefined}
          onCommit={setOne}
        />
        {f.unit && <span className="muted small">{f.unit}</span>}
      </div>
    </Row>
  );
}

function BlockForm({ block, ctx, depth }) {
  const { text, setText, syntax, isMain } = ctx;
  const sc = schemaFor(syntax, block);
  const fileRoot = !!block.root;
  const showAll = sc.showAll && (!fileRoot || isMain);
  const [revealed, setRevealed] = useState([]);
  const [custom, setCustom] = useState({ name: "", value: "", open: false });

  const norm = (k) => (syntax === "apache" ? k.toLowerCase() : k);
  const known = new Set(fieldsOf({ groups: sc.groups }).map((f) => norm(f.key)));
  const isSet = (f) => dirs(block, f.key, syntax).length > 0;
  const visible = (f) => showAll || isSet(f) || revealed.includes(f.key);
  const hidden = fieldsOf({ groups: sc.groups }).filter((f) => !visible(f));
  const other = block.children.filter((c) => c.kind === "dir" && !known.has(norm(c.name)));
  const kids = blocks(block);
  const canAdd = !fileRoot || isMain;
  const addable = fileRoot && !isMain ? [syntax === "apache" ? APACHE.main.add[0] : NGINX.http.add[0]] : sc.add;

  const nameOk = /^[A-Za-z_][\w.-]*$/.test(custom.name.trim());

  return (
    <div className="cf-block">
      {sc.groups.map((g) => {
        const fs = g.fields.filter(visible);
        if (!fs.length) return null;
        return (
          <section key={g.group} className="set-group">
            <h4>{g.group}</h4>
            <div className="set-card">
              {fs.map((f) => (
                <FieldControl key={f.key} f={f} ctx={ctx} block={block} />
              ))}
            </div>
          </section>
        );
      })}

      {other.length > 0 && (
        <section className="set-group">
          <h4>Other settings</h4>
          <div className="set-card">
            {other.map((n, i) => (
              <div key={n.start + ":" + i} className="set-row">
                <div className="set-label">
                  <div className="set-name mono">{n.name}</div>
                </div>
                <div className="set-control cf-line">
                  <CommitInput className="wide" value={n.raw} onCommit={(raw) => setText(setDirective(text, n, syntax, raw))} />
                  <button className="cf-x" title="Remove this setting" onClick={() => setText(removeNode(text, n))}>
                    ×
                  </button>
                </div>
              </div>
            ))}
          </div>
        </section>
      )}

      {kids.map((k, i) => (
        <BlockCard key={`${k.name}:${i}`} node={k} ctx={ctx} depth={depth + 1} />
      ))}

      <div className="cf-actions">
        {canAdd && hidden.length > 0 && (
          <select
            value=""
            onChange={(e) => {
              if (e.target.value) setRevealed([...revealed, e.target.value]);
            }}
          >
            <option value="">+ Add setting…</option>
            {hidden.map((f) => (
              <option key={f.key} value={f.key}>
                {f.label}
              </option>
            ))}
          </select>
        )}
        {canAdd && (
          <button className="btn sm ghost" onClick={() => setCustom({ ...custom, open: !custom.open })}>
            Custom setting
          </button>
        )}
        {addable.map(([name, label, args, body]) => (
          <button key={name} className="btn sm" onClick={() => setText(addBlock(text, block, syntax, name, args, body))}>
            <UiIcon name="plus" size={12} stroke={2.2} /> {label}
          </button>
        ))}
      </div>

      {custom.open && (
        <div className="cf-custom">
          <input placeholder={syntax === "apache" ? "Directive, e.g. Header" : "Directive, e.g. add_header"} value={custom.name} onChange={(e) => setCustom({ ...custom, name: e.target.value })} spellCheck={false} />
          <input placeholder="Value" value={custom.value} onChange={(e) => setCustom({ ...custom, value: e.target.value })} spellCheck={false} />
          <button
            className="btn sm primary"
            disabled={!nameOk}
            onClick={() => {
              setText(addDirective(text, block, syntax, custom.name.trim(), custom.value.trim()));
              setCustom({ name: "", value: "", open: false });
            }}
          >
            Add
          </button>
        </div>
      )}
    </div>
  );
}

function BlockCard({ node, ctx, depth }) {
  const { text, setText, syntax } = ctx;
  const sc = schemaFor(syntax, node);
  const [open, setOpen] = useState(depth <= 2);
  const first = (key) => dirs(node, key, syntax)[0]?.args.join(" ");
  const summary = syntax === "apache" ? first("ServerName") : node.name === "server" ? first("server_name") : "";
  const showArgs = node.raw !== "" || sc.argsLabel || ["location", "upstream", "if"].includes(node.name);

  const remove = () => {
    if (!node.children.length || window.confirm(`Remove this ${sc.title.toLowerCase() || node.name} and everything inside it?`)) setText(removeNode(text, node));
  };

  return (
    <section className="cf-card">
      <div className="cf-card-head">
        <button className="cf-chev" onClick={() => setOpen(!open)} aria-expanded={open} title={open ? "Collapse" : "Expand"}>
          <UiIcon name={open ? "chevronDown" : "chevronRight"} size={14} />
        </button>
        <span className="pill">{sc.title || node.name}</span>
        {showArgs ? (
          <CommitInput
            className="cf-args mono"
            value={node.raw}
            placeholder={sc.argsLabel || "path"}
            title={sc.argsHelp || ""}
            onCommit={(raw) => setText(setBlockArgs(text, node, syntax, raw))}
          />
        ) : (
          <span className="cf-sum">{summary}</span>
        )}
        {showArgs && summary && <span className="cf-sum">{summary}</span>}
        <span className="grow" />
        <button className="cf-x" title="Remove" onClick={remove}>
          ×
        </button>
      </div>
      {open && <BlockForm block={node} ctx={ctx} depth={depth} />}
    </section>
  );
}

function WebForm({ text, setText, syntax, path }) {
  const parsed = useMemo(() => parseTree(text, syntax), [text, syntax]);
  if (parsed.error) return <Unreadable why={parsed.error} />;
  const base = path.split("/").pop();
  const isMain = /^(nginx|apache2|httpd)\.conf$/.test(base) || blocks(parsed.root).some((b) => ["http", "events"].includes(b.name));
  const ctx = { text, setText, syntax, isMain };
  return (
    <div className="cf-body">
      <BlockForm block={parsed.root} ctx={ctx} depth={0} />
    </div>
  );
}

function Unreadable({ why }) {
  return (
    <div className="cf-body">
      <div className="warn-box">
        This file can’t be shown as a form right now: {why}. Switch to Text to fix it, then come back.
      </div>
    </div>
  );
}

// ───────────────────────── ini / key=value ─────────────────────────

function KvField({ f, ctx }) {
  const { text, setText, style } = ctx;
  const sec = f.section;
  const raw = getKv(text, style, sec, f.key);
  const set = (v) => setText(v === "" ? removeKv(text, style, sec, f.key) : setKv(text, style, sec, f.key, v));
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
          placeholder={f.placeholder || f.def || ""}
          inputMode={f.type === "number" ? "numeric" : undefined}
          filter={f.type === "number" ? numeric : undefined}
          onCommit={set}
        />
        {f.unit && <span className="muted small">{f.unit}</span>}
      </div>
    </Row>
  );
}

function KvForm({ text, setText, style, target, path }) {
  const ctx = { text, setText, style };
  const fields = target ? fieldsOf(target) : [];
  const get = (k) => {
    const f = fields.find((x) => x.key === k);
    return f ? getKv(text, style, f.section, f.key) ?? f.def : undefined;
  };
  const applyPreset = (p) => {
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
  const bySection = [];
  rest.forEach((e) => {
    let g = bySection.find((x) => x.name === e.section);
    if (!g) bySection.push((g = { name: e.section, items: [] }));
    g.items.push(e);
  });
  const [nk, setNk] = useState({ section: "", key: "", value: "" });
  const sections = useMemo(() => [...new Set(listKv(text, style).map((e) => e.section).filter((s) => s !== null))], [text, style]);

  return (
    <div className="cf-body">
      {target?.danger && <div className="warn-box">{target.danger}</div>}
      {target?.presets?.length > 0 && (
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
        const fs = g.fields.filter((f) => !f.when || Object.entries(f.when).every(([k, list]) => list.includes(get(k))));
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
            disabled={!/^[A-Za-z_][\w.-]*$/.test(nk.key.trim()) || (nk.section.trim() && !/^[\w. -]+$/.test(nk.section.trim()))}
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

/** `form` comes from detectForm(). */
export default function ConfigForm({ form, text, setText, path }) {
  if (form.kind === "tree") return <WebForm text={text} setText={setText} syntax={form.syntax} path={path} />;
  return <KvForm text={text} setText={setText} style={form.style} target={form.target} path={path} />;
}
