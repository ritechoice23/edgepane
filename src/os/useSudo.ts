import { useCallback, useRef, useState } from "react";
import { api, errText } from "../api.ts";
import { useToast } from "../components/Toast.tsx";
import type { Session } from "../types/core.ts";

export interface SudoControls {
  /** Files and the Editor run with sudo */
  elevated: boolean;
  setElevated: (on: boolean) => void;
  toggle: () => void;
  /** Explicitly chosen account. Null keeps the default for each tool. */
  runAs: string | null;
  setRunAs: (user: string | null) => void;
}

/**
 * The desktop's sudo state: whether Files and the Editor run with sudo, and as which user. The choice of user is
 * kept on the connection (so it survives a reconnect); turning sudo off puts it back to root.
 */
export function useSudo(session: Session): SudoControls {
  const toast = useToast();
  const id = session.id;
  const [elevated, setEl] = useState(false);
  const [runAs, setRun] = useState<string | null>(null);
  const runRef = useRef(runAs);
  runRef.current = runAs;
  const elRef = useRef(elevated);
  elRef.current = elevated;

  const switching = useRef(false);
  const changeAccount = useCallback(
    async (user: string | null, turnOff: boolean) => {
      if (switching.current) {
        toast("Wait for the current account change to finish.", "info");
        return;
      }
      switching.current = true;
      try {
        await api.runAsSet(id, user);
        setRun(user);
        if (turnOff) setEl(false);
        else if (user && !session.isRoot) setEl(true);
      } catch (error) {
        toast(errText(error), "error");
      } finally {
        switching.current = false;
      }
    },
    [id, session.isRoot, toast]
  );

  const setRunAs = useCallback((user: string | null) => {
    void changeAccount(user, false);
  }, [changeAccount]);

  const setElevated = useCallback(
    (on: boolean) => {
      if (!on && (runRef.current || switching.current)) void changeAccount(null, true);
      else setEl(on);
    },
    [changeAccount]
  );

  const toggle = useCallback(() => setElevated(!elRef.current), [setElevated]);
  return { elevated, setElevated, toggle, runAs, setRunAs };
}
