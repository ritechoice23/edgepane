import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { autocompletion } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { MySQL, PostgreSQL, sql } from "@codemirror/lang-sql";
import { defaultHighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState } from "@codemirror/state";
import { oneDark } from "@codemirror/theme-one-dark";
import { EditorView, keymap, lineNumbers, highlightActiveLine, placeholder } from "@codemirror/view";
import type { DbExportFormat, DbQOut, DbQSet, DbSavedQuery } from "../../types/db.ts";
import { api, save as saveFile } from "../../api.ts";
import { UiIcon } from "../../components/Icons.tsx";
import { useToast } from "../../components/Toast.tsx";
import { EXPORTERS, fmtNum, parseErr, writeRows } from "../../lib/dbutil.ts";
import { Prompt } from "./Forms.tsx";
import { Confirm, DataGrid, MenuButton } from "./ui.tsx";
import type { DbCtx } from "./ui.tsx";

/** One editor tab, as kept by the Database shell. */
export interface SqlTab {
  /** editor tab id, used by Cancel */
  id: string;
  title: string;
  db: string;
  schema?: string;
  sql?: string;
  /** id of the saved query this tab belongs to */
  qid?: string | null;
}

export interface SqlEditorProps {
  ctx: DbCtx;
  tab: SqlTab;
  onTab: (patch: Partial<SqlTab>) => void;
  dbs: { name: string }[];
  schemas?: string[];
  /** table name -> columns, for completion */
  completion?: Record<string, string[]>;
  onSchemaChanged?: () => void;
  onAllowChanges: () => void;
  onSaved?: (q: DbSavedQuery) => void;
}

type ResultState = { out: DbQOut; error?: undefined; readonly?: undefined } | { error: string; readonly: boolean; out?: undefined };

const load = (k: string): string[] => {
  try {
    return JSON.parse(localStorage.getItem(k) || "[]") as string[];
  } catch {
    return [];
  }
};
const store = (k: string, v: string[]) => localStorage.setItem(k, JSON.stringify(v));

interface ResultProps {
  set: DbQSet;
  exporting?: boolean;
}

