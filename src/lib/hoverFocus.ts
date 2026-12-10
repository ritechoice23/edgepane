import { useEffect, useState } from "react";

/**
 * Focus follows the pointer: resting the pointer on a window makes it the active one and brings it
 * to the front, exactly as a click would (keyboard, shortcuts and the accent edge move to it).
 * On by default; Settings > Appearance turns it off.
 */

const KEY = "edgepane.hoverFocus";
const EVENT = "edgepane:hoverfocus";

/** How long the pointer must rest on a window before it becomes active, so crossing one does not. */
export const HOVER_FOCUS_DELAY_MS = 140;

export const getHoverFocus = (): boolean => localStorage.getItem(KEY) !== "off";

export function setHoverFocus(on: boolean) {
  localStorage.setItem(KEY, on ? "on" : "off");
  window.dispatchEvent(new Event(EVENT));
}

export function useHoverFocusPref() {
  const [on, setOn] = useState(getHoverFocus);
  useEffect(() => {
    const sync = () => setOn(getHoverFocus());
    window.addEventListener(EVENT, sync);
    return () => window.removeEventListener(EVENT, sync);
  }, []);
  return [on, setHoverFocus] as const;
}

export interface HoverContext {
  enabled: boolean;
  /** the window under the pointer is already the active one */
  alreadyActive: boolean;
  /** a window is being dragged or resized */
  dragging: boolean;
  /** a menu, dialog, Search or All Windows is open */
  overlayOpen: boolean;
  /** the person is typing in a text field that belongs to a different window */
  typingElsewhere: boolean;
}

/** Whether resting on a window should make it the active one. Pure, so every rule is testable. */
export const shouldHoverFocus = (c: HoverContext): boolean => c.enabled && !c.alreadyActive && !c.dragging && !c.overlayOpen && !c.typingElsewhere;

const TEXT_ENTRY = "input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=range]), textarea, select, [contenteditable=true], [contenteditable='']";

/** Reads the page: is a text field in a window other than `winId` focused? (A terminal's hidden input does not count: leaving it by hover is the point.) */
export function typingInOtherWindow(winId: string, doc: Document = document): boolean {
  const el = doc.activeElement;
  if (!el || el === doc.body || !el.matches(TEXT_ENTRY) || el.closest(".xterm")) return false;
  const owner = el.closest("[data-winid]");
  return !!owner && owner.getAttribute("data-winid") !== winId;
}

/** Reads the page: is anything open that should keep the pointer from changing the active window? */
export const overlayIsOpen = (doc: Document = document): boolean => !!doc.querySelector(".overlay, .menu-pop, .ctx, .mc, .spot-wrap");

export const isDragging = (doc: Document = document): boolean => doc.body.classList.contains("dragging");
