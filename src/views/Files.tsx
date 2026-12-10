import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent } from "react";
import { api, errText, open, save } from "../api.ts";
import Modal from "../components/Modal.tsx";
import ContextMenu from "../components/ContextMenu.tsx";
import { useToast } from "../components/Toast.tsx";
import { FsIcon, UiIcon } from "../components/Icons.tsx";
import Permissions from "../components/Permissions.tsx";
import type { ContextMenuItem } from "../components/ContextMenu.tsx";
import type { AppViewProps } from "../os/registry.tsx";
import type { FileEntry } from "../types/core.ts";

type SortKey = "name" | "mtime" | "size" | "mode" | "owner";

/** A rename / delete / create dialog; `onOk` receives the trimmed text (empty for a plain confirmation). */
interface Prompt {
  title: string;
  value?: string;
  confirm?: boolean;
  onOk: (v: string) => void;
}

interface ContextState {
  x: number;
  y: number;
  entry: FileEntry | null;
}

const join = (dir: string, name: string) => (dir === "/" ? "/" + name : dir + "/" + name);
const parent = (p: string) => p.replace(/\/[^/]+\/?$/, "") || "/";

function fmtSize(n: number) {
  if (n < 1024) return `${n} B`;
  const u = ["KB", "MB", "GB", "TB"];
  let i = -1;
  do {
    n /= 1024;
    i++;
  } while (n >= 1024 && i < u.length - 1);
  return `${n.toFixed(n < 10 ? 1 : 0)} ${u[i]}`;
}

