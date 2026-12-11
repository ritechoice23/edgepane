import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, MouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, errText, open, save } from "../api.ts";
import Modal from "../components/Modal.tsx";
import ContextMenu from "../components/ContextMenu.tsx";
import { useToast } from "../components/Toast.tsx";
import { FsIcon, UiIcon } from "../components/Icons.tsx";
import Permissions from "../components/Permissions.tsx";
import type { ContextMenuItem } from "../components/ContextMenu.tsx";
import { bytes, dateTime } from "../lib/format.ts";
import type { AppViewProps } from "../os/registry.tsx";
import type { FileEntry } from "../types/core.ts";
import { FileDetails, FileVersions } from "./FileDetails.tsx";
import { FileSecondPane, FileTrash } from "./FilePanes.tsx";
import { useFileTransfers } from "./FileTransfers.tsx";
import type { ResolveDestination } from "./FileTransfers.tsx";
import { conflictError, joinLocal, joinRemote as join, keepBothName, localName, parentRemote as parent, pasteSource, previewType, rangeSelection, remoteName, trashName, validName } from "./fileManager.ts";

type SortKey = "name" | "mtime" | "size" | "mode" | "owner";
const columns: [SortKey, string][] = [["name", "Name"], ["mtime", "Date modified"], ["size", "Size"], ["mode", "Mode"], ["owner", "Owner"]];
type Choice = "replace" | "keep" | "cancel";
interface Conflict { name: string; replace: boolean; answer: (choice: Choice) => void }
interface Tab { id: number; path: string; entries: FileEntry[]; history: string[]; index: number; error: string; loading: boolean }
interface Prompt { title: string; value?: string; text?: string; danger?: boolean; run: (value: string) => void }
interface Clipboard { paths: { from: string; entry: Pick<FileEntry, "name" | "is_dir"> }[]; move: boolean }
interface RemoteClipboard extends Clipboard { revision: Promise<number | null> }
const newTab = (id: number, path: string): Tab => ({ id, path, entries: [], history: [], index: -1, error: "", loading: false });
const visible = (name: string) => name !== trashName && !name.startsWith(".edgepane-stage.");
const archiveSuffix = /\.(zip|tar(\.(gz|bz2|xz))?|tgz|tbz2|txz)$/i;

function kind(entry: FileEntry) {
  if (entry.is_link) return "link";
  if (entry.is_dir) return "folder";
  const type = previewType(entry.name);
  if (type) return type === "application/pdf" ? "pdf" : "image";
  if (archiveSuffix.test(entry.name) || /\.zip$/i.test(entry.name)) return "archive";
  if (/\.(log|out)$/i.test(entry.name)) return "log";
  if (/\.(conf|ini|env|json|toml|ya?ml)$/i.test(entry.name)) return "config";
  if (/\.(txt|md|rst)$/i.test(entry.name)) return "text";
  if (/\.(tsx?|jsx?|py|sh|php|rs|go|css|html)$/i.test(entry.name)) return "code";
  return "file";
}

function savedBookmarks(key: string): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(value) ? value.filter((item): item is string => typeof item === "string" && item.startsWith("/")) : [];
  } catch { return []; }
}