function Result({ set, exporting }: ResultProps) {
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

export default function SqlEditor({ ctx, tab, onTab, dbs, schemas, completion, onSchemaChanged, onAllowChanges, onSaved }: SqlEditorProps) {
  const toast = useToast();
  const { id, engine } = ctx;
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const langC = useRef(new Compartment());
  const [result, setResult] = useState<ResultState | null>(null);
  const [active, setActive] = useState(0);
  const [running, setRunning] = useState(false);
  const [limit, setLimit] = useState(1000);
  const [confirm, setConfirm] = useState<{ why: string; sql: string } | null>(null);
  const [naming, setNaming] = useState<{ copy: boolean } | null>(null); // while the name prompt is open
  const hkey = `edgepane.db.history.${ctx.key}`;
  const [hist, setHist] = useState(() => load(hkey));

  const tabRef = useRef(tab);
  tabRef.current = tab;
  const runRef = useRef<() => void>(() => {});
  const saveRef = useRef<() => void>(() => {});
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const getView = (): EditorView => {
    const v = view.current;
    if (!v) throw new Error("The editor is not ready");
    return v;
  };

  // The editor is created once per tab; its text goes back to the shell (debounced) so switching tabs keeps it.
  useEffect(() => {
    const dark = document.documentElement.dataset.theme !== "light";
    const flush = () => onTab({ sql: v.state.doc.toString() });
    const v = new EditorView({
      parent: host.current ?? undefined,
      state: EditorState.create({
        doc: tab.sql || "",
        extensions: [
          lineNumbers(),
          highlightActiveLine(),
          history(),
          placeholder("Write SQL here · Ctrl/⌘ + Enter runs it (or just the selected part)"),
          keymap.of([{ key: "Mod-Enter", run: () => (runRef.current(), true) }, { key: "Mod-s", preventDefault: true, run: () => (saveRef.current(), true) }, indentWithTab, ...defaultKeymap, ...historyKeymap]),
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

  const setDoc = (text: string) => {
    const v = getView();
    v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: text } });
    v.focus();
  };

  const remember = (text: string) => {
    const next = [text, ...hist.filter((h) => h !== text)].slice(0, 40);
    setHist(next);
    store(hkey, next);
  };

  const run = useCallback(
    async (confirmed = false, forced: string | null = null) => {
      const v = getView();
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

  // Save keeps the query on this computer, under this server. A query that already has a name is updated in place.
  const persist = async (name: string, copy: boolean) => {
    const t = tabRef.current;
    try {
      const q = await api.dbQuerySave(id, engine, {
        id: copy ? "" : t.qid || "",
        name,
        db: t.db || "",
        schema: t.schema || "",
        folder: "",
        sql: getView().state.doc.toString(),
        created: 0,
        updated: 0,
      });
      onSaved?.(q);
      toast(`Saved \u201c${q.name}\u201d`);
    } catch (e) {
      toast(parseErr(e).msg, "error");
    }
  };
  const save = () => {
    if (!getView().state.doc.toString().trim()) return toast("Write a query first", "error");
    if (tabRef.current.qid) persist(tabRef.current.title, false);
    else setNaming({ copy: false });
  };
  saveRef.current = save;

  const cancel = async () => {
    try {
      await api.dbCancel(id, engine, tab.id);
    } catch (e) {
      toast(parseErr(e).msg, "error");
    }
  };

  const sets = result?.out?.sets || [];
  const cur = sets[active];

  const exportSet = async (format: DbExportFormat) => {
    const set = sets.find((s, i) => i === active && s.columns.length);
    if (!set) return;
    const x = EXPORTERS[format];
    const path = await saveFile({ defaultPath: `result.${x.ext}`, filters: [{ name: x.label, extensions: [x.ext] }] });
    if (!path) return;
    try {
      await writeRows(api, path, format, engine, "table_name", set.columns, set.rows);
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
            <UiIcon name="stop" size={11} /> Stop
          </button>
        ) : (
          <button className="btn sm primary" onClick={() => run(false)} title="Run the selection, or everything (Ctrl/\u2318 + Enter)">
            <UiIcon name="play" size={11} /> Run
          </button>
        )}
        <div className="db-ctx">
          <UiIcon name="db" size={13} />
          <select value={tab.db} onChange={(e) => onTab({ db: e.target.value, schema: pg ? "public" : "" })} title={pg ? "Database" : "Default database for this query"}>
            {!pg && <option value="">(no database)</option>}
            {dbList.map((d) => (
              <option key={d}>{d}</option>
            ))}
          </select>
          {pg && (
            <>
              <span className="db-ctx-sep">/</span>
              <select value={tab.schema || "public"} onChange={(e) => onTab({ schema: e.target.value })} title="Schema">
                {(schemas?.length ? schemas : ["public"]).map((x) => (
                  <option key={x}>{x}</option>
                ))}
              </select>
            </>
          )}
        </div>
        <span className="grow" />
        <select className="db-limit" value={limit} onChange={(e) => setLimit(Number(e.target.value))} title="Most rows to fetch">
          {[100, 1000, 10000, 100000].map((n) => (
            <option key={n} value={n}>
              Limit {fmtNum(n)}
            </option>
          ))}
        </select>
        <MenuButton
          label="History"
          title="Recent statements"
          items={hist.length ? hist.slice(0, 15).map((h) => ({ label: h.replace(/\s+/g, " ").slice(0, 70), run: () => setDoc(h) })) : [{ label: "Nothing run yet", run: () => {}, disabled: true }]}
        />
        <MenuButton
          label="Export"
          title="Save the shown result to a file"
          items={Object.entries(EXPORTERS).map(([k, x]) => ({ label: `${x.label}…`, run: () => exportSet(k as DbExportFormat), disabled: !cur?.columns.length }))}
        />
        <button className="btn sm" onClick={save} title="Save this query on this computer (Ctrl/\u2318 + S)">
          Save
        </button>
        {tab.qid && (
          <button className="btn sm ghost" onClick={() => setNaming({ copy: true })} title="Save under a new name">
            Save as…
          </button>
        )}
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
      {naming && (
        <Prompt
          title={naming.copy ? "Save as" : "Save query"}
          label="Name"
          initial={naming.copy ? `${tab.title} copy` : /^Query \d+$/.test(tab.title) ? "" : tab.title}
          action="Save"
          onSubmit={(name) => persist(name, naming.copy)}
          onClose={() => setNaming(null)}
        />
      )}
    </div>
  );
}
