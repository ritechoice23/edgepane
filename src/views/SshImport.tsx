import { useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import type { SshConfigHost } from "../types/core.ts";

export interface SshImportProps {
  onClose: () => void;
  /** called after servers were added, so the list can refresh */
  onDone: () => void;
}

/** Add servers from the OpenSSH config file (~/.ssh/config). Only reads that file; passwords are never involved. */
export default function SshImport({ onClose, onDone }: SshImportProps) {
  const toast = useToast();
  const [hosts, setHosts] = useState<SshConfigHost[] | null>(null);
  const [pick, setPick] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api
      .sshConfigScan()
      .then((l) => {
        setHosts(l);
        setPick(new Set(l.filter((h) => !h.saved).map((h) => h.alias)));
      })
      .catch((e) => {
        toast(errText(e), "error");
        setHosts([]);
      });
  }, [toast]);

  const toggle = (alias: string) =>
    setPick((s) => {
      const n = new Set(s);
      n.has(alias) ? n.delete(alias) : n.add(alias);
      return n;
    });

  const run = async () => {
    setBusy(true);
    try {
      const r = await api.sshConfigImport([...pick]);
      toast(r.added ? `Added ${r.added} ${r.added === 1 ? "server" : "servers"}${r.skipped ? ` (${r.skipped} already saved)` : ""}.` : "Nothing new to add.");
      if (r.added) onDone();
      onClose();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      title="Import from SSH config"
      onClose={onClose}
      wide
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={busy || pick.size === 0} onClick={run}>
            {busy ? "Importing…" : `Add ${pick.size} ${pick.size === 1 ? "server" : "servers"}`}
          </button>
        </>
      }
    >
      {hosts === null ? (
        <p className="hint">Reading ~/.ssh/config…</p>
      ) : hosts.length === 0 ? (
        <p className="hint">No hosts found. EdgePane reads the Host entries in your ~/.ssh/config file (entries made only of wildcards are skipped).</p>
      ) : (
        <>
          <p className="hint">Servers with an IdentityFile sign in with that key file; the rest use your SSH agent. Jump hosts (ProxyJump) are added too.</p>
          <ul className="ssh-import-list">
            {hosts.map((h) => (
              <li key={h.alias}>
                <label className={h.saved ? "off" : ""}>
                  <input type="checkbox" checked={pick.has(h.alias)} disabled={h.saved} onChange={() => toggle(h.alias)} />
                  <span className="ssh-import-name">{h.alias}</span>
                  <span className="ssh-import-addr">
                    {h.user || "root"}@{h.host}
                    {h.port !== 22 ? `:${h.port}` : ""}
                  </span>
                  {h.proxyJump && <span className="pill">via {h.proxyJump}</span>}
                  {h.saved && <span className="pill ok">saved</span>}
                </label>
              </li>
            ))}
          </ul>
        </>
      )}
    </Modal>
  );
}
