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
      className={`win ${focused ? "focused" : ""} ${win.max ? "max" : ""} ${win.closing ? "closing" : ""} ${win.minimizing ? "minimizing" : ""}`}
      style={{ ...style, display: win.min ? "none" : "flex" }}
      onPointerDown={onFocus}
    >
      <div className="win-title" onPointerDown={startDrag} onDoubleClick={onMaximize}>
        <span className="win-name">{win.title}</span>
        <div className="win-btns">
          <button className="wc" onClick={onMinimize} title="Minimize" aria-label="Minimize">
            <svg width="10" height="10" viewBox="0 0 10 10"><path d="M1 5h8" stroke="currentColor" strokeWidth="1.2" /></svg>
          </button>
          <button className="wc" onClick={onMaximize} title={win.max ? "Restore" : "Maximize"} aria-label="Maximize">
            {win.max ? (
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M3 3V1h6v6H7M1 3h6v6H1z" stroke="currentColor" strokeWidth="1.1" /></svg>
            ) : (
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><rect x="1.5" y="1.5" width="7" height="7" stroke="currentColor" strokeWidth="1.2" /></svg>
            )}
          </button>
          <button className="wc close" onClick={onClose} title="Close" aria-label="Close">
            <svg width="10" height="10" viewBox="0 0 10 10"><path d="M1 1l8 8M9 1L1 9" stroke="currentColor" strokeWidth="1.2" /></svg>
          </button>
        </div>
      </div>
      <div className="win-body">{children}</div>
      {!win.max && DIRS.map((d) => <div key={d} className={`rz rz-${d}`} onPointerDown={startResize(d)} />)}
    </div>
  );
}
