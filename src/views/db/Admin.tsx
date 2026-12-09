import { useCallback, useEffect, useMemo, useState } from "react";
import type { DbDatabase, DbMyUser, DbPgUser, DbProcess, DbUser, DbVariables } from "../../types/db.ts";
import { api, open, save } from "../../api.ts";
import Modal from "../../components/Modal.tsx";
import { useToast } from "../../components/Toast.tsx";
import { PRIVILEGES, fmtNum } from "../../lib/dbutil.ts";
import { Confirm, SqlPreview, errMsg } from "./ui.tsx";
import type { DbCtx } from "./ui.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { ReplicationPane } from "./Replication.tsx";

// ------------------------------------------------------------------ users

const randomPassword = () => {
  const a = "abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
  const b = crypto.getRandomValues(new Uint32Array(20));
  return Array.from(b, (n) => a[n % a.length]).join("");
};

const isPgUser = (u: DbUser): u is DbPgUser => "superuser" in u;
const isMyUser = (u: DbUser): u is DbMyUser => "plugin" in u;
/** MySQL accounts are user@host; PostgreSQL roles have no host. */
const hostOf = (u: DbUser): string | undefined => ("host" in u ? u.host : undefined);

interface PasswordFieldProps {
  value: string;
  onChange: (v: string) => void;
}

function PasswordField({ value, onChange }: PasswordFieldProps) {
  return (
    <div className="db-pass">
      <input className="mono" type="text" value={value} onChange={(e) => onChange(e.target.value)} autoComplete="off" />
      <button className="btn sm" type="button" onClick={() => onChange(randomPassword())}>
        Generate
      </button>
    </div>
  );
}

type NewUserForm = { user: string; host: string; password: string; superuser: boolean; createdb: boolean; createrole: boolean };

interface NewUserProps {
  ctx: DbCtx;
  onClose: () => void;
  onDone: () => void;
}

function NewUser({ ctx, onClose, onDone }: NewUserProps) {
  const pg = ctx.engine === "postgres";
  const [f, setF] = useState<NewUserForm>({ user: "", host: "%", password: randomPassword(), superuser: false, createdb: false, createrole: false });
  const [stmts, setStmts] = useState<string[] | null>(null);
  const [err, setErr] = useState("");
  const set = <K extends keyof NewUserForm>(k: K, v: NewUserForm[K]) => setF((p) => ({ ...p, [k]: v }));
  const next = async () => {
    try {
      setStmts(await api.dbBuild(ctx.engine, "create_user", f));
    } catch (e) {
      setErr(errMsg(e));
    }
  };
  if (stmts) return <SqlPreview ctx={ctx} title={`Create ${pg ? "role" : "user"} ${f.user}`} statements={stmts} onDone={onDone} onClose={onClose} />;
  return (
    <Modal
      title={pg ? "New role" : "New user"}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!f.user.trim()} onClick={next}>
            Preview SQL
          </button>
        </>
      }
    >
      {err && <div className="error-box">{err}</div>}
      <div className="form-grid">
        <label className="field">
          <span>Name</span>
          <input autoFocus className="mono" value={f.user} onChange={(e) => set("user", e.target.value)} />
        </label>
        {!pg && (
          <label className="field">
            <span>Allowed from (host)</span>
            <input className="mono" value={f.host} onChange={(e) => set("host", e.target.value)} />
            <em>% means any host · localhost · 10.0.0.%</em>
          </label>
        )}
        <div className="field span2">
          <span>Password</span>
          <PasswordField value={f.password} onChange={(v) => set("password", v)} />
          <em>Copy it now: it is not shown again.</em>
        </div>
        {pg && (
          <div className="field span2 db-checks">
            <label>
              <input type="checkbox" checked={f.createdb} onChange={(e) => set("createdb", e.target.checked)} /> May create databases
            </label>
            <label>
              <input type="checkbox" checked={f.createrole} onChange={(e) => set("createrole", e.target.checked)} /> May create roles
            </label>
            <label>
              <input type="checkbox" checked={f.superuser} onChange={(e) => set("superuser", e.target.checked)} /> Superuser (full access)
            </label>
          </div>
        )}
      </div>
    </Modal>
  );
}

