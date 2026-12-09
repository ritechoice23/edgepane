//! Saved SQL queries, kept on this computer in the EdgePane data folder:
//! `<data>/queries/<server>/<engine>.json`. They are the user's own notes, so they never go to the server.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::{AppState, Res};
use crate::store;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct SavedQuery {
    pub id: String,
    pub name: String,
    /// Database the query is meant for ("" for none).
    #[serde(default)]
    pub db: String,
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub folder: String,
    pub sql: String,
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub updated: i64,
}

fn read(path: &Path) -> Vec<SavedQuery> {
    fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write(path: &Path, list: &[SavedQuery]) -> Res<()> {
    let body = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    // Write beside, then rename, so a crash never leaves half a file.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body).map_err(|e| format!("Could not save the query: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("Could not save the query: {e}"))
}

/// Insert or replace by id; returns the stored query.
fn upsert(list: &mut Vec<SavedQuery>, mut q: SavedQuery, now: i64) -> Res<SavedQuery> {
    q.name = q.name.trim().to_string();
    if q.name.is_empty() {
        return Err("Give the query a name".into());
    }
    if q.name.chars().count() > 120 || q.folder.chars().count() > 120 {
        return Err("The name is too long".into());
    }
    if q.sql.len() > 2_000_000 {
        return Err("The query is too large to save".into());
    }
    q.folder = q.folder.trim().to_string();
    q.updated = now;
    match list.iter_mut().find(|x| !q.id.is_empty() && x.id == q.id) {
        Some(old) => {
            q.created = old.created;
            *old = q.clone();
        }
        None => {
            q.created = now;
            q.id = format!("{:x}{:x}", now, store::fnv(format!("{}{}{}", q.name, q.sql, list.len()).as_bytes()) & 0xffff_ffff);
            list.push(q.clone());
        }
    }
    Ok(q)
}

fn file(state: &AppState, id: &str, engine: &str) -> Res<std::path::PathBuf> {
    if engine != "mysql" && engine != "postgres" {
        return Err("Unknown engine".into());
    }
    let m = state.meta_of(id).ok_or("Not connected to this server")?;
    Ok(state.store.dir("queries", &m.key).join(format!("{engine}.json")))
}

#[tauri::command]
pub async fn db_queries_list(state: State<'_, AppState>, id: String, engine: String) -> Res<Vec<SavedQuery>> {
    let mut l = read(&file(&state, &id, &engine)?);
    l.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(l)
}

#[tauri::command]
pub async fn db_query_save(state: State<'_, AppState>, id: String, engine: String, query: SavedQuery) -> Res<SavedQuery> {
    let p = file(&state, &id, &engine)?;
    let mut l = read(&p);
    let q = upsert(&mut l, query, store::now())?;
    write(&p, &l)?;
    Ok(q)
}

#[tauri::command]
pub async fn db_query_delete(state: State<'_, AppState>, id: String, engine: String, query_id: String) -> Res<()> {
    let p = file(&state, &id, &engine)?;
    let mut l = read(&p);
    l.retain(|q| q.id != query_id);
    write(&p, &l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(name: &str) -> SavedQuery {
        SavedQuery { name: name.into(), sql: "SELECT 1".into(), ..Default::default() }
    }

    #[test]
    fn upsert_creates_then_updates() {
        let mut l = vec![];
        let a = upsert(&mut l, q("  Users  "), 100).unwrap();
        assert_eq!(a.name, "Users");
        assert!(!a.id.is_empty());
        let b = upsert(&mut l, SavedQuery { id: a.id.clone(), sql: "SELECT 2".into(), ..q("Users 2") }, 200).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!((b.created, b.updated, l[0].sql.as_str()), (100, 200, "SELECT 2"));
        let c = upsert(&mut l, q("Other"), 100).unwrap();
        assert_ne!(a.id, c.id);
        assert!(upsert(&mut l, q("   "), 1).is_err());
    }

    #[test]
    fn file_roundtrip() {
        let dir = std::env::temp_dir().join(format!("edgepane-q-{}", store::now()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("mysql.json");
        assert!(read(&p).is_empty());
        let mut l = vec![];
        upsert(&mut l, q("A"), 1).unwrap();
        write(&p, &l).unwrap();
        assert_eq!(read(&p), l);
        let _ = fs::remove_dir_all(dir);
    }
}
