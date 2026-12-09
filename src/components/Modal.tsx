import { useEffect } from "react";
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
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose?.();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // Rendered on <body>: inside a page that has a transform or filter, a fixed overlay would be positioned and
  // centred within that page area instead of the window.
  return createPortal(
    <div className="overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose?.()}>
      <div className={`modal ${wide ? "wide" : ""} ${form ? "form" : ""} ${className || ""}`}>
        <div className="modal-head">
          <h3>{title}</h3>
          <button className="icon-btn" onClick={onClose} aria-label="Close">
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
