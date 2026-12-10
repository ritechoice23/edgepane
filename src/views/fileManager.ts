import type { FileClipboardSnapshot } from "../types/files.ts";

export const joinRemote = (dir: string, name: string) => dir.replace(/\/$/, "") + "/" + name;
export const parentRemote = (path: string) => path.replace(/\/[^/]+\/?$/, "") || "/";
export const remoteName = (path: string) => path.split("/").filter(Boolean).at(-1) || "/";
const windowsPath = (path: string) => /^[a-z]:|^\\\\/i.test(path);
export const localName = (path: string) => path.split(windowsPath(path) ? /[\\/]/ : "/").filter(Boolean).at(-1) || path;
export const trashName = ".edgepane-trash";

export function joinLocal(dir: string, name: string) {
  const windows = windowsPath(dir);
  const separator = windows ? "\\" : "/";
  if (!validName(name) || (windows && (/[\\:*?"<>|\x00-\x1f]|[. ]$/.test(name) ||
    /^(con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)/i.test(name)))) {
    throw new Error(`“${name}” cannot be used as a local filename`);
  }
  return dir.replace(windows ? /[\\/]$/ : /\/$/, "") + separator + name;
}

export function validName(name: string) {
  return name.length > 0 && name !== "." && name !== ".." && name !== trashName && !name.startsWith(".edgepane-stage.") && !/[\/\0]/.test(name);
}

export function keepBothName(name: string, attempt: number, directory: boolean) {
  const archive = name.match(/\.tar\.(gz|bz2|xz|zst)$/i);
  const ext = archive?.index ?? name.lastIndexOf(".");
  const split = directory || ext <= 0 ? name.length : ext;
  return `${name.slice(0, split)} (${attempt})${name.slice(split)}`;
}

export function rangeSelection(names: string[], anchor: string, target: string) {
  const start = names.indexOf(anchor), end = names.indexOf(target);
  return start < 0 || end < 0 ? [target] : names.slice(Math.min(start, end), Math.max(start, end) + 1);
}

export function pasteSource(local: FileClipboardSnapshot, remoteRevision: number | null | undefined) {
  if (remoteRevision !== undefined && (local.revision === remoteRevision || local.revision === null)) return "remote";
  return local.paths.length ? "local" : null;
}

export function conflictError(error: string) {
  return error.includes("Destination already exists") || /^.*(File exists|Already exists)/i.test(error);
}

export function previewType(name: string) {
  return ({
    png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp",
    bmp: "image/bmp", avif: "image/avif", ico: "image/x-icon", svg: "image/svg+xml", pdf: "application/pdf",
  } as Record<string, string>)[name.split(".").at(-1)?.toLowerCase() ?? ""];
}
