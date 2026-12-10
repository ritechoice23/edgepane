import { useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";
import { api, errText } from "../api.ts";
import { Avatar } from "../views/users/ui.tsx";
import type { LoginUser } from "../types/core.ts";

export interface UserListProps {
  serverId: string;
  /** the account that is picked now (shown with a check) */
  current?: string | null;
  onPick: (u: LoginUser) => void;
  /** small extra buttons at the end of each row */
  extra?: (u: LoginUser) => ReactNode;
  /** how many rows show before the list scrolls */
  maxHeight?: number;
}

/** The accounts on a server: search, people first, service accounts on request. */
export function UserList({ serverId, current, onPick, extra, maxHeight = 220 }: UserListProps) {
  const [users, setUsers] = useState<LoginUser[] | null>(null);
  const [error, setError] = useState("");
  const [q, setQ] = useState("");
  const [system, setSystem] = useState(false);

  useEffect(() => {
    let live = true;
    api.loginUsers(serverId).then((u) => live && setUsers(u)).catch((e) => live && setError(errText(e)));
    return () => {
      live = false;
    };
  }, [serverId]);

  const shown = useMemo(() => (users || []).filter((u) => (system || !u.system || u.uid === 0) && u.name.toLowerCase().includes(q.trim().toLowerCase())), [users, system, q]);
  const hidden = (users || []).filter((u) => u.system && u.uid !== 0).length;

  if (error) return <div className="error-box">{error}</div>;
  if (!users) return <div className="muted small">Loading accounts…</div>;
  return (
    <div className="user-list">
      <input className="search" placeholder="Find a user…" value={q} onChange={(e) => setQ(e.target.value)} />
      <div className="user-rows" style={{ maxHeight }}>
        {shown.map((u) => (
          <div key={u.name} className={`user-row ${current === u.name ? "on" : ""}`}>
            <button className="user-pick" onClick={() => onPick(u)} title={u.login ? `Act as ${u.name}` : `${u.name} has no sign-in shell, but commands can still run as it`}>
              <Avatar name={u.name} size={24} />
              <span className="user-name">{u.name}</span>
              <span className="user-sub">{u.uid === 0 ? "administrator" : u.system ? "service account" : u.home}</span>
              {current === u.name && <span className="user-check">✓</span>}
            </button>
            {extra?.(u)}
          </div>
        ))}
        {shown.length === 0 && <div className="muted small user-none">No user matches.</div>}
      </div>
      {hidden > 0 && (
        <label className="check small muted">
          <input type="checkbox" checked={system} onChange={(e) => setSystem(e.target.checked)} />
          Show service accounts ({hidden})
        </label>
      )}
    </div>
  );
}
