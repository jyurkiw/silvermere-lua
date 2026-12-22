//! Pack tables' stores (`sm.store`): a pack's table held in memory, read and changed by its
//! scripts, written back behind through the persistence worker (docs/pack-tables.md#stores).
//!
//! A store is the table of the same name in the pack's schema. Its columns, as the database
//! has them, decide what a row may hold: a value of the wrong type, a missing NOT NULL value,
//! text longer than a `varchar(n)` or a number out of an integer column's range is refused
//! when the script puts the row, so the write behind rarely meets a refusal. Rows are copies,
//! as `sm.saved`'s values are: changing one changes nothing until it's put.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value as Json;
use silvermere_script::mlua::{Lua, Table, Value};
use silvermere_types::ids::AccountId;

/// A column's type, as far as a store cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColType {
    /// `smallint`, `integer` or `bigint`, with its range.
    Int {
        min: i64,
        max: i64,
    },
    /// `real` or `double precision`.
    Float,
    /// `text`, or `varchar(n)` with its most characters.
    Text {
        max_chars: Option<usize>,
    },
    Bool,
    /// `json` or `jsonb`: any value a saved table may hold, as Lua.
    Json,
}

impl ColType {
    /// The type for PostgreSQL's `pg_type.typname` and `atttypmod`; `None` for one a store
    /// can't hold.
    pub fn of_postgres(typname: &str, typmod: i64) -> Option<Self> {
        Some(match typname {
            "int2" => ColType::Int {
                min: i64::from(i16::MIN),
                max: i64::from(i16::MAX),
            },
            "int4" => ColType::Int {
                min: i64::from(i32::MIN),
                max: i64::from(i32::MAX),
            },
            "int8" => ColType::Int {
                min: i64::MIN,
                max: i64::MAX,
            },
            "float4" | "float8" => ColType::Float,
            "text" => ColType::Text { max_chars: None },
            "varchar" => ColType::Text {
                max_chars: (typmod > 4).then(|| (typmod - 4) as usize),
            },
            "bool" => ColType::Bool,
            "json" | "jsonb" => ColType::Json,
            _ => return None,
        })
    }

    /// Whether a key column may have this type: keys are compared, so no floats or JSON.
    pub fn keyable(self) -> bool {
        matches!(
            self,
            ColType::Int { .. } | ColType::Text { .. } | ColType::Bool
        )
    }
}

/// One column of a store's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub ty: ColType,
    /// The type as PostgreSQL writes it (`character varying(8)`): what bound values are cast
    /// to in the write behind.
    pub sql_type: String,
    pub not_null: bool,
    /// The column's default when it's a plain value, used for a row that leaves the column
    /// out; `None` when there's no default.
    pub default: Option<Cell>,
    /// The column has a default that isn't a plain value (`now()`): a row must give it.
    pub default_unusable: bool,
}

/// One value in a row.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Bool(bool),
    Json(Json),
}

// a cell never holds NaN: non-finite numbers are refused before they get here
impl Eq for Cell {}

impl Cell {
    /// Roughly what the value takes, for the size limits.
    fn size(&self) -> usize {
        match self {
            Cell::Null | Cell::Bool(_) => 1,
            Cell::Int(_) | Cell::Float(_) => 8,
            Cell::Text(s) => s.len(),
            Cell::Json(j) => j.to_string().len(),
        }
    }

    fn json(&self) -> Json {
        match self {
            Cell::Null => Json::Null,
            Cell::Int(n) => Json::from(*n),
            Cell::Float(f) => Json::from(*f),
            Cell::Text(s) => Json::from(s.as_str()),
            Cell::Bool(b) => Json::from(*b),
            Cell::Json(j) => j.clone(),
        }
    }

    fn key(&self) -> Option<KeyCell> {
        match self {
            Cell::Int(n) => Some(KeyCell::Int(*n)),
            Cell::Text(s) => Some(KeyCell::Text(s.clone())),
            Cell::Bool(b) => Some(KeyCell::Bool(*b)),
            _ => None,
        }
    }
}

/// A key column's value: comparable.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyCell {
    Int(i64),
    Text(String),
    Bool(bool),
}