const fmtDate = (s: number) => (s ? new Date(s * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "");

const EXT: Record<string, string> = {
  image: "png jpg jpeg gif webp svg ico bmp avif",
  archive: "zip tar gz tgz bz2 xz 7z rar deb rpm",
  code: "js mjs ts tsx jsx py sh bash php rb go rs c h cpp java lua pl sql html css scss vue",
  config: "conf cfg ini toml yaml yml json env service timer socket",
  log: "log out",
  pdf: "pdf",
  text: "md txt rst",
};
const kindFor = (e: FileEntry) => {
  if (e.is_dir) return "folder";
  if (e.is_link) return "link";
  const x = (e.name.split(".").pop() ?? "").toLowerCase();
  return Object.entries(EXT).find(([, list]) => list.split(" ").includes(x))?.[0] || "file";
};

const COLS: { k: SortKey; label: string }[] = [
  { k: "name", label: "Name" },
  { k: "mtime", label: "Date Modified" },
  { k: "size", label: "Size" },
  { k: "mode", label: "Mode" },
  { k: "owner", label: "Owner" },
];

export default function Files({ session, elevated, runAs, startPath, openApp, setTitle }: AppViewProps) {
  const toast = useToast();
  const id = session.id;
  const root = useRef<HTMLDivElement>(null);
  const [path, setPath] = useState("");
  const [addr, setAddr] = useState("");
  const [entries, setEntries] = useState<FileEntry[]>([]);
  const [sel, setSel] = useState<FileEntry | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  const [perm, setPerm] = useState<{ path: string; name: string } | null>(null);
  const [hist, setHist] = useState<{ stack: string[]; i: number }>({ stack: [], i: -1 });
  const [hidden, setHidden] = useState(false);
  const [sort, setSort] = useState<{ k: SortKey; dir: number }>({ k: "name", dir: 1 });
  const [ctx, setCtx] = useState<ContextState | null>(null);
  const histRef = useRef(hist);
  histRef.current = hist;

  const load = useCallback(
    async (target: string, mode: "push" | "keep" = "push") => {
      setLoading(true);
      setError("");
      try {
        const l = await api.listDir(id, target, elevated);
        setPath(l.path);
        setAddr(l.path);
        setEntries(l.entries);
        setSel(null);
        setTitle(l.path === "/" ? "Computer" : l.path.split("/").pop() ?? l.path);
        if (mode === "push") {
          const h = histRef.current;
          if (h.stack[h.i] !== l.path) setHist({ stack: [...h.stack.slice(0, h.i + 1), l.path], i: h.i + 1 });
        }
      } catch (e) {
        setError(errText(e));
      } finally {
        setLoading(false);
      }
    },
    [id, elevated]
  );

  useEffect(() => {
    load(path || startPath || session.home, path ? "keep" : "push");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [elevated]);

  const closeCtx = useCallback(() => setCtx(null), []);

  const rows = useMemo(() => {
    const list = entries.filter((e) => hidden || !e.name.startsWith("."));
    const { k, dir } = sort;
    return [...list].sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      const x = a[k], y = b[k];
      const c = typeof x === "string" && typeof y === "string" ? x.localeCompare(y, undefined, { numeric: true, sensitivity: "base" }) : Number(x) - Number(y);
      return c * dir || a.name.localeCompare(b.name);
    });
  }, [entries, hidden, sort]);

  const step = (d: number) => {
    const i = hist.i + d;
    if (i < 0 || i >= hist.stack.length) return;
    setHist({ ...hist, i });
    load(hist.stack[i], "keep");
  };

  const run = async (label: string, fn: () => Promise<void>) => {
    try {
      await fn();
      if (label) toast(label);
      load(path, "keep");
    } catch (e) {
      toast(errText(e), "error");
    }
  };

  const openEntry = (e: FileEntry) => {
    const full = join(path, e.name);
    if (e.is_dir) load(full);
    else openApp("editor", { path: full });
  };

  const doUpload = async () => {
    const f = await open({ multiple: false, title: "Upload file" });
    if (typeof f !== "string") return;
    const name = f.split(/[\\/]/).pop() ?? "";
    toast(`Uploading ${name}…`);
    run(`Uploaded ${name}`, () => api.upload(id, f, join(path, name), elevated));
  };

  const doDownload = async (e: FileEntry | null) => {
    if (!e || e.is_dir) return;
    const dest = await save({ defaultPath: e.name });
    if (!dest) return;
    toast(`Downloading ${e.name}…`);
    try {
      await api.download(id, join(path, e.name), dest, elevated);
      toast(`Saved to ${dest}`);
    } catch (err) {
      toast(errText(err), "error");
    }
  };

  const doRename = (e: FileEntry | null) =>
    e &&
    setPrompt({
      title: `Rename “${e.name}”`,
      value: e.name,
      onOk: (v: string) => run("Renamed", () => api.renamePath(id, join(path, e.name), join(path, v), elevated)),
    });

  const doDelete = (e: FileEntry | null) =>
    e &&
    setPrompt({
      title: `Delete “${e.name}”${e.is_dir ? " and everything in it" : ""}?`,
      confirm: true,
      onOk: () => run("Deleted", () => api.deletePath(id, join(path, e.name), elevated)),
    });

  const newFolder = () =>
    setPrompt({ title: "New folder", value: "", onOk: (v) => run("Folder created", () => api.makeDir(id, join(path, v), elevated)) });
  const newFile = () =>
    setPrompt({ title: "New file", value: "", onOk: (v) => run("File created", () => api.writeText(id, join(path, v), "", elevated)) });

  const onKey = (ev: KeyboardEvent<HTMLDivElement>) => {
    if ((ev.target as HTMLElement).tagName === "INPUT") return;
    const i = rows.findIndex((r) => r.name === sel?.name);
    const move = (n: number) => {
      const r = rows[Math.max(0, Math.min(rows.length - 1, n))];
      if (r) {
        setSel(r);
        root.current?.querySelector(`[data-name="${CSS.escape(r.name)}"]`)?.scrollIntoView({ block: "nearest" });
      }
    };
    if (ev.key === "ArrowDown") (ev.preventDefault(), move(i + 1));
    else if (ev.key === "ArrowUp") (ev.preventDefault(), move(i < 0 ? 0 : i - 1));
    else if (ev.key === "Enter" && sel) openEntry(sel);
    else if (ev.key === "Backspace") (ev.preventDefault(), path !== "/" && load(parent(path)));
    else if (ev.key === "F2") doRename(sel);
    else if (ev.key === "Delete") doDelete(sel);
    else if (ev.key === "F5") load(path, "keep");
  };

  const places: [string, string, string][] = [
    ["home", "Home", session.home],
    ["computer", "Computer", "/"],
    ["etc", "etc", "/etc"],
    ["logs", "Logs", "/var/log"],
    ["web", "Web", "/var/www"],
    ["opt", "opt", "/opt"],
    ["tmp", "tmp", "/tmp"],
  ];

  const crumbs = path.split("/").filter(Boolean);
  const hiddenCount = entries.filter((e) => e.name.startsWith(".")).length;

  const menuFor = (e: FileEntry | null): ContextMenuItem[] =>
    e
      ? [
          { label: e.is_dir ? "Open" : "Open in Text Editor", run: () => openEntry(e) },
          e.is_dir && { label: "Open in Terminal", run: () => openApp("terminal", { cwd: join(path, e.name) }) },
          !e.is_dir && { label: "Download…", run: () => doDownload(e) },
          { sep: true },
          { label: "Rename", hint: "F2", run: () => doRename(e) },
          { label: "Permissions…", run: () => setPerm({ path: join(path, e.name), name: e.name }) },
          { label: "Delete…", hint: "Del", run: () => doDelete(e), danger: true },
        ]
      : [
          { label: "New Folder", run: newFolder },
          { label: "New File", run: newFile },
          { label: "Upload…", run: doUpload },
          { sep: true },
          { label: "Open Terminal Here", run: () => openApp("terminal", { cwd: path }) },
          { label: "Folder Permissions…", run: () => setPerm({ path, name: path.split("/").filter(Boolean).pop() || "/" }) },
          { label: hidden ? "Hide Hidden Files" : "Show Hidden Files", run: () => setHidden(!hidden) },
          { label: "Refresh", hint: "F5", run: () => load(path, "keep") },
        ];

  return (
    <div className="finder" ref={root} tabIndex={0} onKeyDown={onKey}>
      <aside className="f-side">
        <div className="f-side-h">Favorites</div>
        {places.map(([ic, label, p]) => (
          <button key={p} className={`f-place ${path === p ? "on" : ""}`} onClick={() => load(p)}>
            <FsIcon kind={ic} size={17} />
            {label}
          </button>
        ))}
      </aside>

      <div className="f-main">
        <div className="f-bar">
          <button className="tbtn" disabled={hist.i <= 0} onClick={() => step(-1)} title="Back">
            <UiIcon name="chevronLeft" size={14} />
          </button>
          <button className="tbtn" disabled={hist.i >= hist.stack.length - 1} onClick={() => step(1)} title="Forward">
            <UiIcon name="chevronRight" size={14} />
          </button>
          <button className="tbtn" disabled={path === "/"} onClick={() => load(parent(path))} title="Enclosing folder (Backspace)">
            <UiIcon name="arrowUp" size={14} />
          </button>
          <form
            className="f-addr"
            onSubmit={(e) => {
              e.preventDefault();
              load(addr);
            }}
          >
            <input value={addr} onChange={(e) => setAddr(e.target.value)} spellCheck={false} />
          </form>
          <button className="tbtn" onClick={() => load(path, "keep")} title="Reload (F5)">
            <UiIcon name="refresh" size={14} />
          </button>
          <button className={`tbtn ${hidden ? "on" : ""}`} onClick={() => setHidden(!hidden)} title="Show hidden files">
            {hidden ? <UiIcon name="eye" size={14} /> : <UiIcon name="eyeOff" size={14} />}
          </button>
          <span className="sep" />
          <button className="tbtn" title="New folder" onClick={newFolder}>
            <UiIcon name="folderPlus" size={14} />
          </button>
          <button className="tbtn" title="Upload" onClick={doUpload}>
            <UiIcon name="upload" size={14} />
          </button>
          <button className="tbtn" title="Open Terminal here" onClick={() => openApp("terminal", { cwd: path })}>
            <UiIcon name="terminal" size={14} />
          </button>
          {elevated && (!session.isRoot || runAs) && <span className="pill warn">{runAs ? `as ${runAs}` : "sudo"}</span>}
        </div>

        {error && (
          <div className="error-box f-err">
            {error}
            {!elevated && !session.isRoot && " — turn on Sudo in the menu bar to see protected folders."}
          </div>
        )}

        <div
          className="f-list"
          onContextMenu={(e) => {
            e.preventDefault();
            setSel(null);
            setCtx({ x: e.clientX, y: e.clientY, entry: null });
          }}
        >
          <table className="table files-table">
            <thead>
              <tr>
                {COLS.map((c) => (
                  <th key={c.k} className={sort.k === c.k ? "sorted" : ""} onClick={() => setSort((s) => (s.k === c.k ? { k: c.k, dir: -s.dir } : { k: c.k, dir: c.k === "mtime" || c.k === "size" ? -1 : 1 }))}>
                    {c.label}
                    {sort.k === c.k && <span className="arrow"><UiIcon name={sort.dir > 0 ? "chevronUp" : "chevronDown"} size={10} stroke={2.2} /></span>}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((e) => (
                <tr
                  key={e.name}
                  data-name={e.name}
                  className={sel?.name === e.name ? "selected" : ""}
                  onClick={() => setSel(e)}
                  onDoubleClick={() => openEntry(e)}
                  onContextMenu={(ev) => {
                    ev.preventDefault();
                    ev.stopPropagation();
                    setSel(e);
                    setCtx({ x: ev.clientX, y: ev.clientY, entry: e });
                  }}
                >
                  <td>
                    <span className="ficon">
                      <FsIcon kind={kindFor(e)} />
                    </span>
                    {e.name}
                  </td>
                  <td>{fmtDate(e.mtime)}</td>
                  <td>{e.is_dir ? "—" : fmtSize(e.size)}</td>
                  <td className="mono">{String(e.mode).padStart(3, "0")}</td>
                  <td>{e.owner}</td>
                </tr>
              ))}
              {!loading && rows.length === 0 && !error && (
                <tr>
                  <td colSpan={5} className="empty">
                    {entries.length ? `${hiddenCount} hidden item${hiddenCount === 1 ? "" : "s"} — use the eye button to show` : "This folder is empty"}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>

        <div className="f-status muted small">
          <span className="f-crumbs">
            {crumbs.length === 0
              ? "Computer"
              : crumbs.map((c, i) => (
                  <span key={i}>
                    {i > 0 && " › "}
                    <a onClick={() => load("/" + crumbs.slice(0, i + 1).join("/"))}>{c}</a>
                  </span>
                ))}
          </span>
          <span>
            {rows.length} items{sel ? ` · “${sel.name}” selected` : ""}
          </span>
        </div>
      </div>

      {ctx && <ContextMenu x={ctx.x} y={ctx.y} items={menuFor(ctx.entry)} onClose={closeCtx} />}

      {perm && (
        <Permissions
          id={id}
          path={perm.path}
          name={perm.name}
          sudo={elevated}
          onClose={() => setPerm(null)}
          onDone={() => {
            setPerm(null);
            toast("Permissions updated");
            load(path, "keep");
          }}
        />
      )}
      {prompt && (
        <Modal
          title={prompt.title}
          onClose={() => setPrompt(null)}
          footer={
            <>
              <button className="btn" onClick={() => setPrompt(null)}>
                Cancel
              </button>
              <button
                className={`btn ${prompt.confirm ? "danger-fill" : "primary"}`}
                disabled={!prompt.confirm && !prompt.value?.trim()}
                onClick={() => {
                  const p = prompt;
                  setPrompt(null);
                  p.onOk(p.value?.trim() ?? "");
                }}
              >
                {prompt.confirm ? "Delete" : "OK"}
              </button>
            </>
          }
        >
          {prompt.confirm ? (
            <p className="muted">This cannot be undone.</p>
          ) : (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                if (prompt.value?.trim()) {
                  const p = prompt;
                  setPrompt(null);
                  p.onOk(p.value?.trim() ?? "");
                }
              }}
            >
              <input autoFocus className="full-input" value={prompt.value} onChange={(e) => setPrompt({ ...prompt, value: e.target.value })} />
            </form>
          )}
        </Modal>
      )}
    </div>
  );
}
