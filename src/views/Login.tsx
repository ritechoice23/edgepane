import { machine, walls } from "../lib/machine.ts";
import { useEffect, useState } from "react";
import type { ChangeEvent } from "react";
import type { ConnectedReq } from "../App.tsx";
import { api, errText, open, uid } from "../api.ts";
import { AccentPicker } from "../components/AccentPicker.tsx";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { useVault } from "../components/Vault.tsx";
import { resolveAccent } from "../lib/accent.ts";
import { jumpMessage, parseJumpError } from "../lib/jump.ts";
import { getMeta, osBrand } from "../lib/servermeta.ts";
import type { ConnectReq, Connected, Profile, ProfileAuth } from "../types/core.ts";

/** The editable fields of a server; the port stays text while it is being typed. */
export interface ServerForm {
  id: string;
  name: string;
  host: string;
  port: number | string;
  user: string;
  auth: ProfileAuth;
  keyPath: string;
  /** id of the saved server to connect through ("" = connect directly) */
  jump: string;
  /** the colour picked for this server ("" = automatic) */
  accent: string;
}

export interface LoginProps {
  initial?: Profile;
  editing?: boolean;
  startup?: boolean;
  initialError?: string;
  /** host key fingerprint the person is being asked to trust */
  initialTrust?: string | null;
  /** set when that fingerprint belongs to a jump host rather than the server itself */
  initialTrustJump?: { host: string; port: number } | null;
  onConnected: (c: Connected, req: ConnectedReq, profile: Profile) => void;
  onBack: () => void;
}

export const blankServer = (): ServerForm => ({ id: uid(), name: "", host: "", port: 22, user: "root", auth: "password", keyPath: "", jump: "", accent: "" });

