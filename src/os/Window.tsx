import { useEffect, useRef, useState } from "react";
import type { PointerEvent as ReactPointerEvent, ReactNode } from "react";
import { HOVER_FOCUS_DELAY_MS } from "../lib/hoverFocus.ts";
import { AppIcon } from "./registry.tsx";
import type { WinState } from "./registry.tsx";
import { fitWindow, snapSideAt } from "./windowLayout.ts";
import type { SnapSide } from "./windowLayout.ts";

const MIN_W = 380;
const MIN_H = 240;
const DIRS: Dir[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

type Dir = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";

export interface WindowProps {
  win: WinState;
  focused: boolean;
  onFocus: () => void;
  onChange: (patch: Partial<WinState>) => void;
  onSnap: (side: SnapSide, floatingPosition: Pick<WinState, "x" | "y">) => void;
  onClose: () => void;
  onMinimize: () => void;
  onMaximize: () => void;
  /** the pointer has rested on this window (see lib/hoverFocus.ts); the desktop decides whether that activates it */
  onHover?: () => void;
  children?: ReactNode;
}

/** A draggable, resizable window. Content stays mounted while minimized. */
export default function Window({ win, focused, onFocus, onChange, onSnap, onClose, onMinimize, onMaximize, onHover, children }: WindowProps) {
  const ref = useRef<HTMLDivElement>(null);
  const hoverTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const gesture = useRef<() => void>(undefined);
  const [preview, setPreview] = useState<SnapSide | null>(null);
  const stopHover = () => clearTimeout(hoverTimer.current);
  useEffect(() => stopHover, []);
  useEffect(() => () => gesture.current?.(), []);

  const track = (pointerId: number, move: (ev: PointerEvent) => void, finish?: (ev: PointerEvent) => void, cancel?: () => void) => {
    gesture.current?.();
    document.body.classList.add("dragging");
    const cleanup = () => {
      document.body.classList.remove("dragging");
      window.removeEventListener("pointermove", moving);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancelled);
      window.removeEventListener("blur", cancelled);
      gesture.current = undefined;
    };
    const moving = (ev: PointerEvent) => { if (ev.pointerId === pointerId) move(ev); };
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      cleanup();
      finish?.(ev);
    };
    const cancelled = (ev: Event) => {
      if (ev instanceof PointerEvent && ev.pointerId !== pointerId) return;
      cleanup();
      cancel?.();
    };
    gesture.current = cleanup;
    window.addEventListener("pointermove", moving);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancelled);
    window.addEventListener("blur", cancelled);
  };

  const startDrag = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || (e.target as Element).closest(".win-btns")) return;
    onFocus();
    const desk = ref.current!.parentElement!;
    const title = e.currentTarget.getBoundingClientRect();
    const wasExpanded = win.snap || win.max;
    const { clientX: sx, clientY: sy } = e;
    const original = { x: win.x, y: win.y, snap: win.snap, max: win.max };
    let moved = false;
    track(e.pointerId, (ev) => {
      if (!moved && Math.hypot(ev.clientX - sx, ev.clientY - sy) < 5) return;
      moved = true;
      const area = desk.getBoundingClientRect();
      const x = wasExpanded ? ev.clientX - area.left - ((sx - title.left) / title.width) * win.w : win.x + ev.clientX - sx;
      const y = wasExpanded ? ev.clientY - area.top - (sy - title.top) : win.y + ev.clientY - sy;
      onChange({
        x: Math.max(0, Math.min(x, area.width - win.w)),
        y: Math.max(0, Math.min(y, area.height - title.height)),
        snap: undefined,
        max: false,
      });
      setPreview(snapSideAt(ev.clientX, ev.clientY, area));
    }, (ev) => {
      const snap = moved ? snapSideAt(ev.clientX, ev.clientY, desk.getBoundingClientRect()) : null;
      if (snap) onSnap(snap, { x: original.x, y: original.y });
      setPreview(null);
    }, () => {
      if (moved) onChange(original);
      setPreview(null);
    });
  };

  const startResize = (dir: Dir) => (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || win.max) return;
    e.stopPropagation();
    onFocus();
    const sx = e.clientX, sy = e.clientY;
    const desk = ref.current!.parentElement!;
    const { x, y, w, h } = win;
    track(e.pointerId, (ev) => {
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
      onChange(fitWindow({ x, y, w, h, ...p }, desk.clientWidth, desk.clientHeight));
    });
  };

  const style = win.max || win.snap
    ? { zIndex: win.z }
    : { left: win.x, top: win.y, width: win.w, height: win.h, zIndex: win.z };

  return <>
    {preview && <div className={`snap-preview tile-${preview}`} aria-hidden="true" />}
    <div
      ref={ref}
      data-winid={win.id}
      className={`win ${focused ? "focused" : ""} ${win.max ? "max" : win.snap ? `tile-${win.snap}` : ""} ${win.closing ? "closing" : ""}`}
      style={{ ...style, display: win.min ? "none" : "flex" }}
      onPointerDown={onFocus}
      onFocus={(event) => {
        if (event.currentTarget.contains(event.target) && !focused) onFocus();
      }}
      onPointerEnter={() => {
        stopHover();
        if (onHover) hoverTimer.current = setTimeout(onHover, HOVER_FOCUS_DELAY_MS);
      }}
      onPointerLeave={stopHover}
    >
      <div className="win-title" onPointerDown={startDrag} onDoubleClick={(e) => {
        if (!(e.target as Element).closest(".win-btns")) onMaximize();
      }}>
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
      {!win.max && !win.snap && DIRS.map((d) => <div key={d} className={`rz rz-${d}`} onPointerDown={startResize(d)} />)}
    </div>
  </>;
}
