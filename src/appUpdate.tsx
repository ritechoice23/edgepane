import { createContext, useCallback, useContext, useEffect, useReducer, useRef, useState, type ReactNode } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { canCloseWorkspace } from "./appState.ts";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { check as checkTauri, type Update as TauriUpdate } from "@tauri-apps/plugin-updater";
import { canStartUpdate, createDownloadTracker, describeUpdateError, parseReleaseNotes, updateReducer, type UpdateInfo, type UpdateStatus } from "./updates.ts";
import { api } from "./api.ts";

const SNOOZE_KEY = "edgepane.update.snoozed";
const BACKGROUND_KEY = "edgepane.update.background";

export type AppUpdate = {
  status: UpdateStatus;
  /** the version of this installed app, when known */
  version: string;
  checkForUpdates: (manual?: boolean) => Promise<void>;
  download: (background?: boolean) => Promise<void>;
  install: () => Promise<void>;
  retry: () => Promise<void>;
  skipVersion: () => void;
  detailsOpen: boolean;
  setDetailsOpen: (open: boolean) => void;
  /** download new versions by themselves (you are always asked before anything restarts) */
  background: boolean;
  setBackground: (on: boolean) => void;
  /** this install cannot replace itself (a Linux .deb or .rpm), so a new version is fetched by hand from the release page */
  manualOnly: boolean;
};

const infoFrom = (u: TauriUpdate): UpdateInfo => ({ currentVersion: u.currentVersion, version: u.version, notes: parseReleaseNotes(u.body) });
const detailFrom = (e: unknown) => (e instanceof Error ? e.message : String(e));
const readBackground = () => {
  try {
    return localStorage.getItem(BACKGROUND_KEY) !== "0";
  } catch {
    return true;
  }
};

