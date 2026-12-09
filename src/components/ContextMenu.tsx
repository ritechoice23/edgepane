import { useEffect, useLayoutEffect, useRef, useState } from "react";

/**
 * A right-click / ⋯ menu positioned at viewport coordinates.
 *
 * It closes on Escape, on a click anywhere outside it (including inside windows that handle their own
 * pointer events), on right-click elsewhere, on scroll/resize and when the app loses focus.
 * `items`: [{ label, run, hint, danger, disabled }] or { sep: true }; falsy entries are skipped.
 */
export default function ContextMenu({ x, y, items, onClose }) {
  const ref = useRef(null);
  const [pos, setPos] = useState({ left: x, top: y });

  // Keep the menu fully on screen.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    const m = 6;
    setPos({
      left: Math.max(m, Math.min(x, window.innerWidth - r.width - m)),
      top: Math.max(m, Math.min(y, window.innerHeight - r.height - m)),
    });
  }, [x, y, items]);

  useEffect(() => {
    ref.current?.focus({ preventScroll: true });
    // Capture phase: windows and other widgets must not be able to swallow the event first.
    const away = (e) => !ref.current?.contains(e.target) && onClose();
    const key = (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    const scroll = (e) => !ref.current?.contains(e.target) && onClose();
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("contextmenu", away, true);
    window.addEventListener("keydown", key, true);
    window.addEventListener("wheel", scroll, { capture: true, passive: true });
    window.addEventListener("resize", onClose);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", away, true);
      window.removeEventListener("contextmenu", away, true);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("wheel", scroll, true);
      window.removeEventListener("resize", onClose);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);

  // Arrow keys move between items.
  const onKeyDown = (e) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const btns = [...ref.current.querySelectorAll("button:not(:disabled)")];
    if (!btns.length) return;
    const i = btns.indexOf(document.activeElement);
    btns[(i + (e.key === "ArrowDown" ? 1 : -1) + btns.length) % btns.length].focus();
  };

  return (
    <div ref={ref} className="ctx ctx-fixed" role="menu" tabIndex={-1} style={{ left: pos.left, top: pos.top, outline: "none" }} onKeyDown={onKeyDown} onContextMenu={(e) => e.preventDefault()}>
      {items.filter(Boolean).map((m, i) =>
        m.sep ? (
          <div key={i} className="ctx-sep" role="separator" />
        ) : (
          <button
            key={i}
            role="menuitem"
            className={m.danger ? "danger" : ""}
            disabled={m.disabled}
            onClick={(e) => {
              e.stopPropagation();
              onClose();
              m.run?.();
            }}
          >
            {m.label}
            {m.hint && <span className="hint">{m.hint}</span>}
          </button>
        )
      )}
    </div>
  );
}
