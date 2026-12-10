use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReq {
    db: String,
    #[serde(default)]
    schema: String,
    table: String,
    format: String,
    path: String,
    #[serde(default)]
    filters: Vec<Filter>,
}

/// Write a whole table (or the filtered part of it) to a local file as CSV, JSON or SQL INSERTs.
#[tauri::command]
pub async fn db_export_table(state: State<'_, AppState>, id: String, engine: String, req: ExportReq) -> Res<u64> {
    use std::io::Write;
    let (s, e) = session(&state, &id, &engine)?;
    if !matches!(req.format.as_str(), "csv" | "json" | "sql" | "xlsx") {
        return Err("Unknown export format".into());
    }
    let q = dbsql::qualified(e, &req.db, &req.schema, &req.table)?;
    let sql = format!("SELECT * FROM {q}{}", dbsql::where_clause(e, &req.filters)?);
    let file = std::fs::File::create(&req.path).map_err(|x| format!("Cannot write the file: {x}"))?;
    let mut w = std::io::BufWriter::new(file);
    let mut count = 0u64;
    let mut cols: Vec<(String, String)> = Vec::new();
    let mut first = true;
    let mut xrows: Vec<Vec<Option<String>>> = Vec::new();
    macro_rules! each_row {
        ($row:expr, $cells:expr) => {{
            let cells: Vec<Option<String>> = $cells;
            if first {
                match req.format.as_str() {
                    "csv" => writeln!(w, "{}", cols.iter().map(|c| dbsql::csv_field(&c.0)).collect::<Vec<_>>().join(",")).map_err(|x| x.to_string())?,
                    "json" => write!(w, "[").map_err(|x| x.to_string())?,
                    _ => {}
                }
                first = false;
            }
            match req.format.as_str() {
                "xlsx" => {
                    if xrows.len() >= crate::xlsx::MAX_ROWS {
                        return Err(format!("Excel sheets hold at most {} rows. Export as CSV instead, or add a filter.", crate::xlsx::MAX_ROWS));
                    }
                    xrows.push(cells);
                }
                "csv" => writeln!(w, "{}", cells.iter().map(|c| c.as_deref().map(dbsql::csv_field).unwrap_or_default()).collect::<Vec<_>>().join(",")).map_err(|x| x.to_string())?,
                "json" => {
                    let obj: serde_json::Map<String, Value> = cols.iter().zip(&cells).map(|(c, v)| (c.0.clone(), v.clone().map(Value::String).unwrap_or(Value::Null))).collect();
                    write!(w, "{}\n{}", if count == 0 { "" } else { "," }, Value::Object(obj)).map_err(|x| x.to_string())?
                }
                _ => {
                    let names = cols.iter().map(|c| dbsql::ident(e, &c.0)).collect::<Res<Vec<_>>>()?.join(", ");
                    let vals = cells.iter().map(|c| match c { Some(v) => dbsql::lit(e, v), None => Ok("NULL".to_string()) }).collect::<Res<Vec<_>>>()?.join(", ");
                    writeln!(w, "INSERT INTO {q} ({names}) VALUES ({vals});").map_err(|x| x.to_string())?
                }
            }
            count += 1;
        }};
    }
    match e {
        Engine::My => {
            let mut c = s.my.as_ref().ok_or("Not connected")?.acquire().await.map_err(dberr)?;
            raw_sql(AssertSqlSafe(format!("USE {}", dbsql::ident(e, &req.db)?))).execute(&mut *c).await.map_err(dberr)?;
            let mut stream = raw_sql(AssertSqlSafe(sql)).fetch(&mut *c);
            while let Some(row) = stream.next().await {
                let row = row.map_err(dberr)?;
                if cols.is_empty() {
                    cols = row.columns().iter().map(|c| (c.name().to_string(), c.type_info().name().to_string())).collect();
                }
                let cells = (0..cols.len()).map(|i| my_cell(row.try_get_unchecked::<Option<&[u8]>, _>(i).ok().flatten(), &cols[i].1, true)).collect();
                each_row!(row, cells);
            }
        }
        Engine::Pg => {
            let pool = s.pg_pool(&req.db).await?;
            let mut c = pool.acquire().await.map_err(dberr)?;
            let mut stream = raw_sql(AssertSqlSafe(sql)).fetch(&mut *c);
            while let Some(row) = stream.next().await {
                let row = row.map_err(dberr)?;
                if cols.is_empty() {
                    cols = row.columns().iter().map(|c| (c.name().to_string(), c.type_info().name().to_string())).collect();
                }
                let cells = (0..cols.len()).map(|i| pg_cell(row.try_get_unchecked::<Option<String>, _>(i).ok().flatten(), &cols[i].1, true)).collect();
                each_row!(row, cells);
            }
        }
    }
    if req.format == "json" {
        write!(w, "{}]\n", if first { "" } else { "\n" }).map_err(|x| x.to_string())?;
    }
    if req.format == "xlsx" {
        let names: Vec<String> = cols.iter().map(|c| c.0.clone()).collect();
        let types: Vec<String> = cols.iter().map(|c| c.1.clone()).collect();
        w.write_all(&crate::xlsx::build(&names, &types, &xrows)?).map_err(|x| x.to_string())?;
    }
    w.flush().map_err(|x| x.to_string())?;
    audit(&state, &id, "Exported a table", &format!("{}.{}", req.db, req.table), true, &format!("{count} rows as {}", req.format));
    Ok(count)
}

