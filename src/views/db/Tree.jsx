import { useCallback, useEffect, useState } from "react";
import { api } from "../../api.js";
import { fmtBytes, fmtNum } from "../../lib/dbutil.js";
import { UiIcon } from "../../components/Icons.jsx";
import { MenuButton, errMsg } from "./ui.jsx";

const Chev = ({ open }) => <span className={`tr-chev ${open ? "open" : ""}`}>›</span>;

/** Databases → (schemas) → tables, views, routines, triggers, events. Trees load when a database is opened. */
export default function Tree({ ctx, dbs, rev, active, onOpenTable, onOpenQuery, onNewTable, onDropDb, onObject, onTableAction, onBackup, onRestore }) {
  const { id, engine } = ctx;
  const [open, setOpen] = useState(() => new Set());
  const [trees, setTrees] = useState({});
  const [q, setQ] = useState("");

  const load = useCallback(
    async (db) => {
      setTrees((t) => ({ ...t, [db]: { ...(t[db] || {}), loading: true } }));
      try {
        const r = await api.dbTree(id, engine, db);
        setTrees((t) => ({ ...t, [db]: r }));
      } catch (e) {
        setTrees((t) => ({ ...t, [db]: { error: errMsg(e) } }));
      }
    },
    [id, engine]
  );

  // Reload what is open when something changed (a table was dropped, a database created…).
  useEffect(() => {
    for (const db of Object.keys(trees)) if (open.has("d:" + db)) load(db);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rev]);

  const toggle = (key, db) =>
    setOpen((s) => {
      const n = new Set(s);
      if (n.has(key)) n.delete(key);
      else {
        n.add(key);
        if (db && !trees[db]) load(db);
      }
      return n;
    });

  const hit = (name) => !q || name.toLowerCase().includes(q.toLowerCase());
  const pg = engine === "postgres";

  const group = (key, label, items, render) => {
    const shown = items.filter((i) => hit(i.name));
    if (!items.length) return null;
    if (q && !shown.length) return null;
    const isOpen = open.has(key) || !!q;
    return (
      <div key={key}>
        <div className="tr-row grp" onClick={() => toggle(key)}>
          <Chev open={isOpen} />
          <span>{label}</span>
          <em>{shown.length}</em>
        </div>
        {isOpen && shown.map(render)}
      </div>
    );
  };

  const schemaBody = (db, s) => (
    <>
      {group(
        `${db}/${s.name}/t`,
        "Tables",
        s.tables.filter((t) => t.kind === "table" || t.kind === "foreign"),
        (t) => (
          <div key={t.name} className="tr-row leaf" onDoubleClick={() => onOpenTable(db, s.name, t.name, t.kind)} onClick={() => onOpenTable(db, s.name, t.name, t.kind)} title={`${fmtNum(t.rows)} rows · ${fmtBytes(t.size)}${t.comment ? "\n" + t.comment : ""}`}>
            <UiIcon name="doc" size={13} />
            <span className="grow">{t.name}</span>
            <em>{fmtNum(t.rows)}</em>
            <MenuButton
              items={[
                { label: "Open data", run: () => onOpenTable(db, s.name, t.name, t.kind) },
                { label: "Open structure", run: () => onOpenTable(db, s.name, t.name, t.kind, "structure") },
                { label: "New query on this table", run: () => onOpenQuery(db, s.name, `SELECT * FROM ${qn(engine, db, s.name, t.name)} LIMIT 100;`) },
                { sep: true },
                { label: "Rename…", run: () => onTableAction("rename", db, s.name, t.name), disabled: ctx.readonly },
                { label: "Truncate…", run: () => onTableAction("truncate", db, s.name, t.name), danger: true, disabled: ctx.readonly },
                { label: "Drop…", run: () => onTableAction("drop", db, s.name, t.name), danger: true, disabled: ctx.readonly },
              ]}
            />
          </div>
        )
      )}
      {group(
        `${db}/${s.name}/v`,
        "Views",
        s.tables.filter((t) => t.kind === "view" || t.kind === "matview"),
        (t) => (
          <div key={t.name} className="tr-row leaf" onClick={() => onOpenTable(db, s.name, t.name, t.kind)}>
            <UiIcon name="search" size={13} />
            <span className="grow">{t.name}</span>
            {t.kind === "matview" && <em>mat.</em>}
            <MenuButton
              items={[
                { label: "Open data", run: () => onOpenTable(db, s.name, t.name, t.kind) },
                { label: "Show definition", run: () => onOpenTable(db, s.name, t.name, t.kind, "structure") },
                { label: "Drop…", run: () => onTableAction("dropview", db, s.name, t.name), danger: true, disabled: ctx.readonly },
              ]}
            />
          </div>
        )
      )}
      {group(`${db}/${s.name}/r`, "Routines", s.routines, (r) => (
        <div key={r.name} className="tr-row leaf" onClick={() => onObject(db, s.name, r.kind, r.name)}>
          <UiIcon name="config" size={13} />
          <span className="grow">{r.name}</span>
          <em>{r.kind.toLowerCase()}</em>
        </div>
      ))}
      {group(`${db}/${s.name}/g`, "Triggers", s.triggers, (r) => (
        <div key={r.name} className="tr-row leaf" onClick={() => onObject(db, s.name, "trigger", r.name)}>
          <UiIcon name="update" size={13} />
          <span className="grow">{r.name}</span>
          <em>{r.table}</em>
        </div>
      ))}
      {group(`${db}/${s.name}/e`, "Events", s.events, (r) => (
        <div key={r.name} className="tr-row leaf" onClick={() => onObject(db, s.name, "event", r.name)}>
          <UiIcon name="clock" size={13} />
          <span className="grow">{r.name}</span>
        </div>
      ))}
    </>
  );

  return (
    <div className="db-tree">
      <div className="db-tree-head">
        <input placeholder="Filter tables…" value={q} onChange={(e) => setQ(e.target.value)} />
      </div>
      <div className="db-tree-body">
        {dbs.map((d) => {
          const key = "d:" + d.name;
          const isOpen = open.has(key);
          const t = trees[d.name];
          const blocked = d.connectable === false;
          return (
            <div key={d.name}>
              <div className={`tr-row db ${blocked ? "off" : ""}`} onClick={() => !blocked && toggle(key, d.name)} title={blocked ? "You cannot connect to this database" : `${d.charset || ""} ${d.collation || ""}`}>
                <Chev open={isOpen} />
                <UiIcon name="db" size={14} />
                <span className="grow">{d.name}</span>
                {d.size > 0 && <em>{fmtBytes(d.size)}</em>}
                {!blocked && (
                  <MenuButton
                    items={[
                      { label: "New query", run: () => onOpenQuery(d.name, "", "") },
                      { label: "New table…", run: () => onNewTable(d.name, pg ? "public" : ""), disabled: ctx.readonly },
                      { label: "Refresh", run: () => load(d.name) },
                      { sep: true },
                      { label: "Back up…", run: () => onBackup(d.name) },
                      { label: "Restore into…", run: () => onRestore(d.name), disabled: ctx.readonly },
                      { sep: true },
                      { label: "Drop database…", run: () => onDropDb(d.name), danger: true, disabled: ctx.readonly },
                    ]}
                  />
                )}
              </div>
              {isOpen && (
                <div className="tr-kids">
                  {(!t || t.loading) && !t?.schemas && <div className="tr-note">Loading…</div>}
                  {t?.error && <div className="tr-note bad">{t.error}</div>}
                  {t?.schemas &&
                    (pg
                      ? t.schemas.map((s) => {
                          const sk = `${d.name}/${s.name}`;
                          const so = open.has(sk) || (!!q && s.tables.some((x) => hit(x.name)));
                          return (
                            <div key={s.name}>
                              <div className="tr-row sch" onClick={() => toggle(sk)}>
                                <Chev open={so} />
                                <UiIcon name="folder" size={13} />
                                <span className="grow">{s.name}</span>
                                <em>{s.tables.length}</em>
                              </div>
                              {so && <div className="tr-kids">{schemaBody(d.name, s)}</div>}
                            </div>
                          );
                        })
                      : schemaBody(d.name, t.schemas[0]))}
                </div>
              )}
            </div>
          );
        })}
        {!dbs.length && <div className="tr-note">No databases</div>}
      </div>
    </div>
  );
}

const quote = (e, n) => (e === "postgres" ? `"${n.replace(/"/g, '""')}"` : `\`${n.replace(/`/g, "``")}\``);
const qn = (e, db, schema, table) => (e === "postgres" ? `${quote(e, schema || "public")}.${quote(e, table)}` : `${quote(e, db)}.${quote(e, table)}`);
