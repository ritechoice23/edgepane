import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.js";
import { useToast } from "../components/Toast.jsx";
import Modal from "../components/Modal.jsx";
import { BrandIcon, UiIcon } from "../components/Icons.jsx";
import { TARGETS, allPatterns, fieldsOf, globToRe, isOn } from "./settingsSchema.js";

const CAT_ORDER = ["Web", "PHP", "Databases", "Security"];

function Field({ f, raw, draft, setDraft }) {
  const edited = draft !== undefined;
  const shown = edited ? draft : raw;
  const reset = () =>
    setDraft((d) => {
      const n = { ...d };
      delete n[f.key + "@" + (f.section || "")];
      return n;
    });
  const set = (v) => setDraft((d) => ({ ...d, [f.key + "@" + (f.section || "")]: v }));
  const unset = raw === undefined || raw === null;

  return (
    <div className={`set-row ${edited ? "edited" : ""}`}>
      <div className="set-label">
        <div className="set-name">
          {f.label}
          {edited && (
            <button className="set-reset" onClick={reset} title="Undo this change">
              undo
            </button>
          )}
        </div>
        {f.help && <div className="set-help">{f.help}</div>}
        {unset && !edited && <div className="set-help dim">Not set in the file, using the default.</div>}
      </div>
      <div className="set-control">
        {f.type === "toggle" && (
          <button className={`switch ${isOn(f, shown) ? "on" : ""}`} onClick={() => set(isOn(f, shown) ? f.off : f.on)} aria-pressed={isOn(f, shown)}>
            <i />
          </button>
        )}
        {f.type === "select" && (
          <select value={shown ?? f.def} onChange={(e) => set(e.target.value)}>
            {!f.options.some(([v]) => v === (shown ?? f.def)) && <option value={shown ?? f.def}>{shown ?? f.def}</option>}
            {f.options.map(([v, l]) => (
              <option key={v} value={v}>
                {l}
              </option>
            ))}
          </select>
        )}
        {(f.type === "text" || f.type === "number") && (
          <div className="set-input">
            <input
              value={shown ?? ""}
              placeholder={f.placeholder || f.def || ""}
              inputMode={f.type === "number" ? "numeric" : undefined}
              onChange={(e) => set(f.type === "number" ? e.target.value.replace(/[^\d]/g, "") : e.target.value)}
            />
            {f.unit && <span className="muted small">{f.unit}</span>}
          </div>
        )}
      </div>
    </div>
  );
}

