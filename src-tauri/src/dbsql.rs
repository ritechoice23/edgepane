//! Pure SQL helpers for the database explorer: identifier and literal quoting, statement scanning and
//! classification (read-only / destructive), and builders for the structure and user-management statements the
//! UI generates. Nothing here touches the network, so all of it is unit-tested.

use serde::Deserialize;
use serde_json::Value;

pub type Res<T> = Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Engine {
    My,
    Pg,
}

impl Engine {
    pub fn parse(s: &str) -> Res<Engine> {
        match s {
            "mysql" | "mariadb" => Ok(Engine::My),
            "postgres" | "postgresql" => Ok(Engine::Pg),
            _ => Err(format!("Unknown database engine '{s}'")),
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Engine::My => "mysql",
            Engine::Pg => "postgres",
        }
    }
}

// ------------------------------------------------------------------ quoting

/// Quote an identifier (database, schema, table, column, role).
pub fn ident(e: Engine, name: &str) -> Res<String> {
    if name.is_empty() {
        return Err("A name is empty".into());
    }
    if name.contains('\0') {
        return Err("A name contains an invalid character".into());
    }
    Ok(match e {
        Engine::My => format!("`{}`", name.replace('`', "``")),
        Engine::Pg => format!("\"{}\"", name.replace('"', "\"\"")),
    })
}

/// Quote a text value. Hex or byte tricks are not needed: MySQL's backslash escapes are doubled here (and the
/// session turns `NO_BACKSLASH_ESCAPES` off), and Postgres uses standard-conforming strings, where only the
/// quote itself needs doubling.
pub fn lit(e: Engine, s: &str) -> Res<String> {
    if s.contains('\0') {
        return Err("A value contains a NUL character, which cannot be sent as text".into());
    }
    Ok(match e {
        Engine::My => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "''")),
        Engine::Pg => format!("'{}'", s.replace('\'', "''")),
    })
}

/// `db`.`table` for MySQL; "schema"."table" for Postgres (the database is the connection there).
pub fn qualified(e: Engine, db: &str, schema: &str, table: &str) -> Res<String> {
    Ok(match e {
        Engine::My => format!("{}.{}", ident(e, db)?, ident(e, table)?),
        Engine::Pg => format!("{}.{}", ident(e, if schema.is_empty() { "public" } else { schema })?, ident(e, table)?),
    })
}

/// A value for an INSERT / UPDATE.
#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Cell {
    Value { value: String },
    Null,
    Default,
}

