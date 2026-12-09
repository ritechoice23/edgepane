import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import type { VaultStatus } from "../types/core.ts";
import Modal from "./Modal.tsx";

export interface VaultApi {
  /** Resolves true once the vault is unlocked (asking for the master password, or creating the vault the first time); false if the person cancelled. */
  require: () => Promise<boolean>;
}

export interface VaultProviderProps {
  children?: ReactNode;
}

const Ctx = createContext<VaultApi | null>(null);

/** `const { require } = useVault()`: `await require()` resolves true once the vault is unlocked (asking for the
 *  master password, or creating the vault the first time), false if the person cancelled. */
export const useVault = (): VaultApi => {
  const v = useContext(Ctx);
  if (!v) throw new Error("useVault must be used inside <VaultProvider>");
  return v;
};

export function VaultProvider({ children }: VaultProviderProps) {
  const [dlg, setDlg] = useState<{ resolve: (ok: boolean) => void } | null>(null);
  const pending = useRef<Promise<boolean> | null>(null);

  const require = useCallback(async (): Promise<boolean> => {
    try {
      if ((await api.vaultStatus()).unlocked) return true;
    } catch {
      /* fall through to the dialog, which shows the error */
    }
    if (pending.current) return pending.current;
    pending.current = new Promise<boolean>((resolve) => setDlg({ resolve }));
    return pending.current;
  }, []);

  const finish = (ok: boolean) => {
    dlg?.resolve(ok);
    pending.current = null;
    setDlg(null);
    if (ok) window.dispatchEvent(new CustomEvent("edgepane:vault-changed"));
  };

  return (
    <Ctx.Provider value={{ require }}>
      {children}
      {dlg && <VaultDialog onDone={finish} />}
    </Ctx.Provider>
  );
}

const MIN = 8;

function VaultDialog({ onDone }: { onDone: (ok: boolean) => void }) {
  const [st, setSt] = useState<VaultStatus | null>(null);
  const [mode, setMode] = useState<"auto" | "recover">("auto");
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const [rk, setRk] = useState("");
  const [remember, setRemember] = useState(false);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [recoveryKey, setRecoveryKey] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    api.vaultStatus().then((s) => (s.unlocked ? onDone(true) : setSt(s))).catch((e) => setErr(errText(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const run = async (fn: () => Promise<void>) => {
    setBusy(true);
    setErr("");
    try {
      await fn();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  if (recoveryKey) {
    return (
      <Modal title="Save your recovery key" onClose={() => {}} footer={<button className="btn primary" disabled={!saved} onClick={() => onDone(true)}>Done</button>}>
        <p>If you ever forget your master password, this key is the only way back in. Store it somewhere safe, apart from this computer (a password manager, or on paper).</p>
        <code className="fp" style={{ fontSize: 15, letterSpacing: 1, userSelect: "all", display: "block", margin: "10px 0" }}>{recoveryKey}</code>
        <button className="btn" onClick={() => navigator.clipboard?.writeText(recoveryKey)}>Copy</button>
        <label className="check" style={{ marginTop: 12 }}>
          <input type="checkbox" checked={saved} onChange={(e) => setSaved(e.target.checked)} />
          I have saved my recovery key
        </label>
      </Modal>
    );
  }
  if (!st) return <Modal title="Saved logins" onClose={() => onDone(false)}>{err ? <div className="error-box">{err}</div> : <div className="muted">Loading…</div>}</Modal>;

  if (!st.exists) {
    const ok = pw.length >= MIN && pw === pw2;
    return (
      <Modal
        title="Protect saved logins"
        onClose={() => onDone(false)}
        footer={
          <>
            <button className="btn ghost" onClick={() => onDone(false)}>Not now</button>
            <button
              className="btn primary"
              disabled={!ok || busy}
              onClick={() => run(async () => setRecoveryKey(await api.vaultCreate(pw, remember)))}
            >
              {busy ? "Creating…" : "Create vault"}
            </button>
          </>
        }
      >
        <form onSubmit={(e) => { e.preventDefault(); if (ok && !busy) run(async () => setRecoveryKey(await api.vaultCreate(pw, remember))); }} className="login-fields">
          <p className="muted small">Passwords and SSH keys are saved encrypted in your data folder, so they move with it when you copy or back it up. One master password unlocks them.</p>
          <label>Master password (at least {MIN} characters)<input type="password" value={pw} onChange={(e) => setPw(e.target.value)} autoFocus /></label>
          <label>Repeat it<input type="password" value={pw2} onChange={(e) => setPw2(e.target.value)} /></label>
          <label className="check">
            <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
            Remember on this computer (no password needed here; other computers still ask)
          </label>
          {pw2 && pw !== pw2 && <div className="muted small">The two passwords do not match.</div>}
          {err && <div className="error-box">{err}</div>}
        </form>
      </Modal>
    );
  }

  if (mode === "recover") {
    const ok = rk.trim() && pw.length >= MIN;
    return (
      <Modal
        title="Use your recovery key"
        onClose={() => onDone(false)}
        footer={
          <>
            <button className="btn ghost" onClick={() => (setMode("auto"), setErr(""))}>Back</button>
            <button className="btn primary" disabled={!ok || busy} onClick={() => run(async () => (await api.vaultRecover(rk, pw), onDone(true)))}>{busy ? "Working…" : "Unlock and set new password"}</button>
          </>
        }
      >
        <div className="login-fields">
          <label>Recovery key<input value={rk} onChange={(e) => setRk(e.target.value)} placeholder="ABCD-EFGH-…" autoFocus /></label>
          <label>New master password<input type="password" value={pw} onChange={(e) => setPw(e.target.value)} /></label>
          {err && <div className="error-box">{err}</div>}
        </div>
      </Modal>
    );
  }

  const go = () => run(async () => (await api.vaultUnlock(pw, remember), onDone(true)));
  return (
    <Modal
      title="Unlock saved logins"
      onClose={() => onDone(false)}
      footer={
        <>
          <button className="btn ghost" onClick={() => onDone(false)}>Cancel</button>
          <button className="btn primary" disabled={!pw || busy} onClick={go}>{busy ? "Unlocking…" : "Unlock"}</button>
        </>
      }
    >
      <form onSubmit={(e) => { e.preventDefault(); if (pw && !busy) go(); }} className="login-fields">
        <label>Master password<input type="password" value={pw} onChange={(e) => setPw(e.target.value)} autoFocus /></label>
        <label className="check">
          <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
          Remember on this computer
        </label>
        {err && <div className="error-box">{err}</div>}
        <button type="button" className="login-edit" onClick={() => (setMode("recover"), setPw(""), setErr(""))}>Forgot it? Use the recovery key</button>
      </form>
    </Modal>
  );
}
