import { cloneElement, isValidElement, useId, type ReactElement, type ReactNode } from "react";
import type { Session } from "../../types/core.ts";
import type { OpenApp } from "../../os/registry.tsx";
import type { ToastFn } from "../../components/Toast.tsx";

/** What every part of the Websites window needs from the window. */
export interface Ctx {
  id: string;
  session: Session;
  elevated: boolean;
  openApp: OpenApp;
  toast: ToastFn;
  /** a job is running: deploys, saves and commands wait for it */
  busy: boolean;
  /** run a job with output in the drawer; resolves when it ends */
  job: (title: string, begin: (jobId: string) => Promise<unknown>, then?: (ok: boolean) => void, retryable?: boolean) => void;
  /** show text in the output drawer */
  showLog: (title: string, text: string) => void;
  /** open the connected GitHub accounts */
  openAccounts: () => void;
}

export function Switch({ on, onChange, label, disabled }: { on: boolean; onChange: (v: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <button type="button" role="switch" aria-checked={on} aria-label={label} className={`switch ${on ? "on" : ""}`} disabled={disabled} onClick={() => onChange(!on)}>
      <i />
    </button>
  );
}

/**
 * Whether the person is signed in in a way that lets EdgePane change things on the server as another account:
 * Sudo is on, the connection is root, or it already is `as` (the account that owns the site).
 */
export const adminRequired = (ctx: Pick<Ctx, "elevated" | "session">, as?: string) =>
  !ctx.elevated && !ctx.session.isRoot && !(as && ctx.session.user === as);

/** The reason a button is off while Sudo is not. */
export const SUDO_HINT = "This changes the server and needs administrator rights. Turn Sudo on in the top bar first.";

type Control = { id?: string; "aria-label"?: string; "aria-labelledby"?: string; "aria-describedby"?: string };

/** A labelled setting in a grouped list. A lone input, select or textarea is named by the label. */
export function Row({ name, help, children, stack }: { name: ReactNode; help?: ReactNode; children: ReactNode; stack?: boolean }) {
  const id = useId();
  const control = isValidElement<Control>(children) && typeof children.type === "string" && ["input", "select", "textarea"].includes(children.type)
    && !children.props.id && !children.props["aria-label"] && !children.props["aria-labelledby"] ? (children as ReactElement<Control>) : null;
  const helpId = help ? id + "-help" : undefined;
  return (
    <div className={`set-row ${stack ? "stack" : ""}`}>
      <div>
        {control ? <label className="set-name" htmlFor={id}>{name}</label> : <div className="set-name">{name}</div>}
        {help && <div className="set-help" id={helpId}>{help}</div>}
      </div>
      <div className="set-control">{control ? cloneElement(control, { id, "aria-describedby": helpId }) : children}</div>
    </div>
  );
}

export function Group({ title, children, note }: { title?: string; children: ReactNode; note?: ReactNode }) {
  return (
    <section className="set-group">
      {title && <h4>{title}</h4>}
      <div className="set-card">{children}</div>
      {note && <div className="set-help dim dp-note-line">{note}</div>}
    </section>
  );
}

/** A plain statement with a tone. */
export function Notice({ tone, children, action }: { tone?: "warn" | "bad" | "ok" | ""; children: ReactNode; action?: ReactNode }) {
  return (
    <div className={`dp-notice ${tone ?? ""}`} role={tone === "bad" ? "alert" : undefined}>
      <div className="dp-notice-body">{children}</div>
      {action}
    </div>
  );
}
