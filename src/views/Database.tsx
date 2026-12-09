import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { useToast } from "../components/Toast.tsx";
import { parseErr } from "../lib/dbutil.ts";
import { UsersPanel, ToolsPanel } from "./db/Admin.tsx";
import type { ToolsInitial } from "./db/Admin.tsx";
import { CreateDatabase, CreateTable, Prompt } from "./db/Forms.tsx";
import SqlEditor from "./db/SqlEditor.tsx";
import TableView from "./db/Table.tsx";
import Sidebar from "./db/Sidebar.tsx";
import type { SideTab } from "./db/Sidebar.tsx";
import { Confirm, MenuButton, SqlPreview, errMsg } from "./db/ui.tsx";
import type { DbCtx } from "./db/ui.tsx";
import type { Session } from "../types/core.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { DbBuildArgs, DbBuildKind, DbConnectOpts, DbDatabase, DbDetectOut, DbEngine, DbObjectKind, DbSavedQuery, DbSessionInfo, DbTableKind } from "../types/db.ts";

const NAMES: Record<DbEngine, string> = { mysql: "MySQL / MariaDB", postgres: "PostgreSQL" };
const autoKey = (session: Session, engine: DbEngine) => `edgepane.db.auto.${session.key}.${engine}`;

// ----------------------------------------------------------------- connecting

interface CredsForm {
  engine: DbEngine;
  host: string;
  port: number;
  user: string;
  password: string;
  remember: boolean;
}

interface CredsDialogProps {
  engine: DbEngine;
  note: string;
  onSubmit: (f: CredsForm) => void;
  onClose: () => void;
}

function CredsDialog({ engine, note, onSubmit, onClose }: CredsDialogProps) {
  const [f, setF] = useState<CredsForm>({ engine, host: "127.0.0.1", port: engine === "postgres" ? 5432 : 3306, user: engine === "postgres" ? "postgres" : "root", password: "", remember: false });
  const set = <K extends keyof CredsForm>(k: K, v: CredsForm[K]) => setF((p) => ({ ...p, [k]: v }));
  return (
    <Modal
      title="Sign in to a database"
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!f.user} onClick={() => (onClose(), onSubmit(f))}>
            Connect
          </button>
        </>
      }
    >
      {note && <div className="warn-box">{note}</div>}
      <div className="form-grid">
        <label className="field">
          <span>Engine</span>
          <select
            value={f.engine}
            onChange={(e) => setF((p) => ({ ...p, engine: e.target.value as DbEngine, port: e.target.value === "postgres" ? 5432 : 3306, user: e.target.value === "postgres" ? "postgres" : "root" }))}
          >
            <option value="mysql">MySQL / MariaDB</option>
            <option value="postgres">PostgreSQL</option>
          </select>
        </label>
        <label className="field">
          <span>Host, as the server sees it</span>
          <input className="mono" value={f.host} onChange={(e) => set("host", e.target.value)} />
          <em>127.0.0.1 for a database on this server, or a hostname it can reach</em>
        </label>
        <label className="field">
          <span>Port</span>
          <input className="mono" type="number" value={f.port} onChange={(e) => set("port", Number(e.target.value))} />
        </label>
        <label className="field">
          <span>User</span>
          <input className="mono" value={f.user} onChange={(e) => set("user", e.target.value)} />
        </label>
        <label className="field span2">
          <span>Password</span>
          <input type="password" autoComplete="off" value={f.password} onChange={(e) => set("password", e.target.value)} onKeyDown={(e) => e.key === "Enter" && f.user && (onClose(), onSubmit(f))} />
        </label>
        <label className="db-checks span2">
          <input type="checkbox" checked={f.remember} onChange={(e) => set("remember", e.target.checked)} /> Remember this login in the credential vault
        </label>
      </div>
      <p className="muted small" style={{ marginTop: 12 }}>
        The connection goes through your SSH session, so the database port is never opened to the internet.
      </p>
    </Modal>
  );
}

