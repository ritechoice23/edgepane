import { useEffect, useRef, useState } from "react";
import type { Profile, Session } from "../../types/core.ts";
import { api as backend } from "../../api.ts";
import { formatCombo, useBindings } from "../../shortcuts.ts";
import { UiIcon } from "../../components/Icons.tsx";
import { useAlerts } from "../../notifications.ts";
import { AccentPicker } from "../../components/AccentPicker.tsx";
import { resolveAccent } from "../../lib/accent.ts";
import type { Accent } from "../../lib/accent.ts";

const Chevron = () => (
  <svg width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 3.5 5 6.5 8 3.5" />
  </svg>
);
const PlusIcon = () => (
  <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
    <path d="M6 2v8M2 6h8" />
  </svg>
);

/** Centered server pill + dropdown: switch between open servers, reopen saved ones, add another. */
interface ServerSwitcherProps {
  session: Session;
  servers: Session[];
  activeId: string | null;
  active: boolean;
  onSwitch: (id: string) => void;
  onAdd: (profile: Profile | null) => void;
  onClose: (id: string) => void;
  onAccent: (id: string, accent: Accent) => void;
}

export function ServerSwitcher({ session, servers, activeId, active, onSwitch, onAdd, onClose, onAccent }: ServerSwitcherProps) {
  const keys = useBindings();
  const allAlerts = useAlerts();
  const [open, setOpen] = useState(false);
  const [saved, setSaved] = useState<Profile[]>([]);
  const state = (id: string) => {
    const a = allAlerts.filter((x) => x.conn === id);
    return a.some((x) => x.severity === "crit") ? "bad" : a.length ? "warn" : "";
  };
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    backend.profilesList().then(setSaved).catch(() => {});
    const off = (e: Event) => !ref.current?.contains(e.target as Node) && !(e.target as Element | null)?.closest?.(".overlay") && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    window.addEventListener("pointerdown", off);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("pointerdown", off);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);

  useEffect(() => {
    if (!active) return;
    const on = (e: Event) => (e as CustomEvent<string>).detail === "serverMenu" && setOpen((o) => !o);
    window.addEventListener("edgepane:action", on);
    return () => window.removeEventListener("edgepane:action", on);
  }, [active]);

  const openIds = new Set(servers.map((x) => x.profileId));
  const others = saved.filter((p) => !openIds.has(p.id));
  const pick = (fn: () => void) => () => {
    setOpen(false);
    fn();
  };

  return (
    <div className="tb-center" ref={ref}>
      <button className={`server-pill ${open ? "open" : ""}`} onClick={() => setOpen(!open)} title={`Switch server (${formatCombo(keys.serverMenu)})`}>
        <span className="srv-mark" aria-hidden />
        <span className="srv-name">{session.label}</span>
        {state(session.id) && <i className={`dot ${state(session.id)}`} title={state(session.id) === "bad" ? "Needs attention" : "Has warnings"} />}
        {servers.length > 1 && <span className="srv-count">{servers.length}</span>}
        <Chevron />
      </button>
      {open && (
        <div className="menu-pop srv-pop">
          <div className="srv-head">Open servers</div>
          {servers.map((x, i) => (
            <div key={x.id} className={`srv-row ${x.id === activeId ? "cur" : ""}`} data-accent={x.accent}>
              <button className="srv-main" onClick={pick(() => onSwitch(x.id))}>
                <span className="srv-mark" aria-hidden />
                <span className="srv-lbl">
                  <b>{x.label}</b>
                  <small>
                    {x.user}@{x.host}
                  </small>
                </span>
                {state(x.id) && <i className={`dot ${state(x.id)}`} />}
                {i < 9 && <kbd>{formatCombo(keys[`server:${i + 1}`])}</kbd>}
              </button>
              <button className="srv-x" title="Disconnect this server" onClick={() => (setOpen(false), onClose(x.id))}>
                <UiIcon name="close" size={11} />
              </button>
            </div>
          ))}
          {others.length > 0 && <div className="srv-head">Saved</div>}
          {others.map((p) => (
            <div key={p.id} className="srv-row off" data-accent={resolveAccent(p.id, p.accent)}>
              <button className="srv-main" onClick={pick(() => onAdd(p))}>
                <span className="srv-mark" aria-hidden />
                <span className="srv-lbl">
                  <b>{p.name}</b>
                  <small>
                    {p.user}@{p.host}
                  </small>
                </span>
              </button>
            </div>
          ))}
          <div className="ctx-sep" />
          <div className="srv-colour">
            <span>Colour for {session.label}</span>
            <AccentPicker value={session.accent} onPick={(a) => onAccent(session.id, a)} label={`Colour for ${session.label}`} />
          </div>
          <div className="ctx-sep" />
          <button className="srv-new" onClick={pick(() => onAdd(null))}>
            <span>
              <PlusIcon /> Connect to a server…
            </span>
            <span className="hint">{formatCombo(keys.newServer)}</span>
          </button>
        </div>
      )}
    </div>
  );
}
