import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import Modal from "../../components/Modal.jsx";
import ContextMenu from "../../components/ContextMenu.jsx";
import { api, errText } from "../../api.js";
import { parseErr } from "../../lib/dbutil.js";
import { UiIcon } from "../../components/Icons.jsx";

const ROW_H = 28;

const widthFor = (col, rows, idx) => {
  let n = col.name.length + 2;
  for (let i = 0; i < Math.min(rows.length, 40); i++) {
    const v = rows[i][idx];
    if (v != null) n = Math.max(n, Math.min(String(v).length, 48));
  }
  return Math.max(70, Math.min(n * 7.6 + 22, 380));
};

/**
 * Virtualised grid: only the rows in view are rendered, so thousands of rows scroll smoothly.
 * `cell(value, rowIndex, colIndex)` may return a custom node (editing); `top` renders above the rows (new rows).
 */
export function DataGrid({ columns, rows, sort, onSort, selected, onSelect, cell, rowClass, cellClass, onCellClick, onCellDoubleClick, cellMenu, top, emptyText = "No rows", numbered = true }) {
  const box = useRef(null);
  const [scroll, setScroll] = useState({ top: 0, h: 400 });
  const widths = useMemo(() => columns.map((c, i) => widthFor(c, rows, i)), [columns, rows]);
  const total = widths.reduce((a, b) => a + b, 0) + (numbered ? 54 : 0);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const upd = () => setScroll((s) => ({ ...s, h: el.clientHeight }));
    upd();
    const ro = new ResizeObserver(upd);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const [menu, setMenu] = useState(null);
  const closeMenu = useCallback(() => setMenu(null), []);
  const openMenu = (e, i, j) => {
    e.preventDefault();
    e.stopPropagation();
    onCellClick?.(i, j);
    const copy = (t) => navigator.clipboard?.writeText(t);
    const v = rows[i][j];
    const items = [
      { label: "Copy value", run: () => copy(v == null ? "" : String(v)) },
      { label: "Copy row as JSON", run: () => copy(JSON.stringify(Object.fromEntries(columns.map((c, k) => [c.name, rows[i][k]])), null, 2)) },
      ...(cellMenu?.(i, j) || []),
    ];
    setMenu({ x: e.clientX, y: e.clientY, items });
  };

  const first = Math.max(0, Math.floor(scroll.top / ROW_H) - 6);
  const last = Math.min(rows.length, Math.ceil((scroll.top + scroll.h) / ROW_H) + 6);
  const tpl = `${numbered ? "54px " : ""}${widths.map((w) => `${w}px`).join(" ")}`;

  return (
    <div className="dg" ref={box} onScroll={(e) => setScroll({ top: e.currentTarget.scrollTop, h: e.currentTarget.clientHeight })}>
      <div className="dg-inner" style={{ width: total }}>
        <div className="dg-head" style={{ gridTemplateColumns: tpl }}>
          {numbered && <div className="dg-hc dg-num">#</div>}
          {columns.map((c, i) => (
            <div key={i} className={`dg-hc ${onSort ? "sortable" : ""} ${sort?.col === c.name ? "sorted" : ""}`} onClick={() => onSort?.(c.name)} title={`${c.name} · ${c.ty || c.type || ""}`}>
              <span>{c.name}</span>
              {c.key === "PRI" && <i className="dg-key" title="Primary key"><UiIcon name="key" size={11} /></i>}
              {sort?.col === c.name && <b className="arrow"><UiIcon name={sort.desc ? "chevronDown" : "chevronUp"} size={10} stroke={2.4} /></b>}
            </div>
          ))}
        </div>
        {typeof top === "function" ? top(tpl) : top}
        {rows.length === 0 && !top && <div className="dg-empty">{emptyText}</div>}
        <div style={{ height: rows.length * ROW_H, position: "relative" }}>
          {rows.slice(first, last).map((r, k) => {
            const i = first + k;
            return (
              <div key={i} className={`dg-row ${selected?.has(i) ? "sel" : ""} ${rowClass?.(i) || ""}`} style={{ gridTemplateColumns: tpl, top: i * ROW_H, height: ROW_H }}>
                {numbered && (
                  <div className="dg-num" onClick={(e) => onSelect?.(i, e)}>
                    {onSelect ? <input type="checkbox" checked={!!selected?.has(i)} readOnly /> : null}
                    <span>{i + 1}</span>
                  </div>
                )}
                {columns.map((c, j) => {
                  const v = r[j];
                  return (
                    <div key={j} className={`dg-cell ${v == null ? "null" : ""} ${c.binary ? "bin" : ""} ${cellClass?.(i, j) || ""}`} onClick={() => onCellClick?.(i, j)} onDoubleClick={() => onCellDoubleClick?.(i, j)} onContextMenu={(e) => openMenu(e, i, j)} title={v == null ? "NULL" : String(v).slice(0, 300)}>
                      {cell ? cell(v, i, j) : v == null ? "NULL" : String(v)}
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
      </div>
      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={closeMenu} />}
    </div>
  );
}

/** A small menu opened from a ⋯ button. `items`: [{label, run, danger, disabled}] or {sep: true}. */
export function MenuButton({ items, label = "⋯", title = "More" }) {
  const [at, setAt] = useState(null);
  const close = useCallback(() => setAt(null), []);
  return (
    <>
      <button
        className="tbtn"
        title={title}
        aria-haspopup="menu"
        onClick={(e) => {
          e.stopPropagation();
          // A second click on the button while open closes it (the outside-click handler already did).
          if (at) return setAt(null);
          const r = e.currentTarget.getBoundingClientRect();
          setAt({ x: Math.min(r.left, window.innerWidth - 230), y: r.bottom + 2 });
        }}
      >
        {label}
      </button>
      {at && <ContextMenu x={at.x} y={at.y} items={items} onClose={close} />}
    </>
  );
}

/** A list row with a ⋯ button and the same menu on right-click. Without `items` it is a plain row. */
export function MenuRow({ items, button = true, children, ...rest }) {
  const [at, setAt] = useState(null);
  const close = useCallback(() => setAt(null), []);
  return (
    <div
      {...rest}
      onContextMenu={(e) => {
        if (!items) return;
        e.preventDefault();
        e.stopPropagation();
        setAt({ x: e.clientX, y: e.clientY });
      }}
    >
      {children}
      {items && button && <MenuButton items={items} />}
      {at && items && <ContextMenu x={at.x} y={at.y} items={items} onClose={close} />}
    </div>
  );
}

export function Confirm({ title, text, action = "Continue", danger, onYes, onClose }) {
  return (
    <Modal
      title={title}
      onClose={onClose}
      footer={
        <>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button
            className={`btn ${danger ? "danger-fill" : "primary"}`}
            autoFocus
            onClick={() => {
              onClose();
              onYes();
            }}
          >
            {action}
          </button>
        </>
      }
    >
      <p>{text}</p>
    </Modal>
  );
}

/**
 * Shows the exact statements an action will run, then runs them. The preview is the confirmation,
 * so the backend is told the statements are `confirmed`.
 */
export function SqlPreview({ ctx, title, statements, db = "", schema = "", danger, note = "", action = "Run", onDone, onClose }) {
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const sql = statements.map((s) => s.replace(/;\s*$/, "") + ";").join("\n");
  const run = async () => {
    setBusy(true);
    setErr("");
    try {
      await api.dbQuery(ctx.id, ctx.engine, { db, schema, sql, confirmed: true, limit: 1 });
      onDone?.();
      onClose();
    } catch (e) {
      setErr(parseErr(e).msg);
    } finally {
      setBusy(false);
    }
  };
  // Passwords never appear in the preview text.
  const shown = sql.replace(/(IDENTIFIED BY|PASSWORD) '(?:[^']|'')*'/gi, "$1 '••••••••'");
  return (
    <Modal
      title={title}
      wide
      onClose={onClose}
      footer={
        <>
          <span className="muted small grow">This is exactly what will run on the server.</span>
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className={`btn ${danger ? "danger-fill" : "primary"}`} disabled={busy} onClick={run}>
            {busy ? "Running…" : action}
          </button>
        </>
      }
    >
      {note && <div className="warn-box">{note}</div>}
      {err && <div className="error-box pre">{err}</div>}
      <pre className="db-sql-preview">{shown}</pre>
    </Modal>
  );
}

export const errMsg = (e) => parseErr(e).msg || errText(e);