interface SetupDialogProps {
  engine: DbEngine;
  onEnable: () => void;
  onOwn: () => void;
  onClose: () => void;
}

function SetupDialog({ engine, onEnable, onOwn, onClose }: SetupDialogProps) {
  return (
    <Modal
      title={`Open ${NAMES[engine]} on this server`}
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onOwn}>
            Use my own login…
          </button>
          <button className="btn primary" onClick={onEnable}>
            Enable automatic access
          </button>
        </>
      }
    >
      <p>You are already signed in to this server, so there is no need for a second password.</p>
      <p>EdgePane will use administrator rights to create a small account named <code>edgepane_admin</code> that can only sign in from the server itself. Its password is random, is never stored anywhere, and is replaced every time you open the database. You can remove the account again from the menu.</p>
    </Modal>
  );
}

type Infos = Partial<Record<DbEngine, DbSessionInfo>>;

interface ConnectProps {
  session: Session;
  det: DbDetectOut | null;
  infos: Infos;
  onConnected: (engine: DbEngine, info: DbSessionInfo) => void;
  onRefresh: () => void;
}

function Connect({ session, det, infos, onConnected, onRefresh }: ConnectProps) {
  const toast = useToast();
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [setup, setSetup] = useState<DbEngine | null>(null);
  const [creds, setCreds] = useState<{ engine: DbEngine; note: string } | null>(null);

  const connect = async (engine: DbEngine, opts: DbConnectOpts = {}) => {
    setBusy(engine);
    setError("");
    try {
      const auto = opts.bootstrap ?? !!localStorage.getItem(autoKey(session, engine));
      const info = await api.dbConnect(session.id, engine, { ...opts, bootstrap: auto && !opts.user });
      if (auto && !opts.user) localStorage.setItem(autoKey(session, engine), "1");
      onConnected(engine, info);
    } catch (e) {
      const p = parseErr(e);
      if (p.code === "NEED_SETUP" && p.msg === "auto") setSetup(engine);
      else if (p.code === "NEED_SETUP" || p.code === "NEED_CREDENTIALS") {
        if (p.code === "NEED_CREDENTIALS") localStorage.removeItem(autoKey(session, engine)); // sudo no longer works: ask again next time
        setCreds({ engine, note: p.code === "NEED_CREDENTIALS" ? p.msg : "" });
      } else setError(p.msg);
    } finally {
      setBusy("");
      onRefresh();
    }
  };

  const engines = det?.engines.filter((e) => e.installed) || [];
  return (
    <div className="db-connect">
      <div className="db-connect-card">
        <div className="db-hero">
          <UiIcon name="db" size={34} stroke={1.5} />
          <div>
            <h2>Databases</h2>
            <p className="muted">Browse, query and manage the databases on this server. No second password: you are already signed in.</p>
          </div>
        </div>
        {error && <div className="error-box pre">{error}</div>}
        {!det && <div className="empty-state">Looking for databases…</div>}
        {det && !engines.length && (
          <div className="empty-state">
            <h3>No database server found</h3>
            <p>Install MySQL, MariaDB or PostgreSQL from Packages, or connect to one that runs somewhere else.</p>
          </div>
        )}
        {engines.map((e) => (
          <div key={e.engine} className="db-engine">
            <div className="db-engine-ico">
              <UiIcon name="db" size={20} />
            </div>
            <div className="grow">
              <b>{e.label}</b>
              <div className="muted small">{e.version || "version unknown"}</div>
            </div>
            <span className={`pill ${e.running ? "ok" : "warn"}`}>{e.running ? "running" : "not running"}</span>
            {e.saved && <span className="pill">saved login</span>}
            {infos[e.engine] ? (
              <button className="btn primary" onClick={() => {
                  const inf = infos[e.engine];
                  if (inf) onConnected(e.engine, inf);
                }}>
                Open
              </button>
            ) : (
              <button className="btn primary" disabled={!!busy || !e.running} title={e.running ? "" : "Start the service first"} onClick={() => connect(e.engine)}>
                {busy === e.engine ? "Connecting…" : "Open"}
              </button>
            )}
          </div>
        ))}
        {det && (
          <div className="db-connect-foot">
            <button className="btn ghost" onClick={() => setCreds({ engine: "mysql", note: "" })}>
              Connect to another database…
            </button>
            {!det.can_manage && engines.length > 0 && <span className="muted small">This SSH user has no sudo rights, so a database login is needed.</span>}
          </div>
        )}
      </div>

      {setup && (
        <SetupDialog
          engine={setup}
          onClose={() => setSetup(null)}
          onEnable={() => {
            const e = setup;
            setSetup(null);
            connect(e, { bootstrap: true });
          }}
          onOwn={() => {
            setCreds({ engine: setup, note: "" });
            setSetup(null);
          }}
        />
      )}
      {creds && (
        <CredsDialog
          engine={creds.engine}
          note={creds.note}
          onClose={() => setCreds(null)}
          onSubmit={(f) => connect(f.engine, { host: f.host, port: f.port, user: f.user, password: f.password, remember: f.remember }).then(() => toast("Connecting…"))}
        />
      )}
    </div>
  );
}

