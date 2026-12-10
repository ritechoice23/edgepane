use super::*;

// -------------------------------------------------------------- browsing

#[tauri::command]
pub async fn db_databases(state: State<'_, AppState>, id: String, engine: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    Ok(match e {
        Engine::My => {
            let rows = s
                .rows("", "SELECT s.schema_name, s.default_character_set_name, s.default_collation_name, \
                    (SELECT COUNT(*) FROM information_schema.tables t WHERE t.table_schema = s.schema_name), \
                    COALESCE((SELECT SUM(t.data_length + t.index_length) FROM information_schema.tables t WHERE t.table_schema = s.schema_name), 0) \
                    FROM information_schema.schemata s ORDER BY s.schema_name".into())
                .await?;
            Value::Array(rows.iter().map(|r| json!({ "name": t(&r[0]), "charset": t(&r[1]), "collation": t(&r[2]), "tables": n(&r[3]), "size": n(&r[4]) })).collect())
        }
        Engine::Pg => {
            let rows = s
                .rows("", "SELECT datname, pg_encoding_to_char(encoding), datcollate, pg_get_userbyid(datdba), \
                    CASE WHEN has_database_privilege(datname, 'CONNECT') THEN pg_database_size(datname) ELSE 0 END, has_database_privilege(datname, 'CONNECT') \
                    FROM pg_database WHERE NOT datistemplate ORDER BY datname".into())
                .await?;
            Value::Array(rows.iter().map(|r| json!({ "name": t(&r[0]), "charset": t(&r[1]), "collation": t(&r[2]), "owner": t(&r[3]), "size": n(&r[4]), "tables": Value::Null, "connectable": flag(&r[5]) })).collect())
        }
    })
}

/// Tables, views, routines, triggers (and events) of one database. Postgres groups them by schema.
#[tauri::command]
pub async fn db_tree(state: State<'_, AppState>, id: String, engine: String, db: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    match e {
        Engine::My => {
            let d = dbsql::lit(e, &db)?;
            let tables = s.rows(&db, format!("SELECT table_name, table_type, engine, table_rows, COALESCE(data_length + index_length, 0), table_comment FROM information_schema.tables WHERE table_schema = {d} ORDER BY table_name")).await?;
            let routines = s.rows(&db, format!("SELECT routine_name, routine_type FROM information_schema.routines WHERE routine_schema = {d} ORDER BY routine_name")).await.unwrap_or_default();
            let triggers = s.rows(&db, format!("SELECT trigger_name, event_object_table FROM information_schema.triggers WHERE trigger_schema = {d} ORDER BY trigger_name")).await.unwrap_or_default();
            let events = s.rows(&db, format!("SELECT event_name FROM information_schema.events WHERE event_schema = {d} ORDER BY event_name")).await.unwrap_or_default();
            Ok(json!({ "schemas": [{
                "name": db,
                "tables": tables.iter().map(|r| json!({ "name": t(&r[0]), "kind": if t(&r[1]).contains("VIEW") { "view" } else { "table" }, "engine": t(&r[2]), "rows": n(&r[3]), "size": n(&r[4]), "comment": t(&r[5]) })).collect::<Vec<_>>(),
                "routines": routines.iter().map(|r| json!({ "name": t(&r[0]), "kind": t(&r[1]) })).collect::<Vec<_>>(),
                "triggers": triggers.iter().map(|r| json!({ "name": t(&r[0]), "table": t(&r[1]) })).collect::<Vec<_>>(),
                "events": events.iter().map(|r| json!({ "name": t(&r[0]) })).collect::<Vec<_>>(),
            }] }))
        }
        Engine::Pg => {
            const NOT_SYS: &str = "n.nspname NOT LIKE 'pg\\_%' AND n.nspname <> 'information_schema'";
            let schemas = s.rows(&db, "SELECT nspname FROM pg_namespace n WHERE nspname NOT LIKE 'pg\\_%' AND nspname <> 'information_schema' ORDER BY nspname".into()).await?;
            let tables = s.rows(&db, format!("SELECT n.nspname, c.relname, c.relkind, c.reltuples::bigint, pg_total_relation_size(c.oid), COALESCE(obj_description(c.oid), '') FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r','v','m','p','f') AND {NOT_SYS} ORDER BY n.nspname, c.relname")).await?;
            let routines = s.rows(&db, format!("SELECT n.nspname, p.proname, CASE p.prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE p.prokind IN ('f','p') AND {NOT_SYS} ORDER BY n.nspname, p.proname")).await.unwrap_or_default();
            let triggers = s.rows(&db, format!("SELECT n.nspname, tg.tgname, c.relname FROM pg_trigger tg JOIN pg_class c ON c.oid = tg.tgrelid JOIN pg_namespace n ON n.oid = c.relnamespace WHERE NOT tg.tgisinternal AND {NOT_SYS} ORDER BY n.nspname, tg.tgname")).await.unwrap_or_default();
            let out: Vec<Value> = schemas
                .iter()
                .map(|sr| {
                    let name = t(&sr[0]);
                    let kind = |k: &str| match k {
                        "v" => "view",
                        "m" => "matview",
                        "f" => "foreign",
                        _ => "table",
                    };
                    json!({
                        "name": name,
                        "tables": tables.iter().filter(|r| t(&r[0]) == name).map(|r| json!({ "name": t(&r[1]), "kind": kind(&t(&r[2])), "rows": n(&r[3]).max(0), "size": n(&r[4]), "comment": t(&r[5]) })).collect::<Vec<_>>(),
                        "routines": routines.iter().filter(|r| t(&r[0]) == name).map(|r| json!({ "name": t(&r[1]), "kind": t(&r[2]) })).collect::<Vec<_>>(),
                        "triggers": triggers.iter().filter(|r| t(&r[0]) == name).map(|r| json!({ "name": t(&r[1]), "table": t(&r[2]) })).collect::<Vec<_>>(),
                        "events": [],
                    })
                })
                .collect();
            Ok(json!({ "schemas": out }))
        }
    }
}

