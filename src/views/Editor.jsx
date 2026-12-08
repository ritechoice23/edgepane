import { useEffect, useMemo, useRef, useState } from "react";
import { api, errText } from "../api.js";
import { useToast } from "../components/Toast.jsx";

const LANGS = {
  js: "JavaScript", mjs: "JavaScript", ts: "TypeScript", tsx: "TSX", jsx: "JSX", py: "Python", sh: "Shell", bash: "Shell", php: "PHP", rb: "Ruby",
  go: "Go", rs: "Rust", c: "C", cpp: "C++", java: "Java", sql: "SQL", html: "HTML", css: "CSS", json: "JSON", yml: "YAML", yaml: "YAML", toml: "TOML",
  md: "Markdown", conf: "Config", ini: "INI", service: "systemd unit", log: "Log", env: "Env", txt: "Plain Text",
};

export default function Editor({ session, elevated, path, setTitle, guard }) {
  const toast = useToast();
  const [text, setText] = useState("");
  const [orig, setOrig] = useState("");
  const [state, setState] = useState("loading"); // loading | ready | error
  const [error, setError] = useState("");
  const [pos, setPos] = useState({ ln: 1, col: 1 });
  const ta = useRef(null);
  const gutter = useRef(null);
  const dirty = state === "ready" && text !== orig;
  const dirtyRef = useRef(false);
  dirtyRef.current = dirty;
  const name = path.split("/").pop();
  const ext = name.includes(".") ? name.split(".").pop().toLowerCase() : "";
  const lang = LANGS[ext] || (name.startsWith(".") ? "Config" : "Plain Text");

  useEffect(() => {
    api
      .readText(session.id, path, elevated)
      .then((t) => (setText(t), setOrig(t), setState("ready")))
      .catch((e) => (setError(errText(e)), setState("error")));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path]);

  useEffect(() => {
    setTitle(`${dirty ? "● " : ""}${name}`);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dirty, name]);

  useEffect(() => {
    guard(() => !dirtyRef.current || confirm(`Close ${name} without saving?`));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const lines = useMemo(() => text.split("\n").length, [text]);

  const save = async () => {
    try {
      await api.writeText(session.id, path, text, elevated);
      setOrig(text);
      toast(`Saved ${name}`);
    } catch (e) {
      toast(errText(e), "error");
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
          {!elevated && " — turn on Sudo in the top bar and reopen."}
        </div>
      </div>
    );

  return (
    <div className="editor-app">
      <div className="editor-bar">
        <span className="mono muted grow ed-path">{path}</span>
        {elevated && !session.isRoot && <span className="pill warn">sudo</span>}
        <button className="btn sm" disabled={!dirty} onClick={() => setText(orig)}>
          Revert
        </button>
        <button className="btn sm primary" disabled={!dirty} onClick={save}>
          Save
        </button>
      </div>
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
          onScroll={(e) => gutter.current && (gutter.current.scrollTop = e.target.scrollTop)}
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
              const t = e.target;
              const s = t.selectionStart;
              setText(text.slice(0, s) + "  " + text.slice(t.selectionEnd));
              requestAnimationFrame(() => (t.selectionStart = t.selectionEnd = s + 2));
            }
          }}
        />
      </div>
      <div className="editor-status small">
        <span>{lang}</span>
        <span className="grow" />
        <span>
          Ln {pos.ln}, Col {pos.col}
        </span>
        <span>{lines} lines</span>
        <span>{dirty ? "● Edited" : "Saved"}</span>
        <span>UTF-8</span>
      </div>
    </div>
  );
}
