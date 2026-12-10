import { useEffect, useState } from "react";
import { api, errText } from "../../api.ts";
import { UiIcon } from "../../components/Icons.tsx";

export interface SudoPromptProps {
  serverId: string;
  /** the account sudo is asking about */
  user: string;
  /** types the saved password into the terminal */
  onFill: () => Promise<void>;
  onDismiss: () => void;
}

/**
 * Appears over the terminal when sudo asks for a password. One click types the saved password in; when none is
 * saved yet it asks for it once (checked with the server, then kept in memory for this connection).
 */
export function SudoPrompt({ serverId, user, onFill, onDismiss }: SudoPromptProps) {
  const [has, setHas] = useState<boolean | null>(null);
  const [change, setChange] = useState(false);
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let live = true;
    api.sudoInfo(serverId).then((i) => live && setHas(i.hasPassword)).catch(() => live && setHas(false));
    return () => {
      live = false;
    };
  }, [serverId]);

  const fill = async () => {
    setBusy(true);
    try {
      await onFill();
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  };

  const saveAndFill = async () => {
    if (!pw || busy) return;
    setBusy(true);
    setError("");
    try {
      await api.sudoSetPassword(serverId, pw);
      await onFill();
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  };

  if (has === null) return null;
  const asking = !has || change;
  return (
    <div className="term-sudo" role="dialog" aria-label="sudo password" onMouseDown={(e) => e.stopPropagation()}>
      <div className="term-sudo-head">
        <UiIcon name="lock" size={14} />
        <b>sudo needs the password for {user}</b>
        <button className="tbtn" onClick={onDismiss} aria-label="Dismiss" title="Dismiss (type it yourself)">
          <UiIcon name="close" size={12} />
        </button>
      </div>
      {asking ? (
        <>
          <div className="term-sudo-row">
            <input type="password" autoComplete="off" placeholder={`Password for ${user}`} value={pw} onChange={(e) => setPw(e.target.value)} onKeyDown={(e) => (e.key === "Enter" ? saveAndFill() : e.key === "Escape" && onDismiss())} />
            <button className="btn primary sm" disabled={!pw || busy} onClick={saveAndFill}>
              {busy ? "Checking…" : "Fill"}
            </button>
          </div>
          <div className="muted small">Checked with the server, then kept in memory until you disconnect. Never written to disk.</div>
        </>
      ) : (
        <div className="term-sudo-row">
          <button className="btn primary sm" disabled={busy} onClick={fill}>
            Fill saved password <kbd>Ctrl+Enter</kbd>
          </button>
          <button className="btn sm" disabled={busy} onClick={() => setChange(true)}>
            Use another
          </button>
        </div>
      )}
      {error && <div className="bad-text small">{error}</div>}
    </div>
  );
}
