import { useCallback, useEffect, useMemo, useState, type Dispatch, type SetStateAction } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import Modal from "../components/Modal.tsx";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import { TARGETS, allPatterns, fieldsOf, globToRe, isOn, sameValue } from "./settingsSchema.ts";
import type { Field as SettingField, Preset, Target, TargetMeta } from "./settingsSchema.ts";
import type { OpenApp, AppViewProps } from "../os/registry.tsx";
import type { Session } from "../types/core.ts";
import type { ConfChange, KeyRef, UnitMode } from "../types/manage.ts";

/** Unsaved edits by slot ("key@section"). */
type Draft = Record<string, string>;

/** A config file found on the server, with the target that knows how to edit it. */
interface Inst {
  key: string;
  target: Target;
  path: string;
  meta: TargetMeta;
}

type LiveState = "loading" | "none" | "ok";

const CAT_ORDER = ["Web", "PHP", "Databases", "Security"];

const show = (v: unknown) => (v === "" ? "(empty)" : String(v));

interface FieldProps {
  f: SettingField;
  raw: string | null | undefined;
  live: string | undefined;
  draft: string | undefined;
  setDraft: Dispatch<SetStateAction<Draft>>;
}

function Field({ f, raw, live, draft, setDraft }: FieldProps) {
  const edited = draft !== undefined;
  const known = (v: string | null | undefined): v is string => v !== undefined && v !== null;
  const base = known(raw) ? raw : live; // what the server is really using, if we could find out
  const shown = edited ? draft : base;
  const slot = f.key + "@" + (f.section || "");
  const reset = () =>
    setDraft((d) => {
      const n = { ...d };
      delete n[slot];
      return n;
    });
  const set = (v: string) => setDraft((d) => ({ ...d, [slot]: v }));
  const nothing = !known(base);

  let note = null;
  if (edited) {
    if (known(base)) note = `Currently ${show(base)}`;
  } else if (nothing) {
    note = `Not set on this server. Software default is ${f.def === "" || f.def === undefined ? "empty" : f.type === "toggle" ? (f.def ? f.on : f.off) : f.def}.`;
  } else if (!known(raw)) {
    note = `Not set in this file. The server is using ${show(live)}.`;
  } else if (known(live) && !sameValue(f, raw, live)) {
    note = `File says ${show(raw)}, but the running server uses ${show(live)} (set elsewhere, or a restart is pending).`;
  }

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
        {note && <div className={`set-help ${edited || !nothing ? "" : "dim"}`}>{note}</div>}
      </div>
      <div className="set-control" style={nothing && !edited ? { opacity: 0.55 } : undefined}>
        {f.type === "toggle" && (
          <button className={`switch ${isOn(f, shown) ? "on" : ""}`} onClick={() => set(isOn(f, shown) ? f.off : f.on)} aria-pressed={isOn(f, shown)}>
            <i />
          </button>
        )}
        {f.type === "select" && (
          <select value={shown ?? ""} onChange={(e) => set(e.target.value)}>
            {shown === undefined && <option value="">Not set (server default)</option>}
            {shown !== undefined && !f.options.some(([v]) => v === shown) && <option value={shown}>{shown}</option>}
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
              placeholder={(f.type === "text" && f.placeholder) || f.def || ""}
              inputMode={f.type === "number" ? "numeric" : undefined}
              onChange={(e) => set(f.type === "number" ? e.target.value.replace(/[^\d]/g, "") : e.target.value)}
            />
            {f.type === "number" && f.unit && <span className="muted small">{f.unit}</span>}
          </div>
        )}
      </div>
    </div>
  );
}

