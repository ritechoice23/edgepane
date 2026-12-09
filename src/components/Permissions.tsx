import { useEffect, useState } from "react";
import { api, errText } from "../api.ts";
import Modal from "./Modal.tsx";
import type { Names, PathInfo } from "../types/security.ts";
import { PRESETS, bitsToMode, describeMode, isWorldWritable, modeToBits, validMode } from "../views/perms.ts";

interface RwxBits {
  r: boolean;
  w: boolean;
  x: boolean;
}

type PermClass = "u" | "g" | "o";
type PermBit = keyof RwxBits;
type PermSpecial = "suid" | "sgid" | "sticky";

interface RowProps {
  label: string;
  bits: RwxBits;
  onChange: (bit: PermBit, on: boolean) => void;
}

function Row({ label, bits, onChange }: RowProps) {
  return (
    <>
      <span>{label}</span>
      {(["r", "w", "x"] as const).map((k) => (
        <label key={k}>
          <input type="checkbox" checked={bits[k]} onChange={(e) => onChange(k, e.target.checked)} />
        </label>
      ))}
    </>
  );
}

/** Files "Permissions…" dialog: owner, group and a read/write/run grid, explained in plain words. */
export interface PermissionsProps {
  /** connection id */
  id: string;
  path: string;
  /** display name for the title */
  name: string;
  sudo: boolean;
  onClose: () => void;
  /** called after the change was applied */
  onDone: () => void;
}

export default function Permissions({ id, path, name, sudo, onClose, onDone }: PermissionsProps) {
  const [info, setInfo] = useState<PathInfo | null>(null);
  const [names, setNames] = useState<Names>({ users: [], groups: [] });
  const [error, setError] = useState("");
  const [mode, setMode] = useState("");
  const [owner, setOwner] = useState("");
  const [group, setGroup] = useState("");
  const [recursive, setRecursive] = useState(false);
  const [adv, setAdv] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api
      .pathInfo(id, path, sudo)
      .then((i) => {
        setInfo(i);
        setMode(i.mode);
        setOwner(i.owner);
        setGroup(i.group);
        setAdv(i.mode.length === 4 && i.mode[0] !== "0");
      })
      .catch((e) => setError(errText(e)));
    api.namesList(id).then(setNames).catch(() => {});
  }, [id, path, sudo]);

  if (!info) {
    return (
      <Modal title={`Permissions · ${name}`} onClose={onClose}>
        {error ? <div className="error-box">{error}</div> : <p className="muted">Reading…</p>}
      </Modal>
    );
  }

  const bits = modeToBits(mode);
  const setBit = (cls: PermClass, k: PermBit, v: boolean) => setMode(bitsToMode({ ...bits, [cls]: { ...bits[cls], [k]: v } }));
  const setSpecial = (k: PermSpecial, v: boolean) => setMode(bitsToMode({ ...bits, [k]: v }));
  const modeOk = validMode(mode);
  const changed = mode !== info.mode || owner !== info.owner || group !== info.group;

  const save = async () => {
    setBusy(true);
    setError("");
    try {
      await api.pathPerms(id, path, mode !== info.mode ? mode : null, owner !== info.owner ? owner : null, group !== info.group ? group : null, recursive, sudo);
      onDone();
    } catch (e) {
      const t = errText(e);
      setError(/not permitted/i.test(t) && !sudo ? `${t}\nTurn on Sudo in the menu bar to change files you do not own.` : t);
      setBusy(false);
    }
  };

  return (
    <Modal
      title={`Permissions · ${name}`}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!changed || !modeOk || busy} onClick={save}>
            {busy ? "Applying…" : "Apply"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field">
          <span>Owner</span>
          <input list="perm-users" value={owner} onChange={(e) => setOwner(e.target.value.trim())} />
          <datalist id="perm-users">
            {names.users.map((n) => (
              <option key={n} value={n} />
            ))}
          </datalist>
        </label>
        <label className="field">
          <span>Group</span>
          <input list="perm-groups" value={group} onChange={(e) => setGroup(e.target.value.trim())} />
          <datalist id="perm-groups">
            {names.groups.map((n) => (
              <option key={n} value={n} />
            ))}
          </datalist>
        </label>

        <div className="field span2">
          <span>Quick setup</span>
          <div className="perm-presets">
            {PRESETS.map((p) => (
              <button key={p.id} className={`btn sm ${mode === (info.is_dir ? p.dir : p.file) ? "primary" : ""}`} title={p.hint} onClick={() => setMode(info.is_dir ? p.dir : p.file)}>
                {p.label}
              </button>
            ))}
          </div>
        </div>

        <div className="field span2">
          <span>Who can do what</span>
          <div className="perm-grid">
            <b />
            <b>{info.is_dir ? "See inside" : "Read"}</b>
            <b>{info.is_dir ? "Add / remove" : "Write"}</b>
            <b>{info.is_dir ? "Open" : "Run"}</b>
            {([
              ["u", "Owner"],
              ["g", "Group"],
              ["o", "Everyone"],
            ] as const).map(([cls, label]) => (
              <Row key={cls} label={label} bits={bits[cls]} onChange={(k, v) => setBit(cls, k, v)} />
            ))}
          </div>
        </div>

        <div className="field span2 perm-sum">
          <b>{modeOk ? mode : "—"}</b>
          {modeOk &&
            describeMode(mode, info.is_dir).map(([who, what]) => (
              <span key={who} className="muted">
                {who} {what}
              </span>
            ))}
        </div>

        {modeOk && isWorldWritable(mode) && <div className="warn-box span2">Anyone with an account on this server can change this {info.is_dir ? "folder" : "file"}. That is rarely what you want.</div>}

        <div className="field span2">
          <button className="set-reset" onClick={() => setAdv(!adv)}>
            {adv ? "Hide" : "Show"} advanced
          </button>
          {adv && (
            <div className="row-inline">
              <label className="check">
                <input type="checkbox" checked={bits.suid} onChange={(e) => setSpecial("suid", e.target.checked)} /> Run as owner (setuid)
              </label>
              <label className="check">
                <input type="checkbox" checked={bits.sgid} onChange={(e) => setSpecial("sgid", e.target.checked)} /> {info.is_dir ? "New files inherit group" : "Run as group"} (setgid)
              </label>
              <label className="check">
                <input type="checkbox" checked={bits.sticky} onChange={(e) => setSpecial("sticky", e.target.checked)} /> Only owners delete (sticky)
              </label>
              <input className="mono" style={{ width: 80 }} value={mode} onChange={(e) => setMode(e.target.value.replace(/[^0-7]/g, "").slice(0, 4))} aria-label="Octal mode" />
            </div>
          )}
        </div>

        {info.is_dir && (
          <label className="check span2">
            <input type="checkbox" checked={recursive} onChange={(e) => setRecursive(e.target.checked)} /> Apply to everything inside this folder
          </label>
        )}
        {recursive && <div className="warn-box span2">Applies the same permissions to every file and subfolder, including ones that should stay private or runnable. Use carefully.</div>}
        {error && <div className="error-box pre span2">{error}</div>}
      </div>
    </Modal>
  );
}
