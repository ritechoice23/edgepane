const DESKTOP_GUTTER = 16;
const CASCADE_STEP = 28;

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
