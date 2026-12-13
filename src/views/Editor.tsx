import { useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import { detectForm } from "../lib/confmodel.ts";
import type { FormKind } from "../lib/confmodel.ts";
import type { AppViewProps } from "../os/registry.tsx";
import ConfigForm from "./ConfigForm.tsx";

// Form is the default for files we understand (web server, PHP, databases, SSH, systemd…); Text is always one click away.
const VIEW_KEY = "edgepane.editor.view";
type EditorView = "form" | "text";

/** Validate-then-reload settings for a config file the backend knows how to apply. */
interface ApplyPlan {
  check: string;
  units: string[];
  mode: "reload";
}

export interface EditorProps extends AppViewProps {
  /** the file to edit */
  path?: string;
}

const savedView = (): EditorView => {
  try {
    return localStorage.getItem(VIEW_KEY) === "text" ? "text" : "form";
  } catch {
    return "form";
  }
};

/** Files whose service can validate them and reload; null means a plain save. Only /etc is supported by the backend. */
function applyPlan(path: string, form: FormKind | null): ApplyPlan | null {
  if (!form || !path.startsWith("/etc/")) return null;
  if (form.kind === "tree") {
    return form.syntax === "nginx" ? { check: "nginx", units: ["nginx"], mode: "reload" } : { check: "apache", units: ["apache2", "httpd"], mode: "reload" };
  }
  const m = form.target?.meta(path);
  return m && m.mode === "reload" ? { check: m.check, units: m.units, mode: "reload" } : null;
}

const LANGS: Record<string, string> = {
  js: "JavaScript", mjs: "JavaScript", ts: "TypeScript", tsx: "TSX", jsx: "JSX", py: "Python", sh: "Shell", bash: "Shell", php: "PHP", rb: "Ruby",
  go: "Go", rs: "Rust", c: "C", cpp: "C++", java: "Java", sql: "SQL", html: "HTML", css: "CSS", json: "JSON", yml: "YAML", yaml: "YAML", toml: "TOML",
  md: "Markdown", conf: "Config", ini: "INI", service: "systemd unit", log: "Log", env: "Env", txt: "Plain Text",
};

export default function Editor({ session, elevated, runAs, path = "", setTitle, guard }: EditorProps) {
  const toast = useToast();
  const [text, setText] = useState("");
  const [orig, setOrig] = useState("");
  const [state, setState] = useState<"loading" | "ready" | "error">("loading");
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  const [saveResult, setSaveResult] = useState<{ message: string; failed: boolean } | null>(null);
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);
  const [pos, setPos] = useState({ ln: 1, col: 1 });
  const [view, setViewState] = useState<EditorView>(savedView);
  const ta = useRef<HTMLTextAreaElement>(null);
  const gutter = useRef<HTMLDivElement>(null);
  const dirty = state === "ready" && text !== orig;
  const dirtyRef = useRef(false);
  dirtyRef.current = dirty;
  const textRef = useRef(text);
  textRef.current = text;
  const name = path.split("/").pop() ?? "";
  const ext = name.includes(".") ? (name.split(".").pop() ?? "").toLowerCase() : "";
  const lang = LANGS[ext] || (name.startsWith(".") ? "Config" : "Plain Text");

  useEffect(() => {
    let current = true;
    setState("loading");
    api
      .readText(session.id, path, elevated)
      .then((t) => { if (current) (setText(t), setOrig(t), setState("ready")); })
      .catch((e) => { if (current) (setError(errText(e)), setState("error")); });
    return () => { current = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session.id, path, retry]);

  useEffect(() => {
    setTitle(`${dirty ? "● " : ""}${name}`);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dirty, name]);

  useEffect(() => {
    guard(() => {
      if (savingRef.current) {
        toast(`Wait for ${name} to finish saving on ${session.label}.`, "error");
        return false;
      }
      return !dirtyRef.current || confirm(`Discard unsaved changes to ${path} on ${session.label}?`);
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const lines = useMemo(() => text.split("\n").length, [text]);
  // Decided from the file as it was opened, so the toggle never vanishes while you edit.
  const form = useMemo(() => (state === "ready" ? detectForm(path, orig) : null), [state, path, orig]);
  const plan = applyPlan(path, form);
  const showForm = !!form && view === "form";
  const setView = (v: EditorView) => {
    setViewState(v);
    try {
      localStorage.setItem(VIEW_KEY, v);
    } catch {
      /* private mode: the choice just won't persist */
    }
  };

  const save = async () => {
    if (savingRef.current || textRef.current === orig) return;
    savingRef.current = true;
    setSaving(true);
    setSaveResult(null);
    try {
      const content = textRef.current;
      if (plan && elevated && runAs) {
        toast("Reset the selected account before applying a system configuration as root.", "error");
        return;
      }
      if (plan && elevated) {
        // the server checks the new config first and the old file is restored if it refuses
        const r = await api.confWrite(session.id, path, content, plan.check, plan.units, plan.mode);
        setOrig(content);
        setSaveResult({ message: r.message, failed: false });
        // a Logs window beside this one reloads to show what the reload wrote
        window.dispatchEvent(new CustomEvent("edgepane:config-saved", { detail: { conn: session.id, path } }));
        toast(r.message);
      } else {
        if (plan && !confirm(`Save ${path} on ${session.label} without validation or reload? Turn on sudo to validate and reload when saving.`)) return;
        await api.writeText(session.id, path, content, elevated);
        setOrig(content);
        setSaveResult({ message: plan ? `Saved ${name} without validation or reload` : `Saved ${name}`, failed: false });
        toast(`Saved ${name}`);
      }
    } catch (e) {
      const message = errText(e);
      setSaveResult({ message, failed: true });
      toast(message, "error");
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  };

  const track = () => {
    const el = ta.current;
    if (!el) return;
    const before = el.value.slice(0, el.selectionStart);
    const ln = before.split("\n").length;
    setPos({ ln, col: before.length - before.lastIndexOf("\n") });
  };

  if (state === "loading") return <div className="center muted">Opening {name}…</div>;
  if (state === "error")
    return (
      <div className="center">
        <div className="error-box">
          {error}
          {!elevated && " Turn on Sudo in the top bar if the file requires it."}
          <button className="btn sm" onClick={() => setRetry((value) => value + 1)}>Retry</button>
        </div>
      </div>
    );

  // Form fields apply when they lose focus; settle that first so Ctrl+S never saves a stale file.
  const saveFromForm = (e: KeyboardEvent<HTMLDivElement>) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "s") {
      e.preventDefault();
      (document.activeElement as HTMLElement | null)?.blur?.();
      setTimeout(save, 0);
    }
  };

  return (
    <div className="editor-app">
      <div className="editor-bar">
        <span className="mono muted grow ed-path">{path}</span>
        {form && (
          <div className="seg" role="tablist" aria-label="View">
            <button className={showForm ? "on" : ""} onClick={() => setView("form")} title="Edit with fields and switches">
              Form
            </button>
            <button className={!showForm ? "on" : ""} onClick={() => setView("text")} title="Edit the raw file">
              Text
            </button>
          </div>
        )}
        {elevated && (!session.isRoot || runAs) && <span className="pill warn">{runAs ? `as ${runAs}` : "sudo"}</span>}
        <button className="btn sm" disabled={!dirty || saving} onClick={() => {
          if (confirm(`Discard unsaved changes to ${path}?`)) {
            setText(orig);
            setSaveResult(null);
          }
        }}>
          Revert
        </button>
        <button className="btn sm primary" disabled={!dirty || saving} onClick={save}>
          {saving ? "Saving" : plan && elevated ? "Save and reload" : "Save"}
        </button>
      </div>
      {showForm ? (
        <div className="ed-form" onKeyDown={saveFromForm}>
          <ConfigForm form={form} text={text} setText={setText} path={path} />
        </div>
      ) : (
        <div className="ed-body">
          <div className="ed-gutter" ref={gutter} aria-hidden>
            <div>
              {Array.from({ length: lines }, (_, i) => (
                <div key={i} className={pos.ln === i + 1 ? "cur" : ""}>
                  {i + 1}
                </div>
              ))}
            </div>
          </div>
          <textarea
            ref={ta}
            className="ed-text"
            spellCheck={false}
            wrap="off"
            value={text}
            autoFocus
            onChange={(e) => setText(e.target.value)}
            onScroll={(e) => gutter.current && (gutter.current.scrollTop = e.currentTarget.scrollTop)}
            onKeyUp={track}
            onClick={track}
            onSelect={track}
            onKeyDown={(e) => {
              if ((e.ctrlKey || e.metaKey) && e.key === "s") {
                e.preventDefault();
                save();
              }
              if (e.key === "Tab") {
                e.preventDefault();
                const t = e.currentTarget;
                const s = t.selectionStart;
                setText(text.slice(0, s) + "  " + text.slice(t.selectionEnd));
                requestAnimationFrame(() => (t.selectionStart = t.selectionEnd = s + 2));
              }
            }}
          />
        </div>
      )}
      {saveResult && <div className={saveResult.failed ? "error-box pre" : "muted small"} role={saveResult.failed ? "alert" : "status"}>{saveResult.message}</div>}
      <div className="editor-status small">
        <span>{showForm ? "Form view" : lang}</span>
        <span className="grow" />
        {!showForm && (
          <span>
            Ln {pos.ln}, Col {pos.col}
          </span>
        )}
        <span>{lines} lines</span>
        <span>{dirty ? "● Edited" : "Saved"}</span>
        <span>UTF-8</span>
      </div>
    </div>
  );
}
