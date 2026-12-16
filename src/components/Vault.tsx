import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import type { VaultStatus } from "../types/core.ts";
import { UiIcon } from "./Icons.tsx";
import { useLayoutEffect } from "react";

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
      {dlg && <VaultLogin onDone={finish} />}
    </Ctx.Provider>
  );
}

const MIN = 8;

function VaultLogin({ onDone }: { onDone: (ok: boolean) => void }) {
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

  const page = useRef<HTMLDialogElement>(null);
  const recovering = mode === "recover";
  const creating = st && !st.exists;
  const title = recoveryKey ? "Save your recovery key" : creating ? "Protect saved logins"
    : recovering ? "Reset master password" : "Unlock saved logins";
  const back = () => {
    if (busy || recoveryKey) return;
    if (!recovering) return onDone(false);
    setMode("auto");
    setPw("");
    setRk("");
    setErr("");
  };

  useLayoutEffect(() => {
    const node = page.current!;
    node.showModal();
    return () => node.close();
  }, []);

  useLayoutEffect(() => {
    page.current?.querySelector<HTMLElement>("[data-focus]")?.focus();
  }, [st, mode, recoveryKey]);

  const valid = recoveryKey ? saved : recovering ? rk.trim() && pw.length >= MIN
    : creating ? pw.length >= MIN && pw === pw2 : !!pw;
  const submit = async () => {
    if (recoveryKey) return onDone(true);
    if (creating) {
      setRecoveryKey(await api.vaultCreate(pw, remember));
      setPw("");
      setPw2("");
      return;
    }
    if (recovering) await api.vaultRecover(rk, pw);
    else await api.vaultUnlock(pw, remember);
    onDone(true);
  };

  return (
    <dialog ref={page} className="overlay vault-page" data-wall="Forest" aria-labelledby="vault-title"
      onCancel={(event) => { event.preventDefault(); back(); }}
      onKeyDown={(event) => event.stopPropagation()}>
      {!recoveryKey && (
        <button className="btn login-back" disabled={busy} onClick={back}>
          <UiIcon name="back" size={16} /> Back
        </button>
      )}
      <form className="machine-lock" onSubmit={(event) => {
        event.preventDefault();
        if (st && valid && !busy) void run(submit);
      }}>
        <div className="login-id">
          <div className="vault-icon"><UiIcon name="lock" size={34} /></div>
          <h1 id="vault-title">{title}</h1>
          <p>{recoveryKey ? "Keep this key somewhere safe. You’ll need it if you forget your master password."
            : creating ? "Choose a master password to encrypt your passwords and SSH keys."
            : recovering ? "Enter your recovery key and choose a new password."
            : "Enter your master password to continue."}</p>
        </div>
        {!st ? (err ? null : <span>Loading…</span>) : recoveryKey ? (
          <>
            <code className="vault-key">{recoveryKey}</code>
            <button data-focus type="button" className="btn" onClick={() => navigator.clipboard?.writeText(recoveryKey)}>Copy recovery key</button>
            <label className="check">
              <input type="checkbox" checked={saved} onChange={(e) => setSaved(e.target.checked)} />
              I have saved my recovery key
            </label>
          </>
        ) : (
          <>
            {recovering && <input data-focus aria-label="Recovery key" placeholder="Recovery key" value={rk}
              onChange={(e) => setRk(e.target.value)} />}
            <input data-focus type="password" autoComplete={creating || recovering ? "new-password" : "current-password"}
              aria-label={recovering ? "New master password" : "Master password"}
              placeholder={recovering ? "New master password" : "Master password"}
              value={pw} onChange={(e) => { setPw(e.target.value); setErr(""); }} />
            {creating && <input type="password" autoComplete="new-password" aria-label="Confirm password"
              placeholder="Confirm password" value={pw2} onChange={(e) => setPw2(e.target.value)} />}
            {(creating || recovering) && <small>{pw2 && pw !== pw2 ? "Passwords do not match." : `Use at least ${MIN} characters.`}</small>}
            {!recovering && <label className="check">
              <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
              Remember on this computer
            </label>}
          </>
        )}
        {err && <div role="alert" className="error-box">{err}</div>}
        {st && <button className="btn primary login-go" disabled={!valid || busy}>
          {busy ? "Please wait…" : recoveryKey ? "Done" : creating ? "Create vault" : recovering ? "Reset and unlock" : "Unlock"}
        </button>}
        {st?.exists && !recovering && !recoveryKey && (
          <button type="button" className="login-edit" disabled={busy}
            onClick={() => { setMode("recover"); setPw(""); setErr(""); }}>
            Forgot your password? Use a recovery key
          </button>
        )}
      </form>
    </dialog>
  );
}
