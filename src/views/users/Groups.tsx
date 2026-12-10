import { useState } from "react";
import { api, errText } from "../../api.ts";
import Modal from "../../components/Modal.tsx";
import { useToast } from "../../components/Toast.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { validUsername } from "../users.ts";
import type { Session } from "../../types/core.ts";
import type { GroupRow, UsersInfo } from "../../types/security.ts";

export interface GroupMembersProps {
  g: GroupRow;
  info: UsersInfo;
  onClose: () => void;
  onSave: (members: string[]) => void;
}

export function GroupMembers({ g, info, onClose, onSave }: GroupMembersProps) {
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

export function Groups({ info, session, readOnly, reload }: GroupsProps) {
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
