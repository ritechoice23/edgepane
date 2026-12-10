import { useState } from "react";
import Modal from "../../components/Modal.tsx";
import { generatePassword, keyLines, validUsername } from "../users.ts";
import type { NewUser as NewUserReq, UserRow, UsersInfo } from "../../types/security.ts";

export interface NewUserForm {
  name: string;
  fullName: string;
  password: string;
  force: boolean;
  shell: string;
  admin: boolean;
  key: string;
  show: boolean;
}

export interface PasswordFormProps {
  name: string;
  onClose: () => void;
  onSave: (password: string, forceChange: boolean) => void;
}

export function PasswordForm({ name, onClose, onSave }: PasswordFormProps) {
  const [pw, setPw] = useState("");
  const [again, setAgain] = useState("");
  const [force, setForce] = useState(false);
  const [show, setShow] = useState(false);
  const ok = pw.length >= 1 && pw === again;
  return (
    <Modal
      title={`Set password for ${name}`}
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={() => onSave(pw, force)}>
            Set password
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field span2">
          <span>New password</span>
          <input autoFocus type={show ? "text" : "password"} className="mono" value={pw} onChange={(e) => setPw(e.target.value)} autoComplete="new-password" />
          {pw && pw.length < 8 && <em className="bad-text">Short passwords are easy to guess. Aim for 12 or more characters.</em>}
        </label>
        <label className="field span2">
          <span>Repeat it</span>
          <input type={show ? "text" : "password"} className="mono" value={again} onChange={(e) => setAgain(e.target.value)} autoComplete="new-password" />
          {again && pw !== again && <em className="bad-text">The passwords do not match.</em>}
        </label>
        <div className="field span2 row-inline">
          <button
            className="btn sm"
            onClick={() => {
              const g = generatePassword();
              setPw(g);
              setAgain(g);
              setShow(true);
            }}
          >
            Generate a strong one
          </button>
          <label className="check">
            <input type="checkbox" checked={show} onChange={(e) => setShow(e.target.checked)} /> Show
          </label>
        </div>
        <label className="check span2">
          <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} /> Make them choose a new password at next sign-in
        </label>
      </div>
    </Modal>
  );
}

export interface NewUserProps {
  info: UsersInfo;
  onClose: () => void;
  onSave: (req: NewUserReq) => void;
}

export function NewUser({ info, onClose, onSave }: NewUserProps) {
  const shells = info.shells.filter((s) => !/nologin|false/.test(s));
  const [f, setF] = useState<NewUserForm>({ name: "", fullName: "", password: "", force: false, shell: shells.includes("/bin/bash") ? "/bin/bash" : shells[0] || "/bin/sh", admin: false, key: "", show: false });
  const set = <K extends keyof NewUserForm>(k: K, v: NewUserForm[K]) => setF((p) => ({ ...p, [k]: v }));
  const taken = info.users.some((u) => u.name === f.name);
  const keyOk = !f.key.trim() || keyLines(f.key).length > 0;
  const ok = validUsername(f.name) && !taken && keyOk && !/[,:]/.test(f.fullName);
  return (
    <Modal
      title="New user"
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!ok} onClick={() => onSave({ name: f.name, fullName: f.fullName, shell: f.shell, password: f.password, admin: f.admin, groups: [], forceChange: f.force && !!f.password, key: f.key.trim() })}>
            Create user
          </button>
        </>
      }
    >
      <div className="form-grid">
        <label className="field">
          <span>Username</span>
          <input autoFocus className="mono" placeholder="deploy" value={f.name} onChange={(e) => set("name", e.target.value.trim())} />
          {f.name && !validUsername(f.name) && <em className="bad-text">Lowercase letters, numbers, - and _. Start with a letter.</em>}
          {taken && <em className="bad-text">That username is already taken.</em>}
        </label>
        <label className="field">
          <span>Full name (optional)</span>
          <input placeholder="Ada Lovelace" value={f.fullName} onChange={(e) => set("fullName", e.target.value)} />
        </label>
        <label className="field span2">
          <span>Password (optional)</span>
          <div className="row-inline">
            <input type={f.show ? "text" : "password"} className="mono" value={f.password} onChange={(e) => set("password", e.target.value)} autoComplete="new-password" />
            <button className="btn sm" onClick={() => setF((p) => ({ ...p, password: generatePassword(), show: true }))}>
              Generate
            </button>
          </div>
          <em>Leave empty for a key-only account that cannot sign in with a password.</em>
        </label>
        {f.password && (
          <label className="check span2">
            <input type="checkbox" checked={f.force} onChange={(e) => set("force", e.target.checked)} /> Must choose a new password at first sign-in
          </label>
        )}
        <label className="field">
          <span>Login shell</span>
          <select value={f.shell} onChange={(e) => set("shell", e.target.value)}>
            {shells.map((s) => (
              <option key={s}>{s}</option>
            ))}
          </select>
        </label>
        <div className="field">
          <span>Access level</span>
          <div className="seg">
            <button className={!f.admin ? "on" : ""} onClick={() => set("admin", false)}>
              Standard
            </button>
            <button className={f.admin ? "on" : ""} disabled={!info.adminGroup} onClick={() => set("admin", true)}>
              Administrator
            </button>
          </div>
        </div>
        <label className="field span2">
          <span>SSH public key (optional)</span>
          <textarea className="mono" rows={3} placeholder="ssh-ed25519 AAAA… name@laptop" value={f.key} onChange={(e) => set("key", e.target.value)} />
          {!keyOk && <em className="bad-text">That does not look like an SSH public key.</em>}
        </label>
      </div>
    </Modal>
  );
}

export interface KeyAddProps {
  onClose: () => void;
  onSave: (lines: string[]) => void;
}

export function KeyAdd({ onClose, onSave }: KeyAddProps) {
  const [text, setText] = useState("");
  const lines = keyLines(text);
  return (
    <Modal
      title="Add SSH key"
      form
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" disabled={!lines.length || lines.length !== text.split("\n").filter((l) => l.trim()).length} onClick={() => onSave(lines)}>
            Add {lines.length > 1 ? `${lines.length} keys` : "key"}
          </button>
        </>
      }
    >
      <p className="muted small">Paste the public key (the .pub file, never the private one). One key per line.</p>
      <textarea autoFocus className="mono raw-area" rows={5} placeholder="ssh-ed25519 AAAA… name@laptop" value={text} onChange={(e) => setText(e.target.value)} />
    </Modal>
  );
}

export interface DeleteUserProps {
  u: UserRow;
  busy?: boolean;
  onClose: () => void;
  onDelete: (removeHome: boolean) => void;
}

export function DeleteUser({ u, onClose, onDelete }: DeleteUserProps) {
  const [home, setHome] = useState(false);
  const [typed, setTyped] = useState("");
  return (
    <Modal
      title={`Delete ${u.name}?`}
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn danger-fill" disabled={typed !== u.name} onClick={() => onDelete(home)}>
            Delete user
          </button>
        </>
      }
    >
      <p className="muted">Their account and sudo rules are removed. Files they own stay on disk unless you delete the home folder too.</p>
      <label className="check">
        <input type="checkbox" checked={home} onChange={(e) => setHome(e.target.checked)} /> Also delete <code>{u.home}</code> and all its files
      </label>
      <label className="field">
        <span>Type <b>{u.name}</b> to confirm</span>
        <input autoFocus className="mono" value={typed} onChange={(e) => setTyped(e.target.value)} />
      </label>
    </Modal>
  );
}
