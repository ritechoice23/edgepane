import { canCloseWorkspace, setConnected } from "./appState.ts";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, errText, listen } from "./api.ts";
import type { Alert } from "./types/security.ts";
import type { ConnectReq, Connected, ConnState, Profile, Session } from "./types/core.ts";
import { resolveAccent } from "./lib/accent.ts";
import type { Accent } from "./lib/accent.ts";
import { connStateText, jumpMessage, parseJumpError } from "./lib/jump.ts";
import { holdPopup } from "./lib/quiet.ts";
import { popupOnce } from "./lib/popups.ts";
import { AgentApprovalBanner } from "./components/AgentApproval.tsx";
import type { NotificationAction } from "./components/Notifications.tsx";
import { ToastProvider, useToast } from "./components/Toast.tsx";
import { useVault, VaultProvider } from "./components/Vault.tsx";
import Home from "./views/Home.tsx";
import { AppUpdateProvider } from "./appUpdate.tsx";
import UpdatePrompt from "./components/UpdatePrompt.tsx";
import SettingsDialog from "./views/SettingsDialog.tsx";
import Desktop from "./os/Desktop.tsx";
import { isAppId } from "./os/registry.tsx";
import type { AppId } from "./os/registry.tsx";
import { actionForEvent, recorder } from "./shortcuts.ts";
import { getPref, resolve, setPref } from "./theme.ts";

const DOCK_PINS_KEY = "edgepane.dockPins";

function readDockPins(): AppId[] {
  try {
    const pins: unknown = JSON.parse(localStorage.getItem(DOCK_PINS_KEY) ?? "null");
    if (Array.isArray(pins)) return [...new Set(pins.filter((pin): pin is AppId => typeof pin === "string" && isAppId(pin) && pin !== "editor"))];
  } catch { /* use the default pins if local preferences are unavailable */ }
  return ["files", "terminal", "services", "logs"];
}

/** What a connect attempt used: the full request, or just where a saved server lives (its secrets came from the vault). */
export type ConnectedReq = ConnectReq | Pick<ConnectReq, "host" | "port" | "user">;

/** The Home page's "connect to a server" state. */
export interface ConnectingState {
  profile?: Profile;
  /** host key fingerprint the person is being asked to trust */
  trust?: string | null;
  /** set when that fingerprint belongs to a jump host rather than the server itself */
  trustJump?: { host: string; port: number } | null;
  error?: string;
}

/** An app a notification wants opened inside a server. */
export interface LaunchRequest {
  conn: string;
  app: string;
  n: number;
}

const toSession = (c: Connected, req: ConnectedReq, profile: Profile): Session => ({
  id: c.id,
  user: c.user,
  isRoot: c.is_root,
  home: c.home,
  key: c.key,
  host: req.host,
  port: req.port,
  profileId: profile.id,
  label: profile.name || req.host,
  accent: resolveAccent(profile.id, profile.accent),
});