function Editor({ session, inst, openApp }: { session: Session; inst: Inst; openApp: OpenApp }) {
  const toast = useToast();
  const { target, path, meta } = inst;
  const [vals, setVals] = useState<Record<string, string | null> | null>(null);
  const [live, setLive] = useState<Record<string, string>>({}); // what the running service reports, by key
  const [liveState, setLiveState] = useState<LiveState>(meta.probe ? "loading" : "none");
  const [draft, setDraft] = useState<Draft>({});
  const [err, setErr] = useState("");
  const [saving, setSaving] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [pending, setPending] = useState(false); // saved but service not yet restarted

  const keys = useMemo((): KeyRef[] => fieldsOf(target).map((f) => ({ key: f.key, section: f.section || null })), [target]);

  const load = useCallback(async () => {
    try {
      const r = await api.confRead(session.id, path, target.style, keys);
      const m: Record<string, string | null> = {};
      r.forEach((v, i) => (m[keys[i].key + "@" + (keys[i].section || "")] = v.value));
      setVals(m);
      setErr("");
    } catch (e) {
      setErr(errText(e));
      return;
    }
    if (!meta.probe) return;
    try {
      const names = keys.map((k) => k.key);
      const r = await api.confLive(session.id, meta.probe, names);
      const l: Record<string, string> = {};
      r.forEach((v) => v.value != null && (l[v.key] = v.value));
      setLive(l);
      setLiveState(Object.keys(l).length ? "ok" : "none");
    } catch {
      setLiveState("none");
    }
  }, [session.id, path, target, keys, meta.probe]);

  useEffect(() => {
    setVals(null);
    setLive({});
    setLiveState(meta.probe ? "loading" : "none");
    setDraft({});
    setPending(false);
    load();
  }, [load, meta.probe]);

  const slot = (f: SettingField) => f.key + "@" + (f.section || "");
  // What the server is using right now: the file's value, else the running service's.
  const baseOf = (f: SettingField) => vals?.[slot(f)] ?? live[f.key];
  const effective = (f: SettingField) => (draft[slot(f)] !== undefined ? draft[slot(f)] : baseOf(f));
  const changes: ConfChange[] = fieldsOf(target)
    .filter((f) => draft[slot(f)] !== undefined && String(draft[slot(f)]).trim() !== "" && !sameValue(f, draft[slot(f)], baseOf(f)))
    .map((f) => ({ key: f.key, value: String(draft[slot(f)]).trim(), section: f.section || null }));

  const applyPreset = (p: Preset) => {
    // Only touch what would actually change; leave the server's own values alone otherwise.
    const next: Draft = {};
    let same = 0;
    for (const f of fieldsOf(target)) {
      if (p.values[f.key] === undefined) continue;
      if (sameValue(f, baseOf(f), p.values[f.key])) same++;
      else next[slot(f)] = p.values[f.key];
    }
    const n = Object.keys(next).length;
    setDraft((d) => ({ ...d, ...next }));
    toast(
      n
        ? `${p.label}: ${n} setting${n > 1 ? "s" : ""} will change${same ? `, ${same} already match` : ""}. Review, then Save`
        : `${p.label}: this server already matches`
    );
  };

  const save = async (mode: UnitMode) => {
    setConfirm(false);
    setSaving(true);
    try {
      const r = await api.confApply(session.id, path, target.style, changes, meta.check, meta.units, mode);
      toast(r.message);
      setPending(mode === "none" && !!meta.needsRestart);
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

      {liveState === "ok" && <div className="muted small">Showing what this server is using now. Nothing changes until you press Save.</div>}
      {liveState === "none" && meta.probe && (
        <div className="muted small">Couldn't read the running service (is it stopped?), so only the config file is shown. Nothing changes until you press Save.</div>
      )}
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
          const shown = g.fields.filter((f) => !f.when || Object.entries(f.when).every(([k, list]) => {
            const dep = fieldsOf(target).find((x) => x.key === k);
            const cur = dep ? effective(dep) ?? dep.def : undefined;
            return typeof cur === "string" && list.includes(cur);
          }));
          if (!shown.length) return null;
          return (
            <section key={g.group} className="set-group">
              <h4>{g.group}</h4>
              <div className="set-card">
                {shown.map((f) => (
                  <Field key={slot(f)} f={f} raw={vals[slot(f)]} live={live[f.key]} draft={draft[slot(f)]} setDraft={setDraft} />
                ))}
              </div>
            </section>
          );
        })}

      <div className={`set-bar ${changes.length ? "on" : ""}`}>
        <span className="muted small">
          {changes.length ? `${changes.length} unsaved change${changes.length > 1 ? "s" : ""}` : "A backup (.edgepane-bak) is kept each time you save."}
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

export default function Settings({ session, openApp }: AppViewProps) {
  const [insts, setInsts] = useState<Inst[] | null>(null);
  const [error, setError] = useState("");
  const [selKey, setSelKey] = useState<string | null>(null);

  useEffect(() => {
    let stop = false;
    (async () => {
      try {
        const found = await api.pathsExist(session.id, allPatterns());
        const list: Inst[] = [];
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
  const groups = CAT_ORDER.map((c): [string, Inst[]] => [c, (insts || []).filter((i) => i.target.cat === c)]).filter(([, l]) => l.length);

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
              Open Packages
            </button>
          </div>
        )}
        {sel && <Editor key={sel.key} session={session} inst={sel} openApp={openApp} />}
      </main>
    </div>
  );
}
