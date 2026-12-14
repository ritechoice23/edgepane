import { machine } from "../lib/machine.ts";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, Suspense } from "react";
import type { MouseEvent as ReactMouseEvent, PointerEvent as ReactPointerEvent } from "react";
import { APPS, APP_LIST, AppIcon, isAppId, preloadApps } from "./registry.tsx";
import type { AppId, AppLaunchProps, CloseGuard, NotifAction, WinState } from "./registry.tsx";
import type { Profile, Session } from "../types/core.ts";
import type { Accent } from "../lib/accent.ts";
import type { UiIconName } from "../components/Icons.tsx";
import { prefetchServer } from "../api.ts";
import Window from "./Window.tsx";
import { getHoverFocus, isDragging, overlayIsOpen, shouldHoverFocus, typingInOtherWindow } from "../lib/hoverFocus.ts";
import TopBar from "./TopBar.tsx";
import { useSudo } from "./useSudo.ts";
import Spotlight from "./Spotlight.tsx";
import MissionControl from "./MissionControl.tsx";
import ErrorBoundary from "../components/ErrorBoundary.tsx";
import ContextMenu from "../components/ContextMenu.tsx";
import type { ContextMenuItem } from "../components/ContextMenu.tsx";
import { fitWindow, placeWindow, snapWindow } from "./windowLayout.ts";
import type { SnapSide } from "./windowLayout.ts";
import { terminalStartupCommand } from "../lib/termsudo.ts";
import { restoreWorkspace, serializeWorkspace } from "./workspace.ts";
import { registerWorkspaceGuard } from "../appState.ts";


interface DesktopIcon {
  key: string;
  app: AppId;
  label: string;
  props: AppLaunchProps;
  glyph?: UiIconName;
}

function topVisible(list: WinState[], except?: string): string | null {
  return list.filter((w) => !w.min && !w.closing && w.id !== except).sort((a, b) => b.z - a.z)[0]?.id ?? null;
}

/** An app a notification wants opened on this server. */
export interface LaunchRequest {
  conn?: string;
  app: string;
  n?: number;
}

export interface DesktopProps {
  session: Session;
  onDisconnect: () => void;
  active?: boolean;
  servers?: Session[];
  activeId: string | null;
  onSwitch: (id: string) => void;
  onAddServer: (profile: Profile | null) => void;
  onCloseServer: (id: string) => void;
  onAccent: (id: string, accent: Accent) => void;
  onHome: () => void;
  onAction: (a: NotifAction) => void;
  dockPins: AppId[];
  onToggleDockPin: (app: AppId) => void;
  onSettings: (section?: string) => void;
  launch: LaunchRequest | null;
  onLaunched?: () => void;
}

