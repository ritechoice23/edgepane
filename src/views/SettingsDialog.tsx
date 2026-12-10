import { lazy, Suspense, useEffect } from "react";
import ErrorBoundary from "../components/ErrorBoundary.tsx";
import { UiIcon, type UiIconName } from "../components/Icons.tsx";
import { useHoverFocusPref } from "../lib/hoverFocus.ts";
import { useThemePref } from "../theme.ts";

const Agents = lazy(() => import("./Agents.tsx"));
const Preferences = lazy(() => import("./Preferences.tsx"));
const Shortcuts = lazy(() => import("./Shortcuts.tsx"));
const VaultSettings = lazy(() => import("./VaultSettings.tsx"));
const AppUpdates = lazy(() => import("./AppUpdates.tsx"));

type ThemeChoice = "system" | "light" | "dark";

function Appearance() {
  const [pref, setPref] = useThemePref();
  const [hoverFocus, setHoverFocus] = useHoverFocusPref();
  const opts: [ThemeChoice, string, string][] = [
    ["system", "Match system", "Follows your computer's light or dark setting."],
    ["light", "Light", "Bright windows."],
    ["dark", "Dark", "Easy on the eyes at night."],
  ];
  return (
    <div className="obs-scroll">
      <div className="pref-sec">
        <h3>Theme</h3>
        <div className="theme-opts">
          {opts.map(([v, name, help]) => (
            <button key={v} className={`theme-opt ${pref === v ? "on" : ""}`} onClick={() => setPref(v)}>
              <span className={`theme-swatch ${v}`} />
              <b>{name}</b>
              <small>{help}</small>
            </button>
          ))}
        </div>
      </div>
      <div className="pref-sec">
        <h3>Windows</h3>
        <div className="pref-box">
          <div className="set-row">
            <div className="set-label">
              <div className="set-name">Focus follows the pointer</div>
              <div className="set-help">Resting the pointer on a window makes it the active one and brings it to the front, so you can type into it straight away without clicking.</div>
            </div>
            <div className="set-control">
              <button className={`switch ${hoverFocus ? "on" : ""}`} role="switch" aria-checked={hoverFocus} aria-label="Focus follows the pointer" onClick={() => setHoverFocus(!hoverFocus)}>
                <i />
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

export const SECTIONS: [id: string, label: string, icon: UiIconName, help: string][] = [
  ["appearance", "Appearance", "palette", "Light, dark, or follow your system."],
  ["agents", "AI agents", "agent", "Let tools such as Claude Code, Codex and OpenCode work with your servers."],
  ["vault", "Saved logins", "lock", "Passwords and SSH keys, encrypted with one master password."],
  ["monitoring", "Monitoring & alerts", "bell", "What to watch while you are connected, and when to tell you."],
  ["data", "Data & storage", "folder", "Where EdgePane keeps your activity log and file versions."],
  ["updates", "Updates", "refresh", "Keep EdgePane up to date."],
  ["shortcuts", "Keyboard shortcuts", "keyboard", "See and change every shortcut."],
];

/** Everything about the app itself (not about one server), in a dialog with a sidebar. */
export interface SettingsDialogProps {
  section: string | null;
  onSection: (id: string) => void;
  onClose: () => void;
}

export default function SettingsDialog({ section, onSection, onClose }: SettingsDialogProps) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !e.defaultPrevented && !document.querySelector(".modal") && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const cur = SECTIONS.find((s) => s[0] === section) || SECTIONS[0];

  return (
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="settings-dlg" role="dialog" aria-label="Settings">
        <nav className="settings-nav">
          <div className="settings-title">Settings</div>
          {SECTIONS.map(([id, label, icon]) => (
            <button key={id} className={`home-nav-item ${cur[0] === id ? "on" : ""}`} onClick={() => onSection(id)}>
              <UiIcon name={icon} size={16} />
              <span>{label}</span>
            </button>
          ))}
        </nav>
        <section className="settings-main">
          <header className="settings-head">
            <div>
              <h2>{cur[1]}</h2>
              <p>{cur[3]}</p>
            </div>
            <button className="icon-btn" onClick={onClose} aria-label="Close settings">
              <UiIcon name="close" size={14} />
            </button>
          </header>
          <div className="settings-body">
            <ErrorBoundary key={cur[0]}>
              <Suspense fallback={<div className="center muted">Loading…</div>}>
                {cur[0] === "appearance" && <Appearance />}
                {cur[0] === "agents" && <Agents active />}
                {cur[0] === "vault" && <VaultSettings />}
                {cur[0] === "monitoring" && <Preferences section="monitoring" />}
                {cur[0] === "data" && <Preferences section="data" />}
                {cur[0] === "updates" && <AppUpdates />}
                {cur[0] === "shortcuts" && <Shortcuts />}
              </Suspense>
            </ErrorBoundary>
          </div>
        </section>
      </div>
    </div>
  );
}