// -------------------------------------------------------------------- the app

let tabSeq = 0;

type TableSub = "data" | "structure";
interface TableTab {
  kind: "table";
  key: string;
  title: string;
  db: string;
  schema: string;
  table: string;
  tkind: DbTableKind;
  sub: TableSub;
}
interface QueryTab {
  kind: "query";
  key: string;
  title: string;
  id: string;
  /** saved-query id once the tab is backed by a saved query */
  qid?: string | null;
  db: string;
  schema: string;
  sql: string;
  /** the saved text, to tell whether the tab has unsaved changes */
  base: string;
}
interface ObjectTab {
  kind: "object";
  key: string;
  title: string;
  db: string;
  schema: string;
  objKind: DbObjectKind;
  name: string;
}
interface UsersTab {
  kind: "users";
  key: string;
  title: string;
}
interface ToolsTab {
  kind: "tools";
  key: string;
  title: string;
  initial?: ToolsInitial;
}
type DbTab = TableTab | QueryTab | ObjectTab | UsersTab | ToolsTab;
type WithOptionalKey<T> = T extends DbTab ? Omit<T, "key"> & { key?: string } : never;
type NewTab = WithOptionalKey<DbTab>;
type TabPatch = Partial<Omit<QueryTab, "kind" | "key">> & { sub?: TableSub };
type TableActionKind = "rename" | "truncate" | "drop" | "dropview";

type Dialog =
  | { kind: "allow" }
  | { kind: "closetab"; key: string; title: string }
  | { kind: "delquery"; q: DbSavedQuery }
  | { kind: "newdb" }
  | { kind: "newtable"; db: string; schema: string }
  | { kind: "sql"; stmts: string[]; title: string; danger: boolean; db: string; schema: string; after?: () => void }
  | { kind: "rename"; db: string; schema: string; table: string }
  | { kind: "remove" };