interface SetPasswordProps {
  ctx: DbCtx;
  user: DbUser;
  onClose: () => void;
}

function SetPassword({ ctx, user, onClose }: SetPasswordProps) {
  const [pw, setPw] = useState(randomPassword());
  const [stmts, setStmts] = useState<string[] | null>(null);
  const [err, setErr] = useState("");
  const next = async () => {
    try {
      setStmts(await api.dbBuild(ctx.engine, "set_password", { user: user.user, host: hostOf(user), password: pw }));
    } catch (e) {
      setErr(errMsg(e));
    }
  };
  if (stmts) return <SqlPreview ctx={ctx} title={`New password for ${user.user}`} statements={stmts} onClose={onClose} />;
  return (
    <Modal
      title={`Change password · ${user.user}`}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!pw} onClick={next}>
            Preview SQL
          </button>
        </>
      }
    >
      {err && <div className="error-box">{err}</div>}
      <div className="field">
        <span>New password</span>
        <PasswordField value={pw} onChange={setPw} />
      </div>
    </Modal>
  );
}

type GrantLevel = "global" | "database" | "schema" | "all_tables" | "table";

interface GrantDialogProps {
  ctx: DbCtx;
  user: DbUser;
  revoke: boolean;
  dbs: DbDatabase[];
  onClose: () => void;
  onDone: () => void;
}

function GrantDialog({ ctx, user, revoke, dbs, onClose, onDone }: GrantDialogProps) {
  const pg = ctx.engine === "postgres";
  const levels: [GrantLevel, string][] = pg ? [["database", "A database"], ["schema", "A schema"], ["all_tables", "All tables in a schema"], ["table", "One table"]] : [["global", "Everything on the server"], ["database", "A database"], ["table", "One table"]];
  const [level, setLevel] = useState<GrantLevel>(levels[0][0]);
  const [target, setTarget] = useState({ db: dbs[0]?.name || "", schema: "public", table: "" });
  const [privs, setPrivs] = useState<string[]>([]);
  const [opt, setOpt] = useState(false);
  const [stmts, setStmts] = useState<string[] | null>(null);
  const [err, setErr] = useState("");
  const list = pg ? PRIVILEGES.postgres[level as keyof typeof PRIVILEGES.postgres] : PRIVILEGES.mysql.global;
  useEffect(() => setPrivs([]), [level]);
  const next = async () => {
    try {
      setStmts(await api.dbBuild(ctx.engine, revoke ? "revoke" : "grant", { user: user.user, host: hostOf(user), privileges: privs, target: { level, ...target }, grant_option: opt }));
    } catch (e) {
      setErr(errMsg(e));
    }
  };
  if (stmts) return <SqlPreview ctx={ctx} title={`${revoke ? "Revoke from" : "Grant to"} ${user.user}`} statements={stmts} danger={revoke} onDone={onDone} onClose={onClose} />;
  const needDb = level !== "global";
  const needSchema = pg && level !== "database";
  const needTable = level === "table";
  return (
    <Modal
      title={`${revoke ? "Revoke privileges from" : "Grant privileges to"} ${user.user}${hostOf(user) ? "@" + hostOf(user) : ""}`}
      wide
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!privs.length || (needTable && !target.table.trim())} onClick={next}>
            Preview SQL
          </button>
        </>
      }
    >
      {err && <div className="error-box">{err}</div>}
      <div className="form-grid">
        <label className="field">
          <span>Applies to</span>
          <select value={level} onChange={(e) => setLevel(e.target.value as GrantLevel)}>
            {levels.map(([v, l]) => (
              <option key={v} value={v}>
                {l}
              </option>
            ))}
          </select>
        </label>
        {needDb && (
          <label className="field">
            <span>Database</span>
            <select value={target.db} onChange={(e) => setTarget({ ...target, db: e.target.value })}>
              {dbs.map((d) => (
                <option key={d.name}>{d.name}</option>
              ))}
            </select>
          </label>
        )}
        {needSchema && (
          <label className="field">
            <span>Schema</span>
            <input className="mono" value={target.schema} onChange={(e) => setTarget({ ...target, schema: e.target.value })} />
          </label>
        )}
        {needTable && (
          <label className="field">
            <span>Table</span>
            <input className="mono" value={target.table} onChange={(e) => setTarget({ ...target, table: e.target.value })} />
          </label>
        )}
      </div>
      <div className="field" style={{ marginTop: 14 }}>
        <span>Privileges</span>
        <div className="db-pick">
          {list.map((p) => (
            <label key={p} className={privs.includes(p) ? "on" : ""}>
              <input type="checkbox" checked={privs.includes(p)} onChange={(e) => setPrivs((l) => (e.target.checked ? [...l, p] : l.filter((x) => x !== p)))} />
              <span>{p.toLowerCase()}</span>
            </label>
          ))}
        </div>
      </div>
      {!revoke && !pg && (
        <label className="db-checks" style={{ marginTop: 12 }}>
          <input type="checkbox" checked={opt} onChange={(e) => setOpt(e.target.checked)} /> Allow this user to pass these privileges on
        </label>
      )}
    </Modal>
  );
}

