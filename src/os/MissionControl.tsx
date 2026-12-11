import { useEffect, useRef } from "react";
import { APPS, AppIcon } from "./registry.tsx";
import type { OpenApp, WinState } from "./registry.tsx";
import { UiIcon } from "../components/Icons.tsx";

const TW = 190;
const TH = 120;

/** A scaled, non-interactive snapshot of a window's current DOM (canvas-drawn content stays blank). */
function Thumb({ w }: { w: WinState }) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = host.current;
    const desk = el?.closest<HTMLElement>(".desk");
    const src = desk?.querySelector<HTMLElement>(`[data-winid="${w.id}"]`);
    if (!src || !el || !desk) return;
    const clone = src.cloneNode(true) as HTMLElement;
    clone.querySelectorAll(".rz").forEach((n) => n.remove());
    const W = w.max ? desk.clientWidth : w.snap ? desk.clientWidth / 2 : w.w;
    const H = w.max || w.snap ? desk.clientHeight : w.h;
    const k = Math.min(TW / W, TH / H);
    Object.assign(clone.style, { display: "flex", position: "absolute", inset: "auto", left: "0", top: "0", width: `${W}px`, height: `${H}px`, transform: `scale(${k})`, transformOrigin: "0 0", pointerEvents: "none", animation: "none", borderRadius: "10px" });
    clone.classList.remove("closing", "max", "tile-left", "tile-right");
    el.style.width = `${W * k}px`;
    el.style.height = `${H * k}px`;
    el.replaceChildren(clone);
  }, [w.id, w.w, w.h, w.max, w.snap]);
  return <div className="mc-thumb" ref={host} aria-hidden="true" />;
}

/** Overview of every open window (minimized ones included). */
export interface MissionControlProps {
  wins: WinState[];
  focusId: string | null;
  focus: (id: string) => void;
  close: (id: string) => void;
  openApp: OpenApp;
  onClose: () => void;
}

export default function MissionControl({ wins, focusId, focus, close, openApp, onClose }: MissionControlProps) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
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
            className={`mc-card ${focusId === w.id && !w.min ? "on" : ""} ${w.min ? "min" : ""}`}
            onClick={() => (onClose(), focus(w.id))}
          >
            <button
              className="mc-x"
              title="Close"
              onClick={(e) => (e.stopPropagation(), close(w.id))}
            >
              <UiIcon name="close" size={11} />
            </button>
            <Thumb w={w} />
            <div className="mc-title"><AppIcon app={w.app} size={18} /> <span>{w.title}</span></div>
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
