import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

const inTauri = () => typeof window !== "undefined" && !!window.__TAURI_INTERNALS__?.metadata;

/** Minimize / maximize / close for the frameless app window (drag the bar to move it). */
export default function SysButtons() {
  const [max, setMax] = useState(false);
  useEffect(() => {
    if (!inTauri()) return;
    const w = getCurrentWindow();
    const sync = () => w.isMaximized().then(setMax).catch(() => {});
    sync();
    let off;
    w.onResized(sync).then((f) => (off = f)).catch(() => {});
    return () => off?.();
  }, []);
  if (!inTauri()) return null;
  const w = getCurrentWindow();
  return (
    <div className="sys-btns">
      <button className="sys-btn" title="Minimize" aria-label="Minimize" onClick={() => w.minimize()}>
        <svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 5h10" stroke="currentColor" strokeWidth="1" /></svg>
      </button>
      <button className="sys-btn" title={max ? "Restore" : "Maximize"} aria-label="Maximize" onClick={() => w.toggleMaximize()}>
        {max ? (
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M2.5 2.5V.5h7v7h-2M.5 2.5h7v7h-7z" stroke="currentColor" strokeWidth="1" /></svg>
        ) : (
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><rect x=".5" y=".5" width="9" height="9" stroke="currentColor" strokeWidth="1" /></svg>
        )}
      </button>
      <button className="sys-btn close" title="Close" aria-label="Close" onClick={() => w.close()}>
        <svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 0l10 10M10 0L0 10" stroke="currentColor" strokeWidth="1" /></svg>
      </button>
    </div>
  );
}
