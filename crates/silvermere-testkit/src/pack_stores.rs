//! A pack's stores (`sm.store`) for its tests, with no database: the store definitions built
//! from the pack's `pack.toml` and the `CREATE TABLE` statements in its migrations.
//!
//! The server builds them from PostgreSQL's catalog at start (`pack_tables::stores`); this
//! reads the same facts from the SQL instead, so a pack's tests use its real migrations and
//! can't drift from them. It understands what a store table needs and no more:
//!
//! - `CREATE TABLE [IF NOT EXISTS] [schema.]name ( ... )`, other statements skipped;
//! - column types `smallint`, `integer`/`int`, `bigint`, `serial`/`bigserial`, `real`,
//!   `double precision`, `text`, `varchar(n)`/`character varying(n)`, `boolean`, `json`,
//!   `jsonb` (anything else is refused, as the server's start refuses it);
//! - `NOT NULL`, `DEFAULT <expr>`, `PRIMARY KEY` and `UNIQUE`, on a column or the table;
//!   `REFERENCES`, `CHECK` and `CONSTRAINT` names are read past.
//!
//! The checks are the server's: the table is in the pack's schema, the key columns exist
//! and are keyable, a character column is a `bigint`, and the table has a unique key on
//! exactly the key's columns (plus the character column). Rows a migration inserts aren't
//! loaded; a test puts the rows it wants.
//!
//! ```ignore
//! use silvermere_testkit::pack_stores;
//! pack_stores::install(&mut world, PACK_TOML, &[MIGRATION_0001])?;
//! ```

use silvermere_engine::World;
use silvermere_engine::pack_store::{ColType, Column, Store, StoreDef, default_of_postgres};
use silvermere_script::pack::Manifest;

/// The default limits, as `[scripts.tables]` has them.
const ROW_KB: usize = 64;
const STORE_MB: usize = 64;

/// One table read from the SQL.
#[derive(Debug)]
struct Table {
    schema: Option<String>,
    name: String,
    columns: Vec<Column>,
    /// The unique keys: the primary key and each UNIQUE, as column lists.
    uniques: Vec<Vec<String>>,
}

/// The pack's stores, built from its manifest and migrations (in order).
pub fn stores(manifest: &str, migrations: &[&str]) -> Result<Vec<Store>, String> {
    let m = Manifest::parse(manifest).map_err(|e| format!("pack.toml: {e}"))?;
    let Some(t) = &m.tables else {
        return Ok(Vec::new());
    };
    let mut tables = Vec::new();
    for sql in migrations {
        tables.extend(parse_tables(sql)?);
    }
    let mut out = Vec::new();
    for (name, spec) in &t.stores {
        let at = format!("pack `{}`: store `{name}`", m.name);
        let table = tables
            .iter()
            .rev()
            .find(|x| x.name == *name && x.schema.as_deref().is_none_or(|s| s == t.schema_name))
            .ok_or_else(|| format!("{at}: no migration makes table `{}.{name}`", t.schema_name))?;
        let index_of = |c: &str| table.columns.iter().position(|x| x.name == c);
        let mut key = Vec::new();
        for k in &spec.key {
            let i =
                index_of(k).ok_or_else(|| format!("{at}: key column `{k}` isn't in the table"))?;
            if !table.columns[i].ty.keyable() {
                return Err(format!(
                    "{at}: key column `{k}` is {}: a key is integers, text or booleans",
                    table.columns[i].sql_type
                ));
            }
            key.push(i);
        }
        let character = match &spec.character {
            None => None,
            Some(c) => {
                let i = index_of(c)
                    .ok_or_else(|| format!("{at}: character column `{c}` isn't in the table"))?;
                if !matches!(table.columns[i].ty, ColType::Int { min, .. } if min == i64::MIN) {
                    return Err(format!(
                        "{at}: character column `{c}` is {}: it holds characters.id, a bigint",
                        table.columns[i].sql_type
                    ));
                }
                Some(i)
            }
        };
        let def = StoreDef {
            pack: m.name.clone(),
            name: name.clone(),
            schema: t.schema_name.clone(),
            columns: table.columns.clone(),
            key,
            character,
            row_max: ROW_KB * 1024,
            store_max: STORE_MB * 1024 * 1024,
        };
        let mut want: Vec<String> = def
            .conflict()
            .iter()
            .map(|&i| def.columns[i].name.clone())
            .collect();
        want.sort();
        if !table.uniques.iter().any(|u| {
            let mut u = u.clone();
            u.sort();
            u == want
        }) {
            return Err(format!(
                "{at}: the table has no primary key or unique constraint on exactly ({})",
                want.join(", ")
            ));
        }
        out.push(Store::new(def));
    }
    Ok(out)
}

