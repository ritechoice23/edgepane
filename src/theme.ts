import { useEffect, useState } from "react";

// pref: "system" | "light" | "dark". Resolved theme lands on <html data-theme>.
const KEY = "edgepane.theme";
const mq = window.matchMedia("(prefers-color-scheme: light)");

export const getPref = () => localStorage.getItem(KEY) || "system";
export const resolve = (pref = getPref()) => (pref === "system" ? (mq.matches ? "light" : "dark") : pref);

export function applyTheme() {
  document.documentElement.dataset.theme = resolve();
  window.dispatchEvent(new Event("themechange"));
}

export function setPref(pref) {
  localStorage.setItem(KEY, pref);
  window.dispatchEvent(new Event("themepref"));
  applyTheme();
}

export function initTheme() {
  applyTheme();
  mq.addEventListener("change", () => getPref() === "system" && applyTheme());
}

export function useThemePref() {
  const [pref, setP] = useState(getPref());
  useEffect(() => {
    const on = () => setP(getPref());
    window.addEventListener("themepref", on);
    return () => window.removeEventListener("themepref", on);
  }, []);
  return [pref, setPref, resolve(pref)];
}

const css = (name) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();

/** xterm theme derived from the current tokens. */
export function termTheme() {
  const light = document.documentElement.dataset.theme === "light";
  const base = { background: css("--term-bg"), foreground: css("--term-fg"), cursor: css("--accent"), selectionBackground: light ? "#b9d6ff" : "#2f4a7a" };
  return light
    ? {
        ...base,
        black: "#1f2430", red: "#c91b3a", green: "#12803f", yellow: "#946200", blue: "#0b5fd6", magenta: "#a626a4", cyan: "#0e7490", white: "#6b7280",
        brightBlack: "#4b5563", brightRed: "#e0405a", brightGreen: "#1a9a52", brightYellow: "#b07800", brightBlue: "#2a74e8", brightMagenta: "#bf3fbd", brightCyan: "#1a8aa8", brightWhite: "#111827",
      }
    : base;
}
