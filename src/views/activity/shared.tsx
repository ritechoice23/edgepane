import { useMemo } from "react";
import { api } from "../../api.ts";
import { diffLines, diffStats, withContext } from "../../lib/diff.ts";
import type { Session, Snap } from "../../types/core.ts";

export interface ActivityProps {
  session: Session;
  active: boolean;
  elevated: boolean;
}


export const now = () => Math.floor(Date.now() / 1000);

/** What a snapshot's file looks like on the server right now. */
export const liveText = (id: string, snap: Snap, elevated: boolean): Promise<string> =>
  snap.kind === "cron" ? api.cronRead(id, snap.path) : snap.kind === "keys" ? api.sshKeysRead(id, snap.path) : api.readText(id, snap.path, elevated);

export const snapTitle = (s: Snap): string => (s.kind === "cron" ? `Crontab (${s.path})` : s.kind === "keys" ? `SSH keys of ${s.path}` : s.path);


export function DiffView({ a, b }: { a: string; b: string }) {
  const d = useMemo(() => diffLines(a, b), [a, b]);
  const { added, removed } = useMemo(() => diffStats(d), [d]);
  const rows = useMemo(() => withContext(d, 3), [d]);
  if (!added && !removed) return <div className="empty-note">These versions are identical.</div>;
  return (
    <>
      <div className="muted small">
        <span style={{ color: "var(--ok)" }}>+{added}</span> &nbsp; <span style={{ color: "var(--bad)" }}>−{removed}</span> lines
      </div>
      <div className="diff">
        {rows.map((l, i) =>
          l.t === "…" ? (
            <div key={i} className="gap">
              <b />
              {l.n} unchanged line{l.n === 1 ? "" : "s"}
            </div>
          ) : (
            <div key={i} className={l.t === "+" ? "add" : l.t === "-" ? "del" : ""}>
              <b>{l.t === " " ? "" : l.t}</b>
              <span>{l.s || " "}</span>
            </div>
          )
        )}
      </div>
    </>
  );
}
