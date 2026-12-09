import { useCallback, useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";
import type { DbDatabase, DbEngine, DbObjectKind, DbSavedQuery, DbTableKind, DbTree, DbTreeSchema } from "../../types/db.ts";
import { api } from "../../api.ts";
import { fmtBytes, fmtNum } from "../../lib/dbutil.ts";
import { UiIcon } from "../../components/Icons.tsx";
import { MenuRow, MenuButton, errMsg } from "./ui.tsx";
import type { DbCtx, MenuEntry } from "./ui.tsx";

export type SideTab = "databases" | "tables" | "queries";
/** Actions offered from a table's menu in the tree. */
export type TableActionKind = "rename" | "truncate" | "drop" | "dropview";

type OpenTableFn = (db: string, schema: string, table: string, kind: DbTableKind, sub?: string) => void;
type OpenQueryFn = (db: string | undefined, schema: string, sql: string) => void;

const Chev = ({ open }: { open: boolean }) => <span className={`tr-chev ${open ? "open" : ""}`}>›</span>;

const quote = (e: DbEngine, n: string) => (e === "postgres" ? `"${n.replace(/"/g, '""')}"` : `\`${n.replace(/`/g, "``")}\``);
const qn = (e: DbEngine, db: string, schema: string, table: string) => (e === "postgres" ? `${quote(e, schema || "public")}.${quote(e, table)}` : `${quote(e, db)}.${quote(e, table)}`);

/**
 * The left column: three tabs.
 *  Databases – a plain list; picking one switches to Tables.
 *  Tables    – what is inside the chosen database.
 *  Queries   – the queries saved for this server.
 */
export interface SidebarProps {
  ctx: DbCtx;
  dbs: DbDatabase[];
  /** bumped when the tree should reload */
  rev: number;
  side: SideTab;
  setSide: (side: SideTab) => void;
  curDb: string;
  onPickDb: (db: string) => void;
  onOpenTable: OpenTableFn;
  onOpenQuery: OpenQueryFn;
  onNewDb: () => void;
  onNewTable: (db: string, schema: string) => void;
  onDropDb: (db: string) => void;
  onObject: (db: string, schema: string, kind: DbObjectKind, name: string) => void;
  onTableAction: (kind: TableActionKind, db: string, schema: string, table: string) => void;
  onBackup: (db: string) => void;
  onRestore: (db: string) => void;
  queries: DbSavedQuery[];
  activeQuery?: string | null;
  onOpenSaved: (q: DbSavedQuery) => void;
  onDeleteSaved: (q: DbSavedQuery) => void;
}

export default function Sidebar({
  ctx, dbs, rev, side, setSide, curDb, onPickDb,
  onOpenTable, onOpenQuery, onNewDb, onNewTable, onDropDb, onObject, onTableAction, onBackup, onRestore,
  queries, activeQuery, onOpenSaved, onDeleteSaved,
}: SidebarProps) {
  const { engine } = ctx;
  const pg = engine === "postgres";
  const tabs: [SideTab, string, number | null][] = [
    ["databases", "Databases", dbs.length],
    ["tables", "Tables", null],
    ["queries", "Queries", queries.length],
  ];
  return (
    <div className="db-tree">
      <div className="db-side-tabs seg">
        {tabs.map(([k, label, n]) => (
          <button key={k} className={side === k ? "on" : ""} onClick={() => setSide(k)}>
            {label}
            {n ? <em>{n}</em> : null}
          </button>
        ))}
      </div>
      {side === "databases" && <Databases ctx={ctx} dbs={dbs} curDb={curDb} pg={pg} onPickDb={onPickDb} onOpenQuery={onOpenQuery} onNewDb={onNewDb} onNewTable={onNewTable} onDropDb={onDropDb} onBackup={onBackup} onRestore={onRestore} />}
      {side === "tables" && (
        <Tables
          ctx={ctx}
          rev={rev}
          pg={pg}
          curDb={curDb}
          setSide={setSide}
          onOpenTable={onOpenTable}
          onOpenQuery={onOpenQuery}
          onNewTable={onNewTable}
          onObject={onObject}
          onTableAction={onTableAction}
          onBackup={onBackup}
        />
      )}
      {side === "queries" && <Queries queries={queries} dbs={dbs} curDb={curDb} activeQuery={activeQuery} onNew={() => onOpenQuery(curDb || dbs[0]?.name, "", "")} onOpenSaved={onOpenSaved} onDeleteSaved={onDeleteSaved} />}
    </div>
  );
}

// ------------------------------------------------------------------ databases

interface DatabasesProps {
  ctx: DbCtx;
  dbs: DbDatabase[];
  curDb: string;
  pg: boolean;
  onPickDb: (db: string) => void;
  onOpenQuery: OpenQueryFn;
  onNewDb: () => void;
  onNewTable: (db: string, schema: string) => void;
  onDropDb: (db: string) => void;
  onBackup: (db: string) => void;
  onRestore: (db: string) => void;
}

