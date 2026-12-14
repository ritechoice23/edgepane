import { useState } from "react";
import ContextMenu from "../../components/ContextMenu.tsx";
import { copyText } from "../../lib/clipboard.ts";
import { ago, dateTime, duration } from "../../lib/format.ts";
import { resultLabel, resultTone, shortSha, triggerLabel } from "../../lib/deploy.ts";
import type { DeployInfo, HistoryRow } from "../../types/deploy.ts";
import type { Ctx } from "./parts.tsx";

interface Props {
  ctx: Ctx;
  info: DeployInfo;
  onRollback: (row: HistoryRow) => void;
  onLog: () => void;
}

/** Every deploy this server remembers, newest first. */
export default function History({ ctx, info, onRollback, onLog }: Props) {
  const [menu, setMenu] = useState<{ x: number; y: number; row: HistoryRow; i: number } | null>(null);
  const rows = info.history;

  // A commit can be returned to when it was deployed well once and is not the one running now.
  const canBack = (r: HistoryRow) => r.sha !== "" && r.sha !== info.head && r.result !== "fail";

  if (rows.length === 0) return <div className="empty-state dp-pad"><h3>No deploys yet</h3><p>Use Deploy in the toolbar to run the first one.</p></div>;

  return (
    <div className="dp-hist">
      <table className="table dp-table">
        <thead>
          <tr>
            <th style={{ width: 120 }}>Result</th>
            <th style={{ width: 84 }}>Commit</th>
            <th>Message</th>
            <th style={{ width: 92 }}>Started by</th>
            <th style={{ width: 64 }}>Took</th>
            <th style={{ width: 96 }}>When</th>
            <th style={{ width: 96 }} />
          </tr>
        </thead>
        <tbody>
          {rows.map((r, i) => (
            <tr
              key={`${r.at}-${i}`}
              className={r.sha === info.head && r.result !== "fail" ? "dp-live" : ""}
              onContextMenu={(e) => {
                e.preventDefault();
                setMenu({ x: e.clientX, y: e.clientY, row: r, i });
              }}
            >
              <td>
                <span className={`dot ${resultTone(r.result)}`} aria-hidden="true" /> {resultLabel(r.result)}
                {r.sha === info.head && r.result !== "fail" && <span className="pill ok dp-now">live</span>}
              </td>
              <td className="mono">{shortSha(r.sha)}</td>
              <td className="dp-trunc" title={r.subject}>
                {r.subject || <span className="muted">No message</span>}
              </td>
              <td>{triggerLabel(r.trigger)}</td>
              <td>{duration(r.secs)}</td>
              <td title={dateTime(r.at)}>{ago(r.at)}</td>
              <td className="dp-rowact">
                {canBack(r) && (
                  <button className="btn sm ghost" disabled={ctx.busy} onClick={() => onRollback(r)} title="Put this version back">
                    Roll back
                  </button>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          onClose={() => setMenu(null)}
          items={[
            { label: "Roll back to this version", disabled: ctx.busy || !canBack(menu.row), run: () => onRollback(menu.row) },
            { sep: true },
            { label: "Show the log of the last deploy", disabled: menu.i !== 0, run: onLog },
            { label: "Copy the commit", disabled: !menu.row.sha, run: () => void copyText(menu.row.sha) },
          ]}
        />
      )}
    </div>
  );
}