export default function Files({ session, elevated, runAs, startPath, revealName, openApp, setTitle, guard, active, focused }: AppViewProps) {
  const id = session.id;
  const sudo = elevated || session.isRoot;
  const toast = useToast();
  const root = useRef<HTMLDivElement>(null);
  const remoteList = useRef<HTMLDivElement>(null);
  const filterRef = useRef<HTMLInputElement>(null);
  const key = `edgepane:files:${session.key}`;
  const [bookmarks, setBookmarks] = useState(() => savedBookmarks(`${key}:bookmarks`));
  const [tabs, setTabs] = useState(() => [newTab(0, startPath || localStorage.getItem(`${key}:last`) || session.home)]);
  const [tabId, setTabId] = useState(0);
  const nextTab = useRef(0);
  const requests = useRef(new Map<number, number>());
  const [addr, setAddr] = useState(tabs[0].path);
  const [selected, setSelected] = useState<string[]>([]);
  const anchor = useRef("");
  const cursor = useRef("");
  const [sort, setSort] = useState<{ key: SortKey; dir: number }>({ key: "name", dir: 1 });
  const [hidden, setHidden] = useState(false);
  const [filter, setFilter] = useState("");
  const [result, setResult] = useState<{ query: string; paths?: string[]; error?: string }>();
  const searching = useRef(0);
  const [prompt, setPrompt] = useState<Prompt>();
  const [conflicts, setConflicts] = useState<Conflict[]>([]);
  const [clipboard, setClipboard] = useState<RemoteClipboard>();
  const readingClipboard = useRef(false);
  const [perm, setPerm] = useState<{ path: string; name: string }>();
  const [detail, setDetail] = useState<{ path: string; mode: "preview" | "link" | "versions"; entry: FileEntry }>();
  const [ctx, setCtx] = useState<{ x: number; y: number; entries: FileEntry[] }>();
  const [trash, setTrash] = useState<string>();
  const [pane, setPane] = useState<"local" | "remote" | null>(null);
  const [panePath, setPanePath] = useState("");
  const [revision, setRevision] = useState(0);
  const tab = tabs.find((item) => item.id === tabId) ?? tabs[0];
  const path = tab.path;
  const latest = useRef(tab);
  latest.current = tab;
  const titleSetter = useRef(setTitle);
  titleSetter.current = setTitle;
  const closing = useRef(false);
  const pending = useRef(0);

  useEffect(() => {
    if (active && focused && !root.current?.contains(document.activeElement)) {
      root.current?.focus({ preventScroll: true });
    }
  }, [active, focused]);

  const clear = () => {
    setSelected([]);
    anchor.current = "";
    cursor.current = "";
    searching.current++;
    setFilter("");
    setResult(undefined);
  };

  const load = useCallback(async (target: string, targetTab: number, index?: number, reveal?: string) => {
    const token = (requests.current.get(targetTab) ?? 0) + 1;
    requests.current.set(targetTab, token);
    setTabs((all) => all.map((item) => item.id === targetTab ? { ...item, loading: true, error: "" } : item));
    try {
      const listing = await api.listDir(id, target, sudo);
      if (requests.current.get(targetTab) !== token) return false;
      setTabs((all) => all.map((item) => {
        if (item.id !== targetTab) return item;
        const same = item.path === listing.path && item.index >= 0;
        const history = index !== undefined || same ? item.history : [...item.history.slice(0, item.index + 1), listing.path];
        return { ...item, ...listing, history, index: index ?? (same ? item.index : history.length - 1), loading: false };
      }));
      if (latest.current.id === targetTab) {
        setAddr(listing.path);
        if (reveal && listing.entries.some((entry) => entry.name === reveal)) {
          anchor.current = reveal;
          cursor.current = reveal;
          setSelected([reveal]);
          if (reveal.startsWith(".")) setHidden(true);
          requestAnimationFrame(() => root.current?.querySelector(`[data-name="${CSS.escape(reveal)}"]`)?.scrollIntoView({ block: "nearest" }));
        }
      }
      return true;
    } catch (error) {
      if (requests.current.get(targetTab) === token) setTabs((all) => all.map((item) => item.id === targetTab ? { ...item, loading: false, error: errText(error) } : item));
      return false;
    }
  }, [id, sudo]);

  useEffect(() => {
    const current = latest.current;
    const initial = current.index < 0;
    const task = load(current.path, current.id, initial ? undefined : current.index, initial ? revealName : undefined);
    const request = requests.current.get(current.id);
    void task.then((ok) => {
      if (!ok && request === requests.current.get(current.id) && initial && !startPath && current.path !== session.home) void load(session.home, current.id);
    });
  }, [load, runAs, revealName, session.home, startPath]);

  useEffect(() => {
    titleSetter.current(`Files · ${path === "/" ? "Computer" : path}`);
    if (tab.index >= 0) localStorage.setItem(`${key}:last`, path);
  }, [key, path, tab.index]);

  const navigate = (target: string, index?: number, reveal?: string) => {
    clear();
    root.current?.focus({ preventScroll: true });
    void load(target, tabId, index, reveal);
  };
  const refresh = useCallback(() => {
    const current = latest.current;
    if (!current.loading) void load(current.path, current.id, current.index < 0 ? undefined : current.index);
    setRevision((value) => value + 1);
  }, [load]);

  const destination = useCallback<ResolveDestination>(async (target, directory, action, local = false, replace = !directory) => {
    try { await action(target, false); return target; }
    catch (error) { if (!conflictError(errText(error))) throw error; }
    if (closing.current) return null;
    const name = local ? localName(target) : remoteName(target);
    const choice = await new Promise<Choice>((answer) => setConflicts((all) => [...all, { name, replace, answer }]));
    if (choice === "cancel") return null;
    if (choice === "replace") { await action(target, true); return target; }
    const dir = local ? target.slice(0, target.length - name.length) : parent(target);
    for (let attempt = 2; attempt <= 1000; attempt++) {
      const candidate = (local ? joinLocal : join)(dir, keepBothName(name, attempt, directory));
      try { await action(candidate, false); return candidate; }
      catch (error) { if (!conflictError(errText(error))) throw error; }
    }
    throw new Error("Could not find an unused name");
  }, []);
  const answer = (choice: Choice) => {
    conflicts[0]?.answer(choice);
    setConflicts((all) => all.slice(1));
  };
  const queue = useFileTransfers(id, destination, refresh);
  const busy = useRef(false);
  busy.current = queue.busy;
  const conflictRef = useRef(conflicts);
  conflictRef.current = conflicts;
  useEffect(() => {
    closing.current = false;
    return () => { closing.current = true; conflictRef.current.forEach((item) => item.answer("cancel")); };
  }, []);
  useEffect(() => {
    guard(() => {
      if (!busy.current && !pending.current && !readingClipboard.current) return true;
      toast("Wait for file operations to finish, or cancel transfers before closing.", "error");
      return false;
    });
  }, [guard, toast]);

  const run = async (work: () => Promise<unknown>) => {
    pending.current++;
    try {
      const result = await work();
      if (result !== null && result !== false) refresh();
      return result !== null && result !== false;
    } catch (error) {
      toast(errText(error), "error");
      return false;
    } finally { pending.current--; }
  };

  const rows = useMemo(() => tab.entries
    .filter((entry) => visible(entry.name) && (hidden || !entry.name.startsWith(".")) && entry.name.toLocaleLowerCase().includes(filter.toLocaleLowerCase()))
    .sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      const x = a[sort.key], y = b[sort.key];
      const compared = typeof x === "string" && typeof y === "string" ? x.localeCompare(y, undefined, { numeric: true, sensitivity: "base" }) : Number(x) - Number(y);
      return compared * sort.dir || a.name.localeCompare(b.name);
    }), [tab.entries, filter, hidden, sort]);
  const chosen = rows.filter((entry) => selected.includes(entry.name));
  const choose = (name: string, extend: boolean, toggle: boolean) => {
    cursor.current = name;
    if (extend) {
      const range = rangeSelection(rows.map((entry) => entry.name), anchor.current, name);
      setSelected((all) => toggle ? [...new Set([...all, ...range])] : range);
    } else {
      anchor.current = name;
      setSelected((all) => toggle ? all.includes(name) ? all.filter((item) => item !== name) : [...all, name] : [name]);
    }
  };

  const download = async (items: FileEntry[], target?: string, folder = path) => {
    try {
      if (!items.length) return;
      const single = !target && items.length === 1 && !items[0].is_dir;
      const local = target || (single ? await save({ title: "Download file", defaultPath: items[0].name }) : await open({ directory: true, title: "Download to folder" }));
      if (typeof local !== "string") return;
      const transfers = [];
      const failures = [];
      for (const entry of items) {
        const input = { local, remote: join(folder, entry.name), upload: false, directory: entry.is_dir, sudo, size: entry.size };
        try {
          if (entry.is_dir && entry.is_link) throw new Error("Folder transfers skip symbolic links");
          if (!single) input.local = joinLocal(local, entry.name);
          transfers.push(input);
        } catch (error) { failures.push({ input, error: errText(error) }); }
      }
      queue.add(transfers, failures);
    } catch (error) { toast(errText(error), "error"); }
  };
  const queueUploads = async (paths: string[], folder: string) => {
    if (!paths.length) return;
    const items = await api.localUploadItems([...new Set(paths)]);
    if (closing.current) return;
    const transfers = [];
    const failures: string[] = [];
    for (const item of items) {
      if (item.status === "failed") failures.push(`${localName(item.path)}: ${item.error}`);
      else if (!validName(item.name)) failures.push(`Cannot upload “${item.name}” with that name`);
      else transfers.push({ local: item.path, remote: join(folder, item.name), upload: true, directory: item.directory, size: item.size, sudo });
    }
    if (transfers.length) queue.add(transfers);
    if (failures.length) {
      toast(failures.length === 1 ? failures[0] : `${failures.length} items could not be queued. ${failures[0]}`, "error");
    }
  };
  const upload = async (directory: boolean) => {
    try {
      const picked = await open({ directory, multiple: true, title: directory ? "Upload folders" : "Upload files" });
      const paths = typeof picked === "string" ? [picked] : picked ?? [];
      await queueUploads(paths, path);
    } catch (error) { toast(errText(error), "error"); }
  };
  const drop = useRef<(paths: string[]) => void>(() => {});
  drop.current = (paths) => {
    if (tab.index >= 0) void queueUploads(paths, path).catch((error) => toast(errText(error), "error"));
  };
  useEffect(() => {
    if (!active || !focused) return;
    let listening = true;
    const listener = getCurrentWindow().onDragDropEvent(({ payload }) => {
      if (!listening || payload.type !== "drop" || !remoteList.current) return;
      const rect = remoteList.current.getBoundingClientRect();
      const { x, y } = payload.position.toLogical(window.devicePixelRatio);
      if (x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom) drop.current(payload.paths);
    });
    void listener.catch(() => {});
    return () => { listening = false; void listener.then((off) => off()).catch(() => {}); };
  }, [active, focused]);

  const clipFor = (items: Pick<FileEntry, "name" | "is_dir">[], move: boolean, folder = path): Clipboard =>
    ({ paths: items.map((entry) => ({ entry, from: join(folder, entry.name) })), move });
  const copy = (items: FileEntry[], move: boolean) => {
    if (!items.length) return;
    const revision = api.clipboardFiles(false).then((snapshot) => snapshot.revision, () => null);
    setClipboard({ ...clipFor(items, move), revision });
    root.current?.focus({ preventScroll: true });
  };
  const showFailures = (errors: string[]) => {
    if (errors.length) setPrompt({ title: "Some items could not be processed", text: errors.join("\n"), run: () => {} });
  };
  const pasteRemote = async (folder: string, clip?: Clipboard) => {
    if (!clip?.paths.length || !folder) return;
    await run(async () => {
      const errors: string[] = [];
      const remaining: Clipboard["paths"] = [];
      for (const item of clip.paths) {
        const { from, entry } = item;
        const target = join(folder, entry.name);
        if (from === target && clip.move) continue;
        try {
          const to = from === target ? join(folder, keepBothName(entry.name, 2, entry.is_dir)) : target;
          if (!await destination(to, entry.is_dir, (dst, replace) => api.fileAction(id, { kind: clip.move ? "move" : "copy", from, to: dst, replace }, sudo))) remaining.push(item);
        } catch (error) { remaining.push(item); errors.push(`${entry.name}: ${errText(error)}`); }
      }
      if (clip.move) setClipboard((current) => current === clip ? remaining.length ? { ...current, paths: remaining } : undefined : current);
      showFailures(errors);
    });
  };
  const pasteClipboard = async (folder: string) => {
    if (!folder || tab.index < 0 || readingClipboard.current) return;
    readingClipboard.current = true;
    try {
      const remoteRevision = await clipboard?.revision;
      const local = await api.clipboardFiles(true);
      if (closing.current) return;
      const source = pasteSource(local, remoteRevision);
      if (source === "local") await queueUploads(local.paths, folder);
      else if (source === "remote") await pasteRemote(folder, clipboard);
      else toast("The clipboard has no files to paste.");
    } catch (error) { toast(errText(error), "error"); }
    finally { readingClipboard.current = false; }
  };
  const editName = (title: string, value: string, work: (name: string) => Promise<unknown>) =>
    setPrompt({ title, value, run: (name) => void run(() => work(name)) });
  const create = (directory: boolean) => editName(directory ? "New folder" : "New file", "", (name) =>
    destination(join(path, name), directory, (path, replace) => api.fileAction(id, { kind: "create", path, directory, replace }, sudo)));
  const rename = (entry?: FileEntry) => {
    if (!entry) return;
    editName("Rename item", entry.name, (name) => name === entry.name ? Promise.resolve(null) : destination(join(path, name), entry.is_dir, (to, replace) =>
      api.fileAction(id, { kind: "move", from: join(path, entry.name), to, replace }, sudo)));
  };
  const remove = (items: FileEntry[], permanently = false) => {
    if (!items.length) return;
    const apply = () => void run(async () => {
      const errors: string[] = [];
      for (const entry of items) {
        const target = join(path, entry.name);
        try {
          if (permanently) await api.deletePath(id, target, sudo);
          else await api.fileAction(id, { kind: "trash", path: target }, sudo);
        } catch (error) { errors.push(`${entry.name}: ${errText(error)}`); }
      }
      setSelected([]);
      showFailures(errors);
    });
    if (permanently) setPrompt({ title: `Permanently delete ${items.length} item(s)?`, text: "This deletes the selected items and everything inside their folders.", danger: true, run: apply });
    else apply();
  };
  const archive = (items: FileEntry[]) => editName("Create tar.gz archive", items.length === 1 ? `${items[0].name}.tar.gz` : "Archive.tar.gz", (name) =>
    destination(join(path, name.endsWith(".tar.gz") ? name : `${name}.tar.gz`), false,
      (to, replace) => api.fileAction(id, { kind: "archive", paths: items.map((entry) => join(path, entry.name)), to, replace }, sudo)));
  const extract = (entry: FileEntry, folder = path) => editName("Extract into a new folder", entry.name.replace(archiveSuffix, "") || "Extracted files", (name) =>
    destination(join(folder, name), true, (to) => api.fileAction(id, { kind: "extract", from: join(folder, entry.name), to }, sudo)));
  const openEntry = (entry: FileEntry, folder = path) => {
    const full = join(folder, entry.name);
    if (entry.is_dir) navigate(full);
    else if (previewType(entry.name)) setDetail({ path: full, mode: "preview", entry });
    else if (/\.log$/i.test(entry.name)) openApp("logs", { query: { file: full } });
    else if (archiveSuffix.test(entry.name)) extract(entry, folder);
    else openApp("editor", { path: full });
  };
  const openResult = async (full: string) => {
    const folder = parent(full);
    try {
      const listing = await api.listDir(id, folder, sudo);
      const entry = listing.entries.find((item) => item.name === remoteName(full));
      if (!entry) throw new Error("This item no longer exists");
      openEntry(entry, listing.path);
    } catch (error) { toast(errText(error), "error"); }
  };
  const search = async () => {
    const query = filter.trim();
    if (!query) return;
    const token = ++searching.current;
    setResult({ query });
    try {
      const paths = await api.fileSearch(id, path, query, hidden, sudo);
      if (token === searching.current) setResult({ query, paths });
    } catch (error) {
      if (token === searching.current) setResult({ query, error: errText(error) });
    }
  };
  const changeTab = (other: Tab) => {
    clear();
    setTabId(other.id);
    setAddr(other.path);
    root.current?.focus({ preventScroll: true });
    void load(other.path, other.id, other.index < 0 ? undefined : other.index);
  };
  const addTab = (target = path) => {
    const other = newTab(++nextTab.current, target);
    setTabs((all) => [...all, other]);
    changeTab(other);
  };
  const closeTab = (closed: number) => {
    if (tabs.length <= 1) return;
    requests.current.delete(closed);
    setTabs((all) => all.filter((item) => item.id !== closed));
    if (closed === tabId) changeTab(tabs[tabs.findIndex((item) => item.id === closed) - 1] ?? tabs[1]);
  };
  const bookmark = () => {
    const next = bookmarks.includes(path) ? bookmarks.filter((name) => name !== path) : [...bookmarks, path];
    localStorage.setItem(`${key}:bookmarks`, JSON.stringify(next));
    setBookmarks(next);
  };
  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement;
    if (event.defaultPrevented || target.closest("input, textarea, select, [contenteditable], .f-transfers, .overlay, .ctx")) return;
    const mod = event.ctrlKey || event.metaKey;
    const pressed = event.key.toLowerCase();
    const secondPane = target.closest(".f-pane");
    if (mod && !event.altKey && pressed === "v") {
      if (!secondPane || pane === "remote") {
        event.preventDefault();
        if (!event.repeat) void pasteClipboard(secondPane ? panePath : path);
      }
      return;
    }
    if (secondPane || target.closest("button, a")) return;
    const entry = rows.find((item) => item.name === cursor.current) ?? chosen[0];
    if (mod && pressed === "a") setSelected(rows.map((item) => item.name));
    else if (mod && pressed === "c") copy(chosen, false);
    else if (mod && pressed === "x") copy(chosen, true);
    else if (mod && pressed === "t") addTab();
    else if (mod && pressed === "f") filterRef.current?.focus();
    else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const index = entry ? rows.indexOf(entry) : -1;
      const next = rows[Math.min(rows.length - 1, Math.max(0, index + (event.key === "ArrowDown" ? 1 : -1)))];
      if (next) {
        choose(next.name, event.shiftKey, false);
        root.current?.querySelector(`[data-name="${CSS.escape(next.name)}"]`)?.scrollIntoView({ block: "nearest" });
      }
    } else if (event.key === "Enter" && entry) openEntry(entry);
    else if (event.key === "Backspace") navigate(parent(path));
    else if (event.key === "F2") rename(chosen.length === 1 ? chosen[0] : undefined);
    else if (event.key === "Delete") remove(chosen, event.shiftKey);
    else if (event.key === "F5") refresh();
    else return;
    event.preventDefault();
  };
  const context = (event: MouseEvent, entries: FileEntry[]) => {
    event.preventDefault();
    event.stopPropagation();
    setCtx({ x: event.clientX, y: event.clientY, entries });
  };
  const menu = (items: FileEntry[]): ContextMenuItem[] => {
    const entry = items.length === 1 ? items[0] : undefined;
    const full = entry ? join(path, entry.name) : path;
    return items.length ? [
      entry && { label: "Open", run: () => openEntry(entry) },
      entry?.is_dir && { label: "Open in New Tab", run: () => addTab(full) },
      entry?.is_dir && { label: "Open in Terminal", run: () => openApp("terminal", { cwd: full }) },
      entry && !entry.is_dir && { label: "Open in Text Editor", run: () => openApp("editor", { path: full }) },
      entry && /\.log$/i.test(entry.name) && { label: "Open in Logs", run: () => openApp("logs", { query: { file: full } }) },
      { label: "Download…", run: () => void download(items) },
      pane === "local" && !!panePath && { label: "Download to Local Pane", run: () => void download(items, panePath) },
      { sep: true },
      { label: "Copy", hint: "Ctrl+C", run: () => copy(items, false) },
      { label: "Cut", hint: "Ctrl+X", run: () => copy(items, true) },
      entry?.is_dir && { label: "Paste into Folder", run: () => void pasteClipboard(full) },
      pane === "remote" && !!panePath && panePath !== path && { label: "Copy to Other Pane", run: () => void pasteRemote(panePath, clipFor(items, false)) },
      pane === "remote" && !!panePath && panePath !== path && { label: "Move to Other Pane", run: () => void pasteRemote(panePath, clipFor(items, true)) },
      { label: "Copy Path", run: () => void navigator.clipboard.writeText(items.map((item) => join(path, item.name)).join("\n")).catch((error) => toast(errText(error), "error")) },
      entry && { label: "Rename…", hint: "F2", run: () => rename(entry) },
      entry && { label: "Permissions…", run: () => setPerm({ path: full, name: entry.name }) },
      entry?.is_link && { label: "Show Symlink Target", run: () => setDetail({ path: full, mode: "link", entry }) },
      entry && !entry.is_dir && { label: "Version History…", run: () => setDetail({ path: full, mode: "versions", entry }) },
      { label: "Create tar.gz Archive…", run: () => archive(items) },
      entry && !entry.is_dir && archiveSuffix.test(entry.name) && { label: "Extract…", run: () => extract(entry) },
      { sep: true },
      { label: "Move to Trash", hint: "Del", run: () => remove(items) },
      { label: "Delete Permanently…", run: () => remove(items, true), danger: true },
    ] : [
      { label: "New Folder…", run: () => create(true) },
      { label: "New File…", run: () => create(false) },
      { label: "Upload Files…", run: () => void upload(false) },
      { label: "Upload Folders…", run: () => void upload(true) },
      { label: "Paste", hint: "Ctrl+V", run: () => void pasteClipboard(path) },
      { sep: true },
      { label: "Open Terminal Here", run: () => openApp("terminal", { cwd: path }) },
      { label: "Folder Permissions…", run: () => setPerm({ path, name: remoteName(path) }) },
      { label: bookmarks.includes(path) ? "Remove Bookmark" : "Bookmark Folder", run: bookmark },
      { label: "Show Trash", run: () => setTrash(path) },
      { label: "Refresh", hint: "F5", run: refresh },
    ];
  };

  const places: [string, string, string][] = [["home", "Home", session.home], ["computer", "Computer", "/"], ["etc", "etc", "/etc"], ["logs", "Logs", "/var/log"], ["web", "Web", "/var/www"], ["opt", "opt", "/opt"], ["tmp", "tmp", "/tmp"]];
  const crumbs = path.split("/").filter(Boolean);
  const conflict = conflicts[0];
  return (
    <div className="finder" ref={root} tabIndex={0} onKeyDown={onKey}>
      <aside className="f-side">
        <div className="f-side-h">Places</div>
        {places.map(([icon, label, target]) => <button key={label} className={`f-place ${target === path ? "on" : ""}`} onClick={() => navigate(target)}><FsIcon kind={icon} size={17} />{label}</button>)}
        <div className="f-side-h">Bookmarks</div>
        {bookmarks.map((target) => <button key={target} title={target} className={`f-place ${target === path ? "on" : ""}`} onClick={() => navigate(target)}><FsIcon kind="folder" size={16} /><span>{remoteName(target)}</span></button>)}
        <button className="f-place muted" disabled={tab.index < 0} onClick={bookmark}>{bookmarks.includes(path) ? "Remove bookmark" : "Bookmark this folder"}</button>
        <button className="f-place" disabled={tab.index < 0} onClick={() => setTrash(path)}>Trash in this folder</button>
      </aside>
      <div className="f-main">
        <div className="f-tabs" aria-label="File tabs">
          {tabs.map((item) => <div className={`f-tab ${item.id === tabId ? "on" : ""}`} key={item.id}>
            <button className="btn sm" aria-current={item.id === tabId ? "page" : undefined} onClick={() => item.id !== tabId && changeTab(item)} title={item.path}>{remoteName(item.path)}</button>
            {tabs.length > 1 && <button className="tbtn" aria-label={`Close ${remoteName(item.path)} tab`} onClick={() => closeTab(item.id)}><UiIcon name="close" size={12} /></button>}
          </div>)}
          <button className="btn sm" aria-label="New tab" title="New tab (Ctrl+T)" onClick={() => addTab()}>+</button>
          <span className="grow" />
          <select className="f-input" aria-label="Pane layout" value={pane ?? ""} onChange={(event) => {
            const next = event.target.value;
            setPane(next === "local" || next === "remote" ? next : null);
            setPanePath("");
          }}>
            <option value="">Single pane</option><option value="local">Local + remote</option><option value="remote">Two remote folders</option>
          </select>
          <button className="btn sm" onClick={queue.show}>Transfers{queue.outstanding ? ` (${queue.outstanding})` : ""}</button>
        </div>
        <div className="f-bar">
          <button className="tbtn" disabled={tab.index <= 0} onClick={() => navigate(tab.history[tab.index - 1], tab.index - 1)} title="Back" aria-label="Back"><UiIcon name="chevronLeft" size={14} /></button>
          <button className="tbtn" disabled={tab.index >= tab.history.length - 1} onClick={() => navigate(tab.history[tab.index + 1], tab.index + 1)} title="Forward" aria-label="Forward"><UiIcon name="chevronRight" size={14} /></button>
          <button className="tbtn" disabled={path === "/"} onClick={() => navigate(parent(path))} title="Parent folder" aria-label="Parent folder"><UiIcon name="arrowUp" size={14} /></button>
          <form className="f-addr" onSubmit={(event) => { event.preventDefault(); if (addr) navigate(addr); }}>
            <input value={addr} aria-label="Remote folder path" onChange={(event) => setAddr(event.target.value)} spellCheck={false} />
          </form>
          <button className="tbtn" onClick={refresh} title="Refresh (F5)" aria-label="Refresh"><UiIcon name="refresh" size={14} /></button>
          <button className={`tbtn ${hidden ? "on" : ""}`} onClick={() => setHidden(!hidden)} title="Hidden files" aria-label="Show hidden files" aria-pressed={hidden}><UiIcon name={hidden ? "eye" : "eyeOff"} size={14} /></button>
          <button className="tbtn" title="New folder" aria-label="New folder" onClick={() => create(true)}><UiIcon name="folderPlus" size={14} /></button>
          <button className="tbtn" title="Upload files" aria-label="Upload files" onClick={() => void upload(false)}><UiIcon name="upload" size={14} /></button>
          <button className="tbtn" title="Open Terminal here" aria-label="Open Terminal here" onClick={() => openApp("terminal", { cwd: path })}><UiIcon name="terminal" size={14} /></button>
          <button className="tbtn" title="Folder actions" aria-label="Folder actions" onClick={(event) => {
            const bounds = event.currentTarget.getBoundingClientRect();
            setCtx({ x: bounds.left, y: bounds.bottom, entries: [] });
          }}>⋯</button>
          {elevated && (!session.isRoot || runAs) && <span className="pill warn">{runAs ? `as ${runAs}` : "sudo"}</span>}
        </div>
        <form className="f-tools" onSubmit={(event) => { event.preventDefault(); void search(); }}>
          <input ref={filterRef} className="f-input grow" type="search" aria-label="Filter files by name" placeholder="Filter by name" value={filter} onChange={(event) => {
            searching.current++; setResult(undefined); setFilter(event.target.value);
          }} />
          <button className="btn sm" type="submit" disabled={!filter.trim() || tab.loading}>Search subfolders</button>
        </form>
        {tab.error && <div className="error-box f-err" role="alert">{tab.error}</div>}
        <div className="f-panes">
          <div className="f-list" ref={remoteList} aria-busy={tab.loading} onClick={(event) => {
            if (!(event.target as HTMLElement).closest("button, a")) root.current?.focus({ preventScroll: true });
          }} onContextMenu={(event) => context(event, [])}>
            {result ? <div className="f-results">
              <header><b>Results for “{result.query}”</b><span className="grow" /><button className="btn sm" onClick={() => { searching.current++; setResult(undefined); }}>Close results</button></header>
              {result.error ? <p className="error-box">{result.error}</p> : !result.paths ? <p className="muted">Searching…</p> : result.paths.length === 0 ? <p className="muted">No matches found.</p> : <>
                {result.paths.slice(0, 200).map((full) => <div className="f-search-match" key={full}>
                  <button className="f-place" onClick={() => navigate(parent(full), undefined, remoteName(full))} title="Reveal in folder">{full}</button>
                  <button className="btn sm" onClick={() => void openResult(full)} aria-label={`Open ${full}`}>Open</button>
                </div>)}
                {result.paths.length > 200 && <p className="muted">Showing the first 200 matches.</p>}
              </>}
            </div> : <table className="table files-table">
              <thead><tr>{columns.map(([key, label]) => <th key={key} scope="col" aria-sort={sort.key === key ? sort.dir > 0 ? "ascending" : "descending" : "none"}>
                <button onClick={() => setSort((old) => ({ key, dir: old.key === key ? -old.dir : key === "size" || key === "mtime" ? -1 : 1 }))}>
                  {label}{sort.key === key && <UiIcon name={sort.dir > 0 ? "chevronUp" : "chevronDown"} size={10} />}
                </button>
              </th>)}</tr></thead>
              <tbody>
                {rows.map((entry) => <tr key={entry.name} data-name={entry.name} aria-selected={selected.includes(entry.name)}
                  className={selected.includes(entry.name) ? "selected" : ""}
                  onClick={(event) => { root.current?.focus(); choose(entry.name, event.shiftKey, event.ctrlKey || event.metaKey); }}
                  onDoubleClick={() => openEntry(entry)}
                  onContextMenu={(event) => { const active = selected.includes(entry.name); if (!active) choose(entry.name, false, false); context(event, active ? chosen : [entry]); }}>
                  <td><span className="ficon"><FsIcon kind={kind(entry)} /></span>{entry.name}</td>
                  <td>{entry.mtime ? dateTime(entry.mtime) : ""}</td><td>{entry.is_dir ? "—" : bytes(entry.size)}</td>
                  <td className="mono">{entry.mode.padStart(3, "0")}</td><td>{entry.owner}</td>
                </tr>)}
                {rows.length === 0 && !tab.error && <tr><td colSpan={5} className="empty">
                  {tab.loading ? "Loading folder…" : filter ? "No matching items" : tab.entries.some((entry) => visible(entry.name)) ? "This folder contains hidden items" : "This folder is empty"}
                </td></tr>}
              </tbody>
            </table>}
          </div>
          {pane && <FileSecondPane key={pane} id={id} sudo={sudo} local={pane === "local"} initial={pane === "remote" ? path : ""} revision={revision}
            onDestination={setPanePath} onUpload={(local, directory, size) => queue.add([{ local, directory, size, remote: join(path, localName(local)), upload: true, sudo }])}
            onRemoteTransfer={(folder, entry, move) => void pasteRemote(path, clipFor([entry], move, folder))} />}
        </div>
        {queue.view}
        <div className="f-status muted small">
          <nav className="f-crumbs" aria-label="Folder breadcrumbs">
            <button onClick={() => navigate("/")}>Computer</button>
            {crumbs.map((name, index) => <span key={index}> › <button onClick={() => navigate("/" + crumbs.slice(0, index + 1).join("/"))}>{name}</button></span>)}
          </nav>
          <span role="status">{rows.length} items{chosen.length ? ` · ${chosen.length} selected` : ""}</span>
        </div>
      </div>
      {ctx && <ContextMenu x={ctx.x} y={ctx.y} items={menu(ctx.entries)} onClose={() => setCtx(undefined)} />}
      {perm && <Permissions id={id} path={perm.path} name={perm.name} sudo={sudo} onClose={() => setPerm(undefined)} onDone={() => { setPerm(undefined); refresh(); }} />}
      {detail && (detail.mode === "versions" ? <FileVersions id={id} server={session.key} path={detail.path} sudo={sudo} close={() => setDetail(undefined)} restored={refresh} />
        : <FileDetails id={id} path={detail.path} sudo={sudo} mode={detail.mode} close={() => setDetail(undefined)} download={() => void download([detail.entry], undefined, parent(detail.path))} />)}
      {trash && <FileTrash id={id} folder={trash} sudo={sudo} close={() => setTrash(undefined)}
        restore={(item) => run(() => destination(join(trash, item.name), false, (to) => api.fileAction(id, { kind: "restore", from: item.from, to }, sudo), false, false))}
        discard={(item) => run(() => api.deletePath(id, parent(item.from), sudo))} />}
      {prompt && <Modal title={prompt.title} onClose={() => setPrompt(undefined)} footer={prompt.value === undefined && !prompt.danger
        ? <button className="btn" onClick={() => setPrompt(undefined)}>Close</button>
        : <><button className="btn" onClick={() => setPrompt(undefined)}>Cancel</button><button className={prompt.danger ? "btn danger-fill" : "btn primary"}
          disabled={prompt.value !== undefined && !validName(prompt.value)} onClick={() => { setPrompt(undefined); prompt.run(prompt.value ?? ""); }}>{prompt.danger ? "Delete permanently" : "OK"}</button></>}>
        {prompt.value === undefined ? <p className="f-operation-message">{prompt.text}</p> :
          <form onSubmit={(event) => { event.preventDefault(); if (validName(prompt.value ?? "")) { setPrompt(undefined); prompt.run(prompt.value!); } }}>
            <input autoFocus className="full-input" aria-label="Name" value={prompt.value} onChange={(event) => setPrompt({ ...prompt, value: event.target.value })} />
          </form>}
      </Modal>}
      {conflict && <Modal title="An item with this name already exists" onClose={() => answer("cancel")} footer={<>
        <button className="btn" onClick={() => answer("cancel")}>Cancel</button>
        <button className="btn primary" onClick={() => answer("keep")}>Keep both</button>
        {conflict.replace && <button className="btn danger-fill" onClick={() => answer("replace")}>Replace</button>}
      </>}><p>Choose what to do with “{conflict.name}”.</p></Modal>}
    </div>
  );
}
