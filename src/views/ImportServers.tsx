import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText, open } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { useVault } from "../components/Vault.tsx";
import type { ImportFound } from "../types/core.ts";

export interface ImportServersProps {
  onClose: () => void;
  /** called after servers were added, so the list can refresh */
  onDone: () => void;
}

/** One line of the preview, whichever source it came from. */
interface Row {
  key: string;
  name: string;
  addr: string;
  saved: boolean;
  via?: string;
  key_file?: boolean;
  /** the source holds a saved password for it */
  pw?: boolean;
}

interface Preview {
  rows: Row[];
  skipped: string[];
  /** passwords that could not be read */
  unreadable: number;
  notes: string[];
}

const addr = (user: string | null, host: string, port: number) => `${user || "root"}@${host}${port !== 22 ? `:${port}` : ""}`;

/**
 * Add servers from other tools. When it opens it looks in the places those tools keep their servers (the SSH config,
 * PuTTY, FileZilla) and opens on the first one that has something. Every source ends in the same checklist; nothing
 * is saved until "Add" is pressed, and passwords are never read.
 */
export default function ImportServers({ onClose, onDone }: ImportServersProps) {
  const toast = useToast();
  const vault = useVault();
  const [withPw, setWithPw] = useState(true);
  const [found, setFound] = useState<ImportFound[] | null>(null);
  const [tab, setTab] = useState("");
  const [file, setFile] = useState("");
  const [preview, setPreview] = useState<Preview | null>(null);
  const [pick, setPick] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);

  const load = useCallback(
    async (source: string, path?: string) => {
      setPreview(null);
      setPick(new Set());
      try {
        let p: Preview;
        if (source === "ssh") {
          const l = await api.sshConfigScan();
          p = { rows: l.map((h) => ({ key: h.alias, name: h.alias, addr: addr(h.user, h.host, h.port), saved: h.saved, via: h.proxyJump ? `via ${h.proxyJump}` : undefined, key_file: !!h.identityFile })), skipped: [], unreadable: 0, notes: [] };
        } else {
          const s = await api.importScan(source, path);
          p = { rows: s.candidates.map((c) => ({ key: String(c.index), name: c.name, addr: addr(c.user, c.host, c.port), saved: c.saved, key_file: !!c.keyPath, pw: c.hasPassword })), skipped: s.skipped, unreadable: s.passwordsUnreadable, notes: s.notes };
        }
        setPreview(p);
        setPick(new Set(p.rows.filter((r) => !r.saved).map((r) => r.key)));
      } catch (e) {
        toast(errText(e), "error");
        setPreview({ rows: [], skipped: [], unreadable: 0, notes: [] });
      }
    },
    [toast],
  );

  // look around once, then open on the first source that has servers
  useEffect(() => {
    api
      .importDiscover()
      .then((f) => {
        setFound(f);
        const first = f.find((x) => x.count > 0)?.id || "ssh";
        setTab(first);
        if (first !== "file") load(first);
        else setPreview({ rows: [], skipped: [], unreadable: 0, notes: [] });
      })
      .catch((e) => {
        toast(errText(e), "error");
        setFound([]);
      });
  }, [load, toast]);

  const choose = (id: string) => {
    setTab(id);
    if (id === "file") {
      if (file) load("file", file);
      else {
        setPreview({ rows: [], skipped: [], unreadable: 0, notes: [] });
        setPick(new Set());
      }
    } else load(id);
  };

  const browse = async () => {
    const f = await open({ multiple: false, title: "Choose a CSV or JSON file", filters: [{ name: "Server list", extensions: ["csv", "json", "txt", "tsv"] }] });
    if (typeof f === "string") {
      setFile(f);
      load("file", f);
    }
  };

  const toggle = (k: string) =>
    setPick((s) => {
      const n = new Set(s);
      n.has(k) ? n.delete(k) : n.add(k);
      return n;
    });

  const run = async () => {
    setBusy(true);
    try {
      // saved passwords go into the encrypted vault, so it has to be unlocked (or created) first
      const savePw = withPw && pickedPw > 0;
      if (savePw && !(await vault.require())) {
        toast("Nothing imported: the vault stayed locked.", "info");
        return;
      }
      const r = tab === "ssh" ? await api.sshConfigImport([...pick]) : await api.importCommit(tab, tab === "file" ? file : undefined, [...pick].map(Number), savePw);
      toast(r.added ? `Added ${r.added} ${r.added === 1 ? "server" : "servers"}${r.skipped ? ` (${r.skipped} already saved)` : ""}.` : "Nothing new to add.");
      if (r.added) onDone();
      onClose();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
    }
  };

  const current = found?.find((f) => f.id === tab);
  // how many of the ticked servers have a saved password in the source
  const pickedPw = preview ? preview.rows.filter((r) => r.pw && pick.has(r.key)).length : 0;
  const anyPw = !!preview && preview.rows.some((r) => r.pw && !r.saved);
  const hint = useMemo(() => {
    if (tab === "ssh") return "Servers with an IdentityFile sign in with that key file; the rest use your SSH agent. Jump hosts (ProxyJump) are added too.";
    return "Servers with a key file sign in with it; the rest use a saved password or ask for one when you connect.";
  }, [tab]);

  return (
    <Modal
      title="Import servers"
      onClose={onClose}
      className="import-dlg"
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
      {found === null ? (
        <p className="hint">Looking for servers in your other tools…</p>
      ) : (
        <>
          <div className="seg import-tabs" role="tablist">
            {found.map((f) => (
              <button key={f.id} role="tab" aria-selected={tab === f.id} className={tab === f.id ? "on" : ""} onClick={() => choose(f.id)}>
                {f.label}
                {f.count > 0 && <span className="import-count">{f.count}</span>}
              </button>
            ))}
          </div>
          {current && <p className="hint import-where">{current.detail}</p>}
          {tab === "file" && (
            <div className="import-file">
              <button className="btn" onClick={browse}>
                {file ? "Choose another file…" : "Choose file…"}
              </button>
              <span className="muted small">{file || "A CSV or JSON list of servers. Columns such as name, host, port, user and key are recognised."}</span>
            </div>
          )}
          {preview === null ? (
            <p className="hint">Reading…</p>
          ) : preview.rows.length === 0 ? (
            <p className="hint">{tab === "file" && !file ? "" : "No servers to import from here."}</p>
          ) : (
            <>
              <p className="hint">{hint}</p>
              <ul className="ssh-import-list">
                {preview.rows.map((r) => (
                  <li key={r.key}>
                    <label className={r.saved ? "off" : ""}>
                      <input type="checkbox" checked={pick.has(r.key)} disabled={r.saved} onChange={() => toggle(r.key)} />
                      <span className="ssh-import-name">{r.name}</span>
                      <span className="ssh-import-addr">{r.addr}</span>
                      {r.via && <span className="pill">{r.via}</span>}
                      {r.key_file && <span className="pill">key</span>}
                      {r.pw && <span className="pill">password</span>}
                      {r.saved && <span className="pill ok">saved</span>}
                    </label>
                  </li>
                ))}
              </ul>
            </>
          )}
          {anyPw && (
            <label className="import-pw">
              <input type="checkbox" checked={withPw} onChange={(e) => setWithPw(e.target.checked)} />
              <span>
                Also import saved passwords <em>({pickedPw} selected)</em>
                <small>They are kept in EdgePane's encrypted vault, never in the server list.</small>
              </span>
            </label>
          )}
          {preview && preview.unreadable > 0 && <p className="hint">{preview.unreadable} saved {preview.unreadable === 1 ? "password" : "passwords"} could not be read because {preview.unreadable === 1 ? "it is" : "they are"} protected by a master password in the other app.</p>}
          {preview?.notes.map((n) => (
            <p key={n} className="hint">
              {n}
            </p>
          ))}
          {preview && preview.skipped.length > 0 && (
            <details className="import-skipped">
              <summary>{preview.skipped.length} left out</summary>
              <ul>
                {preview.skipped.map((s) => (
                  <li key={s}>{s}</li>
                ))}
              </ul>
            </details>
          )}
        </>
      )}
    </Modal>
  );
}