function Shell() {
  const toast = useToast();
  const vault = useVault();
  const [sessions, setSessions] = useState<Session[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  // activeId === null means the Home page (your servers).
  const [settings, setSettings] = useState<string | null>(null); // null | section id of the open Settings dialog
  const [connecting, setConnecting] = useState<ConnectingState | null>(null);
  const [launch, setLaunch] = useState<LaunchRequest | null>(null);
  const [dockPins, setDockPins] = useState(readDockPins);
  useEffect(() => {
    try { localStorage.setItem(DOCK_PINS_KEY, JSON.stringify(dockPins)); } catch { /* this session can still use the dock */ }
  }, [dockPins]);
  const toggleDockPin = useCallback((app: AppId) => {
    setDockPins((pins) => pins.includes(app) ? pins.filter((pin) => pin !== app) : [...pins, app]);
  }, []);
  const sref = useRef({ sessions, activeId });
  sref.current = { sessions, activeId };
  const lastActiveId = useRef<string | null>(null);
  useEffect(() => {
    if (activeId !== null) lastActiveId.current = activeId;
  }, [activeId]);
  useEffect(() => setConnected(sessions.length), [sessions]);
  // Connection details live in memory only for this run, so switching back to a server is instant
  // without ever writing a password to disk.
  const creds = useRef<Record<string, ConnectReq>>({});
  const forgetProfile = (id: string) => {
    delete creds.current[id];
    try {
      for (const key of Object.keys(localStorage)) {
        if (key.startsWith(`edgepane.workspace.v1.${id}.`)) localStorage.removeItem(key);
      }
    } catch {
      toast("Could not clear the saved workspace on this computer.", "error");
    }
  };
  useEffect(() => {
    const clearCredentials = () => { creds.current = {}; };
    window.addEventListener("edgepane:data-changed", clearCredentials);
    return () => window.removeEventListener("edgepane:data-changed", clearCredentials);
  }, []);

  // Alerts raised by the background monitor surface as a message, whichever server they belong to.
  useEffect(() => {
    let off: (() => void) | undefined;
    listen<Alert>("alert", async (e) => {
      // Quiet hours hold back pop-ups for warnings (the bell still lists them); critical alerts always show.
      const prefs = await api.prefsGet().catch(() => null);
      if (prefs && holdPopup(prefs, e.payload.severity)) return;
      // A problem that is still there from last time is in the bell, not a pop-up on every login.
      if (!popupOnce(e.payload)) return;
      toast(`${e.payload.label}: ${e.payload.message}`, "error");
    }).then((f) => (off = f)).catch(() => {});
    return () => off?.();
  }, [toast]);

  // The connection watcher: say when a server's link dropped, came back, or could not be restored.
  useEffect(() => {
    let off: (() => void) | undefined;
    listen<ConnState>("conn-state", (e) => {
      const c = e.payload;
      // one notice per outage: the first try, the recovery, or giving up (the tries in between stay quiet)
      if (c.state === "reconnecting" && c.attempt > 1) return;
      toast(connStateText(c), c.state === "connected" ? "info" : "error");
    }).then((f) => (off = f)).catch(() => {});
    return () => off?.();
  }, [toast]);

  // A saved tunnel that could not start (its port is taken, the target is down...).
  useEffect(() => {
    let off: (() => void) | undefined;
    listen<{ conn: string; name: string; error: string }>("tunnel-error", (e) => toast(`Tunnel “${e.payload.name}” could not start: ${e.payload.error}`, "error")).then((f) => (off = f)).catch(() => {});
    return () => off?.();
  }, [toast]);

  // An agent asking permission needs a human, whichever window is in front.

  const switchTo = useCallback((id: string) => setActiveId(id), []);
  const goHome = useCallback(() => setActiveId(null), []);
  const openSettings = useCallback((section = "appearance") => setSettings(section), []);
  const startConnect = useCallback((c: ConnectingState = {}) => {
    setActiveId(null);
    setConnecting(c);
  }, []);

  /** A notification's button: open the app on its server, or Home / Settings. */
  const runAction = useCallback(
    (a?: NotificationAction) => {
      if (a?.app) {
        const conn = a.conn;
        if (conn !== undefined && sref.current.sessions.some((s) => s.id === conn)) {
          setActiveId(conn);
          setLaunch({ conn, app: a.app, n: Date.now() });
          return;
        }
        toast("That server is not open any more.", "info");
        return goHome();
      }
      if (a?.page === "servers") goHome();
      else openSettings(a?.page || "agents");
    },
    [goHome, openSettings, toast]
  );

  const onConnected = (c: Connected, req: ConnectedReq, profile: Profile) => {
    const dup = sref.current.sessions.find((x) => x.profileId === profile.id);
    if (dup) {
      // Already open: keep that desktop (and its windows) and drop the extra connection.
      api.disconnect(c.id).catch(() => {});
      setActiveId(dup.id);
      setConnecting(null);
      toast(`Already connected to ${dup.label}. Switched to it.`, "info");
      return;
    }
    if ("auth" in req && req.auth) creds.current[profile.id] = req;
    const s = toSession(c, req, profile);
    setSessions((l) => [...l, s]);
    setActiveId(s.id);
    setConnecting(null);
  };

  const disconnecting = useRef(new Set<string>());
  const closeSession = useCallback(async (id: string) => {
    if (disconnecting.current.has(id) || !canCloseWorkspace(id)) return;
    disconnecting.current.add(id);
    try {
      await api.disconnect(id);
      const left = sref.current.sessions.filter((s) => !disconnecting.current.has(s.id));
      setSessions((list) => list.filter((s) => s.id !== id));
      setActiveId((a) => a === id ? left.at(-1)?.id ?? null : a);
    } catch (error) {
      toast(errText(error), "error");
    } finally {
      disconnecting.current.delete(id);
    }
  }, [toast]);

  /** Give a server its colour now and remember it with the saved server. */
  const setAccent = useCallback(
    async (id: string, accent: Accent) => {
      setSessions((l) => l.map((s) => (s.id === id ? { ...s, accent } : s)));
      const pid = sref.current.sessions.find((s) => s.id === id)?.profileId;
      if (!pid) return;
      try {
        const p = (await api.profilesList()).find((x) => x.id === pid);
        if (p) await api.profileSave({ ...p, accent });
      } catch (e) {
        toast(`Could not remember the colour: ${errText(e)}`, "error");
      }
    },
    [toast]
  );

  /** Reconnect a saved server straight away when its credentials are still in memory. */
  const quickConnect = async (p: Profile) => {
    const req = creds.current[p.id];
    try {
      if (req && req.host === p.host && req.port === p.port && req.user === p.user
        && (req.jumpId ?? null) === (p.jump ?? null) && req.auth.type === p.auth
        && (req.auth.type !== "key" || req.auth.path === p.keyPath)) {
        return onConnected(await api.connect({ ...req, acceptFingerprint: null }), req, p);
      }
      delete creds.current[p.id];
      // Not typed this run: use what the vault has saved for this server.
      let c: Connected;
      try {
        c = await api.connectSaved(p.id);
      } catch (e) {
        if (errText(e) !== "VAULT_LOCKED") throw e;
        if (!(await vault.require())) return;
        c = await api.connectSaved(p.id);
      }
      onConnected(c, { host: p.host, port: p.port, user: p.user }, p);
    } catch (e) {
      const msg = errText(e);
      const jump = parseJumpError(msg);
      const unknownHost = msg.startsWith("HOSTKEY_UNKNOWN|");
      if (jump?.kind === "unknown") return startConnect({ profile: p, trust: jump.fp, trustJump: { host: jump.host, port: jump.port } });
      startConnect({ profile: p, trust: unknownHost ? msg.split("|")[1] : null, error: jump ? jumpMessage(jump) : msg === "NO_SECRET" || unknownHost ? "" : msg });
    }
  };

  // Global shortcuts. Server actions are handled here; everything else goes to the active desktop.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (recorder.active || document.querySelector(".overlay")) return;
      const id = actionForEvent(e);
      if (!id) return;
      e.preventDefault();
      e.stopPropagation();
      const { sessions: ss, activeId: cur } = sref.current;
      const idx = ss.findIndex((s) => s.id === cur);
      if (id.startsWith("server:")) {
        const s = ss[Number(id.slice(7)) - 1];
        if (s) setActiveId(s.id);
        else toast(`No server in slot ${id.slice(7)}`, "info");
      } else if ((id === "nextServer" || id === "prevServer") && ss.length > 1) {
        setActiveId(ss[(idx + (id === "nextServer" ? 1 : ss.length - 1)) % ss.length].id);
      } else if (id === "newServer") startConnect({});
      else if (id === "home") goHome();
      else if (id === "settings") openSettings();
      else if (id.startsWith("go:")) openSettings(id.slice(3));
      else if (id === "toggleTheme") setPref(resolve(getPref()) === "dark" ? "light" : "dark");
      else window.dispatchEvent(new CustomEvent("edgepane:action", { detail: id }));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [toast, goHome, openSettings, startConnect]);

  return (
    <>
      {sessions.map((s) => (
        <div key={s.id} className={`desk-layer ${s.id === activeId ? "active" : "hidden"}`}>
          <Desktop
            session={s}
            active={s.id === activeId}
            servers={sessions}
            activeId={activeId}
            onSwitch={switchTo}
            onAddServer={(profile) => (profile ? quickConnect(profile) : startConnect({}))}
            onDisconnect={() => closeSession(s.id)}
            onCloseServer={closeSession}
            onAccent={setAccent}
            onHome={goHome}
            onSettings={openSettings}
            onAction={runAction}
            dockPins={dockPins}
            onToggleDockPin={toggleDockPin}
            launch={launch?.conn === s.id ? launch : null}
            onLaunched={() => setLaunch(null)}
          />
        </div>
      ))}
      {activeId === null && (
        <div className="desk-layer active">
          <Home
            sessions={sessions}
            recentSessionId={lastActiveId.current}
            connecting={connecting}
            onEnter={switchTo}
            onCloseServer={closeSession}
            onForgotten={forgetProfile}
            onConnectProfile={quickConnect}
            onNewServer={() => setConnecting({})}
            onCancelConnect={() => setConnecting(null)}
            onConnected={onConnected}
            onAction={runAction}
            onSettings={openSettings}
          />
        </div>
      )}
      <AgentApprovalBanner />
      {settings && <SettingsDialog section={settings} onSection={setSettings} onClose={() => setSettings(null)} />}
    </>
  );
}

export default function App() {
  return (
    <ToastProvider>
      <VaultProvider>
        <AppUpdateProvider>
          <Shell />
          <UpdatePrompt />
        </AppUpdateProvider>
      </VaultProvider>
    </ToastProvider>
  );
}
