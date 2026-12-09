import { useState } from "react";
import { api, errText, open, uid } from "../api.ts";
import { BrandIcon, UiIcon } from "../components/Icons.tsx";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { useVault } from "../components/Vault.tsx";
import { getMeta, osBrand } from "../lib/servermeta.ts";

export const blankServer = () => ({ id: uid(), name: "", host: "", port: 22, user: "root", auth: "password", keyPath: "" });

/** Sign in to a server (saved or new) on a page of its own. */
export default function Login({ initial, initialError, initialTrust, onConnected, onBack }) {
  const toast = useToast();
  const vault = useVault();
  const saved = !!(initial && initial.host);
  const [form, setForm] = useState(initial ? { ...initial, keyPath: initial.keyPath || "" } : blankServer());
  const [secret, setSecret] = useState(""); // password or key passphrase
  const [sudoPw, setSudoPw] = useState("");
  const [save, setSave] = useState(true); // remember the server
  const [saveLogin, setSaveLogin] = useState(true); // keep the password / key in the encrypted vault
  const [edit, setEdit] = useState(!saved);
  const [busy, setBusy] = useState(false);
  const [trust, setTrust] = useState(initialTrust ? { fp: initialTrust, saved: true } : null); // { fp, saved? }
  const [error, setError] = useState(initialError || "");
  const meta = saved ? getMeta(form.id) : null;

  const set = (k) => (e) => setForm({ ...form, [k]: e.target.value });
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
  const viaVault = async (fp) => {
    setBusy(true);
    setError("");
    try {
      let c;
      try {
        c = await api.connectSaved(form.id, fp || null);
      } catch (e) {
        if (errText(e) !== "VAULT_LOCKED") throw e;
        if (!(await vault.require())) return;
        c = await api.connectSaved(form.id, fp || null);
      }
      onConnected(c, { host: form.host, port: Number(form.port) || 22, user: form.user }, { id: form.id, name: form.name || `${form.user}@${form.host}` });
    } catch (e) {
      const msg = errText(e);
      if (msg.startsWith("HOSTKEY_UNKNOWN|")) setTrust({ fp: msg.split("|")[1], saved: true });
      else if (msg !== "NO_SECRET") setError(msg.startsWith("HOSTKEY_MISMATCH|") ? "The host key for this server CHANGED. This could be a man-in-the-middle attack, or the server was reinstalled. Remove its entry from known_hosts.json in the data folder if you are sure." : msg);
    } finally {
      setBusy(false);
    }
  };

  const connect = async (acceptFingerprint) => {
    setBusy(true);
    setError("");
    const req = {
      host: form.host.trim(),
      port: Number(form.port) || 22,
      user: form.user.trim(),
      auth: form.auth === "key" ? { type: "key", path: form.keyPath, passphrase: secret || null } : { type: "password", password: secret },
      sudoPassword: sudoPw || (form.auth === "password" ? secret : null) || null,
      acceptFingerprint: acceptFingerprint || null,
    };
    try {
      const c = await api.connect(req);
      const name = form.name.trim() || `${req.user}@${req.host}`;
      if (save || saved) {
        await api.profileSave({ id: form.id, name, host: req.host, port: req.port, user: req.user, auth: form.auth, keyPath: form.auth === "key" ? form.keyPath : null });
        if (saveLogin) await keepLogin();
      }
      onConnected(c, req, { id: form.id, name });
    } catch (e) {
      const msg = errText(e);
      if (msg.startsWith("HOSTKEY_UNKNOWN|")) setTrust({ fp: msg.split("|")[1] });
      else if (msg.startsWith("HOSTKEY_MISMATCH|")) {
        const [, expected, got] = msg.split("|");
        setError(`The host key for this server CHANGED. Expected ${expected} but got ${got}. This could be a man-in-the-middle attack, or the server was reinstalled. Remove its entry from known_hosts.json in the app data folder if you are sure.`);
      } else setError(msg);
    } finally {
      setBusy(false);
    }
  };

  const canSubmit = form.host.trim() && form.user.trim() && (form.auth === "key" ? form.keyPath : secret);
  const title = form.name || form.host;

  return (
    <div className="login">
      <button className="login-back" onClick={onBack}>
        <UiIcon name="back" size={15} /> Servers
      </button>
      <form
        className="login-card"
        onSubmit={(e) => {
          e.preventDefault();
          if (canSubmit && !busy) connect();
        }}
      >
        <div className="login-id">
          {saved ? (
            <BrandIcon id={osBrand(meta?.os)} size={56} />
          ) : (
            <div className="login-plus">
              <UiIcon name="plus" size={26} />
            </div>
          )}
          <h1>{saved ? title : "Add a server"}</h1>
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
            <div className="seg">
              <button type="button" className={form.auth === "password" ? "on" : ""} onClick={() => setForm({ ...form, auth: "password" })}>
                Password
              </button>
              <button type="button" className={form.auth === "key" ? "on" : ""} onClick={() => setForm({ ...form, auth: "key" })}>
                SSH key
              </button>
            </div>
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
          <label>
            {form.auth === "key" ? "Key passphrase (if any)" : "Password"}
            <input type="password" value={secret} onChange={(e) => setSecret(e.target.value)} autoFocus={saved} />
          </label>
          {form.auth === "key" && (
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
          {(save || saved) && (
            <label className="check">
              <input type="checkbox" checked={saveLogin} onChange={(e) => setSaveLogin(e.target.checked)} />
              Save the login so I don’t have to type it again (encrypted with your master password)
            </label>
          )}
        </div>

        {error && <div className="error-box">{error}</div>}
        <button className="btn primary login-go" disabled={!canSubmit || busy}>
          {busy ? "Connecting…" : "Connect"}
        </button>
        {saved && (
          <button type="button" className="login-edit" onClick={() => setEdit(!edit)}>
            {edit ? "Hide connection details" : "Edit connection details"}
          </button>
        )}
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
                onClick={() => {
                  const { fp, saved: fromVault } = trust;
                  setTrust(null);
                  fromVault ? viaVault(fp) : connect(fp);
                }}
              >
                Trust and connect
              </button>
            </>
          }
        >
          <p>
            First connection to <b>{form.host}</b>. Verify this fingerprint matches the server before continuing:
          </p>
          <code className="fp">{trust.fp}</code>
        </Modal>
      )}
    </div>
  );
}