#[tauri::command]
pub async fn db_describe(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String) -> Res<Value> {
    let (s, e) = session(&state, &id, &engine)?;
    match e {
        Engine::My => {
            let (d, tb) = (dbsql::lit(e, &db)?, dbsql::lit(e, &table)?);
            let cols = s.rows(&db, format!("SELECT column_name, column_type, is_nullable, column_default, column_key, extra, column_comment FROM information_schema.columns WHERE table_schema = {d} AND table_name = {tb} ORDER BY ordinal_position")).await?;
            let idx = s.rows(&db, format!("SELECT index_name, non_unique, GROUP_CONCAT(column_name ORDER BY seq_in_index SEPARATOR '|||'), index_type FROM information_schema.statistics WHERE table_schema = {d} AND table_name = {tb} GROUP BY index_name, non_unique, index_type ORDER BY index_name = 'PRIMARY' DESC, index_name")).await?;
            let fks = s.rows(&db, format!("SELECT k.constraint_name, GROUP_CONCAT(k.column_name ORDER BY k.ordinal_position SEPARATOR '|||'), k.referenced_table_schema, k.referenced_table_name, GROUP_CONCAT(k.referenced_column_name ORDER BY k.ordinal_position SEPARATOR '|||'), r.update_rule, r.delete_rule FROM information_schema.key_column_usage k JOIN information_schema.referential_constraints r ON r.constraint_schema = k.constraint_schema AND r.constraint_name = k.constraint_name AND r.table_name = k.table_name WHERE k.table_schema = {d} AND k.table_name = {tb} AND k.referenced_table_name IS NOT NULL GROUP BY k.constraint_name, k.referenced_table_schema, k.referenced_table_name, r.update_rule, r.delete_rule ORDER BY k.constraint_name")).await.unwrap_or_default();
            let ddl = s.rows(&db, format!("SHOW CREATE TABLE {}", dbsql::qualified(e, &db, "", &table)?)).await.ok().and_then(|r| r.into_iter().next()).and_then(|r| r.get(1).cloned().flatten()).unwrap_or_default();
            let split = |v: &Option<String>| t(v).split("|||").map(str::to_string).collect::<Vec<_>>();
            Ok(json!({
                "columns": cols.iter().map(|r| json!({ "name": t(&r[0]), "type": t(&r[1]), "nullable": t(&r[2]) == "YES", "default": r[3], "key": t(&r[4]), "extra": t(&r[5]), "comment": t(&r[6]) })).collect::<Vec<_>>(),
                "indexes": idx.iter().map(|r| json!({ "name": t(&r[0]), "unique": t(&r[1]) == "0", "primary": t(&r[0]) == "PRIMARY", "columns": split(&r[2]), "type": t(&r[3]) })).collect::<Vec<_>>(),
                "fks": fks.iter().map(|r| json!({ "name": t(&r[0]), "columns": split(&r[1]), "definition": format!("({}) → {}.{} ({})  on update {}, on delete {}", split(&r[1]).join(", "), t(&r[2]), t(&r[3]), split(&r[4]).join(", "), t(&r[5]).to_lowercase(), t(&r[6]).to_lowercase()) })).collect::<Vec<_>>(),
                "ddl": ddl,
            }))
        }
        Engine::Pg => {
            let schema = if schema.is_empty() { "public".to_string() } else { schema };
            let reg = dbsql::lit(e, &dbsql::qualified(e, &db, &schema, &table)?)?;
            let cols = s.rows(&db, format!("SELECT a.attname, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull, pg_get_expr(d.adbin, d.adrelid), \
                CASE WHEN EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY(i.indkey)) THEN 'PRI' ELSE '' END, \
                CASE WHEN a.attidentity <> '' THEN 'identity' WHEN a.attgenerated <> '' THEN 'generated' ELSE '' END, COALESCE(col_description(a.attrelid, a.attnum), '') \
                FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                WHERE a.attrelid = to_regclass({reg}) AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum")).await?;
            let idx = s.rows(&db, format!("SELECT i.relname, ix.indisunique, ix.indisprimary, am.amname, pg_get_indexdef(ix.indexrelid), \
                (SELECT string_agg(a.attname, '|||' ORDER BY k.ord) FROM unnest(ix.indkey) WITH ORDINALITY AS k(attnum, ord) JOIN pg_attribute a ON a.attrelid = ix.indrelid AND a.attnum = k.attnum) \
                FROM pg_index ix JOIN pg_class i ON i.oid = ix.indexrelid JOIN pg_am am ON am.oid = i.relam WHERE ix.indrelid = to_regclass({reg}) ORDER BY ix.indisprimary DESC, i.relname")).await?;
            let cons = s.rows(&db, format!("SELECT conname, contype, pg_get_constraintdef(oid) FROM pg_constraint WHERE conrelid = to_regclass({reg}) ORDER BY contype, conname")).await.unwrap_or_default();
            let kind = s.rows(&db, format!("SELECT c.relkind, COALESCE(pg_get_viewdef(c.oid, true), '') FROM pg_class c WHERE c.oid = to_regclass({reg})")).await.unwrap_or_default();
            let qn = dbsql::qualified(e, &db, &schema, &table)?;
            let ddl = if let Some(k) = kind.first().filter(|k| matches!(t(&k[0]).as_str(), "v" | "m")) {
                format!("CREATE {}VIEW {qn} AS\n{}", if t(&k[0]) == "m" { "MATERIALIZED " } else { "" }, t(&k[1]))
            } else {
                let mut lines: Vec<String> = cols
                    .iter()
                    .map(|r| {
                        let mut l = format!("  {} {}", dbsql::ident(e, &t(&r[0])).unwrap_or_default(), t(&r[1]));
                        if !flag(&r[2]) {
                            l.push_str(" NOT NULL");
                        }
                        if let Some(d) = &r[3] {
                            l.push_str(&format!(" DEFAULT {d}"));
                        }
                        l
                    })
                    .collect();
                for c in &cons {
                    lines.push(format!("  CONSTRAINT {} {}", dbsql::ident(e, &t(&c[0])).unwrap_or_default(), t(&c[2])));
                }
                let mut ddl = format!("CREATE TABLE {qn} (\n{}\n);", lines.join(",\n"));
                for r in idx.iter().filter(|r| !flag(&r[2])) {
                    ddl.push_str(&format!("\n{};", t(&r[4])));
                }
                ddl
            };
            let split = |v: &Option<String>| t(v).split("|||").filter(|x| !x.is_empty()).map(str::to_string).collect::<Vec<_>>();
            Ok(json!({
                "columns": cols.iter().map(|r| json!({ "name": t(&r[0]), "type": t(&r[1]), "nullable": flag(&r[2]), "default": r[3], "key": t(&r[4]), "extra": t(&r[5]), "comment": t(&r[6]) })).collect::<Vec<_>>(),
                "indexes": idx.iter().map(|r| json!({ "name": t(&r[0]), "unique": flag(&r[1]), "primary": flag(&r[2]), "type": t(&r[3]), "definition": t(&r[4]), "columns": split(&r[5]) })).collect::<Vec<_>>(),
                "fks": cons.iter().filter(|c| t(&c[1]) == "f").map(|c| json!({ "name": t(&c[0]), "columns": [], "definition": t(&c[2]) })).collect::<Vec<_>>(),
                "constraints": cons.iter().filter(|c| matches!(t(&c[1]).as_str(), "c" | "u")).map(|c| json!({ "name": t(&c[0]), "definition": t(&c[2]) })).collect::<Vec<_>>(),
                "ddl": ddl,
            }))
        }
    }
}