export interface UsersPanelProps {
  ctx: DbCtx;
  dbs: DbDatabase[];
}

type UserDialog = { kind: "new" | "password" | "grant" | "revoke" | "drop" };

export function UsersPanel({ ctx, dbs }: UsersPanelProps) {
  const toast = useToast();
  const pg = ctx.engine === "postgres";
  const [users, setUsers] = useState<DbUser[]>([]);
  const [sel, setSel] = useState<DbUser | null>(null);
  const [grants, setGrants] = useState<string[]>([]);
  const [error, setError] = useState("");
  const [dlg, setDlg] = useState<UserDialog | null>(null);
  const [q, setQ] = useState("");

  const load = useCallback(async () => {
    try {
      const l = await api.dbUsers(ctx.id, ctx.engine);
      setUsers(l);
      setError("");
      setSel((s) => (s && l.find((u) => u.user === s.user && hostOf(u) === hostOf(s))) || l[0] || null);
    } catch (e) {
      setError(errMsg(e));
    }
  }, [ctx.id, ctx.engine]);
  useEffect(() => {
    load();
  }, [load]);

  const loadGrants = useCallback(async () => {
    if (!sel) return setGrants([]);
    try {
      setGrants(await api.dbGrants(ctx.id, ctx.engine, sel.user, hostOf(sel) || ""));
    } catch (e) {
      setGrants([`Could not read privileges: ${errMsg(e)}`]);
    }
  }, [ctx.id, ctx.engine, sel]);
  useEffect(() => {
    loadGrants();
  }, [loadGrants]);

  const shown = useMemo(() => users.filter((u) => `${u.user}@${hostOf(u) || ""}`.toLowerCase().includes(q.toLowerCase())), [users, q]);
  const label = (u: DbUser) => (pg ? u.user : `${u.user}@${hostOf(u)}`);
  const ro = ctx.readonly;
  const own = !!sel && sel.user === ctx.user;

  return (
    <div className="db-users">
      <div className="db-users-side">
        <div className="db-tree-head">
          <input placeholder="Find a user…" value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
        <div className="db-tree-body">
          {shown.map((u) => (
            <div key={label(u)} className={`tr-row leaf ${sel && label(sel) === label(u) ? "on" : ""}`} onClick={() => setSel(u)}>
              <span className="grow mono">{label(u)}</span>
              {pg && isPgUser(u) && u.superuser && <em>super</em>}
              {pg && isPgUser(u) && !u.login && <em>no login</em>}
            </div>
          ))}
        </div>
        <div className="db-users-add">
          <button className="btn sm full" disabled={ro} title={ro ? "Read-only mode is on" : ""} onClick={() => setDlg({ kind: "new" })}>
            <UiIcon name="plus" size={12} /> New {pg ? "role" : "user"}
          </button>
        </div>
      </div>
      <div className="db-users-main">
        {error && <div className="error-box pre">{error}</div>}
        {sel && (
          <>
            <div className="db-users-head">
              <h3 className="mono">{label(sel)}</h3>
              {own && <span className="pill warn">used by this app</span>}
              <span className="grow" />
              <button className="btn sm" disabled={ro} onClick={() => setDlg({ kind: "password" })}>
                Change password…
              </button>
              <button className="btn sm" disabled={ro} onClick={() => setDlg({ kind: "grant" })}>
                Grant…
              </button>
              <button className="btn sm" disabled={ro} onClick={() => setDlg({ kind: "revoke" })}>
                Revoke…
              </button>
              <button className="btn sm danger" disabled={ro} onClick={() => setDlg({ kind: "drop" })}>
                Drop…
              </button>
            </div>
            {pg && isPgUser(sel) && (
              <div className="db-flags">
                {(
                  [["superuser", "Superuser"], ["createdb", "Create databases"], ["createrole", "Create roles"], ["login", "Can sign in"]] as const
                ).map(([k, l]) => (
                  <span key={k} className={`pill ${sel[k] ? "ok" : ""}`}>
                    {l}: {sel[k] ? "yes" : "no"}
                  </span>
                ))}
                {sel.connLimit >= 0 && <span className="pill">Connection limit: {fmtNum(sel.connLimit)}</span>}
                {sel.validUntil && <span className="pill">Valid until {sel.validUntil}</span>}
              </div>
            )}
            {!pg && isMyUser(sel) && <div className="db-flags"><span className="pill">Sign-in method: {sel.plugin || "default"}</span></div>}
            <h4>Privileges</h4>
            <pre className="db-ddl">{grants.length ? grants.join("\n") : "No privileges"}</pre>
          </>
        )}
        {!sel && !error && <div className="empty-state">No users found.</div>}
      </div>

      {dlg?.kind === "new" && <NewUser ctx={ctx} onDone={load} onClose={() => setDlg(null)} />}
      {dlg?.kind === "password" && sel && <SetPassword ctx={ctx} user={sel} onClose={() => setDlg(null)} />}
      {(dlg?.kind === "grant" || dlg?.kind === "revoke") && sel && <GrantDialog ctx={ctx} user={sel} revoke={dlg.kind === "revoke"} dbs={dbs} onDone={loadGrants} onClose={() => setDlg(null)} />}
      {dlg?.kind === "drop" && sel && (
        <DropUser
          ctx={ctx}
          user={sel}
          own={own}
          onDone={() => {
            toast(`Dropped ${label(sel)}`);
            load();
          }}
          onClose={() => setDlg(null)}
        />
      )}
    </div>
  );
}