function Databases({ ctx, dbs, curDb, pg, onPickDb, onOpenQuery, onNewDb, onNewTable, onDropDb, onBackup, onRestore }: DatabasesProps) {
  const [q, setQ] = useState("");
  const list = dbs.filter((d) => !q || d.name.toLowerCase().includes(q.toLowerCase()));
  return (
    <>
      <div className="db-tree-head">
        <input placeholder="Filter databases…" value={q} onChange={(e) => setQ(e.target.value)} />
        <button className="btn sm" onClick={onNewDb} disabled={ctx.readonly} title={ctx.readonly ? "Turn off read-only mode to create a database" : "New database"}>
          <UiIcon name="plus" size={13} />
        </button>
      </div>
      <div className="db-tree-body">
        {list.map((d) => {
          const blocked = d.connectable === false;
          return (
            <MenuRow
              key={d.name}
              items={blocked ? null : [
                { label: "Browse tables", run: () => onPickDb(d.name) },
                { label: "New query", run: () => onOpenQuery(d.name, "", "") },
                { label: "New table…", run: () => onNewTable(d.name, pg ? "public" : ""), disabled: ctx.readonly },
                { sep: true },
                { label: "Back up…", run: () => onBackup(d.name) },
                { label: "Restore into…", run: () => onRestore(d.name), disabled: ctx.readonly },
                { sep: true },
                { label: "Drop database…", run: () => onDropDb(d.name), danger: true, disabled: ctx.readonly },
              ]}
              className={`tr-row dbrow ${blocked ? "off" : ""} ${d.name === curDb ? "cur" : ""}`}
              onClick={() => !blocked && onPickDb(d.name)}
              title={blocked ? "You cannot connect to this database" : `${d.charset || ""} ${d.collation || ""}`.trim() || d.name}
            >
              <UiIcon name="db" size={14} />
              <span className="grow">{d.name}</span>
              {d.size > 0 && <em>{fmtBytes(d.size)}</em>}
            </MenuRow>
          );
        })}
        {!list.length && <div className="tr-note">{dbs.length ? "No match" : "No databases"}</div>}
      </div>
    </>
  );
}

// --------------------------------------------------------------------- tables

interface TablesProps {
  ctx: DbCtx;
  rev: number;
  pg: boolean;
  curDb: string;
  setSide: (side: SideTab) => void;
  onOpenTable: OpenTableFn;
  onOpenQuery: OpenQueryFn;
  onNewTable: (db: string, schema: string) => void;
  onObject: (db: string, schema: string, kind: DbObjectKind, name: string) => void;
  onTableAction: (kind: TableActionKind, db: string, schema: string, table: string) => void;
  onBackup: (db: string) => void;
}

/** The tree while loading, after an error, or once loaded (the unused fields are `undefined`). */
type TreeState = (DbTree & { loading?: undefined; error?: undefined }) | { loading: true; error?: undefined; schemas?: undefined } | { error: string; loading?: undefined; schemas?: undefined };

