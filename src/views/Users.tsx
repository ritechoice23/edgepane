import { useCallback, useEffect, useMemo, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import { UiIcon } from "../components/Icons.tsx";
import { userStatus } from "./users.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { NewUser as NewUserReq, UsersInfo } from "../types/security.ts";
import { Groups } from "./users/Groups.tsx";
import { LoginActivity } from "./users/LoginActivity.tsx";
import { Avatar } from "./users/ui.tsx";
import { NewUser } from "./users/UserDialogs.tsx";
import { UserPane } from "./users/UserPane.tsx";

type UsersTab = "users" | "groups" | "activity";
type UserFilter = "people" | "system" | "all";

export interface UsersProps extends Pick<AppViewProps, "session" | "active" | "userName" | "n"> {}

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

export default function Users({ session, active, userName, n }: UsersProps) {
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

  // A search hit opens this window on one account, even a system one the default filter hides.
  useEffect(() => {
    if (!userName) return;
    setTab("users");
    setFilter("all");
    setQ("");
    setSel(userName);
  }, [userName, n]);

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
          <LoginActivity session={session} active={active && tab === "activity"} />
        </div>
      )}
      {creating && <NewUser info={info} onClose={() => setCreating(false)} onSave={create} />}
    </div>
  );
}