/// Save text produced in the UI (a query result as CSV / JSON / SQL) to a local file.
#[tauri::command]
pub async fn db_write_file(path: String, content: String) -> Res<()> {
    std::fs::write(&path, content).map_err(|x| format!("Cannot write the file: {x}"))
}

/// Save rows already in the UI (the current page or a query result) as an Excel workbook.
#[tauri::command]
pub async fn db_write_xlsx(path: String, columns: Vec<String>, types: Vec<String>, rows: Vec<Vec<Option<String>>>) -> Res<()> {
    let bytes = crate::xlsx::build(&columns, &types, &rows)?;
    std::fs::write(&path, bytes).map_err(|x| format!("Cannot write the file: {x}"))
}

#[derive(Serialize)]
pub struct CsvHead {
    rows: Vec<Vec<String>>,
    total: usize,
}

/// First rows of a CSV file, so the user can check the delimiter and the columns before importing.
#[tauri::command]
pub async fn db_csv_head(path: String, delimiter: String) -> Res<CsvHead> {
    let text = std::fs::read_to_string(&path).map_err(|x| format!("Cannot read the file: {x}"))?;
    let rows = dbsql::parse_csv(&text, delimiter.chars().next().unwrap_or(','));
    Ok(CsvHead { total: rows.len(), rows: rows.into_iter().take(8).collect() })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReq {
    db: String,
    #[serde(default)]
    schema: String,
    table: String,
    path: String,
    delimiter: String,
    has_header: bool,
    /// target column for each CSV column, in file order; an empty name skips that CSV column
    columns: Vec<String>,
    #[serde(default)]
    empty_as_null: bool,
}

/// Insert the rows of a CSV file into a table, in one transaction.
#[tauri::command]
pub async fn db_import_csv(state: State<'_, AppState>, id: String, engine: String, req: ImportReq) -> Res<u64> {
    let (s, e) = session(&state, &id, &engine)?;
    s.require_write()?;
    let text = std::fs::read_to_string(&req.path).map_err(|x| format!("Cannot read the file: {x}"))?;
    let mut rows = dbsql::parse_csv(&text, req.delimiter.chars().next().unwrap_or(','));
    if req.has_header && !rows.is_empty() {
        rows.remove(0);
    }
    let picks: Vec<(usize, &String)> = req.columns.iter().enumerate().filter(|(_, c)| !c.is_empty()).collect();
    if picks.is_empty() {
        return Err("Choose at least one column to import".into());
    }
    let q = dbsql::qualified(e, &req.db, &req.schema, &req.table)?;
    let names = picks.iter().map(|(_, c)| dbsql::ident(e, c)).collect::<Res<Vec<_>>>()?.join(", ");
    let mut sql = String::from(if e == Engine::My { "START TRANSACTION;\n" } else { "BEGIN;\n" });
    for chunk in rows.chunks(200) {
        let mut tuples = Vec::new();
        for r in chunk {
            let vals = picks
                .iter()
                .map(|(i, _)| match r.get(*i) {
                    Some(v) if !(req.empty_as_null && v.is_empty()) => dbsql::lit(e, v),
                    _ => Ok("NULL".to_string()),
                })
                .collect::<Res<Vec<_>>>()?;
            tuples.push(format!("({})", vals.join(", ")));
        }
        sql.push_str(&format!("INSERT INTO {q} ({names}) VALUES {};\n", tuples.join(", ")));
    }
    sql.push_str("COMMIT;");
    let total = rows.len() as u64;
    let r = s.exec(&req.db, &req.schema, sql, 1, None).await;
    audit(&state, &id, "Imported CSV", &format!("{}.{}", req.db, req.table), r.is_ok(), &format!("{total} rows"));
    r?;
    Ok(total)
}