/// Puts the pack's stores in `world`, as the server's start does; before `lua::start` or
/// after, either works.
pub fn install(world: &mut World, manifest: &str, migrations: &[&str]) -> Result<(), String> {
    for s in stores(manifest, migrations)? {
        world.pack_stores.insert(s);
    }
    Ok(())
}

/// `sql` without its `--` comments.
fn strip_comments(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut in_quote = false;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_quote = !in_quote;
                out.push(c);
            }
            '-' if !in_quote && chars.peek() == Some(&'-') => {
                for d in chars.by_ref() {
                    if d == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// `s` split at `sep` where it isn't inside parentheses or quotes.
fn split_top(s: &str, sep: char) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut in_quote) = (Vec::new(), String::new(), 0i32, false);
    for c in s.chars() {
        match c {
            '\'' => in_quote = !in_quote,
            '(' if !in_quote => depth += 1,
            ')' if !in_quote => depth -= 1,
            c if c == sep && depth == 0 && !in_quote => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out.into_iter()
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// The words of a column or constraint, with a parenthesised group or a quoted string kept
/// as one word.
fn words(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut in_quote) = (Vec::new(), String::new(), 0i32, false);
    for c in s.chars() {
        match c {
            '\'' => in_quote = !in_quote,
            '(' if !in_quote => {
                if depth == 0 && !cur.is_empty() && !cur.ends_with("::") {
                    // `varchar(8)` stays one word; `PRIMARY KEY (a, b)` gets its own
                    if !cur.chars().last().is_some_and(char::is_alphanumeric) {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                depth += 1;
            }
            ')' if !in_quote => depth -= 1,
            c if c.is_whitespace() && depth == 0 && !in_quote => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The column names in a `(a, b)` group.
fn name_list(group: &str) -> Vec<String> {
    let inner = group.trim().trim_start_matches('(').trim_end_matches(')');
    inner
        .split(',')
        .map(|n| unquote(n.trim()).to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect()
}

fn unquote(s: &str) -> String {
    s.trim_matches('"').to_string()
}

fn upper(w: &str) -> String {
    w.to_ascii_uppercase()
}

/// Every `CREATE TABLE` in `sql`.
fn parse_tables(sql: &str) -> Result<Vec<Table>, String> {
    let mut out = Vec::new();
    for stmt in split_top(&strip_comments(sql), ';') {
        let w = words(&stmt);
        let up: Vec<String> = w.iter().map(|x| upper(x)).collect();
        if up.len() < 3 || up[0] != "CREATE" || up[1] != "TABLE" {
            continue;
        }
        let mut i = 2;
        if up.get(2..5) == Some(&["IF".into(), "NOT".into(), "EXISTS".into()]) {
            i = 5;
        }
        // the name may run straight into the column list: `quests(`
        let (qualified, body) = match w.get(i) {
            Some(n) if n.contains('(') => {
                let (a, b) = n.split_at(n.find('(').unwrap());
                (a.to_string(), b.to_string())
            }
            Some(n) => (
                n.clone(),
                w.get(i + 1)
                    .cloned()
                    .ok_or_else(|| format!("CREATE TABLE {n}: no column list"))?,
            ),
            None => return Err("CREATE TABLE with no name".into()),
        };
        let (schema, name) = match qualified.split_once('.') {
            Some((s, n)) => (
                Some(unquote(s).to_ascii_lowercase()),
                unquote(n).to_ascii_lowercase(),
            ),
            None => (None, unquote(&qualified).to_ascii_lowercase()),
        };
        let inner = body
            .trim()
            .strip_prefix('(')
            .and_then(|b| b.strip_suffix(')'))
            .ok_or_else(|| {
                format!("CREATE TABLE {qualified}: its column list isn't in parentheses")
            })?;
        let mut table = Table {
            schema,
            name,
            columns: Vec::new(),
            uniques: Vec::new(),
        };
        for item in split_top(inner, ',') {
            item_into(&mut table, &item).map_err(|e| format!("table `{}`: {e}", table.name))?;
        }
        out.push(table);
    }
    Ok(out)
}

/// Words that end a column's type or its default.
const STOPS: &[&str] = &[
    "NOT",
    "NULL",
    "DEFAULT",
    "PRIMARY",
    "REFERENCES",
    "UNIQUE",
    "CHECK",
    "CONSTRAINT",
    "GENERATED",
    "COLLATE",
];

/// One item of a column list: a column, or a table constraint.
fn item_into(table: &mut Table, item: &str) -> Result<(), String> {
    let mut w = words(item);
    if w.is_empty() {
        return Ok(());
    }
    if upper(&w[0]) == "CONSTRAINT" {
        w.drain(..2.min(w.len()));
    }
    let up: Vec<String> = w.iter().map(|x| upper(x)).collect();
    match up.first().map(String::as_str) {
        Some("PRIMARY") => {
            let cols = name_list(w.get(2).ok_or("PRIMARY KEY with no columns")?);
            for c in &cols {
                if let Some(col) = table.columns.iter_mut().find(|x| x.name == *c) {
                    col.not_null = true;
                }
            }
            table.uniques.push(cols);
            return Ok(());
        }
        Some("UNIQUE") => {
            table
                .uniques
                .push(name_list(w.get(1).ok_or("UNIQUE with no columns")?));
            return Ok(());
        }
        Some("FOREIGN" | "CHECK" | "EXCLUDE") => return Ok(()),
        _ => {}
    }
    let name = unquote(&w[0]).to_ascii_lowercase();
    let mut j = 1;
    let mut type_words = Vec::new();
    while j < w.len() && !STOPS.contains(&up[j].as_str()) {
        type_words.push(w[j].to_ascii_lowercase());
        j += 1;
    }
    let ty_text = type_words.join(" ");
    let (ty, sql_type, serial) = column_type(&ty_text)
        .ok_or_else(|| format!("column `{name}` is {ty_text}, which a store can't hold"))?;
    let mut col = Column {
        name: name.clone(),
        ty,
        sql_type,
        not_null: serial,
        default: None,
        default_unusable: serial,
    };
    while j < w.len() {
        match up[j].as_str() {
            "NOT" if up.get(j + 1).map(String::as_str) == Some("NULL") => {
                col.not_null = true;
                j += 2;
            }
            "PRIMARY" => {
                col.not_null = true;
                table.uniques.push(vec![name.clone()]);
                j += 2;
            }
            "UNIQUE" => {
                table.uniques.push(vec![name.clone()]);
                j += 1;
            }
            "DEFAULT" => {
                let mut expr = Vec::new();
                j += 1;
                while j < w.len() && !STOPS.contains(&up[j].as_str()) {
                    expr.push(w[j].clone());
                    j += 1;
                }
                let expr = expr.join(" ");
                col.default = default_of_postgres(&expr, ty);
                col.default_unusable = col.default.is_none();
            }
            _ => j += 1,
        }
    }
    table.columns.push(col);
    Ok(())
}

/// A column type's store type, the name PostgreSQL's `format_type` gives it, and whether it's
/// a serial (NOT NULL, with a default a row can't copy).
fn column_type(t: &str) -> Option<(ColType, String, bool)> {
    let int = |sql: &str, min: i64, max: i64| (ColType::Int { min, max }, sql.to_string());
    let (ty, sql) = match t {
        "smallint" | "int2" => int("smallint", i64::from(i16::MIN), i64::from(i16::MAX)),
        "integer" | "int" | "int4" | "serial" => {
            int("integer", i64::from(i32::MIN), i64::from(i32::MAX))
        }
        "bigint" | "int8" | "bigserial" => int("bigint", i64::MIN, i64::MAX),
        "real" | "float4" => (ColType::Float, "real".into()),
        "double precision" | "float8" => (ColType::Float, "double precision".into()),
        "text" => (ColType::Text { max_chars: None }, "text".into()),
        "boolean" | "bool" => (ColType::Bool, "boolean".into()),
        "json" => (ColType::Json, "json".into()),
        "jsonb" => (ColType::Json, "jsonb".into()),
        other => {
            let n = other
                .strip_prefix("varchar(")
                .or_else(|| other.strip_prefix("character varying("))
                .and_then(|r| r.strip_suffix(')'))?
                .trim()
                .parse::<usize>()
                .ok()?;
            (
                ColType::Text { max_chars: Some(n) },
                format!("character varying({n})"),
            )
        }
    };
    Some((ty, sql, matches!(t, "serial" | "bigserial")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use silvermere_engine::pack_store::Cell;

    const PACK: &str = r#"
name = "quest_tracker"
version = "1"
requires = ">=1"
[data]
db_support = true
[data.stores]
quests = { key = ["pack_id", "quest_key"] }
quest_character_data = { key = ["pack_id", "quest_key"], load = "character", character = "character_id" }
"#;

    const SQL: &str = "
-- every quest
CREATE TABLE quest_tracker.quests (
  pack_id            INTEGER NOT NULL REFERENCES quest_tracker.packs (pack_id),
  quest_key          VARCHAR(8) NOT NULL,   -- set by the pack; ';' in a comment is fine
  quest_name         TEXT NOT NULL,
  quest_step         INTEGER NOT NULL DEFAULT 0,
  general            JSONB,
  retired            BOOLEAN NOT NULL DEFAULT false,
  note               TEXT DEFAULT 'it''s; here',
  PRIMARY KEY (pack_id, quest_key)
);
INSERT INTO quest_tracker.quests VALUES (1, 'a', 'b');
CREATE TABLE quest_tracker.quest_character_data (
  pack_id       INTEGER NOT NULL,
  quest_key     VARCHAR(8) NOT NULL,
  character_id  BIGINT NOT NULL REFERENCES public.characters (id) ON DELETE CASCADE,
  complete      BOOLEAN NOT NULL DEFAULT false,
  status_flags  BIGINT NOT NULL DEFAULT 0,
  status_json   JSONB,
  PRIMARY KEY (pack_id, quest_key, character_id),
  FOREIGN KEY (pack_id, quest_key) REFERENCES quest_tracker.quests (pack_id, quest_key)
    ON UPDATE CASCADE ON DELETE RESTRICT
);";

    #[test]
    fn stores_are_built_from_the_migrations() {
        let mut got = stores(PACK, &[SQL]).unwrap();
        got.sort_by(|a, b| a.def.name.cmp(&b.def.name));
        let q = &got[1].def;
        assert_eq!(q.name, "quests");
        assert_eq!(q.schema, "quest_tracker");
        let names: Vec<&str> = q.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "pack_id",
                "quest_key",
                "quest_name",
                "quest_step",
                "general",
                "retired",
                "note"
            ]
        );
        assert_eq!(q.key, [0, 1]);
        assert_eq!(q.columns[1].ty, ColType::Text { max_chars: Some(8) });
        assert_eq!(q.columns[1].sql_type, "character varying(8)");
        assert_eq!(q.columns[3].default, Some(Cell::Int(0)));
        assert_eq!(q.columns[5].default, Some(Cell::Bool(false)));
        assert_eq!(q.columns[6].default, Some(Cell::Text("it's; here".into())));
        assert!(q.columns[0].not_null && !q.columns[4].not_null);
        let p = &got[0].def;
        assert_eq!(p.character, Some(2));
        assert_eq!(p.key, [0, 1]);
        assert_eq!(p.columns[4].default, Some(Cell::Int(0)));
    }

    #[test]
    fn what_the_server_refuses_is_refused_here() {
        let one = |stores_toml: &str, sql: &str| {
            let pack = format!(
                "name = \"p\"\nversion = \"1\"\nrequires = \">=1\"\n[data]\ndb_support = true\n[data.stores]\n{stores_toml}"
            );
            stores(&pack, &[sql]).unwrap_err()
        };
        assert!(one("t = { key = \"id\" }", "").contains("no migration makes table `p.t`"));
        assert!(
            one(
                "t = { key = \"id\" }",
                "CREATE TABLE t (id INTEGER PRIMARY KEY, at TIMESTAMPTZ)"
            )
            .contains("column `at` is timestamptz")
        );
        assert!(
            one("t = { key = \"id\" }", "CREATE TABLE t (id INTEGER)")
                .contains("no primary key or unique constraint on exactly (id)")
        );
        assert!(
            one("t = { key = \"f\" }", "CREATE TABLE t (f REAL PRIMARY KEY)")
                .contains("a key is integers, text or booleans")
        );
        assert!(
            one(
                "t = { key = \"id\", load = \"character\", character = \"c\" }",
                "CREATE TABLE t (id INTEGER, c INTEGER, PRIMARY KEY (id, c))"
            )
            .contains("it holds characters.id, a bigint")
        );
        assert!(
            one(
                "t = { key = \"id\" }",
                "CREATE TABLE other.t (id INTEGER PRIMARY KEY)"
            )
            .contains("no migration makes table")
        );
        // a unique key that isn't the primary key does
        let pack = "name = \"p\"\nversion = \"1\"\nrequires = \">=1\"\n[data]\ndb_support = true\n[data.stores]\nt = { key = \"k\" }";
        stores(
            pack,
            &["CREATE TABLE IF NOT EXISTS p.t (id BIGSERIAL PRIMARY KEY, k TEXT NOT NULL UNIQUE)"],
        )
        .unwrap();
    }
}