pub fn cell_sql(e: Engine, c: &Cell) -> Res<String> {
    match c {
        Cell::Value { value } => lit(e, value),
        Cell::Null => Ok("NULL".into()),
        Cell::Default => Ok("DEFAULT".into()),
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct Filter {
    pub col: String,
    pub op: String,
    #[serde(default)]
    pub value: String,
}

fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

pub fn where_clause(e: Engine, filters: &[Filter]) -> Res<String> {
    let mut parts = Vec::new();
    for f in filters {
        let col = ident(e, &f.col)?;
        // Compare as text for LIKE so that numbers and dates can be searched too.
        let as_text = match e {
            Engine::My => format!("CAST({col} AS CHAR)"),
            Engine::Pg => format!("{col}::text"),
        };
        parts.push(match f.op.as_str() {
            "=" | "!=" | ">" | "<" | ">=" | "<=" => {
                let op = if f.op == "!=" { "<>" } else { f.op.as_str() };
                format!("{col} {op} {}", lit(e, &f.value)?)
            }
            "contains" => format!("{as_text} LIKE {}", lit(e, &format!("%{}%", like_escape(&f.value)))?),
            "starts" => format!("{as_text} LIKE {}", lit(e, &format!("{}%", like_escape(&f.value)))?),
            "ends" => format!("{as_text} LIKE {}", lit(e, &format!("%{}", like_escape(&f.value)))?),
            "null" => format!("{col} IS NULL"),
            "notnull" => format!("{col} IS NOT NULL"),
            other => return Err(format!("Unknown filter '{other}'")),
        });
    }
    Ok(if parts.is_empty() { String::new() } else { format!(" WHERE {}", parts.join(" AND ")) })
}

/// The SELECT that fills the data grid.
#[allow(clippy::too_many_arguments)]
pub fn rows_sql(e: Engine, db: &str, schema: &str, table: &str, filters: &[Filter], sort: Option<(&str, bool)>, offset: u64, limit: u64) -> Res<String> {
    let mut sql = format!("SELECT * FROM {}{}", qualified(e, db, schema, table)?, where_clause(e, filters)?);
    if let Some((col, desc)) = sort {
        sql.push_str(&format!(" ORDER BY {} {}", ident(e, col)?, if desc { "DESC" } else { "ASC" }));
    }
    sql.push_str(&format!(" LIMIT {} OFFSET {}", limit.min(10_000), offset));
    Ok(sql)
}

// ----------------------------------------------------------- statement scanner

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    /// the statement without comments, trimmed
    pub text: String,
    /// lower-case words outside quotes and comments
    pub words: Vec<String>,
}

/// Split a script into statements, ignoring `;` inside quotes and comments.
pub fn scan(sql: &str, e: Engine) -> Vec<Stmt> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = Vec::new();
    let (mut text, mut words, mut word) = (String::new(), Vec::<String>::new(), String::new());
    let mut i = 0;
    let flush_word = |word: &mut String, words: &mut Vec<String>| {
        if !word.is_empty() {
            words.push(word.to_lowercase());
            word.clear();
        }
    };
    let finish = |text: &mut String, words: &mut Vec<String>, word: &mut String, out: &mut Vec<Stmt>| {
        flush_word(word, words);
        let t = text.trim().to_string();
        if !t.is_empty() {
            out.push(Stmt { text: t, words: std::mem::take(words) });
        }
        text.clear();
        words.clear();
    };
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        // -- comment (MySQL needs a space after the dashes)
        if c == '-' && next == Some('-') && (e == Engine::Pg || chars.get(i + 2).map_or(true, |x| x.is_whitespace())) {
            flush_word(&mut word, &mut words);
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            text.push(' ');
            continue;
        }
        if c == '#' && e == Engine::My {
            flush_word(&mut word, &mut words);
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            text.push(' ');
            continue;
        }
        if c == '/' && next == Some('*') {
            flush_word(&mut word, &mut words);
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            text.push(' ');
            continue;
        }
        // quoted text: kept in `text`, hidden from `words`
        if c == '\'' || c == '"' || c == '`' {
            flush_word(&mut word, &mut words);
            text.push(c);
            i += 1;
            while i < chars.len() {
                let q = chars[i];
                text.push(q);
                if q == '\\' && e == Engine::My && c != '`' {
                    if let Some(n) = chars.get(i + 1) {
                        text.push(*n);
                        i += 2;
                        continue;
                    }
                }
                if q == c {
                    if chars.get(i + 1) == Some(&c) {
                        text.push(c);
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            words.push("?".into()); // a placeholder so "delete from t where 'x'" still has structure
            continue;
        }
        // Postgres dollar quoting: $tag$ ... $tag$
        if c == '$' && e == Engine::Pg {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if chars.get(j) == Some(&'$') {
                let tag: String = chars[i..=j].iter().collect();
                let mut k = j + 1;
                let tag_chars: Vec<char> = tag.chars().collect();
                let mut closed = false;
                while k + tag_chars.len() <= chars.len() {
                    if chars[k..k + tag_chars.len()] == tag_chars[..] {
                        closed = true;
                        break;
                    }
                    k += 1;
                }
                let end = if closed { k + tag_chars.len() } else { chars.len() };
                flush_word(&mut word, &mut words);
                text.extend(&chars[i..end]);
                words.push("?".into());
                i = end;
                continue;
            }
        }
        if c == ';' {
            finish(&mut text, &mut words, &mut word, &mut out);
            i += 1;
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush_word(&mut word, &mut words);
        }
        text.push(c);
        i += 1;
    }
    finish(&mut text, &mut words, &mut word, &mut out);
    out
}

#[derive(Debug, PartialEq)]
pub struct Verdict {
    /// every statement only reads
    pub read_only: bool,
    /// a reason to ask the user first (None when nothing needs confirming)
    pub danger: Option<String>,
    /// first word of each statement, for the activity log
    pub verbs: Vec<String>,
}

fn has(words: &[String], w: &str) -> bool {
    words.iter().any(|x| x == w)
}

pub fn classify(sql: &str, e: Engine) -> Verdict {
    let stmts = scan(sql, e);
    let mut read_only = true;
    let mut danger: Option<String> = None;
    let mut verbs = Vec::new();
    for s in &stmts {
        let verb = s.words.iter().find(|w| w.as_str() != "?").cloned().unwrap_or_default();
        verbs.push(verb.clone());
        let ro = match verb.as_str() {
            "select" => !has(&s.words, "into") && !has(&s.words, "outfile") && !has(&s.words, "dumpfile"),
            "show" | "describe" | "desc" | "table" | "values" | "use" => true,
            "explain" => !has(&s.words, "analyze") && !has(&s.words, "analyse"),
            "with" => !["insert", "update", "delete", "merge", "into"].iter().any(|w| has(&s.words, w)),
            _ => false,
        };
        if !ro {
            read_only = false;
        }
        let reason = match verb.as_str() {
            "drop" => Some("drops an object permanently".to_string()),
            "truncate" => Some("empties a table".to_string()),
            "delete" if !has(&s.words, "where") => Some("deletes every row (no WHERE)".to_string()),
            "update" if !has(&s.words, "where") => Some("updates every row (no WHERE)".to_string()),
            "alter" if has(&s.words, "drop") => Some("drops a column or constraint".to_string()),
            "grant" | "revoke" => Some("changes privileges".to_string()),
            "shutdown" => Some("shuts the database down".to_string()),
            _ => None,
        };
        if danger.is_none() {
            danger = reason;
        }
    }
    if stmts.is_empty() {
        read_only = true;
    }
    Verdict { read_only, danger, verbs }
}

// ---------------------------------------------------------------- builders

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

fn b(v: &Value, k: &str) -> bool {
    v.get(k).and_then(|x| x.as_bool()).unwrap_or(false)
}

fn word(name: &str, what: &str) -> Res<String> {
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.') {
        Ok(name.to_string())
    } else {
        Err(format!("Invalid {what}"))
    }
}

/// Column types are typed text; allow only the shapes real types take (`varchar(255)`, `numeric(10,2)`, `int unsigned`, `text[]`).
pub fn column_type(t: &str) -> Res<String> {
    let t = t.trim();
    let ok = !t.is_empty()
        && t.len() < 64
        && t.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && t.chars().all(|c| c.is_ascii_alphanumeric() || " _(),[]".contains(c))
        && t.matches('(').count() == t.matches(')').count();
    if ok { Ok(t.to_string()) } else { Err(format!("'{t}' is not a valid column type")) }
}

fn default_sql(e: Engine, d: &Value) -> Res<Option<String>> {
    let kind = s(d, "kind");
    Ok(match kind {
        "" | "none" => None,
        "null" => Some("NULL".into()),
        "value" => Some(lit(e, s(d, "value"))?),
        "expr" => {
            let x = s(d, "value").trim();
            let ok = !x.is_empty() && x.len() < 40 && x.chars().all(|c| c.is_ascii_alphanumeric() || "_()".contains(c));
            if !ok {
                return Err("Unsupported default expression".into());
            }
            Some(x.to_string())
        }
        _ => return Err("Unknown default".into()),
    })
}

fn column_def(e: Engine, c: &Value) -> Res<String> {
    let mut d = format!("{} {}", ident(e, s(c, "name"))?, column_type(s(c, "type"))?);
    if b(c, "auto") {
        d.push_str(match e {
            Engine::My => " AUTO_INCREMENT",
            Engine::Pg => " GENERATED BY DEFAULT AS IDENTITY",
        });
    }
    if !b(c, "nullable") {
        d.push_str(" NOT NULL");
    }
    if let Some(def) = default_sql(e, c.get("default").unwrap_or(&Value::Null))? {
        d.push_str(&format!(" DEFAULT {def}"));
    }
    if e == Engine::My && !s(c, "comment").is_empty() {
        d.push_str(&format!(" COMMENT {}", lit(e, s(c, "comment"))?));
    }
    Ok(d)
}

fn name_list(e: Engine, v: &Value, key: &str) -> Res<String> {
    let arr = v.get(key).and_then(|x| x.as_array()).ok_or_else(|| format!("'{key}' is missing"))?;
    if arr.is_empty() {
        return Err(format!("'{key}' is empty"));
    }
    arr.iter().map(|x| ident(e, x.as_str().unwrap_or(""))).collect::<Res<Vec<_>>>().map(|l| l.join(", "))
}

const PRIVS: &[&str] = &[
    "ALL PRIVILEGES", "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "ALTER", "INDEX", "REFERENCES", "TRIGGER", "EXECUTE", "CREATE VIEW", "SHOW VIEW",
    "CREATE ROUTINE", "ALTER ROUTINE", "EVENT", "LOCK TABLES", "CREATE TEMPORARY TABLES", "RELOAD", "PROCESS", "FILE", "SUPER", "REPLICATION SLAVE",
    "REPLICATION CLIENT", "CREATE USER", "SHUTDOWN", "TRUNCATE", "CONNECT", "TEMPORARY", "USAGE",
];

fn priv_list(v: &Value) -> Res<String> {
    let arr = v.get("privileges").and_then(|x| x.as_array()).ok_or("Choose at least one privilege")?;
    if arr.is_empty() {
        return Err("Choose at least one privilege".into());
    }
    let mut out = Vec::new();
    for p in arr {
        let p = p.as_str().unwrap_or("").to_uppercase();
        if !PRIVS.contains(&p.as_str()) {
            return Err(format!("Unknown privilege '{p}'"));
        }
        out.push(p);
    }
    Ok(out.join(", "))
}

fn account(e: Engine, v: &Value) -> Res<String> {
    match e {
        Engine::My => {
            let host = if s(v, "host").is_empty() { "%" } else { s(v, "host") };
            Ok(format!("{}@{}", lit(e, s(v, "user"))?, lit(e, host)?))
        }
        Engine::Pg => ident(e, s(v, "user")),
    }
}

/// Where a GRANT applies: `{ level: "global"|"database"|"schema"|"table", db, schema, table }`.
fn grant_target(e: Engine, v: &Value) -> Res<String> {
    let t = v.get("target").unwrap_or(&Value::Null);
    let (db, schema, table) = (s(t, "db"), s(t, "schema"), s(t, "table"));
    Ok(match (e, s(t, "level")) {
        (Engine::My, "global") => "*.*".into(),
        (Engine::My, "database") => format!("{}.*", ident(e, db)?),
        (Engine::My, "table") => format!("{}.{}", ident(e, db)?, ident(e, table)?),
        (Engine::Pg, "database") => format!("DATABASE {}", ident(e, db)?),
        (Engine::Pg, "schema") => format!("SCHEMA {}", ident(e, schema)?),
        (Engine::Pg, "all_tables") => format!("ALL TABLES IN SCHEMA {}", ident(e, schema)?),
        (Engine::Pg, "table") => format!("TABLE {}", qualified(e, db, schema, table)?),
        _ => return Err("That privilege level is not available on this server".into()),
    })
}

/// Build the statements for a structure or user-management action. The UI shows them first and then runs them.
pub fn build(e: Engine, kind: &str, a: &Value) -> Res<Vec<String>> {
    let (db, schema) = (s(a, "db"), s(a, "schema"));
    Ok(match kind {
        "create_database" => {
            let name = ident(e, s(a, "name"))?;
            match e {
                Engine::My => {
                    let mut q = format!("CREATE DATABASE {name}");
                    if !s(a, "charset").is_empty() {
                        q.push_str(&format!(" CHARACTER SET {}", word(s(a, "charset"), "character set")?));
                    }
                    if !s(a, "collation").is_empty() {
                        q.push_str(&format!(" COLLATE {}", word(s(a, "collation"), "collation")?));
                    }
                    vec![q]
                }
                Engine::Pg => {
                    let mut q = format!("CREATE DATABASE {name}");
                    if !s(a, "owner").is_empty() {
                        q.push_str(&format!(" OWNER {}", ident(e, s(a, "owner"))?));
                    }
                    if !s(a, "encoding").is_empty() {
                        q.push_str(&format!(" ENCODING {}", lit(e, &word(s(a, "encoding"), "encoding")?)?));
                    }
                    vec![q]
                }
            }
        }
        "drop_database" => vec![format!("DROP DATABASE {}", ident(e, s(a, "name"))?)],
        "create_table" => {
            let cols = a.get("columns").and_then(|c| c.as_array()).filter(|c| !c.is_empty()).ok_or("Add at least one column")?;
            let mut lines: Vec<String> = cols.iter().map(|c| column_def(e, c).map(|d| format!("  {d}"))).collect::<Res<_>>()?;
            let pk: Vec<String> = cols.iter().filter(|c| b(c, "pk")).map(|c| ident(e, s(c, "name"))).collect::<Res<_>>()?;
            if !pk.is_empty() {
                lines.push(format!("  PRIMARY KEY ({})", pk.join(", ")));
            }
            vec![format!("CREATE TABLE {} (\n{}\n)", qualified(e, db, schema, s(a, "name"))?, lines.join(",\n"))]
        }
        "drop_table" => vec![format!("DROP TABLE {}", qualified(e, db, schema, s(a, "table"))?)],
        "drop_view" => vec![format!("DROP VIEW {}", qualified(e, db, schema, s(a, "table"))?)],
        "truncate_table" => vec![format!("TRUNCATE TABLE {}", qualified(e, db, schema, s(a, "table"))?)],
        "rename_table" => {
            let from = qualified(e, db, schema, s(a, "table"))?;
            vec![match e {
                Engine::My => format!("RENAME TABLE {from} TO {}", qualified(e, db, schema, s(a, "to"))?),
                Engine::Pg => format!("ALTER TABLE {from} RENAME TO {}", ident(e, s(a, "to"))?),
            }]
        }
        "add_column" => vec![format!("ALTER TABLE {} ADD COLUMN {}", qualified(e, db, schema, s(a, "table"))?, column_def(e, a.get("column").ok_or("Missing column")?)?)],
        "drop_column" => vec![format!("ALTER TABLE {} DROP COLUMN {}", qualified(e, db, schema, s(a, "table"))?, ident(e, s(a, "column"))?)],
        "rename_column" => vec![format!("ALTER TABLE {} RENAME COLUMN {} TO {}", qualified(e, db, schema, s(a, "table"))?, ident(e, s(a, "column"))?, ident(e, s(a, "to"))?)],
        "modify_column" => {
            let t = qualified(e, db, schema, s(a, "table"))?;
            let c = a.get("column").ok_or("Missing column")?;
            match e {
                Engine::My => vec![format!("ALTER TABLE {t} MODIFY COLUMN {}", column_def(e, c)?)],
                Engine::Pg => {
                    let col = ident(e, s(c, "name"))?;
                    let mut v = vec![format!("ALTER TABLE {t} ALTER COLUMN {col} TYPE {}", column_type(s(c, "type"))?)];
                    v.push(format!("ALTER TABLE {t} ALTER COLUMN {col} {} NOT NULL", if b(c, "nullable") { "DROP" } else { "SET" }));
                    v.push(match default_sql(e, c.get("default").unwrap_or(&Value::Null))? {
                        Some(d) => format!("ALTER TABLE {t} ALTER COLUMN {col} SET DEFAULT {d}"),
                        None => format!("ALTER TABLE {t} ALTER COLUMN {col} DROP DEFAULT"),
                    });
                    v
                }
            }
        }
        "create_index" => vec![format!(
            "CREATE {}INDEX {} ON {} ({})",
            if b(a, "unique") { "UNIQUE " } else { "" },
            ident(e, s(a, "name"))?,
            qualified(e, db, schema, s(a, "table"))?,
            name_list(e, a, "columns")?
        )],
        "drop_index" => vec![match e {
            Engine::My => format!("DROP INDEX {} ON {}", ident(e, s(a, "name"))?, qualified(e, db, schema, s(a, "table"))?),
            Engine::Pg => format!("DROP INDEX {}.{}", ident(e, if schema.is_empty() { "public" } else { schema })?, ident(e, s(a, "name"))?),
        }],
        "create_user" => match e {
            Engine::My => vec![format!("CREATE USER {} IDENTIFIED BY {}", account(e, a)?, lit(e, s(a, "password"))?)],
            Engine::Pg => {
                let mut opts = vec!["LOGIN".to_string()];
                for (k, w) in [("superuser", "SUPERUSER"), ("createdb", "CREATEDB"), ("createrole", "CREATEROLE")] {
                    if b(a, k) {
                        opts.push(w.into());
                    }
                }
                if !s(a, "password").is_empty() {
                    opts.push(format!("PASSWORD {}", lit(e, s(a, "password"))?));
                }
                vec![format!("CREATE ROLE {} WITH {}", account(e, a)?, opts.join(" "))]
            }
        },
        "drop_user" => vec![format!("DROP {} {}", if e == Engine::My { "USER" } else { "ROLE" }, account(e, a)?)],
        "set_password" => vec![match e {
            Engine::My => format!("ALTER USER {} IDENTIFIED BY {}", account(e, a)?, lit(e, s(a, "password"))?),
            Engine::Pg => format!("ALTER ROLE {} WITH PASSWORD {}", account(e, a)?, lit(e, s(a, "password"))?),
        }],
        "grant" => {
            let q = format!("GRANT {} ON {} TO {}", priv_list(a)?, grant_target(e, a)?, account(e, a)?);
            vec![if b(a, "grant_option") { format!("{q} WITH GRANT OPTION") } else { q }]
        }
        "revoke" => vec![format!("REVOKE {} ON {} FROM {}", priv_list(a)?, grant_target(e, a)?, account(e, a)?)],
        _ => return Err(format!("Unknown action '{kind}'")),
    })
}

// ------------------------------------------------------------------- csv

/// Parse RFC 4180 CSV (quotes, doubled quotes, embedded newlines, CRLF).
pub fn parse_csv(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let (mut row, mut field) = (Vec::new(), String::new());
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            quoted = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            any = false;
        } else {
            field.push(c);
        }
    }
    if any || !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.into_iter().filter(|r| !(r.len() == 1 && r[0].is_empty())).collect()
}