impl KeyCell {
    pub fn cell(&self) -> Cell {
        match self {
            KeyCell::Int(n) => Cell::Int(*n),
            KeyCell::Text(s) => Cell::Text(s.clone()),
            KeyCell::Bool(b) => Cell::Bool(*b),
        }
    }
}

/// What a store is: its pack, its table and columns, and its limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreDef {
    pub pack: String,
    /// The store's name, and its table's.
    pub name: String,
    pub schema: String,
    pub columns: Vec<Column>,
    /// The key columns, as indexes into `columns`, in the order `pack.toml` gives them.
    pub key: Vec<usize>,
    /// A character-level store's character column (`characters.id`), filled in by
    /// silvermere.
    pub character: Option<usize>,
    /// The most one row may take, in bytes (`scripts.tables.row_kb`).
    pub row_max: usize,
    /// The most the store may hold, in bytes (`scripts.tables.store_mb`).
    pub store_max: usize,
}

impl StoreDef {
    /// The columns the write behind upserts on and deletes by: the key, then the character
    /// column if there is one.
    pub fn conflict(&self) -> Vec<usize> {
        let mut c = self.key.clone();
        c.extend(self.character);
        c
    }

    fn label(&self) -> String {
        format!("sm.store('{}')", self.name)
    }
}

/// A change for the write behind: every column's value in table order, or the conflict
/// columns' values for a delete. In a character-level store the character column's value
/// is left out (`Cell::Null` in an upsert, missing from a delete's list) and filled in by
/// the server, which knows the character's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowOp {
    Upsert(Vec<Cell>),
    Delete(Vec<Cell>),
}

/// Where a row lives: its character's account for a character-level store.
type RowKey = (Option<AccountId>, Vec<KeyCell>);

/// One store's rows, in memory.
#[derive(Debug, Clone)]
pub struct Store {
    pub def: Arc<StoreDef>,
    rows: BTreeMap<RowKey, Vec<Cell>>,
    /// The bytes held, as the limits count them: the whole store's for a memory-level store
    /// (`None`), each character's for a character-level one.
    bytes: HashMap<Option<AccountId>, usize>,
}

impl Store {
    pub fn new(def: StoreDef) -> Self {
        Self {
            def: Arc::new(def),
            rows: BTreeMap::new(),
            bytes: HashMap::new(),
        }
    }

    fn row_key(&self, row: &[Cell]) -> Vec<KeyCell> {
        self.def
            .key
            .iter()
            .map(|&i| row[i].key().expect("key columns are checked"))
            .collect()
    }

    fn add_bytes(&mut self, account: Option<AccountId>, add: usize, take: usize) {
        let b = self.bytes.entry(account).or_default();
        *b = (*b + add).saturating_sub(take);
    }

    /// Puts a row read from the database (start, or a character's login); one already there
    /// for the same key stays, since it may hold a change not written yet.
    pub fn load(&mut self, account: Option<AccountId>, row: Vec<Cell>) {
        let key = (account, self.row_key(&row));
        if self.rows.contains_key(&key) {
            return;
        }
        self.add_bytes(account, row_size(&row), 0);
        self.rows.insert(key, row);
    }

    pub fn get(&self, account: Option<AccountId>, key: &[KeyCell]) -> Option<&Vec<Cell>> {
        self.rows.get(&(account, key.to_vec()))
    }

    /// Puts `row` (checked already), within the size limits; the change for the write behind.
    pub fn put(&mut self, account: Option<AccountId>, row: Vec<Cell>) -> Result<RowOp, String> {
        let size = row_size(&row);
        if size > self.def.row_max {
            return Err(format!(
                "{}: the row is about {size} bytes, and the most is {} (scripts.tables.row_kb)",
                self.def.label(),
                silvermere_script::saved::size_text(self.def.row_max)
            ));
        }
        let key = (account, self.row_key(&row));
        let old = self.rows.get(&key).map_or(0, |r| row_size(r));
        let total = self.bytes(account) - old + size;
        if total > self.def.store_max {
            let whose = if account.is_some() {
                "the character's rows would take"
            } else {
                "the store would hold"
            };
            return Err(format!(
                "{}: {whose} about {total} bytes, and the most is {} (scripts.tables.store_mb)",
                self.def.label(),
                silvermere_script::saved::size_text(self.def.store_max)
            ));
        }
        self.add_bytes(account, size, old);
        self.rows.insert(key, row.clone());
        Ok(RowOp::Upsert(row))
    }