interface DropUserProps {
  ctx: DbCtx;
  user: DbUser;
  own: boolean;
  onDone: () => void;
  onClose: () => void;
}

function DropUser({ ctx, user, own, onDone, onClose }: DropUserProps) {
  const [stmts, setStmts] = useState<string[] | null>(null);
  useEffect(() => {
    api.dbBuild(ctx.engine, "drop_user", { user: user.user, host: hostOf(user) }).then(setStmts).catch(() => onClose());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  if (!stmts) return null;
  return (
    <SqlPreview
      ctx={ctx}
      title={own ? `Drop ${user.user} (the account this app uses)` : `Drop ${user.user}`}
      note={own ? "This is the account this window is signed in with. Dropping it ends this database session; the app can create it again next time." : ""}
      statements={stmts}
      danger
      onDone={onDone}
      onClose={onClose}
    />
  );
}

// ------------------------------------------------------------------ tools

interface ToolPaneProps {
  ctx: DbCtx;
}

function Processes({ ctx }: ToolPaneProps) {
  const toast = useToast();
  const [rows, setRows] = useState<DbProcess[]>([]);
  const [error, setError] = useState("");
  const [auto, setAuto] = useState(true);
  const [kill, setKill] = useState<DbProcess | null>(null);
  const load = useCallback(async () => {
    try {
      setRows(await api.dbProcesses(ctx.id, ctx.engine));
      setError("");
    } catch (e) {
      setError(errMsg(e));
    }
  }, [ctx.id, ctx.engine]);
  useEffect(() => {
    load();
    if (!auto) return;
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  }, [load, auto]);
  return (
    <div className="db-pane">
      <div className="toolbar">
        <button className="btn sm" onClick={load}>
          <UiIcon name="refresh" size={13} /> Refresh
        </button>
        <label className="db-inline">
          <input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} /> Every 5 seconds
        </label>
        <span className="muted small">{rows.length} connection{rows.length === 1 ? "" : "s"}</span>
      </div>
      {error && <div className="error-box pre">{error}</div>}
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>Id</th>
              <th>User</th>
              <th>From</th>
              <th>Database</th>
              <th>State</th>
              <th>Seconds</th>
              <th>Statement</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.id}>
                <td className="mono">{r.id}</td>
                <td>{r.user}</td>
                <td className="small">{r.host}</td>
                <td>{r.db}</td>
                <td className="small">{r.state}</td>
                <td>{fmtNum(r.secs)}</td>
                <td className="mono small db-stmt" title={r.info}>{r.info}</td>
                <td className="actions">
                  <button className="btn sm danger" onClick={() => setKill(r)}>
                    End
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {kill && (
        <Confirm
          title={`End connection ${kill.id}?`}
          text={`${kill.user || "This connection"}${kill.info ? " is running: " + kill.info.slice(0, 120) : ""}. Ending it stops its work and rolls back any open transaction.`}
          action="End connection"
          danger
          onYes={async () => {
            try {
              await api.dbKill(ctx.id, ctx.engine, kill.id);
              toast("Connection ended");
              load();
            } catch (e) {
              toast(errMsg(e), "error");
            }
          }}
          onClose={() => setKill(null)}
        />
      )}
    </div>
  );
}

