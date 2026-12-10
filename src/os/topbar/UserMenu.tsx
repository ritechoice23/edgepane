import { useCallback, useEffect, useRef, useState } from "react";
import { api, errText } from "../../api.ts";
import { formatCombo, useBindings } from "../../shortcuts.ts";
import { useToast } from "../../components/Toast.tsx";
import { UiIcon } from "../../components/Icons.tsx";
import { UserList } from "../../components/UserList.tsx";
import { SudoPasswordDialog } from "../../components/SudoPasswordDialog.tsx";
import { Avatar, Switch } from "../../views/users/ui.tsx";
import { switchUserCommand } from "../../lib/termsudo.ts";
import type { LoginUser, Session, SudoInfo, SudoState } from "../../types/core.ts";
import type { OpenApp } from "../registry.tsx";

export const PersonIcon = () => (
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="5.4" r="2.8" />
    <path d="M2.6 14c.5-2.8 2.7-4.4 5.4-4.4s4.9 1.6 5.4 4.4" />
  </svg>
);

const STATE_TEXT: Record<SudoState, [string, "ok" | "warn" | "bad"]> = {
  ok: ["Works", "ok"],
  password: ["Needs your password", "warn"],
  wrong: ["Saved password was refused", "bad"],
  denied: ["Not allowed for this account", "bad"],
  missing: ["sudo is not installed", "bad"],
  error: ["Could not check", "warn"],
};

export interface UserMenuProps {
  session: Session;
  elevated: boolean;
  setElevated: (on: boolean) => void;
  runAs: string | null;
  setRunAs: (user: string | null) => void;
  openApp: OpenApp;
}

/**
 * The person icon in the top bar: who you are on this server, the sudo switch, the sudo password, and which user
 * Files and the Editor act as. Anything you would do with sudo or su in a terminal can be done from here.
 */
export function UserMenu({ session, elevated, setElevated, runAs, setRunAs, openApp }: UserMenuProps) {
  const keys = useBindings();
  const toast = useToast();
  const [open, setOpen] = useState(false);
  const [info, setInfo] = useState<SudoInfo | null>(null);
  const [state, setState] = useState<SudoState | null>(null);
  const [pwDialog, setPwDialog] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const id = session.id;
  const root = session.isRoot;

  const loadInfo = useCallback(() => api.sudoInfo(id).then(setInfo).catch(() => {}), [id]);
  const check = useCallback(() => {
    setState(null);
    api.sudoCheck(id).then(setState).catch(() => setState("error"));
  }, [id]);

  useEffect(() => {
    if (!open) return;
    loadInfo();
    if (!root) check();
  }, [open, root, loadInfo, check]);

  useEffect(() => {
    if (!open) return;
    // the password dialog is a modal on <body>; clicks inside it must not close the menu
    const off = (e: Event) => !pwDialog && !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && !pwDialog && setOpen(false);
    window.addEventListener("pointerdown", off);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("pointerdown", off);
      window.removeEventListener("keydown", esc);
    };
  }, [open, pwDialog]);

  const terminalAs = (name: string) => {
    const cmd = switchUserCommand(name, root);
    if (!cmd) return toast("That is not a user name that can be typed safely.", "error");
    setOpen(false);
    openApp("terminal", { cmd: cmd.trim(), n: Date.now() });
  };

  const forget = async () => {
    try {
      await api.sudoForgetPassword(id);
      toast("Sudo password forgotten");
      loadInfo();
      check();
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const acting = elevated || root ? runAs || "root" : null;
  const [stateText, stateTone] = state ? STATE_TEXT[state] : ["Checking…", "warn" as const];

  return (
    <div className="menu user-wrap" ref={ref}>
      <button className={`menu-btn ${open ? "open" : ""}`} onClick={() => setOpen(!open)} title={`${session.user}: sudo and users`} aria-label="User menu">
        <PersonIcon />
      </button>
      {open && (
        <div className="user-pop">
          <div className="user-head">
            <Avatar name={session.user} size={38} />
            <div className="grow">
              <b>{session.user}</b>
              <div className="muted small">{root ? "Administrator (root)" : "Standard account"} · {session.label}</div>
            </div>
          </div>

          {!root && (
            <div className="user-sec">
              <div className="user-line">
                <div className="grow">
                  <div className="user-title">Sudo</div>
                  <div className="muted small">{elevated ? "Files and the Editor run with administrator rights." : "Turn on to see and change protected files."}</div>
                </div>
                <span className="muted small">{formatCombo(keys.toggleSudo)}</span>
                <Switch on={elevated} onChange={setElevated} label="Sudo" />
              </div>
              <div className="user-line">
                <span className={`pill ${stateTone}`}>{stateText}</span>
                <span className="grow" />
                {info?.hasPassword ? (
                  <>
                    <span className="muted small">Password saved for this session</span>
                    <button className="btn sm" onClick={forget}>
                      Forget
                    </button>
                  </>
                ) : (
                  <button className="btn sm" onClick={() => setPwDialog(true)}>
                    {state === "wrong" || state === "password" ? "Enter sudo password…" : "Save sudo password…"}
                  </button>
                )}
              </div>
            </div>
          )}

          <div className="user-sec">
            <div className="user-line">
              <div className="grow">
                <div className="user-title">Act as another user</div>
                <div className="muted small">
                  {acting === null ? "Pick a user and Sudo turns on for you." : `Files and the Editor are acting as ${acting}.`}
                </div>
              </div>
              {runAs && (
                <button className="btn sm" onClick={() => setRunAs(null)}>
                  Back to root
                </button>
              )}
            </div>
            <UserList
              serverId={id}
              current={acting}
              maxHeight={190}
              onPick={(u: LoginUser) => setRunAs(u.name === "root" ? null : u.name)}
              extra={(u) => (
                <button className="tbtn" title={`Open a terminal as ${u.name}`} aria-label={`Open a terminal as ${u.name}`} onClick={() => terminalAs(u.name)}>
                  <UiIcon name="terminal" size={14} />
                </button>
              )}
            />
            <div className="muted small">The terminal button opens a shell as that user (like sudo -iu). If sudo asks for a password, a prompt offers to fill it in.</div>
          </div>

          <div className="user-sec last">
            <button className="user-link" onClick={() => (setOpen(false), openApp("users"))}>
              <UiIcon name="users" size={14} /> Manage users and groups…
            </button>
          </div>
        </div>
      )}
      {pwDialog && (
        <SudoPasswordDialog
          serverId={id}
          user={session.user}
          onClose={() => setPwDialog(false)}
          onSaved={() => {
            setPwDialog(false);
            loadInfo();
            check();
          }}
        />
      )}
    </div>
  );
}
