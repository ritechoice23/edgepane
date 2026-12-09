import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { getCurrentWindow } from "@tauri-apps/api/window";
import Modal from "./Modal.tsx";
import { getConnected } from "../appState.ts";

// Tauri injects this global into its webview; it is not part of the DOM typings.
interface TauriWindow extends Window {
  __TAURI_INTERNALS__?: { metadata?: unknown };
}

const inTauri = () => typeof window !== "undefined" && !!(window as TauriWindow).__TAURI_INTERNALS__?.metadata;

/** Minimize / maximize / close for the frameless app window (drag the bar to move it). */
export default function SysButtons() {
  const [max, setMax] = useState(false);
  const [ask, setAsk] = useState(false);
  useEffect(() => {
    if (!inTauri()) return;
    const w = getCurrentWindow();
    const sync = () => w.isMaximized().then(setMax).catch(() => {});
    sync();
    let off: (() => void) | undefined;
    w.onResized(sync).then((f) => (off = f)).catch(() => {});
    return () => off?.();
  }, []);
  if (!inTauri()) return null;
  const w = getCurrentWindow();
  return (
    <div className="sys-btns">
      <button className="sys-btn" title="Minimize EdgePane" aria-label="Minimize EdgePane" onClick={() => w.minimize()}>
        <svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 5h10" stroke="currentColor" strokeWidth="1" /></svg>
      </button>
      <button className="sys-btn" title={max ? "Restore" : "Maximize"} aria-label="Maximize EdgePane" onClick={() => w.toggleMaximize()}>
        {max ? (
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M2.5 2.5V.5h7v7h-2M.5 2.5h7v7h-7z" stroke="currentColor" strokeWidth="1" /></svg>
        ) : (
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><rect x=".5" y=".5" width="9" height="9" stroke="currentColor" strokeWidth="1" /></svg>
        )}
      </button>
      <button className="sys-btn close" title="Quit EdgePane" aria-label="Quit EdgePane" onClick={() => (getConnected() > 0 ? setAsk(true) : w.close())}>
        <svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 0l10 10M10 0L0 10" stroke="currentColor" strokeWidth="1" /></svg>
      </button>
      {ask && createPortal(
        <Modal
          title="Quit EdgePane?"
          onClose={() => setAsk(false)}
          footer={
            <>
              <button className="btn" autoFocus onClick={() => setAsk(false)}>Cancel</button>
              <button className="btn danger-fill" onClick={() => w.close()}>Quit EdgePane</button>
            </>
          }
        >
          <p>
            This closes the whole app and disconnects {getConnected() === 1 ? "your server" : `all ${getConnected()} servers`}. To close just one window, use the controls in that window's title bar.
          </p>
        </Modal>,
        document.body
      )}
    </div>
  );
}