/// DDL text of a view, routine or trigger (for the structure tab of non-table objects).
#[tauri::command]
pub async fn db_object_source(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, kind: String, name: String) -> Res<String> {
    let (s, e) = session(&state, &id, &engine)?;
    match (e, kind.as_str()) {
        (Engine::My, "PROCEDURE" | "FUNCTION") => {
            let sql = format!("SHOW CREATE {kind} {}", dbsql::qualified(e, &db, "", &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.get(2).cloned().flatten()).unwrap_or_default())
        }
        (Engine::My, "trigger") => {
            let sql = format!("SHOW CREATE TRIGGER {}", dbsql::qualified(e, &db, "", &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.get(2).cloned().flatten()).unwrap_or_default())
        }
        (Engine::My, "event") => {
            let sql = format!("SHOW CREATE EVENT {}", dbsql::qualified(e, &db, "", &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.get(3).cloned().flatten()).unwrap_or_default())
        }
        (Engine::Pg, "PROCEDURE" | "FUNCTION") => {
            let sql = format!("SELECT pg_get_functiondef(p.oid) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE n.nspname = {} AND p.proname = {} LIMIT 1", dbsql::lit(e, if schema.is_empty() { "public" } else { &schema })?, dbsql::lit(e, &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.into_iter().next().flatten()).unwrap_or_default())
        }
        (Engine::Pg, "trigger") => {
            let sql = format!("SELECT pg_get_triggerdef(tg.oid) FROM pg_trigger tg JOIN pg_class c ON c.oid = tg.tgrelid JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = {} AND tg.tgname = {} LIMIT 1", dbsql::lit(e, if schema.is_empty() { "public" } else { &schema })?, dbsql::lit(e, &name)?);
            Ok(s.rows(&db, sql).await?.into_iter().next().and_then(|r| r.into_iter().next().flatten()).unwrap_or_default())
        }
        _ => Err("No source is available for that object".into()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowsReq {
    db: String,
    #[serde(default)]
    schema: String,
    table: String,
    #[serde(default)]
    filters: Vec<Filter>,
    sort_col: Option<String>,
    #[serde(default)]
    sort_desc: bool,
    #[serde(default)]
    offset: u64,
    limit: u64,
}

#[tauri::command]
pub async fn db_rows(state: State<'_, AppState>, id: String, engine: String, req: RowsReq) -> Res<QOut> {
    let (s, e) = session(&state, &id, &engine)?;
    let sql = dbsql::rows_sql(e, &req.db, &req.schema, &req.table, &req.filters, req.sort_col.as_deref().filter(|c| !c.is_empty()).map(|c| (c, req.sort_desc)), req.offset, req.limit.clamp(1, 10_000))?;
    let started = Instant::now();
    let sets = s.exec(&req.db, &req.schema, sql, 10_000, None).await?;
    Ok(QOut { sets, ms: started.elapsed().as_millis() as u64 })
}

#[tauri::command]
pub async fn db_count(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String, filters: Vec<Filter>) -> Res<i64> {
    let (s, e) = session(&state, &id, &engine)?;
    let sql = format!("SELECT COUNT(*) FROM {}{}", dbsql::qualified(e, &db, &schema, &table)?, dbsql::where_clause(e, &filters)?);
    Ok(s.rows(&db, sql).await?.first().map(|r| n(&r[0])).unwrap_or(0))
}

// ----------------------------------------------------------------- query

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryReq {
    #[serde(default)]
    db: String,
    #[serde(default)]
    schema: String,
    sql: String,
    #[serde(default)]
    tab: String,
    #[serde(default)]
    limit: usize,
    #[serde(default)]
    confirmed: bool,
}

/// Run SQL typed by the user. Writes are refused in read-only mode, and risky statements need `confirmed`.
#[tauri::command]
pub async fn db_query(state: State<'_, AppState>, id: String, engine: String, req: QueryReq) -> Res<QOut> {
    let (s, e) = session(&state, &id, &engine)?;
    let v = dbsql::classify(&req.sql, e);
    if !v.read_only {
        s.require_write()?;
        if let (Some(why), false) = (&v.danger, req.confirmed) {
            return Err(format!("CONFIRM|This statement {why}."));
        }
    }
    if e == Engine::Pg && !v.read_only {
        let low = req.sql.to_lowercase();
        if low.contains("drop") && low.contains("database") {
            s.release_pools().await;
        }
    }
    let started = Instant::now();
    let tab = (!req.tab.is_empty()).then_some(req.tab.as_str());
    let r = s.exec(&req.db, &req.schema, req.sql.clone(), if req.limit == 0 { 1000 } else { req.limit.min(100_000) }, tab).await;
    if !v.read_only {
        let target = if req.db.is_empty() { s.user.clone() } else { req.db.clone() };
        audit(&state, &id, &format!("Ran SQL: {}", v.verbs.join(", ").to_uppercase()), &target, r.is_ok(), &r.as_ref().err().map(|x| x.chars().take(160).collect::<String>()).unwrap_or_default());
    }
    Ok(QOut { sets: r?, ms: started.elapsed().as_millis() as u64 })
}

#[tauri::command]
pub async fn db_cancel(state: State<'_, AppState>, id: String, engine: String, tab: String) -> Res<()> {
    let (s, _) = session(&state, &id, &engine)?;
    s.cancel(&tab).await
}

/// The statements for a structure or user action, for the UI to show before they run.
#[tauri::command]
pub async fn db_build(engine: String, kind: String, args: Value) -> Res<Vec<String>> {
    dbsql::build(Engine::parse(&engine)?, &kind, &args)
}

// ----------------------------------------------------------- row editing

#[derive(Deserialize)]
pub struct KeyVal {
    col: String,
    cell: Cell,
}

fn key_where(e: Engine, key: &[KeyVal]) -> Res<String> {
    if key.is_empty() {
        return Err("This table has no primary key, so its rows cannot be edited safely".into());
    }
    let mut parts = Vec::new();
    for k in key {
        let c = dbsql::ident(e, &k.col)?;
        parts.push(match &k.cell {
            Cell::Null => format!("{c} IS NULL"),
            other => format!("{c} = {}", dbsql::cell_sql(e, other)?),
        });
    }
    Ok(parts.join(" AND "))
}

fn key_names(key: &[KeyVal]) -> String {
    key.iter().map(|k| k.col.as_str()).collect::<Vec<_>>().join(", ")
}

#[tauri::command]
pub async fn db_row_update(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String, key: Vec<KeyVal>, changes: Vec<KeyVal>) -> Res<u64> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    if changes.is_empty() {
        return Ok(0);
    }
    let sets = changes.iter().map(|c| Ok(format!("{} = {}", dbsql::ident(e, &c.col)?, dbsql::cell_sql(e, &c.cell)?))).collect::<Res<Vec<_>>>()?.join(", ");
    let sql = format!("UPDATE {} SET {} WHERE {}{}", dbsql::qualified(e, &db, &schema, &table)?, sets, key_where(e, &key)?, if e == Engine::My { " LIMIT 1" } else { "" });
    let r = s.exec(&db, &schema, sql, 1, None).await;
    audit(&state, &id, "Edited a row", &format!("{db}.{table}"), r.is_ok(), &format!("columns: {}; key: {}", changes.iter().map(|c| c.col.as_str()).collect::<Vec<_>>().join(", "), key_names(&key)));
    Ok(r?.first().map(|x| x.affected).unwrap_or(0))
}

#[tauri::command]
pub async fn db_row_insert(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String, values: Vec<KeyVal>) -> Res<u64> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    let q = dbsql::qualified(e, &db, &schema, &table)?;
    let sql = if values.is_empty() {
        if e == Engine::My { format!("INSERT INTO {q} () VALUES ()") } else { format!("INSERT INTO {q} DEFAULT VALUES") }
    } else {
        let cols = values.iter().map(|v| dbsql::ident(e, &v.col)).collect::<Res<Vec<_>>>()?.join(", ");
        let vals = values.iter().map(|v| dbsql::cell_sql(e, &v.cell)).collect::<Res<Vec<_>>>()?.join(", ");
        format!("INSERT INTO {q} ({cols}) VALUES ({vals})")
    };
    let r = s.exec(&db, &schema, sql, 1, None).await;
    audit(&state, &id, "Added a row", &format!("{db}.{table}"), r.is_ok(), "");
    Ok(r?.first().map(|x| x.affected).unwrap_or(0))
}

#[tauri::command]
pub async fn db_row_delete(state: State<'_, AppState>, id: String, engine: String, db: String, schema: String, table: String, keys: Vec<Vec<KeyVal>>) -> Res<u64> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    if keys.is_empty() {
        return Ok(0);
    }
    let q = dbsql::qualified(e, &db, &schema, &table)?;
    let mut sql = String::from(if e == Engine::My { "START TRANSACTION;\n" } else { "BEGIN;\n" });
    for k in &keys {
        sql.push_str(&format!("DELETE FROM {q} WHERE {}{};\n", key_where(e, k)?, if e == Engine::My { " LIMIT 1" } else { "" }));
    }
    sql.push_str("COMMIT;");
    let r = s.exec(&db, &schema, sql, 1, None).await;
    audit(&state, &id, "Deleted rows", &format!("{db}.{table}"), r.is_ok(), &format!("{} row(s) by {}", keys.len(), keys.first().map(|k| key_names(k)).unwrap_or_default()));
    let sets = r?;
    Ok(sets.iter().map(|x| x.affected).sum())
}