    /// Deletes the row keyed `key`: the change for the write behind, `None` when there was
    /// no such row.
    pub fn delete(&mut self, account: Option<AccountId>, key: &[KeyCell]) -> Option<RowOp> {
        let row = self.rows.remove(&(account, key.to_vec()))?;
        self.add_bytes(account, 0, row_size(&row));
        Some(RowOp::Delete(key.iter().map(KeyCell::cell).collect()))
    }

    /// The rows of `account` (all of a memory-level store's with `None`), in key order.
    pub fn rows(
        &self,
        account: Option<AccountId>,
    ) -> impl Iterator<Item = (&[KeyCell], &Vec<Cell>)> {
        self.rows
            .range((account, Vec::new())..)
            .take_while(move |((a, _), _)| *a == account)
            .map(|((_, k), r)| (k.as_slice(), r))
    }

    /// Drops every row of `account` from memory (its character is gone), without writing
    /// anything.
    pub fn forget(&mut self, account: AccountId) {
        let keys: Vec<RowKey> = self
            .rows
            .range((Some(account), Vec::new())..)
            .take_while(|((a, _), _)| *a == Some(account))
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            self.rows.remove(&k);
        }
        self.bytes.remove(&Some(account));
    }

    /// The bytes `account`'s rows take (a memory-level store's with `None`), as the limits
    /// count them.
    pub fn bytes(&self, account: Option<AccountId>) -> usize {
        self.bytes.get(&account).copied().unwrap_or(0)
    }
}

fn row_size(row: &[Cell]) -> usize {
    row.iter().map(Cell::size).sum()
}

/// A character's rows of one store, as read at login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterRows {
    pub pack: String,
    pub store: String,
    /// Every column's value in table order, the character column's included.
    pub rows: Vec<Vec<Cell>>,
}

/// Every pack's stores, by pack and store name.
#[derive(Debug, Clone, Default)]
pub struct PackStores {
    stores: BTreeMap<(String, String), Store>,
    /// The accounts whose character rows are in memory: loaded at their first login in this
    /// run and kept, so memory, not a later read that may miss a change still being written,
    /// is what the character's rows are from then on.
    loaded: HashSet<AccountId>,
}

impl PackStores {
    pub fn insert(&mut self, store: Store) {
        let k = (store.def.pack.clone(), store.def.name.clone());
        self.stores.insert(k, store);
    }

    pub fn get(&self, pack: &str, name: &str) -> Option<&Store> {
        self.stores.get(&(pack.to_string(), name.to_string()))
    }

    pub fn get_mut(&mut self, pack: &str, name: &str) -> Option<&mut Store> {
        self.stores.get_mut(&(pack.to_string(), name.to_string()))
    }

    /// Every store's definition.
    pub fn defs(&self) -> impl Iterator<Item = &Arc<StoreDef>> {
        self.stores.values().map(|s| &s.def)
    }

    /// The character-level stores' definitions: what a login reads.
    pub fn character_defs(&self) -> Vec<Arc<StoreDef>> {
        self.defs()
            .filter(|d| d.character.is_some())
            .cloned()
            .collect()
    }

    /// Takes a character's rows as read at login: only the first time in this run, since
    /// after that memory has every change and the read may not.
    pub fn load_character(&mut self, account: AccountId, read: Vec<CharacterRows>) {
        if !self.loaded.insert(account) {
            return;
        }
        for r in read {
            if let Some(s) = self.get_mut(&r.pack, &r.store) {
                for row in r.rows {
                    s.load(Some(account), row);
                }
            }
        }
    }

    /// Whether `account`'s character rows are in memory.
    pub fn is_loaded(&self, account: AccountId) -> bool {
        self.loaded.contains(&account)
    }

