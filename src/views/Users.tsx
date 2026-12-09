import { useCallback, useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import Modal from "../components/Modal.tsx";
import { useToast } from "../components/Toast.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { generatePassword, initials, keyLines, parseKeys, userStatus, validUsername, hue } from "./users.ts";
import { validAddr } from "./firewall.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { Session } from "../types/core.ts";
import type { Activity as ActivityData, GroupRow, NewUser as NewUserReq, UserRow, UsersInfo } from "../types/security.ts";

/** One authorized_keys entry as parsed by parseKeys. */
interface SshKey {
  line: number;
  type: string;
  key: string;
  comment: string;
}

type UserDialog = null | "password" | "key" | "delete" | { removeKey: SshKey };
type UsersTab = "users" | "groups" | "activity";
type UserFilter = "people" | "system" | "all";

interface NewUserForm {
  name: string;
  fullName: string;
  password: string;
  force: boolean;
  shell: string;
  admin: boolean;
  key: string;
  show: boolean;
}

const Avatar = ({ name, size = 38 }: { name: string; size?: number }) => (
  <div className="usr-avatar" style={{ width: size, height: size, fontSize: size * 0.4, background: `linear-gradient(145deg, hsl(${hue(name)} 70% 58%), hsl(${hue(name) + 30} 65% 42%))` }}>
    {initials(name)}
  </div>
);

export interface RowProps {
  title: string;
  help?: string;
  children: ReactNode;
  danger?: boolean;
}

function Row({ title, help, children, danger }: RowProps) {
  return (
    <div className="set-row">
      <div>
        <div className={`set-name ${danger ? "bad-text" : ""}`}>{title}</div>
        {help && <div className="set-help">{help}</div>}
      </div>
      <div className="set-control">{children}</div>
    </div>
  );
}

export interface SwitchProps {
  on: boolean;
  onChange: (on: boolean) => void;
  disabled?: boolean;
  label: string;
}

const Switch = ({ on, onChange, disabled, label }: SwitchProps) => (
  <button className={`switch ${on ? "on" : ""}`} disabled={disabled} onClick={() => onChange(!on)} aria-label={label} role="switch" aria-checked={on}>
    <i />
  </button>
);

// ---------------------------------------------------------------- password

export interface PasswordFormProps {
  name: string;
  onClose: () => void;
  onSave: (password: string, forceChange: boolean) => void;
}

function PasswordForm({ name, onClose, onSave }: PasswordFormProps) {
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

// ---------------------------------------------------------------- new user

export interface NewUserProps {
  info: UsersInfo;
  onClose: () => void;
  onSave: (req: NewUserReq) => void;
}

function NewUser({ info, onClose, onSave }: NewUserProps) {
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

// ---------------------------------------------------------------- one user

export interface KeyAddProps {
  onClose: () => void;
  onSave: (lines: string[]) => void;
}

function KeyAdd({ onClose, onSave }: KeyAddProps) {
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

export interface UserPaneProps {
  u: UserRow;
  info: UsersInfo;
  session: Session;
  readOnly: boolean;
  reload: () => void;
  onDeleted: () => void;
}

function UserPane({ u, info, session, readOnly, reload, onDeleted }: UserPaneProps) {
  const toast = useToast();
  const id = session.id;
  const me = u.name === session.user;
  const self = me && !session.isRoot;
  const [busy, setBusy] = useState(false);
  const [dlg, setDlg] = useState<UserDialog>(null);
  const [full, setFull] = useState(u.fullName);
  const [shell, setShell] = useState(u.shell);
  const [keys, setKeys] = useState<string | null>(null); // raw authorized_keys text
  const [groups, setGroups] = useState(u.groups.filter((g) => g !== info.adminGroup));
  const [showSys, setShowSys] = useState(false);
  const st = userStatus(u);

  useEffect(() => {
    let live = true;
    api.sshKeysRead(id, u.name).then((t) => live && setKeys(t)).catch(() => live && setKeys(""));
    return () => {
      live = false;
    };
  }, [id, u.name, u.keys]);

  const act = async (fn: () => Promise<unknown>, ok?: string, after?: () => void) => {
    setBusy(true);
    try {
      await fn();
      if (ok) toast(ok);
      after?.();
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      setBusy(false);
      reload();
    }
  };

  const dirtyAccount = full !== u.fullName || shell !== u.shell;
  const baseGroups = u.groups.filter((g) => g !== info.adminGroup);
  const dirtyGroups = groups.slice().sort().join() !== baseGroups.slice().sort().join();
  const full_groups = (g: string[]) => (u.admin && info.adminGroup && u.groups.includes(info.adminGroup) ? [...g, info.adminGroup] : g);
  const shells = [...new Set([u.shell, ...info.shells])].filter(Boolean);

  const toggleAdmin = (on: boolean) => {
    const next = on ? [...u.groups, info.adminGroup] : u.groups.filter((g) => g !== info.adminGroup);
    act(() => api.userSetGroups(id, u.name, next), on ? `${u.name} is now an administrator` : `${u.name} is now a standard user`);
  };

  const keyList = keys == null ? [] : parseKeys(keys);
  const writeKeys = (text: string, ok: string) => act(async () => { await api.sshKeysWrite(id, u.name, text); setKeys(text); }, ok);
  const removeKey = (k: SshKey) => {
    if (keys === null) return;
    const lines = keys.split("\n");
    lines.splice(k.line, 1);
    writeKeys(lines.join("\n"), "Key removed");
  };

  const groupChoices = info.groups.filter((g) => (showSys || !g.system || groups.includes(g.name)) && g.name !== u.primaryGroup && g.name !== info.adminGroup);

  return (
    <div className="usr-pane">
      <div className="usr-head">
        <Avatar name={u.name} size={56} />
        <div className="grow">
          <h2>
            {u.fullName || u.name} {me && <span className="pill ok">You</span>}
          </h2>
          <div className="muted mono">
            {u.name} · uid {u.uid} · {u.home}
          </div>
        </div>
        <span className={`pill ${st.tone}`}>{st.label}</span>
      </div>

      {st.warn && <div className="warn-box">{st.warn}</div>}

      <div className="set-group">
        <h4>Account</h4>
        <div className="set-card">
          <Row title="Full name">
            <input value={full} disabled={readOnly} onChange={(e) => setFull(e.target.value)} className="usr-input" />
          </Row>
          <Row title="Login shell" help={u.canLogin ? "" : "This account cannot open a shell, which is normal for service accounts."}>
            <select value={shell} disabled={readOnly} onChange={(e) => setShell(e.target.value)}>
              {shells.map((s) => (
                <option key={s}>{s}</option>
              ))}
            </select>
          </Row>
          {dirtyAccount && (
            <div className="set-row">
              <span className="grow" />
              <button className="btn" onClick={() => (setFull(u.fullName), setShell(u.shell))}>
                Revert
              </button>
              <button className="btn primary" disabled={busy || /[,:]/.test(full)} onClick={() => act(() => api.userUpdate(id, u.name, full, shell), "Saved")}>
                Save
              </button>
            </div>
          )}
        </div>
      </div>

      <div className="set-group">
        <h4>Access</h4>
        <div className="set-card">
          <Row title="Administrator" help={info.adminGroup ? `Can run any command as root with sudo (member of “${info.adminGroup}”).` : "This server has no sudo, wheel or admin group."}>
            <Switch on={u.admin} disabled={readOnly || busy || !info.adminGroup || self || u.uid === 0} onChange={toggleAdmin} label="Administrator" />
          </Row>
          {u.admin && (
            <Row title="No password for sudo" help={u.nopasswd ? "Runs sudo without asking. Convenient for automation, risky if the account is compromised." : "sudo asks for this user's password."}>
              <Switch on={u.nopasswd} disabled={readOnly || busy || (self && u.nopasswd)} onChange={(v) => act(() => api.userNopasswd(id, u.name, v), v ? "Passwordless sudo on" : "Passwordless sudo off")} label="Passwordless sudo" />
            </Row>
          )}
          <Row title="Account enabled" help={me ? "You are signed in with this account, so it can't be turned off here." : "Turn off to block every sign-in, including SSH keys, and end active sessions."}>
            <Switch on={!st.disabled} disabled={readOnly || busy || me} onChange={(v) => act(() => api.userSetEnabled(id, u.name, v), v ? "Account enabled" : "Account disabled")} label="Account enabled" />
          </Row>
        </div>
      </div>

      <div className="set-group">
        <h4>Password</h4>
        <div className="set-card">
          <Row title={st.password} help="Passwords are never shown. You can only set a new one.">
            <button className="btn" disabled={readOnly || busy} onClick={() => setDlg("password")}>
              Set password…
            </button>
          </Row>
        </div>
      </div>

      <div className="set-group">
        <h4>SSH keys</h4>
        <div className="set-card">
          {keys == null && <div className="set-row muted">Reading keys…</div>}
          {keys != null && keyList.length === 0 && <div className="set-row muted">No keys. This user can only sign in with a password.</div>}
          {keyList.map((k) => (
            <div key={k.line} className="set-row">
              <div className="usr-key">
                <div className="set-name">
                  {k.comment || "(no label)"} <span className="pill">{k.type.replace(/^ssh-/, "")}</span>
                </div>
                <div className="set-help mono">…{k.key.slice(-18)}</div>
              </div>
              <button className="tbtn danger" disabled={readOnly || busy} title="Remove key" onClick={() => setDlg({ removeKey: k })}>
                <UiIcon name="trash" size={15} />
              </button>
            </div>
          ))}
          <div className="set-row">
            <span className="grow" />
            <button className="btn" disabled={readOnly || busy || keys == null} onClick={() => setDlg("key")}>
              <UiIcon name="plus" size={13} stroke={2.2} /> Add key
            </button>
          </div>
        </div>
      </div>

      <div className="set-group">
        <h4>Groups</h4>
        <div className="set-card pad">
          <div className="muted small usr-main-group">
            Main group: <b>{u.primaryGroup || u.gid}</b>
          </div>
          <div className="usr-groups">
            {groupChoices.map((g) => (
              <label key={g.name} className={`usr-gchip ${groups.includes(g.name) ? "on" : ""}`}>
                <input type="checkbox" disabled={readOnly} checked={groups.includes(g.name)} onChange={(e) => setGroups((l) => (e.target.checked ? [...l, g.name] : l.filter((x) => x !== g.name)))} />
                {g.name}
              </label>
            ))}
            {groupChoices.length === 0 && <span className="muted small">No other groups yet. Create one in the Groups tab.</span>}
          </div>
          <div className="usr-gfoot">
            <label className="check small">
              <input type="checkbox" checked={showSys} onChange={(e) => setShowSys(e.target.checked)} /> Show system groups
            </label>
            <span className="grow" />
            {dirtyGroups && (
              <>
                <button className="btn" onClick={() => setGroups(baseGroups)}>
                  Revert
                </button>
                <button className="btn primary" disabled={busy} onClick={() => act(() => api.userSetGroups(id, u.name, full_groups(groups)), "Groups updated")}>
                  Save groups
                </button>
              </>
            )}
          </div>
        </div>
      </div>

      {!u.system && u.uid !== 0 && (
        <div className="set-group">
          <h4>Danger zone</h4>
          <div className="set-card">
            <Row title="Delete this user" help={me ? "You can't delete the account you are signed in with." : "Removes the account. You can also delete their home folder."} danger>
              <button className="btn danger" disabled={readOnly || busy || me} onClick={() => setDlg("delete")}>
                Delete…
              </button>
            </Row>
          </div>
        </div>
      )}

      {dlg === "password" && (
        <PasswordForm
          name={u.name}
          onClose={() => setDlg(null)}
          onSave={(pw, force) => {
            setDlg(null);
            act(() => api.userPassword(id, u.name, pw, force), "Password changed");
          }}
        />
      )}
      {dlg === "key" && (
        <KeyAdd
          onClose={() => setDlg(null)}
          onSave={(lines) => {
            setDlg(null);
            writeKeys([...(keys || "").split("\n").filter((l) => l.trim()), ...lines].join("\n"), "Key added");
          }}
        />
      )}
      {typeof dlg === "object" && dlg !== null && (
        <Modal
          title="Remove this SSH key?"
          onClose={() => setDlg(null)}
          footer={
            <>
              <button className="btn" onClick={() => setDlg(null)}>
                Cancel
              </button>
              <button
                className="btn danger-fill"
                onClick={() => {
                  const k = dlg.removeKey;
                  setDlg(null);
                  removeKey(k);
                }}
              >
                Remove key
              </button>
            </>
          }
        >
          <p className="muted">
            “{dlg.removeKey.comment || "this key"}” will no longer be able to sign in as {u.name}.
            {me && keyList.length === 1 && " This is your only key; if the server does not allow passwords you could be locked out."}
          </p>
        </Modal>
      )}
      {dlg === "delete" && <DeleteUser u={u} busy={busy} onClose={() => setDlg(null)} onDelete={(home) => (setDlg(null), act(() => api.userDelete(id, u.name, home), `${u.name} deleted`, onDeleted))} />}
    </div>
  );
}

export interface DeleteUserProps {
  u: UserRow;
  busy?: boolean;
  onClose: () => void;
  onDelete: (removeHome: boolean) => void;
}

function DeleteUser({ u, onClose, onDelete }: DeleteUserProps) {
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

// ------------------------------------------------------------------ groups

export interface GroupMembersProps {
  g: GroupRow;
  info: UsersInfo;
  onClose: () => void;
  onSave: (members: string[]) => void;
}

function GroupMembers({ g, info, onClose, onSave }: GroupMembersProps) {
  const candidates = info.users.filter((u) => !u.system || g.members.includes(u.name) || u.uid === 0);
  const [sel, setSel] = useState(g.members);
  return (
    <Modal
      title={`Members of ${g.name}`}
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn primary" onClick={() => onSave(sel)}>
            Save
          </button>
        </>
      }
    >
      <div className="usr-groups">
        {candidates.map((u) => (
          <label key={u.name} className={`usr-gchip ${sel.includes(u.name) ? "on" : ""}`}>
            <input type="checkbox" checked={sel.includes(u.name)} onChange={(e) => setSel((l) => (e.target.checked ? [...l, u.name] : l.filter((x) => x !== u.name)))} />
            {u.name}
          </label>
        ))}
      </div>
      {g.name === info.adminGroup && <p className="warn-box">Members of this group can run any command as root.</p>}
    </Modal>
  );
}

export interface GroupsProps {
  info: UsersInfo;
  session: Session;
  readOnly: boolean;
  reload: () => void;
}

function Groups({ info, session, readOnly, reload }: GroupsProps) {
  const toast = useToast();
  const id = session.id;
  const [showSys, setShowSys] = useState(false);
  const [edit, setEdit] = useState<GroupRow | null>(null);
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [del, setDel] = useState<GroupRow | null>(null);
  const run = async (fn: () => Promise<unknown>, ok: string) => {
    try {
      await fn();
      toast(ok);
    } catch (e) {
      toast(errText(e), "error");
    } finally {
      reload();
    }
  };
  const list = info.groups.filter((g) => showSys || !g.system || g.name === info.adminGroup);
  return (
    <div className="usr-groups-tab">
      <div className="cron-bar">
        <label className="check">
          <input type="checkbox" checked={showSys} onChange={(e) => setShowSys(e.target.checked)} /> Show system groups
        </label>
        <button className="btn primary" disabled={readOnly} onClick={() => setCreating(true)}>
          <UiIcon name="plus" size={13} stroke={2.2} /> New group
        </button>
      </div>
      <div className="cron-list">
        {list.map((g) => (
          <div key={g.name} className="cron-row">
            <div className="usr-gicon">
              <UiIcon name="users" size={18} />
            </div>
            <div className="cron-main">
              <div className="cron-when">
                {g.name} {g.name === info.adminGroup && <span className="pill warn">administrators</span>} <span className="cron-note">· gid {g.gid}</span>
              </div>
              <div className="cron-cmd">{g.members.length ? g.members.join(", ") : "No members"}</div>
            </div>
            <button className="btn sm" disabled={readOnly} onClick={() => setEdit(g)}>
              Members…
            </button>
            {!g.system && (
              <button className="tbtn danger" disabled={readOnly} title="Delete group" onClick={() => setDel(g)}>
                <UiIcon name="trash" size={15} />
              </button>
            )}
          </div>
        ))}
      </div>
      {edit && (
        <GroupMembers
          g={edit}
          info={info}
          onClose={() => setEdit(null)}
          onSave={(m) => {
            const g = edit;
            setEdit(null);
            run(() => api.groupMembers(id, g.name, m), "Members updated");
          }}
        />
      )}
      {creating && (
        <Modal
          title="New group"
          onClose={() => setCreating(false)}
          footer={
            <>
              <button className="btn" onClick={() => setCreating(false)}>
                Cancel
              </button>
              <button
                className="btn primary"
                disabled={!validUsername(name) || info.groups.some((g) => g.name === name)}
                onClick={() => {
                  setCreating(false);
                  run(() => api.groupCreate(id, name), `Group ${name} created`);
                  setName("");
                }}
              >
                Create
              </button>
            </>
          }
        >
          <label className="field">
            <span>Group name</span>
            <input autoFocus className="mono" placeholder="developers" value={name} onChange={(e) => setName(e.target.value.trim())} />
            {name && !validUsername(name) && <em className="bad-text">Lowercase letters, numbers, - and _.</em>}
          </label>
        </Modal>
      )}
      {del && (
        <Modal
          title={`Delete group ${del.name}?`}
          onClose={() => setDel(null)}
          footer={
            <>
              <button className="btn" onClick={() => setDel(null)}>
                Cancel
              </button>
              <button
                className="btn danger-fill"
                onClick={() => {
                  const g = del;
                  setDel(null);
                  run(() => api.groupDelete(id, g.name), "Group deleted");
                }}
              >
                Delete group
              </button>
            </>
          }
        >
          <p className="muted">Members lose any access this group gave them. Files owned by the group keep working but show a number instead of a name.</p>
        </Modal>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- activity

async function blockAddress(id: string, ip: string) {
  const fw = await api.fwStatus(id);
  if (fw.backend === "none") throw new Error("No firewall is installed. Open the Firewall app to install one.");
  await api.fwAdd(id, fw.backend, fw.zone, { action: "deny", direction: "in", proto: "", port: "", from: ip, comment: "Blocked after failed logins" });
}

export interface ActivityProps {
  session: Session;
  active: boolean;
}

function Activity({ session, active }: ActivityProps) {
  const toast = useToast();
  const id = session.id;
  const [data, setData] = useState<ActivityData | null>(null);
  const [error, setError] = useState("");
  const [block, setBlock] = useState<string | null>(null);
  const load = useCallback(async () => {
    try {
      setData(await api.loginActivity(id));
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);
  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const attackers = useMemo(() => {
    const m = new Map<string, { host: string; count: number; users: Set<string>; last: string }>();
    for (const f of data?.failed || []) {
      const e = m.get(f.host) || { host: f.host, count: 0, users: new Set<string>(), last: f.when };
      e.count++;
      e.users.add(f.user);
      m.set(f.host, e);
    }
    return [...m.values()].filter((e) => e.host).sort((a, b) => b.count - a.count).slice(0, 12);
  }, [data]);

  if (!data) return <div className="empty-state">{error || "Reading sign-in history…"}</div>;
  const now = data.recent.filter((r) => r.active);
  return (
    <div className="usr-activity">
      {error && <div className="error-box">{error}</div>}
      <div className="set-group">
        <h4>Signed in now</h4>
        <div className="set-card">
          {now.length === 0 && <div className="set-row muted">No one else is signed in.</div>}
          {now.map((r, i) => (
            <div key={i} className="set-row">
              <div>
                <div className="set-name">
                  <span className="dot ok" /> {r.user}
                </div>
                <div className="set-help">
                  {r.tty}
                  {r.host && ` · from ${r.host}`} · since {r.when}
                </div>
              </div>
            </div>
          ))}
        </div>
      </div>

      <div className="set-group">
        <h4>Failed sign-in attempts</h4>
        <div className="set-card">
          {attackers.length === 0 && <div className="set-row muted">No failed attempts recorded. That is good news, or this server does not keep a record.</div>}
          {attackers.map((a) => (
            <div key={a.host} className="set-row">
              <div>
                <div className="set-name mono">{a.host}</div>
                <div className="set-help">
                  {a.count} attempt{a.count === 1 ? "" : "s"} · tried {[...a.users].slice(0, 4).join(", ")}
                  {a.users.size > 4 && ` and ${a.users.size - 4} more`}
                </div>
              </div>
              <button className="btn sm danger" disabled={!validAddr(a.host)} onClick={() => setBlock(a.host)}>
                Block address…
              </button>
            </div>
          ))}
        </div>
      </div>

      <div className="set-group">
        <h4>Recent sign-ins</h4>
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>User</th>
                <th>From</th>
                <th>Terminal</th>
                <th>When</th>
              </tr>
            </thead>
            <tbody>
              {data.recent.slice(0, 40).map((r, i) => (
                <tr key={i}>
                  <td>
                    <b>{r.user}</b>
                  </td>
                  <td className="mono muted">{r.host || "local"}</td>
                  <td className="muted">{r.tty}</td>
                  <td>
                    {r.when} {r.active && <span className="pill ok">active</span>}
                  </td>
                </tr>
              ))}
              {data.recent.length === 0 && (
                <tr>
                  <td colSpan={4} className="empty">
                    No sign-ins recorded.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>

      {block && (
        <Modal
          title={`Block ${block}?`}
          onClose={() => setBlock(null)}
          footer={
            <>
              <button className="btn" onClick={() => setBlock(null)}>
                Cancel
              </button>
              <button
                className="btn danger-fill"
                onClick={async () => {
                  const ip = block;
                  setBlock(null);
                  try {
                    await blockAddress(id, ip);
                    toast(`Blocked ${ip}. See it in Firewall.`);
                  } catch (e) {
                    toast(errText(e), "error");
                  }
                }}
              >
                Block address
              </button>
            </>
          }
        >
          <p className="muted">Adds a firewall rule that drops all incoming traffic from this address. Make sure it is not your own address, or you will lose access.</p>
        </Modal>
      )}
    </div>
  );
}

// -------------------------------------------------------------------- app

export interface UsersProps extends Pick<AppViewProps, "session" | "active"> {}

const USER_TABS: ReadonlyArray<readonly [UsersTab, string]> = [
  ["users", "Users"],
  ["groups", "Groups"],
  ["activity", "Activity"],
];
const USER_FILTERS: ReadonlyArray<readonly [UserFilter, string]> = [
  ["people", "People"],
  ["system", "System"],
  ["all", "All"],
];

export default function Users({ session, active }: UsersProps) {
  const toast = useToast();
  const id = session.id;
  const [info, setInfo] = useState<UsersInfo | null>(null);
  const [error, setError] = useState("");
  const [tab, setTab] = useState<UsersTab>("users");
  const [filter, setFilter] = useState<UserFilter>("people");
  const [q, setQ] = useState("");
  const [sel, setSel] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);

  const load = useCallback(async () => {
    try {
      setInfo(await api.usersList(id));
      setError("");
    } catch (e) {
      setError(errText(e));
    }
  }, [id]);

  useEffect(() => {
    if (active) load();
  }, [active, load]);

  const list = useMemo(
    () => (info?.users || []).filter((u) => (filter === "all" || (filter === "system") === u.system) && `${u.name} ${u.fullName}`.toLowerCase().includes(q.toLowerCase())),
    [info, filter, q]
  );
  const current = info?.users.find((u) => u.name === sel) || null;
  useEffect(() => {
    if (info && !current && list.length) setSel((list.find((u) => u.name === session.user) || list[0]).name);
  }, [info, current, list, session.user]);

  if (!info) {
    return (
      <div className="page">
        {error ? <div className="error-box pre">{error}</div> : <div className="empty-state">Reading users…</div>}
        {error && (
          <button className="btn" onClick={load}>
            Try again
          </button>
        )}
      </div>
    );
  }

  const create = async (req: NewUserReq) => {
    setCreating(false);
    try {
      await api.userCreate(id, req);
      toast(`${req.name} created`);
      await load();
      setSel(req.name);
      setFilter("people");
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const admins = info.users.filter((u) => u.admin && !u.system).length;
  const weak = info.users.filter((u) => u.state === "empty").length;

  return (
    <div className="usr">
      <div className="usr-top">
        <div className="seg">
          {USER_TABS.map(([k, t]) => (
            <button key={k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
              {t}
            </button>
          ))}
        </div>
        <span className="muted small">
          {info.users.filter((u) => !u.system).length} people · {admins} administrator{admins === 1 ? "" : "s"}
        </span>
        <span className="grow" />
        <button className="btn" onClick={load}>
          <UiIcon name="refresh" size={14} /> Refresh
        </button>
        {tab === "users" && (
          <button className="btn primary" disabled={info.limited} onClick={() => setCreating(true)}>
            <UiIcon name="plus" size={13} stroke={2.2} /> New user
          </button>
        )}
      </div>
      {info.limited && <div className="warn-box usr-banner">Read-only: administrator access isn't available for this connection. Sign in as root or with a sudo password to make changes.</div>}
      {weak > 0 && <div className="error-box usr-banner">{weak} account{weak === 1 ? " has" : "s have"} an empty password, which lets anyone sign in. Set a password or disable it.</div>}
      {error && <div className="error-box usr-banner">{error}</div>}

      {tab === "users" && (
        <div className="usr-body">
          <aside className="usr-side">
            <input className="search full-input" placeholder="Search users…" value={q} onChange={(e) => setQ(e.target.value)} />
            <div className="seg usr-seg">
              {USER_FILTERS.map(([k, t]) => (
                <button key={k} className={filter === k ? "on" : ""} onClick={() => setFilter(k)}>
                  {t}
                </button>
              ))}
            </div>
            <div className="usr-list">
              {list.map((u) => {
                const st = userStatus(u);
                return (
                  <button key={u.name} className={`usr-item ${sel === u.name ? "on" : ""}`} onClick={() => setSel(u.name)}>
                    <Avatar name={u.name} />
                    <div className="usr-item-main">
                      <b>{u.fullName || u.name}</b>
                      <small>
                        {u.name}
                        {u.lastLogin ? ` · ${u.lastLogin}` : ""}
                      </small>
                    </div>
                    {u.admin && <span className="pill warn">admin</span>}
                    {st.disabled && <span className="pill bad">off</span>}
                  </button>
                );
              })}
              {list.length === 0 && <div className="empty-state">No users match.</div>}
            </div>
          </aside>
          <main className="usr-main">{current ? <UserPane key={current.name} u={current} info={info} session={session} readOnly={info.limited} reload={load} onDeleted={() => setSel(null)} /> : <div className="empty-state">Select a user</div>}</main>
        </div>
      )}
      {tab === "groups" && (
        <div className="usr-scroll">
          <Groups info={info} session={session} readOnly={info.limited} reload={load} />
        </div>
      )}
      {tab === "activity" && (
        <div className="usr-scroll">
          <Activity session={session} active={active && tab === "activity"} />
        </div>
      )}
      {creating && <NewUser info={info} onClose={() => setCreating(false)} onSave={create} />}
    </div>
  );
}
