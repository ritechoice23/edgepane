import { useEffect, useId, useLayoutEffect, useRef } from "react";
import type { ReactNode } from "react";
import { createPortal } from "react-dom";
import { UiIcon } from "./Icons.tsx";

export interface ModalProps {
  title: ReactNode;
  onClose?: () => void;
  children?: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
  form?: boolean;
  /** extra class for the dialog box, for a one-off size */
  className?: string;
}

export default function Modal({ title, onClose, children, footer, wide, form, className }: ModalProps) {
  const titleId = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const opener = useRef(document.activeElement);
  useLayoutEffect(() => {
    const node = dialog.current!;
    if (!node.contains(document.activeElement)) node.focus();
    const previous = opener.current;
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const node = dialog.current;
      const overlays = document.querySelectorAll(".overlay");
      if (!node || node.parentElement !== overlays[overlays.length - 1] || e.defaultPrevented) return;
      if (e.key === "Escape") {
        e.preventDefault();
        onClose?.();
      }
      if (e.key !== "Tab") return;
      const controls = Array.from(node.querySelectorAll<HTMLElement>(
        "button, input, select, textarea, a[href], [tabindex], [contenteditable=true]",
      )).filter((el) => el.tabIndex >= 0 && !el.matches(":disabled") && el.getClientRects().length);
      const first = controls[0] ?? node;
      const last = controls.at(-1) ?? node;
      const current = document.activeElement;
      if (!node.contains(current) || current === node || current === (e.shiftKey ? first : last)) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // Rendered on <body>: inside a page that has a transform or filter, a fixed overlay would be positioned and
  // centred within that page area instead of the window.
  return createPortal(
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose?.()}>
      <div ref={dialog} role="dialog" aria-modal="true" aria-labelledby={titleId} tabIndex={-1} className={`modal ${wide ? "wide" : ""} ${form ? "form" : ""} ${className || ""}`}>
        <div className="modal-head">
          <h3 id={titleId}>{title}</h3>
          <button className="icon-btn" disabled={!onClose} onClick={onClose} aria-label="Close">
            <UiIcon name="close" size={14} />
          </button>
        </div>
        <div className="modal-body">{children}</div>
        {footer && <div className="modal-foot">{footer}</div>}
      </div>
    </div>,
    document.body,
  );
}