    /// Drops `account`'s rows from every character-level store: its character, or the
    /// account, is deleted, and the database drops the rows with it. The account counts as
    /// loaded from then on, so its next character starts with none, and a login read made
    /// before the deletion can't bring the old rows back.
    pub fn forget(&mut self, account: AccountId) {
        self.loaded.insert(account);
        for s in self.stores.values_mut() {
            if s.def.character.is_some() {
                s.forget(account);
            }
        }
    }

    /// The memory-level stores' rows, as the sources that carry them to the scripts
    /// (`sm.store(name):at_start()`), one a pack. A column with no value is left out.
    pub fn at_start_sources(&self) -> Vec<(String, String)> {
        let mut packs: BTreeMap<&str, serde_json::Map<String, Json>> = BTreeMap::new();
        for s in self.stores.values().filter(|s| s.def.character.is_none()) {
            let rows = s
                .rows(None)
                .map(|(_, row)| {
                    let cells = s.def.columns.iter().zip(row);
                    let cells = cells.filter(|(_, c)| **c != Cell::Null);
                    Json::Object(cells.map(|(c, v)| (c.name.clone(), v.json())).collect())
                })
                .collect();
            packs
                .entry(&s.def.pack)
                .or_default()
                .insert(s.def.name.clone(), Json::Array(rows));
        }
        packs
            .into_iter()
            .map(|(p, rows)| silvermere_script::pack::stored_rows_source(p, &Json::Object(rows)))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.stores.is_empty()
    }
}

/// A Lua value as column `c`'s value; the error names the store and the column.
pub fn cell_from_lua(def: &StoreDef, c: &Column, v: &Value) -> Result<Cell, String> {
    let at = || format!("{}: column `{}`", def.label(), c.name);
    if matches!(v, Value::Nil) {
        return if c.not_null {
            Err(format!("{}: has no value, and it's NOT NULL", at()))
        } else {
            Ok(Cell::Null)
        };
    }
    Ok(match c.ty {
        ColType::Int { min, max } => {
            let n = match v {
                Value::Integer(n) => *n,
                Value::Number(f) if f.fract() == 0.0 && f.is_finite() => *f as i64,
                other => {
                    return Err(format!("{}: an integer, not {}", at(), describe(other)));
                }
            };
            if n < min || n > max {
                return Err(format!("{}: {n} is out of its range, {min} to {max}", at()));
            }
            Cell::Int(n)
        }
        ColType::Float => match v {
            Value::Integer(n) => Cell::Float(*n as f64),
            Value::Number(f) if f.is_finite() => Cell::Float(*f),
            other => {
                return Err(format!(
                    "{}: a finite number, not {}",
                    at(),
                    describe(other)
                ));
            }
        },
        ColType::Text { max_chars } => {
            let Value::String(s) = v else {
                return Err(format!("{}: a string, not {}", at(), describe(v)));
            };
            let s = s
                .to_str()
                .map_err(|_| format!("{}: a string that isn't UTF-8", at()))?
                .to_string();
            if let Some(max) = max_chars {
                let n = s.chars().count();
                if n > max {
                    return Err(format!(
                        "{}: \"{s}\" is {n} characters, and the most is {max}",
                        at()
                    ));
                }
            }
            Cell::Text(s)
        }
        ColType::Bool => match v {
            Value::Boolean(b) => Cell::Bool(*b),
            other => return Err(format!("{}: true or false, not {}", at(), describe(other))),
        },
        ColType::Json => Cell::Json(
            silvermere_script::saved::lua_to_json(v, &c.name)
                .map_err(|e| format!("{}: {e}", def.label()))?,
        ),
    })
}

fn describe(v: &Value) -> String {
    match v {
        Value::String(s) => format!("\"{}\"", s.to_string_lossy()),
        Value::Integer(n) => n.to_string(),
        Value::Number(f) => f.to_string(),
        Value::Boolean(b) => b.to_string(),
        other => format!("a {}", other.type_name()),
    }
}

