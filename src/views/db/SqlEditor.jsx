import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { autocompletion } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { MySQL, PostgreSQL, sql } from "@codemirror/lang-sql";
import { defaultHighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState } from "@codemirror/state";
import { oneDark } from "@codemirror/theme-one-dark";
import { EditorView, keymap, lineNumbers, highlightActiveLine, placeholder } from "@codemirror/view";
import { api, save } from "../../api.js";
import Modal from "../../components/Modal.jsx";
import { useToast } from "../../components/Toast.jsx";
import { EXPORTERS, fmtNum, parseErr } from "../../lib/dbutil.js";
import { Prompt } from "./Forms.jsx";
import { Confirm, DataGrid, MenuButton } from "./ui.jsx";

const load = (k) => {
  try {
    return JSON.parse(localStorage.getItem(k) || "[]");
  } catch {
    return [];
  }
};
const store = (k, v) => localStorage.setItem(k, JSON.stringify(v));

function Result({ set, exporting }) {
  if (!set.columns.length)
    return (
      <div className="db-affected">
        {set.affected} row{set.affected === 1 ? "" : "s"} affected
      </div>
    );
  return (
    <div className="db-gridwrap">
      <DataGrid columns={set.columns} rows={set.rows} emptyText="The query returned no rows" />
      {set.truncated && <div className="db-trunc">Showing the first {fmtNum(set.rows.length)} rows. Raise the limit or narrow the query to see more.</div>}
    </div>
  );
}