export default function Database({ session, active }: AppViewProps) {
  const toast = useToast();
  const id = session.id;
  const [det, setDet] = useState<DbDetectOut | null>(null);
  const [infos, setInfos] = useState<Infos>({}); // engine -> info of an open database session
  const [engine, setEngine] = useState<DbEngine | null>(null); // the engine being worked on; null shows the connect page
  const [dbs, setDbs] = useState<DbDatabase[]>([]);
  const [rev, setRev] = useState(0);
  const [tabs, setTabs] = useState<DbTab[]>([]);
  const [cur, setCur] = useState<string | null>(null);
  const [dlg, setDlg] = useState<Dialog | null>(null);
  const [error, setError] = useState("");
  const [completion, setCompletion] = useState<Record<string, Record<string, string[]>>>({}); // db -> { table: [] }
  const [schemasOf, setSchemasOf] = useState<Record<string, string[]>>({}); // db -> [schema]
  const loadedTrees = useRef<Record<string, boolean>>({});
  const [side, setSide] = useState<SideTab>("databases"); // sidebar tab
  const [curDb, setCurDb] = useState(""); // the database being browsed
  const [queries, setQueries] = useState<DbSavedQuery[]>([]); // saved queries of this server

  const info = engine ? infos[engine] : null;
  const ctx = useMemo((): DbCtx | null => (info && engine ? { id, engine, key: session.key, user: info.user, managed: info.managed, readonly: info.readonly } : null), [id, engine, info, session.key]);

  const detect = useCallback(async () => {
    try {
      const d = await api.dbDetect(id);
      setDet(d);
      return d;
    } catch (e) {
      setError(errMsg(e));
    }
  }, [id]);

  // Pick up sessions that are already open (the window may have been closed and reopened).
  useEffect(() => {
    if (!active || det) return;
    detect().then(async (d) => {
      for (const e of d?.engines.filter((x) => x.connected) || []) {
        try {
          const inf = await api.dbConnect(id, e.engine, {});
          setInfos((m) => ({ ...m, [e.engine]: inf }));
          setEngine((cur) => cur || e.engine);
        } catch {
          /* it will show on the connect page */
        }
      }
    });
  }, [active, det, detect, id]);

  const loadDbs = useCallback(async () => {
    if (!engine || !infos[engine]) return;
    try {
      setDbs(await api.dbDatabases(id, engine));
      setError("");
    } catch (e) {
      const p = parseErr(e);
      if (p.code === "DB_NOT_CONNECTED") {
        setInfos((m) => ({ ...m, [engine]: undefined }));
        setEngine(null);
      } else setError(p.msg);
    }
  }, [id, engine, infos]);
  useEffect(() => {
    loadDbs();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, rev, !!info]);

  const loadQueries = useCallback(async () => {
    if (!engine || !infos[engine]) return setQueries([]);
    try {
      setQueries(await api.dbQueriesList(id, engine));
    } catch {
      setQueries([]);
    }
  }, [id, engine, infos]);
  useEffect(() => {
    loadQueries();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [engine, !!info]);

  // A database that was dropped elsewhere stops being the current one.
  useEffect(() => {
    if (curDb && dbs.length && !dbs.some((d) => d.name === curDb)) {
      setCurDb("");
      setSide("databases");
    }
  }, [dbs, curDb]);

  const bump = useCallback(() => {
    loadedTrees.current = {};
    setRev((r) => r + 1);
  }, []);

  const onConnected = (e: DbEngine, inf: DbSessionInfo) => {
    setInfos((m) => ({ ...m, [e]: inf }));
    setEngine(e);
    setTabs([]);
    setCur(null);
    setDbs([]);
    setCurDb("");
    setSide("databases");
    detect();
  };

  const disconnect = async () => {
    if (!engine) return;
    await api.dbDisconnect(id, engine).catch(() => {});
    setInfos((m) => ({ ...m, [engine]: undefined }));
    setEngine(null);
    setTabs([]);
    setCur(null);
    detect();
  };

  const setReadonly = async (ro: boolean) => {
    if (!engine) return;
    try {
      await api.dbSetReadonly(id, engine, ro);
      setInfos((m) => {
        const cur = m[engine];
        return cur ? { ...m, [engine]: { ...cur, readonly: ro } } : m;
      });
    } catch (e) {
      toast(errMsg(e), "error");
    }
  };

  // ---- tabs
  const addTab = (t: NewTab) => {
    const key = t.key || `t${++tabSeq}`;
    setTabs((l) => (l.some((x) => x.key === key) ? l : [...l, { ...t, key }]));
    setCur(key);
  };
  const patchTab = useCallback((key: string, patch: TabPatch) => setTabs((l) => l.map((t) => (t.key === key ? { ...t, ...patch } : t))), []);
  const closeTab = (key: string) => {
    setTabs((l) => {
      const n = l.filter((t) => t.key !== key);
      setCur((c) => (c === key ? n[n.length - 1]?.key ?? null : c));
      return n;
    });
  };
  const pg = engine === "postgres";
  const openTable = (db: string, schema: string, table: string, kind: DbTableKind, subName = "data") => {
    const sub: TableSub = subName === "structure" ? "structure" : "data";
    const key = `tbl:${db}/${schema}/${table}`;
    if (tabs.some((t) => t.key === key)) {
      patchTab(key, { sub });
      return setCur(key);
    }
    addTab({ key, kind: "table", title: table, db, schema, table, tkind: kind, sub });
  };
  const openQuery = (db: string | undefined, schema = "", sql = "") => {
    const n = tabs.filter((t) => t.kind === "query").length + 1;
    addTab({ kind: "query", title: `Query ${n}`, id: `q${Date.now()}`, db: db ?? curDb ?? dbs[0]?.name ?? "", schema: schema || (pg ? "public" : ""), sql, base: "" });
  };
  const openSaved = (q: DbSavedQuery) => {
    const open = tabs.find((t) => t.kind === "query" && t.qid === q.id);
    if (open) return setCur(open.key);
    addTab({ key: `sq:${q.id}`, kind: "query", title: q.name, id: `q${Date.now()}`, qid: q.id, db: q.db ?? "", schema: q.schema || (pg ? "public" : ""), sql: q.sql, base: q.sql });
  };
  // A query was saved from its tab: remember it and name the tab after it.
  const querySaved = (tabKey: string, q: DbSavedQuery) => {
    setQueries((l) => [...l.filter((x) => x.id !== q.id), q].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase())));
    patchTab(tabKey, { qid: q.id, title: q.name, base: q.sql });
  };
  const deleteSaved = async (q: DbSavedQuery) => {
    if (!engine) return;
    try {
      await api.dbQueryDelete(id, engine, q.id);
      setQueries((l) => l.filter((x) => x.id !== q.id));
      setTabs((l) => l.map((t) => (t.kind === "query" && t.qid === q.id ? { ...t, qid: null, base: "" } : t))); // an open tab stays, as an unsaved query
      toast(`Deleted “${q.name}”`);
    } catch (e) {
      toast(errMsg(e), "error");
    }
  };
  const isDirty = (t: DbTab) => t.kind === "query" && (t.sql || "") !== (t.base || "") && (!!t.qid || (t.sql || "").trim() !== "");
  const askClose = (key: string) => {
    const t = tabs.find((x) => x.key === key);
    if (t && isDirty(t)) setDlg({ kind: "closetab", key, title: t.title });
    else closeTab(key);
  };
  const pickDb = (name: string) => {
    setCurDb(name);
    setSide("tables");
  };
  const openObject = (db: string, schema: string, objKind: DbObjectKind, name: string) => addTab({ key: `obj:${db}/${schema}/${objKind}/${name}`, kind: "object", title: name, db, schema, objKind, name });

  // Table names for completion in a query tab (loaded once per database).
  const wantCompletion = useCallback(
    async (db: string) => {
      if (!db || loadedTrees.current[db] || !engine) return;
      loadedTrees.current[db] = true;
      try {
        const t = await api.dbTree(id, engine, db);
        const map: Record<string, string[]> = {};
        for (const s of t.schemas) for (const x of s.tables) map[x.name] = [];
        setCompletion((c) => ({ ...c, [db]: map }));
        setSchemasOf((c) => ({ ...c, [db]: t.schemas.map((s) => s.name) }));
      } catch {
        /* completion is optional */
      }
    },
    [id, engine]
  );
  const curTab = tabs.find((t) => t.key === cur);
  const curQueryDb = curTab?.kind === "query" ? curTab.db : undefined;
  useEffect(() => {
    if (curTab?.kind === "query") wantCompletion(curTab.db);
  }, [curTab?.kind, curQueryDb, wantCompletion, rev]);

  // ---- structure actions that start from the tree
  const build = async (kind: DbBuildKind, args: DbBuildArgs, title: string, danger: boolean, after?: () => void) => {
    if (!engine) return;
    try {
      setDlg({ kind: "sql", stmts: await api.dbBuild(engine, kind, args), title, danger, db: typeof args.db === "string" ? args.db : "", schema: typeof args.schema === "string" ? args.schema : "", after });
    } catch (e) {
      toast(errMsg(e), "error");
    }
  };
  const forgetTabs = (pred: (t: DbTab) => boolean) => setTabs((l) => (setCur((c) => (l.find((t) => t.key === c && pred(t)) ? null : c)), l.filter((t) => !pred(t))));
  const tableAction = (kind: TableActionKind, db: string, schema: string, table: string) => {
    const gone = () => (forgetTabs((t) => t.kind === "table" && t.db === db && t.schema === schema && t.table === table), bump());
    if (kind === "rename") setDlg({ kind: "rename", db, schema, table });
    else if (kind === "truncate") build("truncate_table", { db, schema, table }, `Empty ${table}`, true, bump);
    else if (kind === "drop") build("drop_table", { db, schema, table }, `Drop table ${table}`, true, gone);
    else if (kind === "dropview") build("drop_view", { db, schema, table }, `Drop view ${table}`, true, gone);
  };

  if (!active && !det) return null;

  // ---- connect page
  if (!engine || !info || !ctx) return <Connect session={session} det={det} infos={infos} onConnected={onConnected} onRefresh={detect} />;

  const connectedEngines = (Object.keys(infos) as DbEngine[]).filter((k) => infos[k]);
  const isUsers = (t: DbTab) => t.kind === "users";

  return (
    <div className="db">
      <div className="db-bar">
        <UiIcon name="db" size={16} />
        {connectedEngines.length > 1 ? (
          <div className="seg">
            {connectedEngines.map((k) => (
              <button key={k} className={k === engine ? "on" : ""} onClick={() => (setEngine(k), setTabs([]), setCur(null))}>
                {k === "postgres" ? "PostgreSQL" : "MySQL"}
              </button>
            ))}
          </div>
        ) : (
          <b>{NAMES[engine]}</b>
        )}
        <span className="muted small db-ver" title={info.version}>
          {info.version.split("-")[0]} · {info.user}
          {info.managed ? " (automatic)" : ""}
        </span>
        <span className="grow" />
        <label className={`db-ro ${info.readonly ? "on" : ""}`} title={info.readonly ? "Nothing can be changed. Turn off to allow changes." : "Changes are allowed"}>
          <span>{info.readonly ? "Read-only" : "Changes allowed"}</span>
          <button className={`switch ${info.readonly ? "on" : ""}`} onClick={() => (info.readonly ? setDlg({ kind: "allow" }) : setReadonly(true))} aria-label="Read-only mode">
            <i />
          </button>
        </label>
        <button className="btn sm" onClick={() => openQuery(curDb || dbs[0]?.name, "", "")}>
          <UiIcon name="plus" size={12} /> Query
        </button>
        <button className="btn sm" onClick={() => addTab({ key: "users", kind: "users", title: pg ? "Roles" : "Users & privileges" })}>
          Users
        </button>
        <button className="btn sm" onClick={() => addTab({ key: "tools", kind: "tools", title: "Server tools" })}>
          Tools
        </button>
        <button className="btn sm" onClick={bump} title="Reload databases">
          <UiIcon name="refresh" size={14} />
        </button>
        <MenuButton
          items={[
            { label: "New database…", run: () => setDlg({ kind: "newdb" }), disabled: info.readonly },
            { sep: true },
            { label: "Connect to another database…", run: () => setEngine(null) },
            { label: "Close this connection", run: disconnect },
            ...(info.managed ? [{ sep: true as const }, { label: "Remove the automatic account…", run: () => setDlg({ kind: "remove" }), danger: true }] : []),
            ...(det?.engines.find((e) => e.engine === engine)?.saved ? [{ label: "Forget the saved login", run: () => api.dbForgetSaved(id, engine).then(() => (toast("Saved login removed"), detect())) }] : []),
          ]}
        />
      </div>
      {error && <div className="error-box pre" style={{ margin: 10 }}>{error}</div>}

      <div className="db-body">
        <Sidebar
          ctx={ctx}
          dbs={dbs}
          rev={rev}
          side={side}
          setSide={setSide}
          curDb={curDb}
          onPickDb={pickDb}
          onOpenTable={openTable}
          onOpenQuery={openQuery}
          onNewDb={() => setDlg({ kind: "newdb" })}
          onNewTable={(db, schema) => setDlg({ kind: "newtable", db, schema })}
          onDropDb={(name) => build("drop_database", { name }, `Drop database ${name}`, true, () => (forgetTabs((t) => "db" in t && t.db === name), bump()))}
          onObject={openObject}
          onTableAction={tableAction}
          onBackup={(db) => addTab({ key: "tools", kind: "tools", title: "Server tools", initial: { tab: "backups", mode: "backup", db } })}
          onRestore={(db) => addTab({ key: "tools", kind: "tools", title: "Server tools", initial: { tab: "backups", mode: "restore", db } })}
          queries={queries}
          activeQuery={curTab?.kind === "query" ? curTab.qid ?? undefined : undefined}
          onOpenSaved={openSaved}
          onDeleteSaved={(q) => setDlg({ kind: "delquery", q })}
        />
        <div className="db-main">
          <div className="db-tabs">
            {tabs.map((t) => (
              <div key={t.key} className={`db-tab ${t.key === cur ? "on" : ""}`} onClick={() => setCur(t.key)} onAuxClick={(e) => e.button === 1 && askClose(t.key)}>
                <UiIcon name={t.kind === "query" ? "terminal" : t.kind === "users" ? "users" : t.kind === "tools" ? "config" : "doc"} size={13} />
                <span title={"db" in t && t.db ? `${t.db}${t.schema ? "." + t.schema : ""}` : ""}>{t.title}</span>
                {isDirty(t) && <i className="db-dirty" title="Not saved" />}
                <button
                  className="icon-btn"
                  onClick={(e) => {
                    e.stopPropagation();
                    askClose(t.key);
                  }}
                >
                  <UiIcon name="close" size={10} />
                </button>
              </div>
            ))}
          </div>
          <div className="db-content">
            {!tabs.length && (
              <div className="empty-state db-welcome">
                <h3>Pick a table, or write a query</h3>
                <p>Choose a database on the left, then a table to see its rows and structure. Saved queries are under the Queries tab. Everything is read-only until you turn changes on.</p>
                <button className="btn primary" onClick={() => openQuery(curDb || dbs[0]?.name, "", "")}>
                  New query
                </button>
              </div>
            )}
            {tabs.map((t) => (
              <div key={t.key} className="db-page" hidden={t.key !== cur}>
                {t.kind === "table" && <TableView ctx={ctx} db={t.db} schema={t.schema} table={t.table} kind={t.tkind} startTab={t.sub} onChanged={bump} />}
                {t.kind === "query" && (
                  <SqlEditor
                    ctx={ctx}
                    tab={t}
                    onTab={(p) => patchTab(t.key, p)}
                    dbs={dbs}
                    schemas={schemasOf[t.db]}
                    completion={completion[t.db]}
                    onSchemaChanged={bump}
                    onSaved={(q) => querySaved(t.key, q)}
                    onAllowChanges={() => setDlg({ kind: "allow" })}
                  />
                )}
                {isUsers(t) && <UsersPanel ctx={ctx} dbs={dbs} />}
                {t.kind === "tools" && <ToolsPanel ctx={ctx} dbs={dbs} initial={t.initial} />}
                {t.kind === "object" && <ObjectSource ctx={ctx} t={t} />}
              </div>
            ))}
          </div>
        </div>
      </div>

      {dlg?.kind === "allow" && (
        <Confirm
          title="Allow changes?"
          text="With changes allowed, queries and edits can modify or delete data on this server. Every change is recorded in the Activity log. You can turn read-only mode back on at any time."
          action="Allow changes"
          danger
          onYes={() => setReadonly(false)}
          onClose={() => setDlg(null)}
        />
      )}
      {dlg?.kind === "closetab" && (
        <Confirm title="Close without saving?" text={`“${dlg.title}” has changes that are not saved.`} action="Close anyway" danger onYes={() => closeTab(dlg.key)} onClose={() => setDlg(null)} />
      )}
      {dlg?.kind === "delquery" && (
        <Confirm title="Delete this saved query?" text={`“${dlg.q.name}” will be removed from this computer. This cannot be undone.`} action="Delete" danger onYes={() => deleteSaved(dlg.q)} onClose={() => setDlg(null)} />
      )}
      {dlg?.kind === "newdb" && <CreateDatabase ctx={ctx} onDone={bump} onClose={() => setDlg(null)} />}
      {dlg?.kind === "newtable" && <CreateTable ctx={ctx} db={dlg.db} schema={dlg.schema} onDone={bump} onClose={() => setDlg(null)} />}
      {dlg?.kind === "sql" && <SqlPreview ctx={ctx} title={dlg.title} statements={dlg.stmts} db={pg ? dlg.db : ""} schema={dlg.schema} danger={dlg.danger} onDone={dlg.after || bump} onClose={() => setDlg(null)} />}
      {dlg?.kind === "rename" && (
        <Prompt
          title={`Rename ${dlg.table}`}
          label="New name"
          initial={dlg.table}
          action="Preview SQL"
          onSubmit={(to) => build("rename_table", { db: dlg.db, schema: dlg.schema, table: dlg.table, to }, `Rename ${dlg.table} to ${to}`, false, () => (forgetTabs((t) => t.kind === "table" && t.db === dlg.db && t.table === dlg.table), bump()))}
          onClose={() => setDlg(null)}
        />
      )}
      {dlg?.kind === "remove" && (
        <Confirm
          title="Remove the automatic account?"
          text="This drops the edgepane_admin account from the server and closes this connection. Opening the database again will offer to set it up once more."
          action="Remove account"
          danger
          onYes={async () => {
            try {
              await api.dbRemoveAccess(id, engine);
              localStorage.removeItem(autoKey(session, engine));
              setInfos((m) => ({ ...m, [engine]: undefined }));
              setEngine(null);
              setTabs([]);
              detect();
              toast("Account removed");
            } catch (e) {
              toast(errMsg(e), "error");
            }
          }}
          onClose={() => setDlg(null)}
        />
      )}
    </div>
  );
}

function ObjectSource({ ctx, t }: { ctx: DbCtx; t: ObjectTab }) {
  const [text, setText] = useState("Loading…");
  useEffect(() => {
    api
      .dbObjectSource(ctx.id, ctx.engine, t.db, t.schema, t.objKind, t.name)
      .then((s) => setText(s || "No definition available"))
      .catch((e) => setText(errMsg(e)));
  }, [ctx.id, ctx.engine, t.db, t.schema, t.objKind, t.name]);
  return (
    <div className="db-struct">
      <div className="db-struct-bar">
        <b>{t.name}</b>
        <span className="pill">{t.objKind.toLowerCase()}</span>
        <span className="grow" />
        <button className="btn sm" onClick={() => navigator.clipboard?.writeText(text)}>
          Copy SQL
        </button>
      </div>
      <pre className="db-ddl">{text}</pre>
    </div>
  );
}
