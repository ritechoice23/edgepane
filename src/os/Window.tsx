import { useRef } from "react";

const MIN_W = 380;
const MIN_H = 240;
const DIRS = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

/** A draggable, resizable window. Content stays mounted while minimized. */
export default function Window({ win, focused, onFocus, onChange, onClose, onMinimize, onMaximize, children }) {
  const ref = useRef(null);

  const track = (move) => {
    document.body.classList.add("dragging");
    const up = () => {
      document.body.classList.remove("dragging");
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const startDrag = (e) => {
    if (e.button !== 0 || e.target.closest(".win-btns")) return;
    onFocus();
    if (win.max) return;
    const sx = e.clientX, sy = e.clientY, ox = win.x, oy = win.y;
    track((ev) => onChange({ x: ox + ev.clientX - sx, y: Math.max(0, oy + ev.clientY - sy) }));
  };

  const startResize = (dir) => (e) => {
    if (e.button !== 0 || win.max) return;
    e.stopPropagation();
    onFocus();
    const sx = e.clientX, sy = e.clientY;
    const { x, y, w, h } = win;
    track((ev) => {
      const dx = ev.clientX - sx, dy = ev.clientY - sy;
      const p = {};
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
    >
      <div className="win-title" onPointerDown={startDrag} onDoubleClick={onMaximize}>
        <div className="win-btns">
          <button className="wc min" onClick={onMinimize} title="Minimize window" aria-label="Minimize window">
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M2.5 6h7" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" /></svg>
          </button>
          <button className="wc max" onClick={onMaximize} title={win.max ? "Restore" : "Maximize"} aria-label="Maximize">
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none">
              {win.max ? <path d="M4 4V2.5h5.5V8H8M2.5 4H8v5.5H2.5z" stroke="currentColor" strokeWidth="1.2" strokeLinejoin="round" /> : <rect x="2.5" y="2.5" width="7" height="7" rx="1.5" stroke="currentColor" strokeWidth="1.3" />}
            </svg>
          </button>
          <button className="wc close" onClick={onClose} title="Close window" aria-label="Close window">
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M3 3l6 6M9 3L3 9" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" /></svg>
          </button>
        </div>
        <span className="win-name">{win.title}</span>
      </div>
      <div className="win-body">{children}</div>
      {!win.max && DIRS.map((d) => <div key={d} className={`rz rz-${d}`} onPointerDown={startResize(d)} />)}
    </div>
  );
}
