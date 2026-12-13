import type { AppId, AppLaunchProps, WinState } from "./registry.tsx";

const MAX_WINDOWS = 64;
const record = (value: unknown): Record<string, unknown> => value && typeof value === "object" ? value as Record<string, unknown> : {};
const path = (value: unknown) => typeof value === "string" && value.length <= 4096 && value.startsWith("/") && !value.includes("\0") ? value : undefined;
const name = (value: unknown) => typeof value === "string" && value.length <= 1024 && value.length > 0 && !/[\x00-\x1f]/.test(value) ? value : undefined;

function savedProps(app: AppId, value: unknown): AppLaunchProps {
  const props = record(value);
  if (app === "files") return { startPath: path(props.startPath) };
  if (app === "editor") return { path: path(props.path) };
  if (app === "logs") {
    const query = record(props.query);
    const file = path(query.file);
    const unit = name(query.unit);
    const logSources = Array.isArray(props.logSources) ? props.logSources.slice(0, 32).flatMap((entry) => {
      const row = record(entry);
      const file = path(row.file);
      const label = name(row.label);
      return file && label ? [{ file, label }] : [];
    }) : undefined;
    const configPath = path(props.configPath);
    const pairing = configPath ? { configPath } : {};
    return file ? { query: { file }, logSources, ...pairing } : unit ? { query: { unit }, ...pairing } : {};
  }
  if (app === "websites") return { siteId: name(props.siteId) };
  if (app === "services") return { unit: name(props.unit) };
  if (app === "users") return { userName: name(props.userName) };
  if (app === "pm2") return { pm2Name: name(props.pm2Name) };
  return {};
}

export function serializeWorkspace(windows: WinState[]): string {
  return JSON.stringify(windows.filter((window) => !window.closing).slice(-MAX_WINDOWS).map((window) => ({
    app: window.app, x: window.x, y: window.y, w: window.w, h: window.h, z: window.z,
    min: window.min, max: window.max, snap: window.snap, props: savedProps(window.app, window.props),
  })));
}

export function restoreWorkspace(raw: string | null, apps: Partial<Record<string, { title: string }>>, width: number, height: number): WinState[] {
  let parsed: unknown;
  try { parsed = JSON.parse(raw ?? "null"); } catch { return []; }
  if (!Array.isArray(parsed)) return [];

  const restored: WinState[] = [];
  for (const value of parsed.slice(-MAX_WINDOWS)) {
    const saved = record(value);
    const { app, x, y, w, h, z } = saved;
    if (typeof app !== "string" || !Object.hasOwn(apps, app)
      || typeof x !== "number" || typeof y !== "number" || typeof w !== "number" || typeof h !== "number" || typeof z !== "number"
      || ![x, y, w, h, z].every(Number.isFinite)) continue;
    const props = savedProps(app as AppId, saved.props);
    if (app === "editor" && !props.path) continue;
    const fitWidth = Math.min(width, Math.max(380, w));
    const fitHeight = Math.min(height, Math.max(240, h));
    restored.push({
      id: `w${restored.length + 1}`, app: app as AppId, props, title: apps[app]!.title,
      x: Math.max(0, Math.min(x, width - fitWidth)), y: Math.max(0, Math.min(y, height - fitHeight)),
      w: fitWidth, h: fitHeight, z, min: saved.min === true, max: saved.max === true,
      snap: saved.snap === "left" || saved.snap === "right" ? saved.snap : undefined,
    });
  }
  // Rebuild a bounded stacking order from relative positions.
  [...restored].sort((a, b) => a.z - b.z).forEach((window, index) => { window.z = index + 11; });
  return restored;
}
