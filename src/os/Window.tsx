import { useEffect, useRef } from "react";
import type { PointerEvent as ReactPointerEvent, ReactNode } from "react";
import { HOVER_FOCUS_DELAY_MS } from "../lib/hoverFocus.ts";
import { AppIcon } from "./registry.tsx";
import type { WinState } from "./registry.tsx";

const MIN_W = 380;
const MIN_H = 240;
const DIRS: Dir[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

type Dir = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";

export interface WindowProps {
  win: WinState;
  focused: boolean;
  onFocus: () => void;
  onChange: (patch: Partial<WinState>) => void;
  onClose: () => void;
  onMinimize: () => void;
  onMaximize: () => void;
  /** the pointer has rested on this window (see lib/hoverFocus.ts); the desktop decides whether that activates it */
  onHover?: () => void;
  children?: ReactNode;
}

/** A draggable, resizable window. Content stays mounted while minimized. */
export default function Window({ win, focused, onFocus, onChange, onClose, onMinimize, onMaximize, onHover, children }: WindowProps) {
  const ref = useRef<HTMLDivElement>(null);
  const hoverTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const stopHover = () => clearTimeout(hoverTimer.current);
  useEffect(() => stopHover, []);

  const track = (move: (ev: PointerEvent) => void) => {
    document.body.classList.add("dragging");
    const up = () => {
      document.body.classList.remove("dragging");
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const startDrag = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || (e.target as Element).closest(".win-btns")) return;
    onFocus();
    if (win.max) return;
    const sx = e.clientX, sy = e.clientY, ox = win.x, oy = win.y;
    track((ev) => onChange({ x: ox + ev.clientX - sx, y: Math.max(0, oy + ev.clientY - sy) }));
  };

  const startResize = (dir: Dir) => (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || win.max) return;
    e.stopPropagation();
    onFocus();
    const sx = e.clientX, sy = e.clientY;
    const { x, y, w, h } = win;
    track((ev) => {
      const dx = ev.clientX - sx, dy = ev.clientY - sy;
      const p: Partial<WinState> = {};
      if (dir.includes("e")) p.w = Math.max(MIN_W, w + dx);
      if (dir.includes("s")) p.h = Math.max(MIN_H, h + dy);
      if (dir.includes("w")) {
        p.w = Math.max(MIN_W, w - dx);
        p.x = x + (w - p.w);
      }
      if (dir.includes("n")) {
        p.h = Math.max(MIN_H, h - dy);
        p.y = Math.max(0, y + (h - p.h));
      }
      onChange(p);
    });
  };

  const style = win.max
    ? { zIndex: win.z }
    : { left: win.x, top: win.y, width: win.w, height: win.h, zIndex: win.z };

  return (
    <div
      ref={ref}
      data-winid={win.id}
      className={`win ${focused ? "focused" : ""} ${win.max ? "max" : ""} ${win.closing ? "closing" : ""} ${win.minimizing ? "minimizing" : ""}`}
      style={{ ...style, display: win.min ? "none" : "flex" }}
      onPointerDown={onFocus}
      onPointerEnter={() => {
        stopHover();
        if (onHover) hoverTimer.current = setTimeout(onHover, HOVER_FOCUS_DELAY_MS);
      }}
      onPointerLeave={stopHover}
    >
      <div className="win-title" onPointerDown={startDrag} onDoubleClick={onMaximize}>
        <AppIcon app={win.app} size={18} />
        <span className="win-name">{win.title}</span>
        <div className="win-btns">
          <button className="wc min" onClick={onMinimize} title="Minimize window" aria-label="Minimize window">
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M2.5 6h7" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" /></svg>
          </button>
          <button className="wc max" onClick={onMaximize} title={win.max ? "Restore" : "Maximize"} aria-label={win.max ? "Restore window" : "Maximize window"}>
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none">
              {win.max ? <path d="M4 4V2.5h5.5V8H8M2.5 4H8v5.5H2.5z" stroke="currentColor" strokeWidth="1.2" strokeLinejoin="round" /> : <rect x="2.5" y="2.5" width="7" height="7" rx="1.5" stroke="currentColor" strokeWidth="1.3" />}
            </svg>
          </button>
          <button className="wc close" onClick={onClose} title="Close window" aria-label="Close window">
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M3 3l6 6M9 3L3 9" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" /></svg>
          </button>
        </div>
      </div>
      <div className="win-body">{children}</div>
      {!win.max && DIRS.map((d) => <div key={d} className={`rz rz-${d}`} onPointerDown={startResize(d)} />)}
    </div>
  );
}
