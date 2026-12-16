import { useState } from "react";
import ContextMenu from "../../components/ContextMenu.tsx";
import { copyText } from "../../lib/clipboard.ts";
import { ago, dateTime, duration } from "../../lib/format.ts";
import { resultLabel, resultTone, shortSha, triggerLabel } from "../../lib/deploy.ts";
import type { DeployInfo, HistoryRow } from "../../types/deploy.ts";
import { SUDO_HINT, adminRequired, type Ctx } from "./parts.tsx";

interface Props {
  ctx: Ctx;
  info: DeployInfo;
  onRollback: (row: HistoryRow) => void;
  onLog: (at?: number) => void;
}

/** Every deploy this server remembers, newest first. */
export default function History({ ctx, info, onRollback, onLog }: Props) {
  const [menu, setMenu] = useState<{ x: number; y: number; row: HistoryRow; i: number } | null>(null);
  const rows = info.history;

  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState("");
  const keyOf = (r: HistoryRow) => [r.logId ?? r.at, r.sha, r.trigger, r.result].join(":");
  const visible = rows.filter(r => !filter || r.result === filter);
  const active = visible.find(r => keyOf(r) === selected) ?? visible[0];
  const current = rows.find(r => r.sha && r.sha === info.head && r.result === "ok");
  // a commit whose release is still kept comes back with a switch, not a rebuild
  const kept = (r: HistoryRow) => !!r.sha && !!info.releases?.some(x => r.sha.startsWith(x.sha) || x.sha.startsWith(r.sha));
  const canBack = (r: HistoryRow) => !!r.sha && r.sha !== info.head && r.result === "ok";
  // a roll back runs as the site's account: it needs Sudo unless that is who is signed in
  const blocked = adminRequired(ctx, info.spec?.owner);
  const copyCommit = async (sha: string) => {
    const ok = await copyText(sha);
    ctx.toast(ok ? "Commit copied" : "Could not copy the commit", ok ? undefined : "error");
  };

  if (!rows.length) return <div className="empty-state dp-pad"><h3>No deployments yet</h3><p>Choose Deploy to run the first one.</p></div>;

  return (
    <div className="dp-hist">
      <div className="dp-stage-head">
        <h3>Deployments</h3>
        <span className="grow" />
        <select aria-label="Filter deployments" value={filter} onChange={e => setFilter(e.target.value)}>
          <option value="">All results</option>
          {["ok", "fail", "rolledback"].map(result => <option key={result} value={result}>{resultLabel(result)}</option>)}
        </select>
      </div>
      {!active ? <p className="muted">No deployments match this filter.</p> :
        <div className="dp-runs">
          <div className="set-card">
            {visible.map((r, i) => (
              <button key={keyOf(r) + i} className="dp-run" aria-pressed={r === active}
                onClick={() => setSelected(keyOf(r))}
                onContextMenu={e => {
                  e.preventDefault();
                  setSelected(keyOf(r));
                  setMenu({ x: e.clientX, y: e.clientY, row: r, i: rows.indexOf(r) });
                }}>
                <span className={`pill ${resultTone(r.result)}`}>{resultLabel(r.result)}</span>
                <span className="mono">{shortSha(r.sha)}</span>
                {r === current && <b>Current</b>}
                {kept(r) && <span className="pill" title="Its build is still on the server, so going back is instant">Kept</span>}
                <span className="grow" />
                <span title={dateTime(r.at)}>{ago(r.at)}</span>
                <span className="dp-trunc muted">{r.subject || "No message"}</span>
              </button>
            ))}
          </div>
          <div className="set-card dp-run-detail">
            <strong>{active.subject || "No commit message"}</strong>
            <span>{dateTime(active.at)}</span>
            <span>{triggerLabel(active.trigger)} · {duration(active.secs)} · {resultLabel(active.result)}</span>
            {active.sha && <button className="dp-link" onClick={() => void copyCommit(active.sha)}>Copy commit {shortSha(active.sha)}</button>}
            <button className="btn sm" disabled={ctx.busy} onClick={() => onLog(active.logId ?? (active === rows[0] ? undefined : active.at))}>View log</button>
            {canBack(active) && kept(active) && <span className="muted small">Its release is kept: going back switches to it without a build.</span>}
            {canBack(active) && <button className="btn sm" disabled={ctx.busy || blocked} title={blocked ? SUDO_HINT : undefined} onClick={() => onRollback(active)}>Roll back to this version</button>}
          </div>
        </div>}
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          onClose={() => setMenu(null)}
          items={[
            { label: "Roll back to this version", disabled: ctx.busy || blocked || !canBack(menu.row), run: () => onRollback(menu.row) },
            { sep: true },
            { label: "Show log", disabled: ctx.busy, run: () => onLog(menu.row.logId ?? (menu.i ? menu.row.at : undefined)) },
            { label: "Copy the commit", disabled: !menu.row.sha, run: () => void copyCommit(menu.row.sha) },
          ]}
        />
      )}
    </div>
  );
}
