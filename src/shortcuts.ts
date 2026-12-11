import { useEffect, useState } from "react";

// Every global action, its group and default key. Users can rebind any of them (stored in localStorage).
// "open:<app>" actions are handled by the active desktop; server, "home" and "go:<page>" actions by the app shell.
/** The parts of a keyboard event the shortcut matcher reads. */
export type KeyEventLike = Pick<KeyboardEvent, "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;

/** One bindable action: its id, group, label and default combo. */
export interface Action {
  id: string;
  group: string;
  label: string;
  def: string;
}

const APP_KEYS: [id: string, label: string, def: string][] = [
  ["files", "Files", "Ctrl+Alt+F"],
  ["terminal", "Terminal", "Ctrl+Alt+T"],
  ["websites", "Websites", "Ctrl+Alt+W"],
  ["settings", "Server Settings", "Ctrl+Alt+Comma"],
  ["cron", "Scheduled Tasks", "Ctrl+Alt+C"],
  ["updates", "Package Updates", "Ctrl+Alt+U"],
  ["services", "Services", "Ctrl+Alt+V"],
  ["firewall", "Firewall", "Ctrl+Alt+R"],
  ["fail2ban", "Fail2ban", "Ctrl+Alt+B"],
  ["users", "Users & Groups", "Ctrl+Alt+P"],
  ["software", "Packages", "Ctrl+Alt+S"],
  ["monitor", "System Monitor", "Ctrl+Alt+M"],
  ["overview", "Overview", "Ctrl+Alt+O"],
  ["activity", "Activity", "Ctrl+Alt+A"],
  ["logs", "Logs", "Ctrl+Alt+G"],
  ["security", "Security", "Ctrl+Alt+E"],
  ["pm2", "Node (PM2)", "Ctrl+Alt+Y"],
];

const mac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);

// macOS keeps Ctrl+Space (input source) and Ctrl+↑ (Mission Control) for itself, so the app would never see them.
const MAC_DEFAULTS: Record<string, string> = { spotlight: "Meta+K", missionControl: "Ctrl+Alt+ArrowUp" };

/** The key an action starts with on this computer: the Windows / Linux default, or the macOS one. */
export const platformDefault = (a: Action, onMac: boolean) => (onMac && MAC_DEFAULTS[a.id]) || a.def;

const BASE_ACTIONS: Action[] = [
  { id: "spotlight", group: "General", label: "Search (Spotlight)", def: "Ctrl+Space" },
  { id: "missionControl", group: "General", label: "Show all windows", def: "Ctrl+ArrowUp" },
  { id: "showDesktop", group: "General", label: "Show desktop", def: "Ctrl+Alt+D" },
  { id: "toggleTheme", group: "General", label: "Switch light / dark", def: "Ctrl+Alt+L" },
  { id: "toggleSudo", group: "General", label: "Toggle sudo", def: "Ctrl+Alt+X" },

  { id: "closeWindow", group: "Windows", label: "Close window", def: "Ctrl+Alt+Q" },
  { id: "minimizeWindow", group: "Windows", label: "Minimize window", def: "Ctrl+Alt+H" },
  { id: "maximizeWindow", group: "Windows", label: "Maximize / restore window", def: "Ctrl+Alt+Enter" },
  { id: "nextWindow", group: "Windows", label: "Next window", def: "Ctrl+Alt+ArrowRight" },
  { id: "prevWindow", group: "Windows", label: "Previous window", def: "Ctrl+Alt+ArrowLeft" },
  { id: "snapWindowLeft", group: "Windows", label: "Snap window left / restore", def: "Ctrl+Alt+Shift+ArrowLeft" },
  { id: "snapWindowRight", group: "Windows", label: "Snap window right / restore", def: "Ctrl+Alt+Shift+ArrowRight" },

  { id: "serverMenu", group: "Servers", label: "Open server switcher", def: "Alt+S" },
  { id: "nextServer", group: "Servers", label: "Next server", def: "Alt+BracketRight" },
  { id: "prevServer", group: "Servers", label: "Previous server", def: "Alt+BracketLeft" },
  { id: "newServer", group: "Servers", label: "Connect to another server", def: "Ctrl+Alt+N" },
  ...Array.from({ length: 9 }, (_, i) => ({ id: `server:${i + 1}`, group: "Servers", label: `Switch to server ${i + 1}`, def: `Alt+${i + 1}` })),

  { id: "home", group: "Home", label: "Go to Home (all servers)", def: "Alt+Home" },
  { id: "go:agents", group: "Home", label: "AI agents", def: "Ctrl+Alt+J" },
  { id: "settings", group: "Home", label: "Settings", def: "Ctrl+Alt+I" },
  { id: "go:shortcuts", group: "Home", label: "Keyboard shortcuts", def: "Ctrl+Slash" },

  ...APP_KEYS.map(([id, label, def]) => ({ id: `open:${id}`, group: "Open app", label, def })),
];

export const ACTIONS: Action[] = BASE_ACTIONS.map((a) => ({ ...a, def: platformDefault(a, mac) }));

const KEY = "edgepane.keys";
const read = (): Record<string, string> => {
  try {
    return JSON.parse(localStorage.getItem(KEY) || "{}");
  } catch {
    return {};
  }
};