function Variables({ ctx }: ToolPaneProps) {
  const [data, setData] = useState<DbVariables | null>(null);
  const [error, setError] = useState("");
  const [which, setWhich] = useState<keyof DbVariables>("variables");
  const [q, setQ] = useState("");
  useEffect(() => {
    api.dbVariables(ctx.id, ctx.engine).then(setData).catch((e) => setError(errMsg(e)));
  }, [ctx.id, ctx.engine]);
  const set = data?.[which];
  const rows = useMemo(() => (set ? set.rows.filter((r) => r.some((c) => c && String(c).toLowerCase().includes(q.toLowerCase()))) : []), [set, q]);
  return (
    <div className="db-pane">
      <div className="toolbar">
        <div className="seg">
          <button className={which === "variables" ? "on" : ""} onClick={() => setWhich("variables")}>
            {ctx.engine === "postgres" ? "settings" : "variables"}
          </button>
          <button className={which === "status" ? "on" : ""} onClick={() => setWhich("status")}>
            {ctx.engine === "postgres" ? "activity" : "status"}
          </button>
        </div>
        <input className="search" placeholder="Search…" value={q} onChange={(e) => setQ(e.target.value)} />
        <span className="muted small">{rows.length} shown</span>
      </div>
      {error && <div className="error-box pre">{error}</div>}
      {!data && !error && <div className="empty-state">Reading…</div>}
      {set && (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                {set.columns.map((c) => (
                  <th key={c.name}>{c.name}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r, i) => (
                <tr key={i}>
                  {r.map((c, j) => (
                    <td key={j} className="mono small">
                      {c}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

interface BackupsProps {
  ctx: DbCtx;
  dbs: DbDatabase[];
  initialDb?: string;
  mode?: string;
}

function Backups({ ctx, dbs, initialDb = "", mode = "" }: BackupsProps) {
  const toast = useToast();
  const [db, setDb] = useState(mode === "backup" ? initialDb : "");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [target, setTarget] = useState(mode === "restore" ? initialDb : "");
  const stamp = new Date().toISOString().slice(0, 10);

  const backup = async () => {
    const path = await save({ defaultPath: `${db || "all-databases"}-${stamp}.sql`, filters: [{ name: "SQL dump", extensions: ["sql"] }] });
    if (!path) return;
    setBusy("backup");
    setError("");
    try {
      await api.dbBackup(ctx.id, ctx.engine, db, path);
      toast("Backup saved");
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy("");
    }
  };

  const restore = async () => {
    const path = await open({ multiple: false, filters: [{ name: "SQL dump", extensions: ["sql", "gz"] }] });
    if (!path) return;
    setBusy("restore");
    setError("");
    try {
      await api.dbRestore(ctx.id, ctx.engine, target, path);
      toast("Restore finished");
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy("");
    }
  };

  const [confirm, setConfirm] = useState(false);
  return (
    <div className="db-pane db-backups">
      <p className="muted">Backups run on the server as an administrator (through its local socket), so they work with every database on it. The file is saved on this computer.</p>
      {error && <div className="error-box pre">{error}</div>}
      <div className="db-card">
        <h4>Back up</h4>
        <div className="toolbar">
          <select value={db} onChange={(e) => setDb(e.target.value)}>
            <option value="">All databases</option>
            {dbs.map((d) => (
              <option key={d.name}>{d.name}</option>
            ))}
          </select>
          <button className="btn primary" disabled={!!busy} onClick={backup}>
            {busy === "backup" ? "Backing up…" : "Back up to a file…"}
          </button>
        </div>
      </div>
      <div className="db-card">
        <h4>Restore</h4>
        <p className="muted small">Runs the SQL in a .sql or .sql.gz file. Leave the database empty when the file creates its own databases (dumps made with “all databases” do).</p>
        <div className="toolbar">
          <select value={target} onChange={(e) => setTarget(e.target.value)}>
            <option value="">(the file decides)</option>
            {dbs.map((d) => (
              <option key={d.name}>{d.name}</option>
            ))}
          </select>
          <button className="btn danger" disabled={!!busy || ctx.readonly} title={ctx.readonly ? "Read-only mode is on" : ""} onClick={() => setConfirm(true)}>
            {busy === "restore" ? "Restoring…" : "Restore from a file…"}
          </button>
        </div>
      </div>
      {confirm && <Confirm title="Restore from a file?" text={`The statements in the file run as an administrator${target ? ` against ${target}` : ""} and can overwrite existing data.`} action="Choose file…" danger onYes={restore} onClose={() => setConfirm(false)} />}
    </div>
  );
}

type ToolsTab = "processes" | "variables" | "replication" | "backups";

/** What a Tools tab was opened with (e.g. straight to Back up for one database). */
export interface ToolsInitial {
  tab?: ToolsTab;
  db?: string;
  mode?: string;
}

export interface ToolsPanelProps {
  ctx: DbCtx;
  dbs: DbDatabase[];
  initial?: ToolsInitial;
}

export function ToolsPanel({ ctx, dbs, initial = {} }: ToolsPanelProps) {
  const [t, setT] = useState<ToolsTab>(initial.tab || "processes");
  const tabs: [ToolsTab, string][] = [["processes", "connections"], ["variables", ctx.engine === "postgres" ? "settings" : "variables"], ["replication", "replication"], ["backups", "backup & restore"]];
  return (
    <div className="db-tools">
      <div className="db-sub">
        <div className="seg">
          {tabs.map(([k, l]) => (
            <button key={k} className={t === k ? "on" : ""} onClick={() => setT(k)}>
              {l}
            </button>
          ))}
        </div>
      </div>
      {t === "processes" && <Processes ctx={ctx} />}
      {t === "variables" && <Variables ctx={ctx} />}
      {t === "replication" && <ReplicationPane ctx={ctx} />}
      {t === "backups" && <Backups ctx={ctx} dbs={dbs} initialDb={initial.db} mode={initial.mode} />}
    </div>
  );
}