pub fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quoting() {
        assert_eq!(ident(Engine::My, "a`b").unwrap(), "`a``b`");
        assert_eq!(ident(Engine::Pg, "a\"b").unwrap(), "\"a\"\"b\"");
        assert!(ident(Engine::My, "").is_err());
        assert!(ident(Engine::My, "a\0b").is_err());
        assert_eq!(lit(Engine::My, "it's \\ ok").unwrap(), "'it''s \\\\ ok'");
        assert_eq!(lit(Engine::Pg, "it's \\ ok").unwrap(), "'it''s \\ ok'");
        assert!(lit(Engine::Pg, "a\0").is_err());
        assert_eq!(qualified(Engine::Pg, "d", "", "t").unwrap(), "\"public\".\"t\"");
        assert_eq!(qualified(Engine::My, "d", "ignored", "t").unwrap(), "`d`.`t`");
    }

    #[test]
    fn filters_and_rows() {
        let f = vec![
            Filter { col: "name".into(), op: "contains".into(), value: "50%_x".into() },
            Filter { col: "id".into(), op: ">=".into(), value: "3".into() },
            Filter { col: "n".into(), op: "null".into(), value: String::new() },
        ];
        let w = where_clause(Engine::My, &f).unwrap();
        assert_eq!(w, " WHERE CAST(`name` AS CHAR) LIKE '%50\\\\%\\\\_x%' AND `id` >= '3' AND `n` IS NULL");
        let q = rows_sql(Engine::Pg, "d", "public", "t", &f[1..2], Some(("id", true)), 100, 50).unwrap();
        assert_eq!(q, "SELECT * FROM \"public\".\"t\" WHERE \"id\" >= '3' ORDER BY \"id\" DESC LIMIT 50 OFFSET 100");
        assert!(where_clause(Engine::My, &[Filter { col: "a".into(), op: "; drop".into(), value: "".into() }]).is_err());
        // injection through a value stays inside the literal
        let w = where_clause(Engine::My, &[Filter { col: "a".into(), op: "=".into(), value: "x' OR '1'='1".into() }]).unwrap();
        assert_eq!(w, " WHERE `a` = 'x'' OR ''1''=''1'");
    }

    #[test]
    fn scanner_ignores_quotes_and_comments() {
        let s = scan("select 'a;b' as x; -- comment; drop table t\n/* ; */ select 2", Engine::My);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].words, vec!["select", "?", "as", "x"]);
        let s = scan("do $$ begin delete from t; end $$; select 1", Engine::Pg);
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn classification() {
        let c = |q: &str| classify(q, Engine::My);
        assert!(c("SELECT * FROM t").read_only);
        assert!(c("show tables; describe t").read_only);
        assert!(!c("select * from t into outfile '/tmp/x'").read_only);
        assert!(!c("select 1; delete from t where id=1").read_only);
        assert!(!c("WITH x AS (SELECT 1) DELETE FROM t").read_only);
        assert!(c("with x as (select 1) select * from x").read_only);
        assert!(!classify("explain analyze delete from t", Engine::Pg).read_only);
        assert_eq!(c("delete from t").danger.as_deref(), Some("deletes every row (no WHERE)"));
        assert!(c("delete from t where id = 1").danger.is_none());
        assert!(c("update t set a = 1").danger.is_some());
        assert!(c("update t set a = 1 where id = 2").danger.is_none());
        assert!(c("-- note\n DROP TABLE t").danger.is_some());
        assert!(c("select 'drop table'").danger.is_none());
        assert!(c("truncate t").danger.is_some());
        assert!(c("grant select on *.* to x").danger.is_some());
        assert_eq!(c("insert into t values (1); select 1").verbs, vec!["insert", "select"]);
    }

    #[test]
    fn builders() {
        let q = build(Engine::My, "create_table", &json!({
            "db": "shop", "name": "orders",
            "columns": [
                { "name": "id", "type": "bigint unsigned", "auto": true, "pk": true },
                { "name": "note", "type": "varchar(255)", "nullable": true, "default": { "kind": "value", "value": "it's" } },
                { "name": "at", "type": "datetime", "default": { "kind": "expr", "value": "CURRENT_TIMESTAMP" } },
            ]
        })).unwrap();
        assert_eq!(q[0], "CREATE TABLE `shop`.`orders` (\n  `id` bigint unsigned AUTO_INCREMENT NOT NULL,\n  `note` varchar(255) DEFAULT 'it''s',\n  `at` datetime NOT NULL DEFAULT CURRENT_TIMESTAMP,\n  PRIMARY KEY (`id`)\n)");
        let q = build(Engine::Pg, "create_user", &json!({ "user": "bob", "password": "p'w", "createdb": true })).unwrap();
        assert_eq!(q[0], "CREATE ROLE \"bob\" WITH LOGIN CREATEDB PASSWORD 'p''w'");
        let q = build(Engine::My, "grant", &json!({ "user": "bob", "host": "%", "privileges": ["select", "insert"], "target": { "level": "database", "db": "shop" }, "grant_option": true })).unwrap();
        assert_eq!(q[0], "GRANT SELECT, INSERT ON `shop`.* TO 'bob'@'%' WITH GRANT OPTION");
        assert!(build(Engine::My, "grant", &json!({ "user": "bob", "privileges": ["select; drop"], "target": { "level": "global" } })).is_err());
        assert!(build(Engine::Pg, "grant", &json!({ "user": "bob", "privileges": ["select"], "target": { "level": "global" } })).is_err());
        assert!(build(Engine::My, "add_column", &json!({ "db": "d", "table": "t", "column": { "name": "x", "type": "int); drop table t;--" } })).is_err());
        let q = build(Engine::Pg, "modify_column", &json!({ "schema": "public", "table": "t", "column": { "name": "x", "type": "text", "nullable": false } })).unwrap();
        assert_eq!(q.len(), 3);
        assert!(build(Engine::My, "nope", &json!({})).is_err());
    }

    #[test]
    fn csv_parsing() {
        let r = parse_csv("a,b\r\n1,\"x,\"\"y\"\"\"\n\"multi\nline\",3", ',');
        assert_eq!(r, vec![vec!["a", "b"], vec!["1", "x,\"y\""], vec!["multi\nline", "3"]]);
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
        assert_eq!(parse_csv("", ',').len(), 0);
    }
}
