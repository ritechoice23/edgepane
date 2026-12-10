import { useState } from "react";
import { api } from "../../api.ts";
import Modal from "../../components/Modal.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { useToast } from "../../components/Toast.tsx";
import { parseErr } from "../../lib/dbutil.ts";
import type { Session } from "../../types/core.ts";
import type { DbConnectOpts, DbDetectOut, DbEngine, DbSessionInfo } from "../../types/db.ts";

export const NAMES: Record<DbEngine, string> = { mysql: "MySQL / MariaDB", postgres: "PostgreSQL" };
export const autoKey = (session: Session, engine: DbEngine) => `edgepane.db.auto.${session.key}.${engine}`;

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

export type Infos = Partial<Record<DbEngine, DbSessionInfo>>;

interface ConnectProps {
  session: Session;
  det: DbDetectOut | null;
  infos: Infos;
  onConnected: (engine: DbEngine, info: DbSessionInfo) => void;
  onRefresh: () => void;
}

export function Connect({ session, det, infos, onConnected, onRefresh }: ConnectProps) {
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
