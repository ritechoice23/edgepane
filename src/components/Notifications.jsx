import { UiIcon } from "./Icons.jsx";
import { ago } from "../lib/format.js";
import { clearResolved, useNotifications } from "../notifications.js";

function Card({ n, onAction, compact }) {
  const go = () => !n.resolved && onAction?.(n.action);
  return (
    <div className={`note ${n.severity} ${n.resolved ? "done" : ""} ${compact ? "compact" : ""}`} role="button" tabIndex={0} onClick={go} onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), go())}>
      <i className="note-bar" />
      <div className="note-main">
        <div className="note-title">{n.title}</div>
        {n.body && <div className="note-body">{n.body}</div>}
        <div className="note-meta">
          {n.server && <span>{n.server}</span>}
          {n.server && <span>·</span>}
          <span>{n.resolved ? "Resolved" : n.kind === "approval" ? "Waiting" : `since ${ago(n.ts)}`}</span>
        </div>
      </div>
      {!n.resolved && (
        <span className="note-cta">
          {n.action.label}
          <UiIcon name="external" size={12} />
        </span>
      )}
    </div>
  );
}

/** The list of things that need attention. Used by the bell popover and the Home notifications page. */
export default function Notifications({ onAction, compact = false, limit }) {
  const { active, resolved } = useNotifications();
  const shown = limit ? active.slice(0, limit) : active;
  return (
    <div className="notes">
      {active.length === 0 && (
        <div className="note-empty">
          <UiIcon name="shield" size={26} />
          <b>All clear</b>
          <span>Nothing needs your attention right now.</span>
        </div>
      )}
      {shown.map((n) => (
        <Card key={n.id} n={n} onAction={onAction} compact={compact} />
      ))}
      {limit && active.length > limit && <div className="note-more">+{active.length - limit} more</div>}
      {!compact && resolved.length > 0 && (
        <>
          <div className="note-sec">
            <span>Recently resolved</span>
            <button className="btn ghost sm" onClick={clearResolved}>
              Clear
            </button>
          </div>
          {resolved.map((n) => (
            <Card key={`${n.id}:${n.ts}`} n={n} />
          ))}
        </>
      )}
    </div>
  );
}