/** id -> combo ("" means unassigned) */
export function bindings(): Record<string, string> {
  const o = read();
  return Object.fromEntries(ACTIONS.map((a) => [a.id, a.id in o ? o[a.id] : a.def]));
}

const emit = () => window.dispatchEvent(new Event("edgepane:keys"));

export function setBinding(id: string, combo: string) {
  const o = read();
  const def = ACTIONS.find((a) => a.id === id)?.def;
  if (combo === def) delete o[id];
  else o[id] = combo;
  localStorage.setItem(KEY, JSON.stringify(o));
  emit();
}
export const resetBinding = (id: string) => {
  const o = read();
  delete o[id];
  localStorage.setItem(KEY, JSON.stringify(o));
  emit();
};
export const resetAll = () => {
  localStorage.removeItem(KEY);
  emit();
};
export const isCustom = (id: string) => id in read();

export function useBindings() {
  const [b, setB] = useState(bindings());
  useEffect(() => {
    const on = () => setB(bindings());
    window.addEventListener("edgepane:keys", on);
    return () => window.removeEventListener("edgepane:keys", on);
  }, []);
  return b;
}

// ---- combos ----
const NAMED: Record<string, string> = {
  Space: "Space", Enter: "Enter", Tab: "Tab", Backspace: "Backspace", Delete: "Delete", Escape: "Escape",
  ArrowUp: "ArrowUp", ArrowDown: "ArrowDown", ArrowLeft: "ArrowLeft", ArrowRight: "ArrowRight",
  Home: "Home", End: "End", PageUp: "PageUp", PageDown: "PageDown", Comma: "Comma", Period: "Period", Slash: "Slash",
  Backslash: "Backslash", Semicolon: "Semicolon", Quote: "Quote", BracketLeft: "BracketLeft", BracketRight: "BracketRight",
  Backquote: "Backquote", Minus: "Minus", Equal: "Equal",
};

export function keyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit\d$/.test(code)) return code.slice(5);
  if (/^F\d{1,2}$/.test(code)) return code;
  return NAMED[code] || null;
}

/** Turn a keydown into "Ctrl+Alt+T", or null for a bare modifier / unknown key. */
export function comboFromEvent(e: KeyEventLike): string | null {
  const k = keyName(e.code);
  if (!k) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Meta"].filter(Boolean);
  return [...mods, k].join("+");
}

const PRETTY: Record<string, string> = {
  ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→", Comma: ",", Period: ".", Slash: "/", Backslash: "\\",
  Semicolon: ";", Quote: "'", BracketLeft: "[", BracketRight: "]", Backquote: "`", Minus: "-", Equal: "=",
};
export function formatCombo(combo: string) {
  if (!combo) return "Not set";
  return combo
    .split("+")
    .map((p) => (p === "Meta" ? (mac ? "⌘" : "Win") : PRETTY[p] || p))
    .join(" + ");
}

const RESERVED = new Set(["Ctrl+C", "Ctrl+V", "Ctrl+X", "Ctrl+A", "Ctrl+Z", "Ctrl+Y", "Ctrl+S", "Ctrl+F", "Ctrl+R", "Ctrl+W", "Alt+F4", "Ctrl+Shift+C", "Ctrl+Shift+V"]);

/** null when OK, otherwise why the combo cannot be used. */
export function checkCombo(combo: string): string | null {
  const parts = combo.split("+");
  const key = parts[parts.length - 1];
  const hasMod = parts.some((p) => ["Ctrl", "Alt", "Meta"].includes(p));
  if (!hasMod && !/^F\d{1,2}$/.test(key)) return "Include Ctrl, Alt or Win, so typing is never interrupted.";
  if (RESERVED.has(combo)) return `${formatCombo(combo)} is used for copy, paste and editing.`;
  return null;
}

/** Another action already using this combo, if any. */
export function conflictFor(combo: string, exceptId?: string): Action | null {
  const b = bindings();
  const hit = ACTIONS.find((a) => a.id !== exceptId && b[a.id] === combo);
  return hit || null;
}

export function actionForEvent(e: KeyEventLike): string | null {
  const c = comboFromEvent(e);
  if (!c) return null;
  const b = bindings();
  return ACTIONS.find((a) => b[a.id] === c)?.id || null;
}

// Set by the rebinding UI while it is listening, so the global handler stays out of the way.
export const recorder = { active: false };

// Fixed keys inside individual apps (shown for reference).
export const APP_SHORTCUTS: [app: string, keys: [action: string, key: string][]][] = [
  ["Files", [["Open", "Enter"], ["Go up", "Backspace"], ["Move selection", "↑ ↓"], ["Rename", "F2"], ["Delete", "Delete"], ["Refresh", "F5"]]],
  ["Text Editor", [["Save", "Ctrl + S"], ["Indent", "Tab"]]],
  ["System Monitor", [["Move selection", "↑ ↓"], ["Search", "/"], ["Kill process", "F9 / Delete"], ["Pause", "P / Space"]]],
  ["Spotlight", [["Move", "↑ ↓"], ["Open", "Enter"], ["Close", "Esc"]]],
  ["Dialogs", [["Close", "Esc"]]],
];