/// A row from the Lua table `t`: every column's value in table order, with the character
/// column left `Null` for the server. A column the table leaves out takes its default, or
/// null; a key the table has that isn't a column is an error, so a misspelt name is found
/// at once.
pub fn row_from_lua(def: &StoreDef, t: &Table) -> Result<Vec<Cell>, String> {
    for pair in t.clone().pairs::<Value, Value>() {
        let (k, _) = pair.map_err(|e| e.to_string())?;
        let name = match &k {
            Value::String(s) => s.to_string_lossy(),
            other => {
                return Err(format!(
                    "{}: a row's keys are column names, not {}",
                    def.label(),
                    describe(other)
                ));
            }
        };
        match def.columns.iter().position(|c| c.name == name) {
            None => return Err(format!("{}: there's no column `{name}`", def.label())),
            Some(i) if Some(i) == def.character => {
                return Err(format!(
                    "{}: `{name}` is the character column, which silvermere fills in",
                    def.label()
                ));
            }
            Some(_) => {}
        }
    }
    let mut row = Vec::with_capacity(def.columns.len());
    for (i, c) in def.columns.iter().enumerate() {
        if Some(i) == def.character {
            row.push(Cell::Null);
            continue;
        }
        let v: Value = t.raw_get(c.name.as_str()).map_err(|e| e.to_string())?;
        if matches!(v, Value::Nil) {
            if let Some(d) = &c.default {
                row.push(d.clone());
                continue;
            }
            if c.default_unusable {
                return Err(format!(
                    "{}: column `{}` has a default silvermere can't copy into memory, so the row must give it",
                    def.label(),
                    c.name
                ));
            }
        }
        row.push(cell_from_lua(def, c, &v)?);
    }
    for &k in &def.key {
        if row[k] == Cell::Null {
            return Err(format!(
                "{}: key column `{}` has no value",
                def.label(),
                def.columns[k].name
            ));
        }
    }
    Ok(row)
}

/// The key from the values `args` give for the key columns, in order.
pub fn key_from_lua(def: &StoreDef, args: &[Value]) -> Result<Vec<KeyCell>, String> {
    if args.len() != def.key.len() {
        let names: Vec<&str> = def
            .key
            .iter()
            .map(|&i| def.columns[i].name.as_str())
            .collect();
        return Err(format!(
            "{}: the key is {} value{} ({}), and {} {} given",
            def.label(),
            names.len(),
            if names.len() == 1 { "" } else { "s" },
            names.join(", "),
            args.len(),
            if args.len() == 1 { "was" } else { "were" }
        ));
    }
    def.key
        .iter()
        .zip(args)
        .map(|(&i, v)| {
            let c = &def.columns[i];
            cell_from_lua(def, c, v).and_then(|cell| {
                cell.key()
                    .ok_or_else(|| format!("{}: key column `{}` has no value", def.label(), c.name))
            })
        })
        .collect()
}

/// `row` as a new Lua table, by column name: nulls and the character column left out.
pub fn row_to_lua(
    lua: &Lua,
    def: &StoreDef,
    row: &[Cell],
) -> silvermere_script::mlua::Result<Table> {
    let t = lua.create_table()?;
    for (i, (c, cell)) in def.columns.iter().zip(row).enumerate() {
        if Some(i) == def.character {
            continue;
        }
        let v = cell_to_lua(lua, cell)?;
        t.raw_set(c.name.as_str(), v)?;
    }
    Ok(t)
}

fn cell_to_lua(lua: &Lua, cell: &Cell) -> silvermere_script::mlua::Result<Value> {
    Ok(match cell {
        Cell::Null => Value::Nil,
        Cell::Int(n) => Value::Integer(*n),
        Cell::Float(f) => Value::Number(*f),
        Cell::Text(s) => Value::String(lua.create_string(s)?),
        Cell::Bool(b) => Value::Boolean(*b),
        Cell::Json(j) => silvermere_script::saved::json_to_lua(lua, j)?,
    })
}

/// A key as Lua: the value alone for a key of one column, else a list of them.
pub fn key_to_lua(lua: &Lua, key: &[KeyCell]) -> silvermere_script::mlua::Result<Value> {
    if let [one] = key {
        return cell_to_lua(lua, &one.cell());
    }
    let t = lua.create_table()?;
    for (i, k) in key.iter().enumerate() {
        t.raw_set(i + 1, cell_to_lua(lua, &k.cell())?)?;
    }
    Ok(Value::Table(t))
}

