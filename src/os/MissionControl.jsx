import { useEffect } from "react";
import { APPS, AppIcon } from "./registry.jsx";

/** Overview of every open window (minimized ones included). */
export default function MissionControl({ wins, focusId, focus, close, openApp, onClose }) {
  useEffect(() => {
    const onKey = (e) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const ordered = [...wins].sort((a, b) => b.z - a.z);

  return (
    <div className="mc" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="mc-head">{wins.length ? `${wins.length} open window${wins.length > 1 ? "s" : ""}` : "No open windows"}</div>
      <div className="mc-grid" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
        {ordered.map((w) => (
          <div
            key={w.id}
            className={`mc-card ${focusId === w.id && !w.min ? "on" : ""}`}
            onClick={() => (onClose(), focus(w.id))}
          >
            <button
              className="mc-x"
              title="Close"
              onClick={(e) => (e.stopPropagation(), close(w.id))}
            >
              ✕
            </button>
            <AppIcon app={w.app} size={64} />
            <div className="mc-title">{w.title}</div>
            <div className="mc-sub">
              {APPS[w.app].title}
              {w.min ? " · minimized" : ""}
            </div>
          </div>
        ))}
        {!wins.length && (
          <button className="btn primary" onClick={() => (onClose(), openApp("terminal"))}>
            Open a Terminal
          </button>
        )}
      </div>
    </div>
  );
}
