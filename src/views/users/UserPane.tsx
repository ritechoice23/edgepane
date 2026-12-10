import { useEffect, useState } from "react";
import { api, errText } from "../../api.ts";
import Modal from "../../components/Modal.tsx";
import { useToast } from "../../components/Toast.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { parseKeys, userStatus } from "../users.ts";
import type { Session } from "../../types/core.ts";
import type { UserRow, UsersInfo } from "../../types/security.ts";
import { Avatar, Row, Switch } from "./ui.tsx";
import { DeleteUser, KeyAdd, PasswordForm } from "./UserDialogs.tsx";

/** One authorized_keys entry as parsed by parseKeys. */
export interface SshKey {
  line: number;
  type: string;
  key: string;
  comment: string;
}

type UserDialog = null | "password" | "key" | "delete" | { removeKey: SshKey };

export interface UserPaneProps {
  u: UserRow;
  info: UsersInfo;
  session: Session;
  readOnly: boolean;
  reload: () => void;
  onDeleted: () => void;
}

export function UserPane({ u, info, session, readOnly, reload, onDeleted }: UserPaneProps) {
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