export default function SqlEditor({ ctx, tab, onTab, dbs, schemas, completion, onSchemaChanged, onAllowChanges }) {
  const toast = useToast();
  const { id, engine } = ctx;
  const host = useRef(null);
  const view = useRef(null);
  const langC = useRef(new Compartment());
  const [result, setResult] = useState(null); // { out } | { error, readonly }
  const [active, setActive] = useState(0);
  const [running, setRunning] = useState(false);
  const [limit, setLimit] = useState(1000);
  const [confirm, setConfirm] = useState(null);
  const [saving, setSaving] = useState(false);
  const [manage, setManage] = useState(false);
  const hkey = `edgepane.db.history.${ctx.key}`;
  const skey = `edgepane.db.saved.${ctx.key}`;
  const [hist, setHist] = useState(() => load(hkey));
  const [saved, setSaved] = useState(() => load(skey));

  const tabRef = useRef(tab);
  tabRef.current = tab;
  const runRef = useRef(() => {});
  const timer = useRef(null);

  // The editor is created once per tab; its text goes back to the shell (debounced) so switching tabs keeps it.
  useEffect(() => {
    const dark = document.documentElement.dataset.theme !== "light";
    const flush = () => onTab({ sql: view.current.state.doc.toString() });
    const v = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: tab.sql || "",
        extensions: [
          lineNumbers(),
          highlightActiveLine(),
          history(),
          placeholder("Write SQL here · Ctrl/⌘ + Enter runs it (or just the selected part)"),
          keymap.of([{ key: "Mod-Enter", run: () => (runRef.current(), true) }, indentWithTab, ...defaultKeymap, ...historyKeymap]),
          langC.current.of(sql({ dialect: engine === "postgres" ? PostgreSQL : MySQL, upperCaseKeywords: true })),
          autocompletion(),
          dark ? oneDark : syntaxHighlighting(defaultHighlightStyle),
          EditorView.theme({
            "&": { height: "100%", fontSize: "13px", backgroundColor: "var(--input-bg)" },
            ".cm-scroller": { fontFamily: "var(--font-mono)", lineHeight: "1.55" },
            ".cm-gutters": { backgroundColor: "transparent", border: "none", color: "var(--text-3)" },
            "&.cm-focused": { outline: "none" },
          }),
          EditorView.updateListener.of((u) => {
            if (!u.docChanged) return;
            clearTimeout(timer.current);
            timer.current = setTimeout(flush, 300);
          }),
        ],
      }),
    });
    view.current = v;
    return () => {
      clearTimeout(timer.current);
      onTab({ sql: v.state.doc.toString() });
      v.destroy();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Completion knows the tables (and the columns of tables already opened) of the chosen database.
  useEffect(() => {
    view.current?.dispatch({ effects: langC.current.reconfigure(sql({ dialect: engine === "postgres" ? PostgreSQL : MySQL, upperCaseKeywords: true, schema: completion || {} })) });
  }, [completion, engine]);

  const setDoc = (text) => {
    const v = view.current;
    v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: text } });
    v.focus();
  };

  const remember = (text) => {
    const next = [text, ...hist.filter((h) => h !== text)].slice(0, 40);
    setHist(next);
    store(hkey, next);
  };

  const run = useCallback(
    async (confirmed = false, forced = null) => {
      const v = view.current;
      const sel = v.state.selection.main;
      const text = (forced ?? (sel.empty ? v.state.doc.toString() : v.state.sliceDoc(sel.from, sel.to))).trim();
      if (!text) return;
      setRunning(true);
      const t = tabRef.current;
      try {
        const out = await api.dbQuery(id, engine, { db: t.db, schema: t.schema, sql: text, tab: t.id, limit, confirmed });
        setResult({ out });
        setActive(0);
        remember(text);
        if (/\b(create|drop|alter|rename|truncate)\b/i.test(text)) onSchemaChanged?.();
      } catch (e) {
        const p = parseErr(e);
        if (p.code === "CONFIRM") setConfirm({ why: p.msg, sql: text });
        else setResult({ error: p.msg, readonly: p.code === "READONLY" });
      } finally {
        setRunning(false);
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [id, engine, limit, hist]
  );
  runRef.current = () => run(false);

  const cancel = async () => {
    try {
      await api.dbCancel(id, engine, tab.id);
    } catch (e) {
      toast(parseErr(e).msg, "error");
    }
  };

  const sets = result?.out?.sets || [];
  const cur = sets[active];

  const exportSet = async (format) => {
    const set = sets.find((s, i) => i === active && s.columns.length);
    if (!set) return;
    const x = EXPORTERS[format];
    const path = await save({ defaultPath: `result.${x.ext}`, filters: [{ name: x.label, extensions: [x.ext] }] });
    if (!path) return;
    try {
      await api.dbWriteFile(path, x.make(engine, "table_name", set.columns, set.rows));
      toast(`Saved ${fmtNum(set.rows.length)} rows`);
    } catch (e) {
      toast(parseErr(e).msg, "error");
    }
  };

  const dbList = useMemo(() => dbs.map((d) => d.name), [dbs]);
  const pg = engine === "postgres";

  return (
    <div className="db-sql">
      <div className="toolbar db-toolbar">
        {running ? (
          <button className="btn sm danger-fill" onClick={cancel}>
            ■ Stop
          </button>
        ) : (
          <button className="btn sm primary" onClick={() => run(false)} title="Ctrl/⌘ + Enter">
            ▶ Run
          </button>
        )}
        <label className="db-inline">
          {pg ? "Database" : "Use"}
          <select value={tab.db} onChange={(e) => onTab({ db: e.target.value, schema: pg ? "public" : "" })}>
            {!pg && <option value="">(none)</option>}
            {dbList.map((d) => (
              <option key={d}>{d}</option>
            ))}
          </select>
        </label>
        {pg && (
          <label className="db-inline">
            Schema
            <select value={tab.schema || "public"} onChange={(e) => onTab({ schema: e.target.value })}>
              {(schemas?.length ? schemas : ["public"]).map((s) => (
                <option key={s}>{s}</option>
              ))}
            </select>
          </label>
        )}
        <label className="db-inline">
          Limit
          <select value={limit} onChange={(e) => setLimit(Number(e.target.value))}>
            {[100, 1000, 10000, 100000].map((n) => (
              <option key={n} value={n}>
                {fmtNum(n)} rows
              </option>
            ))}
          </select>
        </label>
        <span className="grow" />
        <MenuButton
          label="History ▾"
          title="Recent statements"
          items={hist.length ? hist.slice(0, 15).map((h) => ({ label: h.replace(/\s+/g, " ").slice(0, 70), run: () => setDoc(h) })) : [{ label: "Nothing run yet", run: () => {}, disabled: true }]}
        />
        <MenuButton
          label="Saved ▾"
          title="Saved queries"
          items={[
            { label: "Save this query…", run: () => setSaving(true) },
            ...(saved.length ? [{ sep: true }, ...saved.map((s) => ({ label: s.name, run: () => setDoc(s.sql) })), { sep: true }, { label: "Manage…", run: () => setManage(true) }] : []),
          ]}
        />
        <MenuButton
          label="Export ▾"
          title="Save the shown result"
          items={Object.entries(EXPORTERS).map(([k, x]) => ({ label: `${x.label}…`, run: () => exportSet(k), disabled: !cur?.columns.length }))}
        />
      </div>

      <div className="db-split">
        <div className="db-cm" ref={host} />
        <div className="db-results">
          {!result && <div className="db-hint">Results appear here.</div>}
          {result?.error && (
            <div className="error-box pre">
              {result.error}
              {result.readonly && (
                <div style={{ marginTop: 8 }}>
                  <button className="btn sm" onClick={onAllowChanges}>
                    Allow changes…
                  </button>
                </div>
              )}
            </div>
          )}
          {result?.out && (
            <>
              <div className="db-result-bar">
                {sets.length > 1 &&
                  sets.map((s, i) => (
                    <button key={i} className={`btn sm ${i === active ? "primary" : ""}`} onClick={() => setActive(i)}>
                      Result {i + 1}
                    </button>
                  ))}
                <span className="muted small">
                  {cur?.columns.length ? `${fmtNum(cur.rows.length)} row${cur.rows.length === 1 ? "" : "s"}` : cur ? `${cur.affected} affected` : "No output"} · {result.out.ms} ms
                </span>
              </div>
              {cur ? <Result set={cur} /> : <div className="db-affected">Done</div>}
            </>
          )}
        </div>
      </div>

      {confirm && (
        <Confirm
          title="Run this statement?"
          text={`${confirm.why} This cannot be undone.`}
          action="Run anyway"
          danger
          onYes={() => run(true, confirm.sql)}
          onClose={() => setConfirm(null)}
        />
      )}
      {saving && (
        <Prompt
          title="Save query"
          label="Name"
          action="Save"
          onSubmit={(name) => {
            const next = [...saved.filter((s) => s.name !== name), { name, sql: view.current.state.doc.toString() }];
            setSaved(next);
            store(skey, next);
          }}
          onClose={() => setSaving(false)}
        />
      )}
      {manage && (
        <Modal title="Saved queries" onClose={() => setManage(false)}>
          {saved.map((s) => (
            <div key={s.name} className="db-saved">
              <div className="grow">
                <b>{s.name}</b>
                <div className="mono small muted">{s.sql.replace(/\s+/g, " ").slice(0, 90)}</div>
              </div>
              <button
                className="btn sm"
                onClick={() => {
                  setDoc(s.sql);
                  setManage(false);
                }}
              >
                Open
              </button>
              <button
                className="btn sm danger"
                onClick={() => {
                  const next = saved.filter((x) => x.name !== s.name);
                  setSaved(next);
                  store(skey, next);
                }}
              >
                Delete
              </button>
            </div>
          ))}
          {!saved.length && <div className="empty-state">Nothing saved yet.</div>}
        </Modal>
      )}
    </div>
  );
}
