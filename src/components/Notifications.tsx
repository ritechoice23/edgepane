import { api, errText } from "../api.ts";
import { UiIcon } from "./Icons.tsx";
import { useToast } from "./Toast.tsx";
import { ago } from "../lib/format.ts";
import { clearResolved, useNotifications } from "../notifications.ts";
import { AgentApproval } from "./AgentApproval.tsx";
import type { PendingInfo } from "../types/core.ts";

/** What a notification's button does: open an app on a server (`conn` + `app`), or go to a Home / Settings `page`. */
export interface NotificationAction {
  label?: string;
  page?: string;
  conn?: string;
  app?: string;
}

/** One entry in the attention list (an alert or an agent approval request), as built by notifications.ts. */
export interface NotificationItem {
  id: string;
  kind: "alert" | "approval";
  severity: "warn" | "crit";
  title: string;
  body: string;
  server: string;
  /** unix seconds */
  ts: number;
  resolved: boolean;
  /** set while snoozed: when it comes back (-1 = when the problem clears) */
  snoozedUntil?: number;
  action: NotificationAction;
  approval?: PendingInfo;
}

export interface NotificationsProps {
  onAction?: (action: NotificationAction) => void;
  compact?: boolean;
  /** show at most this many active notifications */
  limit?: number;
}

interface CardProps {
  n: NotificationItem;
  onAction?: (action: NotificationAction) => void;
  compact?: boolean;
  /** shown in the "Snoozed" list: offers to bring the alert back instead of snoozing it */
  snoozed?: boolean;
}

const SNOOZES: [string, number][] = [
  ["1 hour", 60],
  ["8 hours", 480],
  ["24 hours", 1440],
  ["Until it is fixed", -1],
];

const until = (n: NotificationItem) =>
  n.snoozedUntil === -1 ? "until it is fixed" : `until ${new Date((n.snoozedUntil || 0) * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`;

function Card({ n, onAction, compact, snoozed }: CardProps) {
  const toast = useToast();
  const go = () => !n.resolved && !snoozed && onAction?.(n.action);
  const canSnooze = n.kind === "alert" && !n.resolved;
  const snooze = async (minutes: number) => {
    try {
      await api.alertSnooze(n.id, minutes);
    } catch (e) {
      toast(errText(e), "error");
    }
  };
  return (
    <div className={`note ${n.severity} ${n.resolved || snoozed ? "done" : ""} ${compact ? "compact" : ""}`} role="button" tabIndex={0} onClick={go} onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), go())}>
      <i className="note-bar" />
      <div className="note-main">
        <div className="note-title">{n.title}</div>
        {n.body && !snoozed && <div className="note-body">{n.body}</div>}
        <div className="note-meta">
          {n.server && <span>{n.server}</span>}
          {n.server && <span>·</span>}
          <span>{n.resolved ? "Resolved" : snoozed ? `Snoozed ${until(n)}` : n.kind === "approval" ? "Waiting" : `since ${ago(n.ts)}`}</span>
        </div>
      </div>
      {!n.resolved && !snoozed && (
        <span className="note-cta">
          {n.action.label}
          <UiIcon name="external" size={12} />
        </span>
      )}
      {canSnooze && !snoozed && (
        <select
          className="note-snooze"
          value=""
          aria-label="Snooze this alert"
          title="Hide this alert for a while"
          onClick={(e) => e.stopPropagation()}
          onKeyDown={(e) => e.stopPropagation()}
          onChange={(e) => e.target.value && snooze(Number(e.target.value))}
        >
          <option value="">Snooze…</option>
          {SNOOZES.map(([label, m]) => (
            <option key={m} value={m}>
              {label}
            </option>
          ))}
        </select>
      )}
      {snoozed && (
        <button
          className="btn ghost sm"
          onClick={(e) => {
            e.stopPropagation();
            snooze(0);
          }}
        >
          Bring back
        </button>
      )}
    </div>
  );
}

/** The list of things that need attention. Used by the bell popover and the Home notifications page. */
export default function Notifications({ onAction, compact = false, limit }: NotificationsProps) {
  const { active, resolved, snoozed } = useNotifications();
  const shown = limit ? active.slice(0, limit) : active;
  return (
    <div className="notes">
      {active.length === 0 && (
        <div className="note-empty">
          <UiIcon name="shield" size={26} />
          <b>All clear</b>
          <span>{snoozed.length ? `Nothing needs your attention right now (${snoozed.length} snoozed).` : "Nothing needs your attention right now."}</span>
        </div>
      )}
      {shown.map((n) => (
        n.approval ? <AgentApproval key={n.id} request={n.approval} /> : <Card key={n.id} n={n} onAction={onAction} compact={compact} />
      ))}
      {limit && active.length > limit && <div className="note-more">+{active.length - limit} more</div>}
      {!compact && snoozed.length > 0 && (
        <>
          <div className="note-sec">
            <span>Snoozed</span>
          </div>
          {snoozed.map((n) => (
            <Card key={`${n.id}:snoozed`} n={n} snoozed />
          ))}
        </>
      )}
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
