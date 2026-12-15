import { useCallback, useEffect, useState, type ReactNode } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import { useVault } from "../components/Vault.tsx";
import Modal from "../components/Modal.tsx";
import type { Prefs, Profile, SavedSecret, Secret, VaultStatus } from "../types/core.ts";

interface RevealState {
  id: string;
  name: string;
  pw: string;
  secret?: Secret;
  err?: string;
}

interface ChangeState {
  old: string;
  next: string;
}

const Row = ({ name, help, children }: { name: string; help?: string; children?: ReactNode }) => (
  <div className="set-row">
    <div className="set-label">
      <div className="set-name">{name}</div>
      {help && <div className="set-help">{help}</div>}
    </div>
    <div className="set-control">{children}</div>
  </div>
);

const what = (s: SavedSecret) => [s.password && "password", s.key && "SSH key", s.passphrase && "key passphrase", s.sudo && "sudo password"].filter(Boolean).join(", ") || "nothing";

/** Saved logins: status of the encrypted vault, what is stored per server, and the master password controls. */
export default function VaultSettings() {
  const toast = useToast();
  const vault = useVault();
  const [st, setSt] = useState<VaultStatus | null>(null);
  const [saved, setSaved] = useState<Record<string, SavedSecret>>({});
  const [servers, setServers] = useState<Profile[]>([]);
  const [prefs, setPrefs] = useState<Prefs | null>(null);
  const [reveal, setReveal] = useState<RevealState | null>(null); // { id, name, pw, secret? }
  const [change, setChange] = useState<ChangeState | null>(null); // { old, next }
  /** shown once after a password change: the data key is replaced, so the recovery key is a new one */
  const [newKey, setNewKey] = useState<string | null>(null);
  const [keySaved, setKeySaved] = useState(false);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const s = await api.vaultStatus();
      setSt(s);
      setSaved(s.unlocked ? await api.vaultSaved() : {});
      setServers(await api.profilesList());
      setPrefs(await api.prefsGet());
    } catch (e) {
      toast(errText(e), "error");
    }
  }, [toast]);

  useEffect(() => {
    load();
    window.addEventListener("edgepane:vault-changed", load);
    window.addEventListener("edgepane:data-changed", load);
    return () => {
      window.removeEventListener("edgepane:vault-changed", load);
      window.removeEventListener("edgepane:data-changed", load);
    };
  }, [load]);

  const act = async (fn: () => Promise<unknown>, ok?: string) => {
    setBusy(true);
    try {
      await fn();
      if (ok) toast(ok);
      await load();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };

  if (!st || !prefs) return <div className="center muted">Loading…</div>;
  const name = (id: string) => servers.find((s) => s.id === id)?.name || "Server removed from the list";
  const ids = Object.keys(saved);

  return (
    <div className="obs-scroll" style={{ height: "100%" }}>
      <div className="pref-sec">
        <h3>Vault</h3>
        <div className="pref-box">
          {!st.exists ? (
            <Row name="Not set up" help="Save passwords and SSH keys so you never retype them. They are encrypted with one master password and kept in your data folder, so they move with it.">
              <button className="btn primary" onClick={() => vault.require()}>Set up</button>
            </Row>
          ) : (
            <>
              <Row name={st.unlocked ? "Unlocked" : "Locked"} help={st.unlocked ? `${st.servers} server${st.servers === 1 ? "" : "s"} with a saved login.` : "Enter the master password to use or see saved logins."}>
                {st.unlocked ? (
                  <button className="btn" onClick={() => act(() => api.vaultLock(), "Vault locked")}>Lock now</button>
                ) : (
                  <button className="btn primary" onClick={() => vault.require()}>Unlock</button>
                )}
              </Row>
              <Row name="Lock automatically after" help="Idle time without connecting to a saved server.">
                <select value={prefs.vaultLockMins} onChange={(e) => act(async () => setPrefs(await api.prefsSet({ ...prefs, vaultLockMins: Number(e.target.value) })))}>
                  {([[5, "5 minutes"], [15, "15 minutes"], [30, "30 minutes"], [120, "2 hours"], [0, "Never"]] satisfies [number, string][]).map(([v, l]) => (
                    <option key={v} value={v}>{l}</option>
                  ))}
                  {![5, 15, 30, 120, 0].includes(prefs.vaultLockMins) && <option value={prefs.vaultLockMins}>{prefs.vaultLockMins} minutes</option>}
                </select>
              </Row>
              <Row name="Remembered on this computer" help={st.remembered ? "EdgePane unlocks the vault by itself here, using this computer's secure storage." : "The master password is asked each time the app starts."}>
                {st.remembered ? <button className="btn" disabled={busy} onClick={() => act(() => api.vaultForgetDevice(), "This computer no longer unlocks the vault by itself")}>Forget this computer</button> : <span className="muted small">Off</span>}
              </Row>
              <Row name="Master password">
                <button className="btn" onClick={() => setChange({ old: "", next: "" })}>Change…</button>
              </Row>
            </>
          )}
        </div>
      </div>

      {st.exists && st.unlocked && (
        <div className="pref-sec">
          <h3>Saved logins</h3>
          <div className="pref-box">
            {ids.length === 0 && <div className="empty-note" style={{ padding: "10px 14px" }}>Nothing saved yet. Tick “Save the login” when you sign in to a server.</div>}
            {ids.map((id) => (
              <Row key={id} name={name(id)} help={`Saved: ${what(saved[id])}`}>
                <button className="btn" onClick={() => setReveal({ id, name: name(id), pw: "" })}>Show…</button>
                <button className="btn ghost" disabled={busy} onClick={() => act(() => api.vaultDelete(id), "Removed")}>Remove</button>
              </Row>
            ))}
          </div>
          <p className="muted small" style={{ marginTop: 8 }}>
            Saved logins live in <code>vault.edgevault</code> inside your data folder. Copy or sync that folder to another computer, open it there (Settings → Data &amp; storage), and enter the master password to get every server and login back.
          </p>
        </div>
      )}

      {reveal && (
        <Modal
          title={`Saved login: ${reveal.name}`}
          onClose={() => setReveal(null)}
          footer={<button className="btn" onClick={() => setReveal(null)}>Close</button>}
        >
          {!reveal.secret ? (
            <form
              className="login-fields"
              onSubmit={async (e) => {
                e.preventDefault();
                try {
                  setReveal({ ...reveal, secret: await api.vaultReveal(reveal.id, reveal.pw), err: "" });
                } catch (er) {
                  setReveal({ ...reveal, err: errText(er) });
                }
              }}
            >
              <label>Master password (asked every time you show a secret)<input type="password" autoFocus value={reveal.pw} onChange={(e) => setReveal({ ...reveal, pw: e.target.value })} /></label>
              {reveal.err && <div className="error-box">{reveal.err}</div>}
              <button className="btn primary" disabled={!reveal.pw}>Show</button>
            </form>
          ) : (
            <div className="login-fields">
              {([["Password", reveal.secret.password], ["Key passphrase", reveal.secret.passphrase], ["sudo password", reveal.secret.sudo]] satisfies [string, string | null][]).filter((e): e is [string, string] => !!e[1]).map(([l, v]) => (
                <label key={l}>{l}<input readOnly value={v} onFocus={(e) => e.target.select()} /></label>
              ))}
              {reveal.secret.keyPem && <label>Private key<textarea readOnly rows={6} className="mono" value={reveal.secret.keyPem} onFocus={(e) => e.target.select()} /></label>}
              <p className="muted small">Hide this when you are done. Showing a login is recorded in the activity log.</p>
            </div>
          )}
        </Modal>
      )}

      {newKey && (
        <Modal
          title="Save your new recovery key"
          onClose={() => keySaved && setNewKey(null)}
          footer={<button className="btn primary" disabled={!keySaved} onClick={() => setNewKey(null)}>Done</button>}
        >
          <div className="login-fields">
            <p>Your master password is changed. Your old recovery key no longer works. Keep this one somewhere safe: you will need it if you forget your master password.</p>
            <code className="vault-key">{newKey}</code>
            <button type="button" className="btn" onClick={() => navigator.clipboard?.writeText(newKey)}>Copy recovery key</button>
            <label className="check"><input type="checkbox" checked={keySaved} onChange={(e) => setKeySaved(e.target.checked)} /> I have saved the new recovery key</label>
          </div>
        </Modal>
      )}

      {change && (
        <Modal
          title="Change master password"
          onClose={() => setChange(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setChange(null)}>Cancel</button>
              <button
                className="btn primary"
                disabled={!change.old || change.next.length < 8 || busy}
                onClick={() => act(async () => { const key = await api.vaultChangePassword(change.old, change.next); setChange(null); setKeySaved(false); setNewKey(key); }, "Master password changed")}
              >
                Change
              </button>
            </>
          }
        >
          <div className="login-fields">
            <label>Current password<input type="password" autoFocus value={change.old} onChange={(e) => setChange({ ...change, old: e.target.value })} /></label>
            <label>New password (at least 8 characters)<input type="password" value={change.next} onChange={(e) => setChange({ ...change, next: e.target.value })} /></label>
            <p className="muted small">Changing the password also replaces your recovery key. You will be shown the new one once, and the old one stops working.</p>
          </div>
        </Modal>
      )}
    </div>
  );
}