/// A column default as `pg_get_expr` writes it, when it's a plain value: `0`, `-1`, `1.5`,
/// `true`, `'text'::character varying`, `'{}'::jsonb`, `NULL::text`. `None` for anything
/// else (`now()`, `nextval(...)`).
pub fn default_of_postgres(expr: &str, ty: ColType) -> Option<Cell> {
    let mut e = expr.trim();
    while let Some(inner) = e.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        e = inner.trim();
    }
    if e.starts_with("NULL") {
        return Some(Cell::Null);
    }
    // a quoted literal, with its cast
    let literal = if let Some(rest) = e.strip_prefix('\'') {
        let mut out = String::new();
        let mut chars = rest.chars().peekable();
        loop {
            match chars.next()? {
                '\'' if chars.peek() == Some(&'\'') => {
                    chars.next();
                    out.push('\'');
                }
                '\'' => break,
                c => out.push(c),
            }
        }
        let tail: String = chars.collect();
        if !(tail.is_empty() || tail.starts_with("::")) {
            return None;
        }
        out
    } else {
        e.split("::").next()?.trim().to_string()
    };
    match ty {
        ColType::Int { min, max } => literal
            .parse::<i64>()
            .ok()
            .filter(|n| (min..=max).contains(n))
            .map(Cell::Int),
        ColType::Float => literal.parse::<f64>().ok().map(Cell::Float),
        ColType::Bool => match literal.as_str() {
            "true" => Some(Cell::Bool(true)),
            "false" => Some(Cell::Bool(false)),
            _ => None,
        },
        ColType::Text { .. } => e.starts_with('\'').then_some(Cell::Text(literal)),
        ColType::Json => serde_json::from_str(&literal).ok().map(Cell::Json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str, ty: ColType, not_null: bool) -> Column {
        Column {
            name: name.into(),
            ty,
            sql_type: String::new(),
            not_null,
            default: None,
            default_unusable: false,
        }
    }

    fn def() -> StoreDef {
        let mut flags = col(
            "status_flags",
            ColType::Int {
                min: i64::MIN,
                max: i64::MAX,
            },
            true,
        );
        flags.default = Some(Cell::Int(0));
        StoreDef {
            pack: "quest_tracker".into(),
            name: "progress".into(),
            schema: "quest_tracker".into(),
            columns: vec![
                col(
                    "pack_id",
                    ColType::Int {
                        min: i64::from(i32::MIN),
                        max: i64::from(i32::MAX),
                    },
                    true,
                ),
                col("quest_key", ColType::Text { max_chars: Some(8) }, true),
                col(
                    "character_id",
                    ColType::Int {
                        min: i64::MIN,
                        max: i64::MAX,
                    },
                    true,
                ),
                flags,
                col("status_json", ColType::Json, false),
            ],
            key: vec![0, 1],
            character: Some(2),
            row_max: 200,
            store_max: 1000,
        }
    }

    #[test]
    fn types_come_from_postgres_names() {
        assert_eq!(
            ColType::of_postgres("varchar", 12),
            Some(ColType::Text { max_chars: Some(8) })
        );
        assert_eq!(
            ColType::of_postgres("varchar", -1),
            Some(ColType::Text { max_chars: None })
        );
        assert_eq!(ColType::of_postgres("numeric", -1), None);
        assert!(!ColType::Float.keyable() && ColType::Bool.keyable());
    }

    #[test]
    fn defaults_are_read_when_they_are_plain_values() {
        let int = ColType::Int {
            min: i64::from(i32::MIN),
            max: i64::from(i32::MAX),
        };
        assert_eq!(default_of_postgres("0", int), Some(Cell::Int(0)));
        assert_eq!(
            default_of_postgres("'-1'::integer", int),
            Some(Cell::Int(-1))
        );
        assert_eq!(default_of_postgres("(-1)", int), Some(Cell::Int(-1)));
        assert_eq!(
            default_of_postgres("false", ColType::Bool),
            Some(Cell::Bool(false))
        );
        assert_eq!(
            default_of_postgres(
                "'it''s'::character varying",
                ColType::Text { max_chars: Some(9) }
            ),
            Some(Cell::Text("it's".into()))
        );
        assert_eq!(
            default_of_postgres("'{\"a\": 1}'::jsonb", ColType::Json),
            Some(Cell::Json(serde_json::json!({"a": 1})))
        );
        assert_eq!(
            default_of_postgres("NULL::text", ColType::Text { max_chars: None }),
            Some(Cell::Null)
        );
        assert_eq!(
            default_of_postgres("now()", ColType::Text { max_chars: None }),
            None
        );
        assert_eq!(default_of_postgres("nextval('x_seq'::regclass)", int), None);
    }

    #[test]
    fn rows_are_checked_against_the_columns() {
        let lua = Lua::new();
        let d = def();
        let row = |code: &str| {
            let t: Table = lua.load(code).eval().unwrap();
            row_from_lua(&d, &t)
        };
        let ok =
            row("{ pack_id = 1, quest_key = 'orchole1', status_json = { kills = 3 } }").unwrap();
        assert_eq!(ok[2], Cell::Null, "the character column is the server's");
        assert_eq!(ok[3], Cell::Int(0), "a left-out column takes its default");
        assert_eq!(ok[4], Cell::Json(serde_json::json!({"kills": 3})));
        let err = |code: &str| row(code).unwrap_err();
        assert!(
            err("{ pack_id = 1, quest_key = 'toolongkey' }")
                .contains("is 10 characters, and the most is 8")
        );
        assert!(err("{ pack_id = 1 }").contains("`quest_key`: has no value, and it's NOT NULL"));
        assert!(err("{ pack_id = 'one', quest_key = 'a' }").contains("an integer, not \"one\""));
        assert!(err("{ pack_id = 3000000000, quest_key = 'a' }").contains("out of its range"));
        assert!(
            err("{ pack_id = 1, quest_key = 'a', qest = 1 }").contains("there's no column `qest`")
        );
        assert!(
            err("{ pack_id = 1, quest_key = 'a', character_id = 5 }")
                .contains("silvermere fills in")
        );
        assert!(
            err("{ pack_id = 1, quest_key = 'a', status_json = { print } }").contains("a function")
        );
    }

    #[test]
    fn the_store_keeps_rows_by_key_within_the_limits() {
        let d = def();
        let mut s = Store::new(d);
        let a = Some(AccountId(7));
        let row = |k: &str, flags: i64| {
            vec![
                Cell::Int(1),
                Cell::Text(k.into()),
                Cell::Null,
                Cell::Int(flags),
                Cell::Null,
            ]
        };
        assert!(matches!(s.put(a, row("a", 1)), Ok(RowOp::Upsert(_))));
        s.put(a, row("b", 2)).unwrap();
        s.put(Some(AccountId(8)), row("a", 3)).unwrap();
        let key = [KeyCell::Int(1), KeyCell::Text("a".into())];
        assert_eq!(s.get(a, &key).unwrap()[3], Cell::Int(1));
        assert_eq!(s.rows(a).count(), 2);
        assert_eq!(s.rows(Some(AccountId(8))).count(), 1);
        // a loaded row never replaces one already in memory
        s.load(a, row("a", 99));
        assert_eq!(s.get(a, &key).unwrap()[3], Cell::Int(1));
        assert_eq!(
            s.delete(a, &key),
            Some(RowOp::Delete(vec![Cell::Int(1), Cell::Text("a".into())]))
        );
        assert_eq!(s.delete(a, &key), None);
        s.forget(AccountId(8));
        assert_eq!(s.rows(Some(AccountId(8))).count(), 0);
        // the limits
        let big = vec![
            Cell::Int(1),
            Cell::Text("c".into()),
            Cell::Null,
            Cell::Int(0),
            Cell::Json(serde_json::json!("x".repeat(300))),
        ];
        assert!(s.put(a, big).unwrap_err().contains("row_kb"));
        let before = s.bytes(a);
        let mut n = 0;
        let e = loop {
            n += 1;
            let r = vec![
                Cell::Int(n),
                Cell::Text("k".into()),
                Cell::Null,
                Cell::Int(0),
                Cell::Json(serde_json::json!("y".repeat(100))),
            ];
            if let Err(e) = s.put(a, r) {
                break e;
            }
        };
        assert!(
            e.contains("store_mb") && s.bytes(a) > before && s.bytes(a) <= 1000,
            "{e}"
        );
    }
}