/** Sign in to a server (saved or new) on a page of its own. */
export default function Login({ startup, editing, initial, initialError, initialTrust, initialTrustJump, onConnected, onBack }: LoginProps) {
  const toast = useToast();
  const vault = useVault();
  const saved = !!(initial && initial.host);
  const [form, setForm] = useState<ServerForm>(initial ? { ...initial, keyPath: initial.keyPath || "", jump: initial.jump || "", accent: initial.accent || "" } : blankServer());
  const [secret, setSecret] = useState(""); // password or key passphrase
  const [sudoPw, setSudoPw] = useState("");
  const [save, setSave] = useState(true); // remember the server
  const [saveLogin, setSaveLogin] = useState(false); // opt-in: keeping the password / key in the encrypted vault
  const [edit, setEdit] = useState(!saved || !!editing);
  const [reveal, setReveal] = useState(false);
  const identity = machine(form.id);
  const [busy, setBusy] = useState(false);
  // `jump` is set when the fingerprint belongs to a bastion the connection goes through
  const [trust, setTrust] = useState<{ fp: string; saved?: boolean; jump?: { host: string; port: number } } | null>(
    initialTrust ? { fp: initialTrust, saved: true, jump: initialTrustJump || undefined } : null
  );
  const [error, setError] = useState(initialError || "");
  const [others, setOthers] = useState<Profile[]>([]); // other saved servers, to pick a jump host from
  const meta = saved ? getMeta(form.id) : null;
  useEffect(() => {
    api.profilesList().then((l) => setOthers(l.filter((p) => p.id !== form.id))).catch(() => {});
  }, [form.id]);

  /** Show what went wrong; a jump host with an unknown key becomes a trust question instead of an error. */
  const fail = (msg: string, fromVault: boolean) => {
    const j = parseJumpError(msg);
    if (j?.kind === "unknown") setTrust({ fp: j.fp, saved: fromVault, jump: { host: j.host, port: j.port } });
    else if (j) setError(jumpMessage(j));
    else if (msg.startsWith("HOSTKEY_UNKNOWN|")) setTrust({ fp: msg.split("|")[1], saved: fromVault });
    else if (msg.startsWith("HOSTKEY_MISMATCH|")) {
      const [, expected, got] = msg.split("|");
      setError(`The host key for this server CHANGED. Expected ${expected} but got ${got}. This could be a man-in-the-middle attack, or the server was reinstalled. Do not continue unless you know why it changed. If the server was reinstalled, remove this server from known_hosts.json in the data folder (Preferences shows where) and connect again.`);
    } else if (!(fromVault && msg === "NO_SECRET")) setError(msg);
  };

  const set = (k: "name" | "host" | "port" | "user" | "keyPath") => (e: ChangeEvent<HTMLInputElement>) => setForm({ ...form, [k]: e.target.value });
  const browseKey = async () => {
    const f = await open({ multiple: false, title: "Select private key" });
    if (typeof f === "string") setForm({ ...form, keyPath: f });
  };

  /** Put what was typed into the encrypted vault (asking for / creating the master password first). */
  const keepLogin = async () => {
    try {
      if (!(await vault.require())) return toast("Login not saved: the vault stayed locked.", "info");
      await api.vaultPut(form.id, {
        password: form.auth === "password" ? secret : null,
        passphrase: form.auth === "key" ? secret : null,
        sudo: sudoPw || null,
        keyFile: form.auth === "key" ? form.keyPath : null,
      });
    } catch (e) {
      toast(`Could not save the login: ${errText(e)}`, "error");
    }
  };

  /** Sign in with what the vault already holds (no typing). */
  const viaVault = async (fp?: string) => {
    setBusy(true);
    setError("");
    try {
      let c: Connected;
      try {
        c = await api.connectSaved(form.id, fp || null);
      } catch (e) {
        if (errText(e) !== "VAULT_LOCKED") throw e;
        if (!(await vault.require())) return;
        c = await api.connectSaved(form.id, fp || null);
      }
      const port = Number(form.port) || 22;
      onConnected(c, { host: form.host, port, user: form.user }, { id: form.id, name: form.name || `${form.user}@${form.host}`, host: form.host, port, user: form.user, auth: form.auth, keyPath: form.keyPath || null, jump: form.jump || null, accent: form.accent || null, meta: null });
    } catch (e) {
      if (errText(e) === "NO_SECRET") setError("No saved login. Enter your credentials to continue.");
      else fail(errText(e), true);
    } finally {
      setBusy(false);
    }
  };

  const connect = async (acceptFingerprint?: string) => {
    setBusy(true);
    setError("");
    const auth: ConnectReq["auth"] = form.auth === "agent" ? { type: "agent" } : form.auth === "key" ? { type: "key", path: form.keyPath, passphrase: secret || null } : { type: "password", password: secret };
    const req: ConnectReq = {
      host: form.host.trim(),
      port: Number(form.port) || 22,
      user: form.user.trim(),
      auth,
      sudoPassword: sudoPw || (form.auth === "password" ? secret : null) || null,
      acceptFingerprint: acceptFingerprint || null,
      jumpId: form.jump || null,
    };
    try {
      let c: Connected;
      try {
        c = await api.connect(req);
      } catch (e) {
        // a jump host's saved login is in the vault, which may be locked
        if (errText(e) !== "VAULT_LOCKED") throw e;
        if (!(await vault.require())) return;
        c = await api.connect(req);
      }
      const name = form.name.trim() || `${req.user}@${req.host}`;
      const entry = { id: form.id, name, host: req.host, port: req.port, user: req.user, auth: form.auth, keyPath: form.auth === "key" ? form.keyPath : null, jump: form.jump || null, accent: form.accent || null };
      if (save || saved) {
        await api.profileSave(entry);
        if (saveLogin && form.auth !== "agent") await keepLogin();
      }
      onConnected(c, req, { ...entry, meta: null });
    } catch (e) {
      fail(errText(e), false);
    } finally {
      setBusy(false);
    }
  };

  const canSubmit = form.host.trim() && form.user.trim() && (form.auth === "agent" || (form.auth === "key" ? form.keyPath : secret));
  const title = form.name || form.host;
  if (busy) return <MachineLoading id={form.id} name={title} />;

  const allMachines = (
    <button type="button" className="btn login-back" onClick={onBack}>
      <UiIcon name="back" size={15} /> All machines
    </button>
  );

  return (
    <div className="login">
      {edit && allMachines}
      <form
        className={edit ? "login-card" : "machine-lock"}
        data-accent={resolveAccent(form.id, form.accent)}
        onSubmit={(e) => {
          e.preventDefault();
          if (canSubmit && !busy) connect();
        }}
      >
        {!edit ? <>
          <div className="login-id">
            <span className="machine-avatar">{(identity.display || form.user).split(/\s+/).slice(0,2).map(n => n[0]).join("").toUpperCase()}</span>
            <h1>{title}</h1>
            {identity.display && <strong>{identity.display}</strong>}
            <p>{form.user}@{form.host}{Number(form.port) !== 22 && ":" + form.port}</p>
          </div>
          <div className="unlock">
            {form.auth !== "agent" && <>
              <input autoFocus aria-label={form.auth === "key" ? "Key passphrase" : "Password"} placeholder={form.auth === "key" ? "Key passphrase (optional)" : "Enter password"} type={reveal ? "text" : "password"} value={secret} onChange={e => setSecret(e.target.value)} />
              <button type="button" aria-pressed={reveal} onClick={() => setReveal(!reveal)}>{reveal ? "Hide" : "Show"}</button>
            </>}
            <button aria-label="Sign in" disabled={!canSubmit || busy}>{form.auth === "agent" ? "Sign in with agent" : "→"}</button>
          </div>
          {startup && form.auth !== "agent" && initial?.host === form.host && initial.user === form.user && Number(initial.port) === Number(form.port) &&
            <button type="button" disabled={busy} onClick={() => viaVault()}>Use saved login</button>}
          {error && <div role="alert" className="error-box">{error}</div>}
          <button type="button" disabled={busy} onClick={() => { setReveal(false); setEdit(true); }}>Sign-in options</button>
        </> : <>
        <div className="login-id">
          {saved ? (
            <BrandIcon id={osBrand(meta?.os)} size={56} />
          ) : (
            <div className="login-plus">
              <UiIcon name="plus" size={26} />
            </div>
          )}
          <h1>{saved ? title : "Add machine"}</h1>
          <p>{saved ? `${form.user}@${form.host}${Number(form.port) !== 22 ? `:${form.port}` : ""}${meta?.os ? ` · ${meta.os}` : ""}` : "Enter its address and how you sign in."}</p>
        </div>

        {edit && (
          <div className="login-fields">
            <label>
              Name
              <input value={form.name} onChange={set("name")} placeholder="My Ubuntu server" />
            </label>
            <div className="row">
              <label className="grow">
                Host or IP address
                <input value={form.host} onChange={set("host")} placeholder="203.0.113.10" autoFocus={!form.host} />
              </label>
              <label className="port">
                Port
                <input type="number" value={form.port} onChange={set("port")} />
              </label>
            </div>
            <label>
              User
              <input value={form.user} onChange={set("user")} />
            </label>
            <div className="seg login-auth" role="group" aria-label="SSH authentication method">
              <button type="button" className={form.auth === "password" ? "on" : ""} aria-pressed={form.auth === "password"} onClick={() => setForm({ ...form, auth: "password" })}>
                Password
              </button>
              <button type="button" className={form.auth === "key" ? "on" : ""} aria-pressed={form.auth === "key"} onClick={() => setForm({ ...form, auth: "key" })}>
                SSH key
              </button>
              <button type="button" className={form.auth === "agent" ? "on" : ""} aria-pressed={form.auth === "agent"} onClick={() => setForm({ ...form, auth: "agent" })} title="Use the keys loaded in the Windows OpenSSH agent or Pageant">
                SSH agent
              </button>
            </div>
            <label>
              Connect through
              <select value={form.jump} onChange={(e) => setForm({ ...form, jump: e.target.value })}>
                <option value="">Directly (no jump server)</option>
                {others.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} ({p.user}@{p.host})
                  </option>
                ))}
              </select>
              {form.jump && <span className="hint">EdgePane signs in to that server first, then reaches this one from it. Its saved login is used.</span>}
            </label>
          </div>
        )}

        <div className="login-fields">
          {form.auth === "key" && (
            <label>
              Private key file
              <div className="row">
                <input className="grow" value={form.keyPath} onChange={set("keyPath")} placeholder="C:\Users\you\.ssh\id_ed25519" />
                <button type="button" className="btn" onClick={browseKey}>
                  Browse
                </button>
              </div>
            </label>
          )}
          {form.auth === "agent" ? (
            <p className="hint">Signs in with the keys held by your SSH agent (the Windows “OpenSSH Authentication Agent” service or Pageant). Nothing secret is typed or stored here.</p>
          ) : (
            <label>
              {form.auth === "key" ? "Key passphrase (if any)" : "Password"}
              <input type="password" value={secret} onChange={(e) => setSecret(e.target.value)} autoFocus={saved} />
            </label>
          )}
          {form.auth !== "password" && (
            <label>
              sudo password (optional)
              <input type="password" value={sudoPw} onChange={(e) => setSudoPw(e.target.value)} />
            </label>
          )}
          {!saved && (
            <label className="check">
              <input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} />
              Remember this server
            </label>
          )}
          {(save || saved) && form.auth !== "agent" && (
            <label className="check">
              <input type="checkbox" checked={saveLogin} onChange={(e) => setSaveLogin(e.target.checked)} />
              Save login in the encrypted vault
            </label>
          )}
        </div>

        {edit && (
          <details className="login-colour">
            <summary>Server colour</summary>
            <AccentPicker value={resolveAccent(form.id, form.accent)} onPick={(a) => setForm({ ...form, accent: a })} label="Server colour" />
          </details>
        )}
        {error && <div className="error-box">{error}</div>}
        <button className="btn primary login-go" disabled={!canSubmit || busy}>
          Connect
        </button>
        {saved && (
          <button type="button" className="login-edit" aria-expanded={edit} onClick={() => setEdit(!edit)}>
            {edit ? "Return to sign-in" : "Edit connection details"}
          </button>
        )}
        </>}
        {!edit && allMachines}
      </form>

      {trust && (
        <Modal
          title="Trust this server?"
          onClose={() => setTrust(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setTrust(null)}>
                Cancel
              </button>
              <button
                className="btn primary"
                onClick={async () => {
                  const { fp, saved: fromVault, jump } = trust;
                  setTrust(null);
                  if (jump) {
                    // a jump host's key is pinned directly; the connection is then retried and checks it again
                    try {
                      await api.trustJumpHost(jump.host, jump.port, fp);
                    } catch (e) {
                      return setError(errText(e));
                    }
                    return fromVault ? viaVault() : connect();
                  }
                  fromVault ? viaVault(fp) : connect(fp);
                }}
              >
                Trust and connect
              </button>
            </>
          }
        >
          <p>
            First connection to {trust.jump ? "the jump server " : ""}
            <b>{trust.jump ? trust.jump.host : form.host}</b>. Verify this fingerprint matches the server before continuing:
          </p>
          <code className="fp">{trust.fp}</code>
          <p className="muted small">
            Your hosting provider's console often shows the server's fingerprint. Otherwise, run <code>ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub</code> on the server and compare.
          </p>
        </Modal>
      )}
    </div>
  );
}

export function MachineLoading({ id, name }: { id: string; name: string }) {
  return (
    <div className="login machine-loading" role="status">
      <div className="machine-lock">
        <div className="login-id">
          <span className="machine-avatar" data-wall={walls[machine(id).wall]} aria-hidden="true" />
          <h1>{name}</h1>
        </div>
        <div className="machine-progress" role="progressbar" aria-label={`Connecting to ${name}`} />
        <span>Connecting…</span>
      </div>
    </div>
  );
}