function Tables({ ctx, rev, pg, curDb, setSide, onOpenTable, onOpenQuery, onNewTable, onObject, onTableAction, onBackup }: TablesProps) {
  const { id, engine } = ctx;
  const [tree, setTree] = useState<TreeState | null>(null);
  const [schema, setSchema] = useState("public");
  const [open, setOpen] = useState<Set<string>>(() => new Set(["t", "v"]));
  const [q, setQ] = useState("");

  const load = useCallback(async () => {
    if (!curDb) return;
    setTree((t) => (t?.schemas ? t : { loading: true }));
    try {
      const r = await api.dbTree(id, engine, curDb);
      setTree(r);
      if (pg && !r.schemas.some((s) => s.name === schema)) setSchema(r.schemas.find((s) => s.name === "public")?.name || r.schemas[0]?.name || "public");
    } catch (e) {
      setTree({ error: errMsg(e) });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id, engine, curDb, pg]);

  useEffect(() => {
    setTree(null);
    load();
  }, [curDb]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (tree) load();
  }, [rev]); // eslint-disable-line react-hooks/exhaustive-deps

  const s = useMemo(() => (tree?.schemas ? (pg ? tree.schemas.find((x) => x.name === schema) : tree.schemas[0]) : null), [tree, schema, pg]);
  const hit = (name: string) => !q || name.toLowerCase().includes(q.toLowerCase());
  const toggle = (k: string) =>
    setOpen((o) => {
      const n = new Set(o);
      n.has(k) ? n.delete(k) : n.add(k);
      return n;
    });

  if (!curDb)
    return (
      <div className="db-side-empty">
        <UiIcon name="db" size={26} stroke={1.4} />
        <p>Choose a database to see its tables.</p>
        <button className="btn sm" onClick={() => setSide("databases")}>
          Show databases
        </button>
      </div>
    );

  const group = <T extends { name: string }>(key: string, label: string, items: T[], render: (item: T) => ReactNode, menu?: MenuEntry[]) => {
    if (!items.length) return null;
    const shown = items.filter((i) => hit(i.name));
    if (q && !shown.length) return null;
    const isOpen = open.has(key) || !!q;
    return (
      <div key={key}>
        <MenuRow
          className="tr-row grp"
          onClick={() => toggle(key)}
          button={false}
          items={[{ label: isOpen ? "Collapse" : "Expand", run: () => toggle(key) }, ...(menu || []), { sep: true }, { label: "Refresh", run: load }]}
        >
          <Chev open={isOpen} />
          <span>{label}</span>
          <em>{shown.length}</em>
        </MenuRow>
        {isOpen && shown.map(render)}
      </div>
    );
  };

  const body = (sc: DbTreeSchema) => (
    <>
      {group("t", "Tables", sc.tables.filter((t) => t.kind === "table" || t.kind === "foreign"), (t) => (
        <MenuRow key={t.name} className="tr-row leaf" onClick={() => onOpenTable(curDb, sc.name, t.name, t.kind)} title={`${fmtNum(t.rows)} rows · ${fmtBytes(t.size)}${t.comment ? "\n" + t.comment : ""}`} items={[
              { label: "Open data", run: () => onOpenTable(curDb, sc.name, t.name, t.kind) },
              { label: "Open structure", run: () => onOpenTable(curDb, sc.name, t.name, t.kind, "structure") },
              { label: "New query on this table", run: () => onOpenQuery(curDb, sc.name, `SELECT * FROM ${qn(engine, curDb, sc.name, t.name)} LIMIT 100;`) },
              { sep: true },
              { label: "Rename…", run: () => onTableAction("rename", curDb, sc.name, t.name), disabled: ctx.readonly },
              { label: "Truncate…", run: () => onTableAction("truncate", curDb, sc.name, t.name), danger: true, disabled: ctx.readonly },
              { label: "Drop…", run: () => onTableAction("drop", curDb, sc.name, t.name), danger: true, disabled: ctx.readonly },
            ]}>
          <UiIcon name="doc" size={13} />
          <span className="grow">{t.name}</span>
          <em>{fmtNum(t.rows)}</em>
                  </MenuRow>
      ), [{ label: "New table…", run: () => onNewTable(curDb, pg ? schema : ""), disabled: ctx.readonly }])}
      {group("v", "Views", sc.tables.filter((t) => t.kind === "view" || t.kind === "matview"), (t) => (
        <MenuRow key={t.name} className="tr-row leaf" onClick={() => onOpenTable(curDb, sc.name, t.name, t.kind)} items={[
              { label: "Open data", run: () => onOpenTable(curDb, sc.name, t.name, t.kind) },
              { label: "Show definition", run: () => onOpenTable(curDb, sc.name, t.name, t.kind, "structure") },
              { label: "Drop…", run: () => onTableAction("dropview", curDb, sc.name, t.name), danger: true, disabled: ctx.readonly },
            ]}>
          <UiIcon name="search" size={13} />
          <span className="grow">{t.name}</span>
          {t.kind === "matview" && <em>mat.</em>}
                  </MenuRow>
      ))}
      {group("r", "Routines", sc.routines, (r) => (
        <MenuRow key={r.name} className="tr-row leaf" onClick={() => onObject(curDb, sc.name, r.kind as DbObjectKind, r.name)} items={[{ label: "Show definition", run: () => onObject(curDb, sc.name, r.kind as DbObjectKind, r.name) }]}>
          <UiIcon name="config" size={13} />
          <span className="grow">{r.name}</span>
          <em>{r.kind.toLowerCase()}</em>
        </MenuRow>
      ))}
      {group("g", "Triggers", sc.triggers, (r) => (
        <MenuRow key={r.name} className="tr-row leaf" onClick={() => onObject(curDb, sc.name, "trigger", r.name)} items={[{ label: "Show definition", run: () => onObject(curDb, sc.name, "trigger", r.name) }]}>
          <UiIcon name="update" size={13} />
          <span className="grow">{r.name}</span>
          <em>{r.table}</em>
        </MenuRow>
      ))}
      {group("e", "Events", sc.events, (r) => (
        <MenuRow key={r.name} className="tr-row leaf" onClick={() => onObject(curDb, sc.name, "event", r.name)} items={[{ label: "Show definition", run: () => onObject(curDb, sc.name, "event", r.name) }]}>
          <UiIcon name="clock" size={13} />
          <span className="grow">{r.name}</span>
        </MenuRow>
      ))}
    </>
  );

  const empty = s && !s.tables.length && !s.routines.length && !s.triggers.length && !s.events.length;
  return (
    <>
      <div className="db-side-crumb">
        <button className="icon-btn" onClick={() => setSide("databases")} title="Back to databases">
          ‹
        </button>
        <UiIcon name="db" size={14} />
        <b className="grow" title={curDb}>
          {curDb}
        </b>
        <MenuButton
          items={[
            { label: "New table…", run: () => onNewTable(curDb, pg ? schema : ""), disabled: ctx.readonly },
            { label: "New query", run: () => onOpenQuery(curDb, pg ? schema : "", "") },
            { label: "Refresh", run: load },
            { sep: true },
            { label: "Back up…", run: () => onBackup(curDb) },
          ]}
        />
      </div>
      <div className="db-tree-head">
        {pg && tree?.schemas && (
          <select value={schema} onChange={(e) => setSchema(e.target.value)} title="Schema">
            {tree.schemas.map((x) => (
              <option key={x.name} value={x.name}>
                {x.name}
              </option>
            ))}
          </select>
        )}
        <input placeholder="Filter tables…" value={q} onChange={(e) => setQ(e.target.value)} />
      </div>
      <div className="db-tree-body">
        {(!tree || tree.loading) && <div className="tr-note">Loading…</div>}
        {tree?.error && <div className="tr-note bad">{tree.error}</div>}
        {s && body(s)}
        {empty && <div className="tr-note">This {pg ? "schema" : "database"} has no tables yet.</div>}
      </div>
    </>
  );
}

