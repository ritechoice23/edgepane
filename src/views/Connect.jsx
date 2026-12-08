import { useState } from "react";
import { api, errText, open, uid } from "../api.js";
import Modal from "../components/Modal.jsx";

const blank = () => ({
  id: uid(),
  name: "",
  host: "",
  port: 22,
  user: "root",
  auth: "password",
  keyPath: "",
});

/** Add or reconnect a server: a sheet over the Home page. */
export default function Connect({ onConnected, onClose, initial, initialError }) {
  const [form, setForm] = useState(initial ? { ...initial, keyPath: initial.keyPath || "" } : blank());
  const [secret, setSecret] = useState(""); // password or key passphrase
  const [sudoPw, setSudoPw] = useState("");
  const [save, setSave] = useState(true);
  const [busy, setBusy] = useState(false);
  const [trust, setTrust] = useState(null); // { fp }
  const [error, setError] = useState(initialError || "");

  const set = (k) => (e) => setForm({ ...form, [k]: e.target.value });

  const browseKey = async () => {
    const f = await open({ multiple: false, title: "Select private key" });
    if (typeof f === "string") setForm({ ...form, keyPath: f });
  };

  const connect = async (acceptFingerprint) => {
    setBusy(true);
    setError("");
    const req = {
      host: form.host.trim(),
      port: Number(form.port) || 22,
      user: form.user.trim(),
      auth:
        form.auth === "key"
          ? { type: "key", path: form.keyPath, passphrase: secret || null }
          : { type: "password", password: secret },
      sudoPassword: sudoPw || (form.auth === "password" ? secret : null) || null,
      acceptFingerprint: acceptFingerprint || null,
    };
    try {
      const c = await api.connect(req);
      if (save) {
        const name = form.name.trim() || `${req.user}@${req.host}`;
        await api.profileSave({
          id: form.id,
          name,
          host: req.host,
          port: req.port,
          user: req.user,
          auth: form.auth,
          keyPath: form.auth === "key" ? form.keyPath : null,
        });
      }
      onConnected(c, req, { id: form.id, name: form.name.trim() || `${req.user}@${req.host}` });
    } catch (e) {
      const msg = errText(e);
      if (msg.startsWith("HOSTKEY_UNKNOWN|")) setTrust({ fp: msg.split("|")[1] });
      else if (msg.startsWith("HOSTKEY_MISMATCH|")) {
        const [, expected, got] = msg.split("|");
        setError(
          `The host key for this server CHANGED. Expected ${expected} but got ${got}. This could be a man-in-the-middle attack, or the server was reinstalled. Remove its entry from known_hosts.json in the app data folder if you are sure.`
        );
      } else setError(msg);
    } finally {
      setBusy(false);
    }
  };

  const canSubmit = form.host.trim() && form.user.trim() && (form.auth === "key" ? form.keyPath : secret);

    return (
    <>
      <Modal
        title={initial?.id && initial.host ? `Connect to ${initial.name || initial.host}` : "Connect to a server"}
        onClose={() => !trust && onClose?.()}
        footer={
          <>
            <button type="button" className="btn" onClick={onClose}>
              Cancel
            </button>
            <button type="submit" form="connect-form" className="btn primary" disabled={!canSubmit || busy}>
              {busy ? "Connecting…" : "Connect"}
            </button>
          </>
        }
      >
        <form
          id="connect-form"
          className="connect-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (canSubmit && !busy) connect();
          }}
        >
          <label>
            Name
            <input value={form.name} onChange={set("name")} placeholder="My Ubuntu server" />
          </label>
          <div className="row">
            <label className="grow">
              Host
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
          {form.auth === "key" && (
            <label>
              Private key file
              <div className="row">
                <input className="grow" value={form.keyPath} onChange={set("keyPath")} placeholder="C:Usersyou.sshid_ed25519" />
                <button type="button" className="btn" onClick={browseKey}>
                  Browse
                </button>
              </div>
            </label>
          )}
          <label>
            {form.auth === "key" ? "Key passphrase (if any)" : "Password"}
            <input type="password" value={secret} onChange={(e) => setSecret(e.target.value)} autoFocus={!!form.host} />
          </label>
          {form.auth === "key" && (
            <label>
              sudo password (optional)
              <input type="password" value={sudoPw} onChange={(e) => setSudoPw(e.target.value)} />
            </label>
          )}
          <label className="check">
            <input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} />
            Remember this server (passwords are never saved)
          </label>
          {error && <div className="error-box">{error}</div>}
        </form>
      </Modal>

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
                  const fp = trust.fp;
                  setTrust(null);
                  connect(fp);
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
    </>
  );
}
