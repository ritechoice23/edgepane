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

  const setRunAs = useCallback(
    (user: string | null) => {
      api
        .runAsSet(id, user)
        .then(() => {
          setRun(user);
          // acting as someone needs sudo on (a root session always has it)
          if (user && !session.isRoot) setEl(true);
        })
        .catch((e) => toast(errText(e), "error"));
    },
    [id, session.isRoot, toast]
  );

  const setElevated = useCallback(
    (on: boolean) => {
      setEl(on);
      if (!on && runRef.current) {
        api.runAsSet(id, null).catch(() => {});
        setRun(null);
      }
    },
    [id]
  );

  const toggle = useCallback(() => setElevated(!elRef.current), [setElevated]);
  return { elevated, setElevated, toggle, runAs, setRunAs };
}