function useAppUpdateState(): AppUpdate {
  const [status, dispatch] = useReducer(updateReducer, { phase: "idle" } as UpdateStatus);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [background, setBackgroundState] = useState(readBackground);
  const [version, setVersion] = useState("");
  const [manualOnly, setManualOnly] = useState(false);
  const statusRef = useRef(status);
  statusRef.current = status;
  const updateRef = useRef<TauriUpdate | null>(null);
  const busy = useRef(false);
  const failedStage = useRef<"download" | "install">("download");

  // Release files can be refreshed while a window stays open, so a failed download re-reads them once.
  const refreshUpdate = useCallback(async () => {
    const fresh = await checkTauri({ timeout: 20_000 });
    if (fresh) {
      await updateRef.current?.close().catch(() => {});
      updateRef.current = fresh;
    }
    return fresh;
  }, []);

  const checkForUpdates = useCallback(async (manual = false) => {
    if (busy.current) return;
    if (statusRef.current.phase === "ready") {
      if (manual) setDetailsOpen(true);
      return;
    }
    // A background check must not disturb a download, an install or an error the person has not seen yet.
    if (!manual && statusRef.current.phase !== "idle" && statusRef.current.phase !== "current") return;
    busy.current = true;
    dispatch({ type: "checking" });
    try {
      const found = await checkTauri({ timeout: 20_000 });
      await updateRef.current?.close().catch(() => {});
      updateRef.current = found;
      if (!found) {
        dispatch({ type: "current" });
        return;
      }
      const snoozed = manual ? null : localStorage.getItem(SNOOZE_KEY);
      setDetailsOpen(snoozed !== found.version);
      dispatch(snoozed === found.version ? { type: "idle" } : { type: "available", info: infoFrom(found) });
    } catch (e) {
      updateRef.current = null;
      setDetailsOpen(manual);
      dispatch(manual ? { type: "error", message: "Couldn’t check for updates. Check your connection and try again.", detail: detailFrom(e) } : { type: "idle" });
    } finally {
      busy.current = false;
    }
  }, []);

  const download = useCallback(
    async (inBackground = false) => {
      const found = updateRef.current;
      if (!found || busy.current || !canStartUpdate(statusRef.current.phase, failedStage.current, "download")) return;
      const retrying = statusRef.current.phase === "error";
      busy.current = true;
      failedStage.current = "download";
      setDetailsOpen(!inBackground);
      let target = found;
      let lastError: unknown;
      try {
        for (let attempt = 0; attempt < 2; attempt++) {
          const tracker = createDownloadTracker();
          dispatch({ type: "download", info: infoFrom(target), snapshot: tracker.snapshot() });
          try {
            if (retrying && attempt === 0) {
              target = (await refreshUpdate().catch(() => null)) ?? target;
              dispatch({ type: "download", info: infoFrom(target), snapshot: tracker.snapshot() });
            }
            await target.download((ev) => dispatch({ type: "progress", snapshot: tracker.apply(ev) }));
            dispatch({ type: "ready" });
            setDetailsOpen(true);
            return;
          } catch (e) {
            lastError = e;
            if (attempt === 0) {
              const fresh = await refreshUpdate().catch(() => null);
              if (!fresh) break;
              target = fresh;
            }
          }
        }
        const detail = detailFrom(lastError);
        dispatch({ type: "error", message: describeUpdateError(detail, "download"), detail });
        setDetailsOpen(true);
      } finally {
        busy.current = false;
      }
    },
    [refreshUpdate]
  );

  const install = useCallback(async () => {
    const found = updateRef.current;
    if (!found || busy.current || !canStartUpdate(statusRef.current.phase, failedStage.current, "install")) return;
    if (!canCloseWorkspace()) return;
    busy.current = true;
    failedStage.current = "install";
    dispatch({ type: "installing" });
    try {
      // On Windows this exits the app and runs the installer, which reopens EdgePane on the new version.
      await found.install({ restartAfterInstall: true });
      // macOS and Linux return here with the old process still running, so start the new version ourselves.
      await api.restartApp();
    } catch (e) {
      const detail = detailFrom(e);
      dispatch({ type: "error", message: describeUpdateError(detail, "install"), detail });
      setDetailsOpen(true);
    } finally {
      busy.current = false;
    }
  }, []);

  const retry = useCallback(async () => {
    if (!updateRef.current) await checkForUpdates(true);
    else if (failedStage.current === "install") await install();
    else await download();
  }, [checkForUpdates, install, download]);

  const skipVersion = useCallback(() => {
    if (busy.current || statusRef.current.phase !== "available") return;
    const found = updateRef.current;
    if (found) {
      localStorage.setItem(SNOOZE_KEY, found.version);
      void found.close().catch(() => {});
      updateRef.current = null;
    }
    setDetailsOpen(false);
    dispatch({ type: "idle" });
  }, []);

  const setBackground = useCallback((on: boolean) => {
    setBackgroundState(on);
    try {
      localStorage.setItem(BACKGROUND_KEY, on ? "1" : "0");
    } catch {
      /* storage unavailable: the choice lasts until the app restarts */
    }
  }, []);

  // A downloaded update never interrupts work: it installs when the app is closed, or on "Restart now".
  useEffect(() => {
    if (!isTauri()) return;
    let stop: (() => void) | undefined;
    let disposed = false;
    void getCurrentWindow()
      .onCloseRequested(async (event) => {
        if (!canCloseWorkspace()) return event.preventDefault();
        const found = updateRef.current;
        if (statusRef.current.phase !== "ready" || !found || busy.current) return;
        event.preventDefault();
        busy.current = true;
        try {
          await found.install({ restartAfterInstall: false });
          // Windows has already exited by now; elsewhere the install is done and the window can finally close.
          await getCurrentWindow().destroy();
        } catch {
          busy.current = false;
          await getCurrentWindow().destroy();
        }
      })
      .then((un) => (disposed ? un() : (stop = un)));
    return () => {
      disposed = true;
      stop?.();
    };
  }, []);

  // Look for a new release shortly after launch, then every few hours while the app stays open.
  useEffect(() => {
    if (!isTauri()) return;
    import("@tauri-apps/api/app").then((a) => a.getVersion()).then(setVersion).catch(() => {});
    api.selfUpdateSupported().then((ok) => setManualOnly(!ok)).catch(() => {});
    const first = window.setTimeout(() => void checkForUpdates(), 5000);
    const again = window.setInterval(() => void checkForUpdates(), 6 * 60 * 60 * 1000);
    return () => {
      window.clearTimeout(first);
      window.clearInterval(again);
    };
  }, [checkForUpdates]);

  // With background updates on, an available version downloads by itself (once per version).
  const autoTried = useRef("");
  useEffect(() => {
    if (!background || manualOnly || status.phase !== "available") return;
    if (autoTried.current === status.info.version) return;
    autoTried.current = status.info.version;
    void download(true);
  }, [background, manualOnly, status, download]);

  return { status, version, checkForUpdates, download, install, retry, skipVersion, detailsOpen, setDetailsOpen, background, setBackground, manualOnly };
}

const Ctx = createContext<AppUpdate | null>(null);

export function AppUpdateProvider({ children }: { children: ReactNode }) {
  return <Ctx.Provider value={useAppUpdateState()}>{children}</Ctx.Provider>;
}

export function useAppUpdate(): AppUpdate {
  const v = useContext(Ctx);
  if (!v) throw new Error("useAppUpdate needs <AppUpdateProvider>");
  return v;
}
