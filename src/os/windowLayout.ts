import type { WinState } from "./registry.tsx";

const DESKTOP_GUTTER = 16;
const CASCADE_STEP = 28;
const SNAP_EDGE = 24;

export type SnapSide = "left" | "right";

type Bounds = Pick<WinState, "x" | "y" | "w" | "h">;

export function fitWindow(bounds: Bounds, width: number, height: number): Bounds {
  const w = Math.min(width, Math.max(380, bounds.w));
  const h = Math.min(height, Math.max(240, bounds.h));
  const x = Math.max(0, Math.min(bounds.x, width - w));
  const y = Math.max(0, Math.min(bounds.y, height - h));
  return { x, y, w, h };
}

export function snapSideAt(x: number, y: number, desk: Pick<DOMRect, "left" | "right" | "top" | "bottom">): SnapSide | null {
  if (y < desk.top || y >= desk.bottom) return null;
  if (x >= desk.left && x < desk.left + SNAP_EDGE) return "left";
  if (x <= desk.right && x > desk.right - SNAP_EDGE) return "right";
  return null;
}

export function snapWindow(windows: WinState[], id: string, side: SnapSide, floatingPosition?: Pick<WinState, "x" | "y">): WinState[] {
  const target = windows.find((window) => window.id === id && !window.min && !window.closing);
  if (!target) return windows;

  // A repeated keyboard shortcut restores the floating bounds. A drop always snaps.
  if (!floatingPosition && !target.max && target.snap === side) {
    return windows.map((window) => window === target ? { ...window, snap: undefined } : window);
  }

  let partner: WinState | undefined;
  for (const window of windows) {
    if (window !== target && window.max && !window.min && !window.closing && (!partner || window.z > partner.z)) {
      partner = window;
    }
  }

  const opposite = side === "left" ? "right" : "left";
  return windows.map((window) => {
    if (window === target) return { ...window, ...floatingPosition, max: false, snap: side };
    if (window === partner) return { ...window, max: false, snap: opposite };
    return window;
  });
}

/** Leave the shortcuts visible where space permits, then stagger overlapping windows. */
export function placeWindow(width: number, height: number, launcherRight: number, preferredWidth: number, preferredHeight: number, index: number) {
  const w = Math.min(preferredWidth, Math.max(0, width - DESKTOP_GUTTER * 2));
  const h = Math.min(preferredHeight, Math.max(0, height - DESKTOP_GUTTER * 2));
  const stagger = Math.max(0, index - 1) * CASCADE_STEP;
  const left = launcherRight + DESKTOP_GUTTER + (index ? width * 0.22 + stagger : 0);
  const top = height * (index ? 0.3 : 0.075) + stagger;
  return {
    x: Math.max(DESKTOP_GUTTER, Math.min(Math.round(left), width - w - DESKTOP_GUTTER)),
    y: Math.max(DESKTOP_GUTTER, Math.min(Math.round(top), height - h - DESKTOP_GUTTER)),
    w,
    h,
  };
}