function Editor({ session, inst, openApp }) {
  const toast = useToast();
  const { target, path, meta } = inst;
  const [vals, setVals] = useState(null);
  const [draft, setDraft] = useState({});
  const [err, setErr] = useState("");
  const [saving, setSaving] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [pending, setPending] = useState(false); // saved but service not yet restarted

  const keys = useMemo(() => fieldsOf(target).map((f) => ({ key: f.key, section: f.section || null })), [target]);

  const load = useCallback(async () => {
    try {
      const r = await api.confRead(session.id, path, target.style, keys);
      const m = {};
      r.forEach((v, i) => (m[keys[i].key + "@" + (keys[i].section || "")] = v.value));
      setVals(m);
      setErr("");
    } catch (e) {
      setErr(errText(e));
    }
  }, [session.id, path, target, keys]);

  useEffect(() => {
    setVals(null);
    setDraft({});
    setPending(false);
    load();
  }, [load]);

  const slot = (f) => f.key + "@" + (f.section || "");
  const effective = (f) => (draft[slot(f)] !== undefined ? draft[slot(f)] : vals?.[slot(f)]);
  const changes = fieldsOf(target)
    .filter((f) => draft[slot(f)] !== undefined && String(draft[slot(f)]).trim() !== "" && draft[slot(f)] !== (vals?.[slot(f)] ?? undefined))
    .map((f) => ({ key: f.key, value: String(draft[slot(f)]).trim(), section: f.section || null }));

  const applyPreset = (p) => {
    const next = {};
    for (const f of fieldsOf(target)) {
      if (p.values[f.key] !== undefined) next[slot(f)] = p.values[f.key];
    }
    setDraft((d) => ({ ...d, ...next }));
    toast(`${p.label}: review the highlighted settings, then Save`);
  };

  const save = async (mode) => {
    setConfirm(false);
    setSaving(true);
    try {
      const r = await api.confApply(session.id, path, target.style, changes, meta.check, meta.units, mode);
      toast(r.message);
      setPending(mode === "none" && meta.needsRestart);
      setDraft({});
      await load();
    } catch (e) {
      setErr(errText(e));
    }
    setSaving(false);
  };

  const restartNow = async () => {
    try {
      await api.unitsApply(session.id, meta.units, "restart");
      toast("Service restarted");
      setPending(false);
    } catch (e) {
      setErr(errText(e));
    }
  };

  const onSave = () => (meta.mode === "restart" ? setConfirm(true) : save(meta.mode));

  return (
    <div className="set-editor">
      <div className="set-head">
        <BrandIcon id={target.brand} size={40} />
        <div className="grow">
          <h3>{meta.title}</h3>
          <div className="set-path">{path}</div>
        </div>
        <button className="btn sm" onClick={() => openApp("editor", { path })} title="Edit the raw file">
          <UiIcon name="doc" size={13} /> Open file
        </button>
      </div>

      {target.danger && <div className="warn-box">{target.danger}</div>}
      {vals && target.presets?.length > 0 && (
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
      {err && <div className="error-box pre">{err}</div>}
      {pending && (
        <div className="warn-box row">
          <span>Saved. Restart {meta.title} for the changes to take effect.</span>
          <button className="btn sm primary" onClick={restartNow}>
            Restart now
          </button>
        </div>
      )}

      {!vals && !err && <div className="muted pad">Reading {path}…</div>}

      {vals &&
        target.groups.map((g) => {
          const shown = g.fields.filter((f) => !f.when || Object.entries(f.when).every(([k, list]) => list.includes(effective(fieldsOf(target).find((x) => x.key === k)) ?? fieldsOf(target).find((x) => x.key === k)?.def)));
          if (!shown.length) return null;
          return (
            <section key={g.group} className="set-group">
              <h4>{g.group}</h4>
              <div className="set-card">
                {shown.map((f) => (
                  <Field key={slot(f)} f={f} raw={vals[slot(f)]} draft={draft[slot(f)]} setDraft={setDraft} />
                ))}
              </div>
            </section>
          );
        })}

      <div className={`set-bar ${changes.length ? "on" : ""}`}>
        <span className="muted small">
          {changes.length ? `${changes.length} unsaved change${changes.length > 1 ? "s" : ""}` : "A backup (.edge-bak) is kept each time you save."}
        </span>
        <span className="grow" />
        <button className="btn" disabled={!changes.length || saving} onClick={() => setDraft({})}>
          Revert
        </button>
        <button className="btn primary" disabled={!changes.length || saving} onClick={onSave}>
          {saving ? "Saving…" : meta.mode === "restart" ? "Save & restart" : meta.mode === "reload" ? "Save & apply" : "Save"}
        </button>
      </div>

      {confirm && (
        <Modal
          title={`Restart ${meta.title}?`}
          onClose={() => setConfirm(false)}
          footer={
            <>
              <button className="btn" onClick={() => setConfirm(false)}>
                Cancel
              </button>
              <button className="btn" onClick={() => save("none")}>
                Save, restart later
              </button>
              <button className="btn primary" onClick={() => save("restart")}>
                Save & restart
              </button>
            </>
          }
        >
          <p>These settings only take effect after a restart. Connections to this service drop for a moment.</p>
        </Modal>
      )}
    </div>
  );
}

export default function Settings({ session, openApp }) {
  const [insts, setInsts] = useState(null);
  const [error, setError] = useState("");
  const [selKey, setSelKey] = useState(null);

  useEffect(() => {
    let stop = false;
    (async () => {
      try {
        const found = await api.pathsExist(session.id, allPatterns());
        const list = [];
        for (const t of TARGETS) {
          for (const p of found) {
            if (t.paths.some((g) => globToRe(g).test(p)) && !list.some((i) => i.path === p && i.target.id === t.id)) {
              list.push({ key: `${t.id}:${p}`, target: t, path: p, meta: t.meta(p) });
            }
          }
        }
        if (!stop) {
          setInsts(list);
          setSelKey((k) => k || list[0]?.key || null);
        }
      } catch (e) {
        if (!stop) setError(errText(e));
      }
    })();
    return () => {
      stop = true;
    };
  }, [session.id]);

  const sel = insts?.find((i) => i.key === selKey);
  const groups = CAT_ORDER.map((c) => [c, (insts || []).filter((i) => i.target.cat === c)]).filter(([, l]) => l.length);

  return (
    <div className="settings">
      <aside className="set-side">
        <div className="set-side-title">Server Settings</div>
        {!insts && !error && <div className="muted pad small">Looking for services…</div>}
        {groups.map(([c, list]) => (
          <div key={c}>
            <div className="f-side-h">{c}</div>
            {list.map((i) => (
              <button key={i.key} className={`set-item ${i.key === selKey ? "on" : ""}`} onClick={() => setSelKey(i.key)}>
                <BrandIcon id={i.target.brand} size={28} />
                <span>
                  <b>{i.meta.title}</b>
                  <small>{i.meta.sub}</small>
                </span>
              </button>
            ))}
          </div>
        ))}
      </aside>
      <main className="set-main">
        {error && <div className="error-box">{error}</div>}
        {insts && insts.length === 0 && (
          <div className="empty-state">
            <UiIcon name="settings" size={44} stroke={1.3} />
            <h3>Nothing to configure yet</h3>
            <p className="muted">Install Nginx, PHP, a database or Redis and their settings appear here.</p>
            <button className="btn primary" onClick={() => openApp("software")}>
              Open Software
            </button>
          </div>
        )}
        {sel && <Editor key={sel.key} session={session} inst={sel} openApp={openApp} />}
      </main>
    </div>
  );
}
