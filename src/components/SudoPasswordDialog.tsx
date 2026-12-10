import { useState } from "react";
import { api, errText } from "../api.ts";
import Modal from "./Modal.tsx";
import { useToast } from "./Toast.tsx";

export interface SudoPasswordDialogProps {
  serverId: string;
  user: string;
  onClose: () => void;
  onSaved: () => void;
}

/** Ask for the account's sudo password, check it with the server, and keep it in memory for this connection. */
export function SudoPasswordDialog({ serverId, user, onClose, onSaved }: SudoPasswordDialogProps) {
  const toast = useToast();
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const save = async () => {
    if (!pw || busy) return;
    setBusy(true);
    setError("");
    try {
      await api.sudoSetPassword(serverId, pw);
      toast("Sudo password saved for this session");
      onSaved();
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  };

  return (
    <Modal
      title="Sudo password"
      form
      onClose={() => !busy && onClose()}
      footer={
        <>
          <button className="btn" disabled={busy} onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!pw || busy} onClick={save}>
            {busy ? "Checking…" : "Save"}
          </button>
        </>
      }
    >
      <label className="field">
        <span>Password for {user}</span>
        <input type="password" autoFocus autoComplete="off" value={pw} onChange={(e) => setPw(e.target.value)} onKeyDown={(e) => e.key === "Enter" && save()} />
        {error && <em className="bad-text">{error}</em>}
      </label>
      <p className="muted small">
        EdgePane checks it with the server, then keeps it in memory only. It lets Files, the Editor and the terminal's sudo prompt use sudo without asking again. It is forgotten when you disconnect, and never written to disk.
      </p>
    </Modal>
  );
}