// -------------------------------------------------------------------- queries

interface QueriesProps {
  queries: DbSavedQuery[];
  dbs: DbDatabase[];
  curDb: string;
  activeQuery?: string | null;
  onNew: () => void;
  onOpenSaved: (q: DbSavedQuery) => void;
  onDeleteSaved: (q: DbSavedQuery) => void;
}

function Queries({ queries, dbs, curDb, activeQuery, onNew, onOpenSaved, onDeleteSaved }: QueriesProps) {
  const [q, setQ] = useState("");
  const [shut, setShut] = useState<Set<string>>(() => new Set());
  const list = queries.filter((x) => !q || x.name.toLowerCase().includes(q.toLowerCase()) || x.sql.toLowerCase().includes(q.toLowerCase()));
  // Group by database, the current one first, then the rest alphabetically; queries with no database last.
  const groups = useMemo(() => {
    const m = new Map<string, DbSavedQuery[]>();
    for (const x of list) m.set(x.db || "", [...(m.get(x.db || "") || []), x]);
    return [...m.entries()].sort(([a], [b]) => (a === curDb ? -1 : b === curDb ? 1 : !a ? 1 : !b ? -1 : a.localeCompare(b)));
  }, [list, curDb]);
  const known = new Set(dbs.map((d) => d.name));

  return (
    <>
      <div className="db-tree-head">
        <input placeholder="Search queries…" value={q} onChange={(e) => setQ(e.target.value)} />
        <button className="btn sm" onClick={onNew} title="New query">
          <UiIcon name="plus" size={13} />
        </button>
      </div>
      <div className="db-tree-body">
        {groups.map(([db, items]) => {
          const isOpen = !shut.has(db) || !!q;
          return (
            <div key={db || "(none)"}>
              <div
                className="tr-row grp"
                onClick={() =>
                  setShut((s) => {
                    const n = new Set(s);
                    n.has(db) ? n.delete(db) : n.add(db);
                    return n;
                  })
                }
              >
                <Chev open={isOpen} />
                <UiIcon name="db" size={13} />
                <span className="grow">{db || "No database"}</span>
                {db && !known.has(db) && <em title="This database no longer exists">gone</em>}
                <em>{items.length}</em>
              </div>
              {isOpen &&
                items.map((x) => (
                  <MenuRow key={x.id} className={`tr-row leaf ${activeQuery === x.id ? "cur" : ""}`} onClick={() => onOpenSaved(x)} title={x.sql.slice(0, 400)} items={[{ label: "Open", run: () => onOpenSaved(x) }, { sep: true }, { label: "Delete…", run: () => onDeleteSaved(x), danger: true }]}>
                    <UiIcon name="terminal" size={13} />
                    <span className="grow">{x.name}</span>
                  </MenuRow>
                ))}
            </div>
          );
        })}
        {!queries.length && (
          <div className="db-side-empty">
            <UiIcon name="terminal" size={26} stroke={1.4} />
            <p>No saved queries yet. Write one and press Save (Ctrl/⌘ + S). It is kept on this computer, for this server.</p>
            <button className="btn sm" onClick={onNew}>
              New query
            </button>
          </div>
        )}
        {queries.length > 0 && !list.length && <div className="tr-note">No match</div>}
      </div>
    </>
  );
}