export default function Desktop({ session, onDisconnect, active = true, servers = [], activeId, onSwitch, onAddServer, onCloseServer, onAccent, onHome, onAction, dockPins, onToggleDockPin, onSettings, launch, onLaunched }: DesktopProps) {
  const [wins, setWins] = useState<WinState[]>([]);
  const [focusId, setFocusId] = useState<string | null>(null);
  const { elevated, setElevated, toggle: toggleSudo, runAs, setRunAs } = useSudo(session);
  const [menu, setMenu] = useState<{ x: number; y: number; items: ContextMenuItem[] } | null>(null);
  const [selIcon, setSelIcon] = useState<string | null>(null);
  const [spot, setSpot] = useState(false);
  const [mc, setMc] = useState(false);
  const zRef = useRef(10);
  const seq = useRef(0);
  const guards = useRef<Record<string, CloseGuard>>({});
  const deskRef = useRef<HTMLDivElement>(null);
  const iconsRef = useRef<HTMLDivElement>(null);
  const dockRef = useRef<HTMLElement>(null);
  const winsRef = useRef(wins);
  winsRef.current = wins;
  const [, refreshWall] = useState(0);
  useEffect(() => {
    const update = () => refreshWall(n => n + 1);
    window.addEventListener("edgepane:machine", update);
    return () => window.removeEventListener("edgepane:machine", update);
  }, []);
  useEffect(() => {
    if (active && session.profileId) machine(session.profileId).update({ last: Date.now() });
  }, [active, session.profileId]);
  const workspaceKey = session.profileId ? `edgepane.workspace.v1.${session.profileId}.${session.key}` : null;
  const [workspaceReady, setWorkspaceReady] = useState(false);

  useLayoutEffect(() => {
    if (workspaceKey && deskRef.current) {
      try {
        const { clientWidth, clientHeight } = deskRef.current;
        const windows = restoreWorkspace(localStorage.getItem(workspaceKey), APPS, clientWidth, clientHeight);
        seq.current = windows.length;
        zRef.current = 10 + windows.length;
        setWins(windows);
        setFocusId(topVisible(windows));
      } catch { /* workspaces still function without local storage */ }
    }
    setWorkspaceReady(true);
  }, [workspaceKey]);

  useLayoutEffect(() => {
    const desk = deskRef.current;
    if (!desk) return;
    const observer = new ResizeObserver(() => {
      const { clientWidth, clientHeight } = desk;
      if (!clientWidth || !clientHeight) return;
      setWins((windows) => windows.map((w) => ({
        ...w, ...fitWindow(w, clientWidth, clientHeight),
      })));
    });
    observer.observe(desk);
    return () => observer.disconnect();
  }, []);

  const saveWorkspace = useCallback(() => {
    if (!workspaceKey) return;
    try {
      const next = serializeWorkspace(winsRef.current);
      if (localStorage.getItem(workspaceKey) !== next) localStorage.setItem(workspaceKey, next);
    } catch { /* workspaces still function without local storage */ }
  }, [workspaceKey]);

  const canCloseWindows = useCallback(() =>
    winsRef.current.every((w) => w.closing || guards.current[w.id]?.() !== false), []);

  useLayoutEffect(() => registerWorkspaceGuard(session.id, () => {
    if (!canCloseWindows()) return false;
    saveWorkspace();
    return true;
  }), [session.id, canCloseWindows, saveWorkspace]);

  useEffect(() => {
    if (!workspaceReady || !workspaceKey) return;
    const timer = setTimeout(saveWorkspace, 200);
    return () => clearTimeout(timer);
  }, [wins, workspaceReady, workspaceKey, saveWorkspace]);

  useEffect(() => {
    if (!workspaceReady || !workspaceKey) return;
    window.addEventListener("pagehide", saveWorkspace);
    return () => {
      window.removeEventListener("pagehide", saveWorkspace);
      saveWorkspace();
    };
  }, [workspaceReady, workspaceKey, saveWorkspace]);

  const patch = useCallback((id: string, p: Partial<WinState>) => setWins((l) => l.map((w) => (w.id === id ? { ...w, ...p } : w))), []);

  const focus = useCallback((id: string) => {
    setFocusId((cur) => {
      if (cur === id) return cur;
      zRef.current += 1;
      const z = zRef.current;
      setWins((l) => l.map((w) => (w.id === id ? { ...w, z, min: false } : w)));
      return id;
    });
  }, []);

  /** The pointer rested on a window: make it the active one and bring it to the front, as a click would. */
  const hoverFocus = useCallback((id: string) => {
    const w = winsRef.current.find((x) => x.id === id);
    if (!w || w.min || w.closing) return;
    const ok = shouldHoverFocus({ enabled: getHoverFocus(), alreadyActive: focusRef.current === id, dragging: isDragging(), overlayOpen: overlayIsOpen(), typingElsewhere: typingInOtherWindow(id) });
    if (ok) focus(id);
  }, [focus]);

  const openApp = useCallback((app: AppId, props: AppLaunchProps = {}, side?: SnapSide) => {
    const a = APPS[app];
    const existing = winsRef.current.find((w) => w.app === app && !w.closing && (a.single || (side && app === "editor" && w.props.path === props.path)));
    const z = ++zRef.current;
    if (existing) {
      // Re-opening a single-window app with new props (a search hit) hands them to the running window.
      const fresh = Object.keys(props).length ? { props: { ...props, n: Date.now() } } : {};
      const tile = side ? { snap: side, max: false } : {};
      setWins((l) => l.map((w) => (w.id === existing.id ? { ...w, ...fresh, ...tile, min: false, z } : w)));
      setFocusId(existing.id);
      return;
    }
    seq.current += 1;
    const id = `w${seq.current}`;
    const n = (seq.current - 1) % 8;
    const r = deskRef.current!.getBoundingClientRect();
    const icons = iconsRef.current;
    const launcherRight = icons ? icons.offsetLeft + icons.offsetWidth : 0;
    const bounds = placeWindow(r.width, r.height, launcherRight, a.w, a.h, n);
    const launchProps = app === "terminal" ? { ...props, cmd: terminalStartupCommand(props, session, runAs) } : props;
    setWins((l) => [...l, { id, app, props: launchProps, title: a.title, ...bounds, z, min: false, max: false, snap: side }]);
    setFocusId(id);
  }, [session, runAs]);

  const close = useCallback((id: string) => {
    const guard = guards.current[id];
    if (guard && guard() === false) return;
    delete guards.current[id];
    patch(id, { closing: true });
    setTimeout(() => {
      setWins((l) => {
        const next = l.filter((w) => w.id !== id);
        setFocusId((cur) => (cur === id ? topVisible(next) : cur));
        return next;
      });
    }, 160);
  }, [patch]);

  const minimize = useCallback((id: string) => {
    patch(id, { min: true });
    setFocusId((cur) => cur === id ? topVisible(winsRef.current, id) : cur);
  }, [patch]);

  const toggleMax = useCallback((id: string) => setWins((l) => l.map((w) => (w.id === id ? { ...w, max: !w.max } : w))), []);
  const applySnap = useCallback((id: string, side: SnapSide, floatingPosition?: Pick<WinState, "x" | "y">) => {
    setWins((list) => snapWindow(list, id, side, floatingPosition));
  }, []);

  // Show Desktop: hide every window, or bring back the ones it hid.
  const hidden = useRef<string[]>([]);
  const showDesktop = useCallback(() => {
    const visible = winsRef.current.filter((w) => !w.min);
    if (visible.length) {
      hidden.current = visible.map((w) => w.id);
      setWins((l) => l.map((w) => (w.min ? w : { ...w, min: true })));
      setFocusId(null);
    } else if (hidden.current.length) {
      const ids = hidden.current;
      hidden.current = [];
      setWins((l) => l.map((w) => (ids.includes(w.id) ? { ...w, min: false } : w)));
      setFocusId(topVisible(winsRef.current.filter((w) => ids.includes(w.id)).map((w) => ({ ...w, min: false }))));
    }
  }, []);

  // Warm every app's code in the background so windows open with no spinner.
  useEffect(() => {
    preloadApps();
  }, []);

  // ...and the data each app asks for when it first opens.
  useEffect(() => prefetchServer(session), [session.id]);

  // A notification asked for an app on this server.
  useEffect(() => {
    if (launch && isAppId(launch.app)) {
      openApp(launch.app);
      onLaunched?.();
    }
  }, [launch, openApp, onLaunched]);

  const toggleMc = useCallback(() => setMc((v) => !v), []);
  const api = { openApp, focus, close, minimize, toggleMax, showDesktop, toggleMc };

  // Shortcuts arrive from the app shell as "edgepane:action" events; only the visible desktop answers.
  const focusRef = useRef<string | null>(null);
  focusRef.current = focusId;
  const elevRef = useRef(elevated);
  elevRef.current = elevated;
  useEffect(() => {
    if (!active) return;
    const cycle = (dir: number) => {
      const list = winsRef.current.filter((w) => !w.closing).sort((a, b) => a.id.localeCompare(b.id, undefined, { numeric: true }));
      if (!list.length) return;
      const i = list.findIndex((w) => w.id === focusRef.current);
      focus(list[(i + dir + list.length) % list.length].id);
    };
    const on = (e: Event) => {
      const id = (e as CustomEvent<string>).detail;
      const cur = focusRef.current;
      if (id.startsWith("open:")) {
        const app = id.slice(5);
        if (isAppId(app)) openApp(app);
      }
      else if (id === "spotlight") setSpot((v) => !v);
      else if (id === "missionControl") setMc((v) => !v);
      else if (id === "showDesktop") showDesktop();
      else if (id === "toggleSudo") !session.isRoot && toggleSudo();
      else if (id === "closeWindow") cur && close(cur);
      else if (id === "minimizeWindow") cur && minimize(cur);
      else if (id === "maximizeWindow") cur && toggleMax(cur);
      else if (id === "nextWindow") cycle(1);
      else if (id === "prevWindow") cycle(-1);
      else if (id === "snapWindowLeft") cur && applySnap(cur, "left");
      else if (id === "snapWindowRight") cur && applySnap(cur, "right");
    };
    window.addEventListener("edgepane:action", on);
    return () => window.removeEventListener("edgepane:action", on);
  }, [active, openApp, focus, close, minimize, toggleMax, applySnap, showDesktop, toggleSudo, session.isRoot]);

  const desktopIcons: DesktopIcon[] = [
    ...APP_LIST.filter(([, a]) => a.desktop).map(([id, a]) => ({ key: id, app: id, label: a.title, props: {} })),
  ];
  desktopIcons.splice(1, 0, { key: "home", app: "files", label: "Home", props: { startPath: session.home }, glyph: "home" });

  // Right-click: the menu depends on what was clicked. Windows own their own menus (a window that has none
  // gets no menu at all); only the bare desktop and its icons answer here.
  const closeMenu = useCallback(() => setMenu(null), []);
  const pinAction = (app: AppId): ContextMenuItem => ({
    label: dockPins.includes(app) ? "Unpin from Dock" : "Pin to Dock",
    run: () => onToggleDockPin(app),
  });

  const ctx = (e: ReactMouseEvent<HTMLDivElement>) => {
    const t = e.target as Element;
    if (t.closest?.(".win")) {
      // Keep the native menu where it is useful (text fields, terminal, selected text); otherwise hide it.
      const editable = t.closest("input, textarea, select, [contenteditable='true'], .xterm, .cm-editor");
      if (!editable && !window.getSelection()?.toString()) e.preventDefault();
      return;
    }
    e.preventDefault();
    const icon = t.closest<HTMLElement>(".dicon");
    if (icon) {
      const i = desktopIcons.find((d) => d.key === icon.dataset.key);
      if (i) {
        setSelIcon(i.key);
        const { left, bottom } = icon.getBoundingClientRect();
        setMenu({ x: e.clientX || left, y: e.clientY || bottom, items: [
          { label: "Open", run: () => openApp(i.app, i.props) },
          i.key !== "home" && pinAction(i.app),
        ] });
        return;
      }
    }
    setSelIcon(null);
    setMenu({ x: e.clientX, y: e.clientY, items: menuItems });
  };

  const menuItems: ContextMenuItem[] = [
    { label: "New Terminal", run: () => openApp("terminal") },
    { label: "Open Files", run: () => openApp("files") },
    { label: "System Monitor", run: () => openApp("monitor") },
    { sep: true },
    { label: "All Windows", run: toggleMc },
    { label: "Show Desktop", run: showDesktop },
    { label: "Clear Workspace", disabled: wins.length === 0, run: () => {
      if (!confirm("Close all windows and clear this server's saved workspace?")) return;
      if (!canCloseWindows()) return;
      guards.current = {};
      hidden.current = [];
      setWins([]);
      setFocusId(null);
    } },
    { label: "Websites", run: () => openApp("websites") },
    { label: "Packages", run: () => openApp("software") },
    { label: "Server Settings", run: () => openApp("settings") },
    { label: "Services", run: () => openApp("services") },
    { label: "Settings…", run: () => onSettings() },
    { label: "Home (all servers)", run: () => onHome() },
    { sep: true },
    { label: "Disconnect", run: onDisconnect },
  ];

  const openWindows = wins.filter((w) => !w.closing);
  const autoHideDock = openWindows.some((w) => w.max && !w.min);
  const pinnedItems = dockPins.map((app) => ({ app, win: openWindows.find((w) => w.app === app), key: app }));
  const pinnedWindows = new Set(pinnedItems.map((item) => item.win?.id));
  const dockItems = [...pinnedItems, ...openWindows.filter((w) => !pinnedWindows.has(w.id)).map((w) => ({ app: w.app, win: w, key: w.id }))];

  return (
    <div className="os" data-accent={session.accent}>
      <TopBar
        session={session}
        elevated={elevated}
        setElevated={setElevated}
        runAs={runAs}
        setRunAs={setRunAs}
        onDisconnect={onDisconnect}
        active={active}
        servers={servers}
        activeId={activeId}
        onSwitch={onSwitch}
        onAddServer={onAddServer}
        onCloseServer={onCloseServer}
        onAccent={onAccent}
        onHome={onHome}
        onAction={onAction}
        onSettings={onSettings}
        {...api}
      />
      <div
        className="desk"
        style={{ background: "linear-gradient(var(--machine-shade),var(--machine-shade)),url(" + machine(session.profileId || session.id).image + ") center/cover" }}
        ref={deskRef}
        onPointerDown={(e: ReactPointerEvent<HTMLDivElement>) => {
          if (e.target === e.currentTarget || (e.target as Element).classList.contains("icons")) {
            setSelIcon(null);
          }
        }}
        onContextMenu={ctx}
      >
        <div className="icons" ref={iconsRef}>
          {desktopIcons.map((i) => (
            <button
              key={i.key}
              type="button"
              className={`dicon ${selIcon === i.key ? "sel" : ""}`}
              data-key={i.key}
              onPointerDown={(e) => (e.stopPropagation(), setSelIcon(i.key))}
              onClick={(e) => {
                if (e.detail === 0) openApp(i.app, i.props);
              }}
              onDoubleClick={() => openApp(i.app, i.props)}
            >
              <AppIcon app={i.app} glyph={i.glyph} />
              <span className="dicon-label">{i.label}</span>
            </button>
          ))}
        </div>

        {wins.map((w) => {
          const { Component } = APPS[w.app];
          return (
            <Window
              key={w.id}
              win={w}
              focused={focusId === w.id}
              onFocus={() => focus(w.id)}
              onHover={() => hoverFocus(w.id)}
              onChange={(p) => patch(w.id, p)}
              onSnap={(side, floatingPosition) => applySnap(w.id, side, floatingPosition)}
              onClose={() => close(w.id)}
              onMinimize={() => minimize(w.id)}
              onMaximize={() => toggleMax(w.id)}
            >
              <ErrorBoundary>
              <Suspense fallback={<div className="center muted">Loading…</div>}>
              <Component
                {...w.props}
                winId={w.id}
                session={session}
                elevated={elevated || session.isRoot}
                runAs={runAs}
                active={active && !w.min}
                focused={active && focusId === w.id}
                openApp={openApp}
                openSettings={onSettings}
                setTitle={(t: string) => patch(w.id, { title: t })}
                guard={(fn) => void (guards.current[w.id] = fn)}
              />
              </Suspense>
              </ErrorBoundary>
            </Window>
          );
        })}

        {mc && <MissionControl wins={wins} focusId={focusId} focus={focus} close={close} openApp={openApp} onClose={() => setMc(false)} />}
        {active && spot && <Spotlight key={runAs ?? ""} session={session} elevated={elevated || session.isRoot} openApp={openApp} onHome={onHome} onSettings={onSettings} onDisconnect={onDisconnect} onClose={() => setSpot(false)} />}

      </div>
      {active && dockItems.length > 0 && <div className={`dock-tray${autoHideDock ? " auto-hide" : ""}`} inert={spot || mc}>
        {autoHideDock && <button
          type="button"
          className="dock-handle"
          title="Show app dock"
          aria-label="Show app dock"
          onClick={() => dockRef.current?.querySelector("button")?.focus()}
        />}
        <nav ref={dockRef} className="dock" aria-label="App dock" onContextMenu={(e) => e.preventDefault()}>
          {dockItems.map(({ app, win, key }) => {
            const selected = !!win && focusId === win.id && !win.min;
            const title = win ? `${win.title}${win.min ? " (minimized)" : ""}` : `Open ${APPS[app].title}`;
            return <button
              key={key}
              type="button"
              className={`dock-item ${win ? "running" : ""} ${win?.min ? "min" : ""} ${selected ? "on" : ""}`}
              title={title}
              aria-label={title}
              aria-pressed={win ? selected : undefined}
              onClick={(e) => {
                if (e.detail > 0) e.currentTarget.blur();
                if (!win) openApp(app);
                else if (selected) minimize(win.id);
                else focus(win.id);
              }}
              onContextMenu={(e) => {
                e.preventDefault();
                const { left, bottom } = e.currentTarget.getBoundingClientRect();
                setMenu({ x: e.clientX || left, y: e.clientY || bottom, items: [
                  app !== "editor" && !APPS[app].single && { label: `New ${APPS[app].title} window`, run: () => openApp(app) },
                  app !== "editor" && pinAction(app),
                  win && { label: "Close Window", run: () => close(win.id) },
                ] });
              }}
            >
              <AppIcon app={app} size={34} />
            </button>;
          })}
        </nav>
      </div>}
      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={closeMenu} />}
    </div>
  );
}
