//! Packs: folders of scripts under `scripts/packs/<name>/`, each with a `pack.toml`.
//!
//! A pack's record names belong to it: `sm.id.item('mjolnir')` in a file of the `weapons`
//! pack is `weapons:mjolnir` in `ids.lock`, so two packs can each name a record the same.
//! A file's pack is the folder it's in (see [`pack_of`]). The manifest says which script
//! API the pack needs ([`API_VERSION`]) and which other packs it depends on; [`read_packs`]
//! checks both before anything runs.
//!
//! ```toml
//! name = "armsman"
//! version = "1.2.0"
//! description = "The Armsman: tactics and maneuvers"
//! requires = ">=1"
//! depends = ["armsman-weapons"]
//! origin = "github.com/jyurkiw/silvermere-modules"   # the repository that publishes it
//!
//! [settings]                      # the pack's own settings, read with sm.settings()
//! change_rounds = 5
//!
//! [data]                          # pack tables: a database space of the pack's own
//! db_support = true
//! username = "armsman_db_user"    # PostgreSQL role; default {pack}_db_user
//! schema_name = "armsman"         # PostgreSQL schema; default {pack}
//! database = "any"                # or "postgres"
//!
//! [data.stores]
//! cargo = { key = "id" }                          # load = "memory", the default
//! quests = { key = ["pack_id", "quest_key"] }     # a key of several columns
//! journals = { key = "entry", load = "character", character = "character_id" }
//!
//! [db]
//! echo = ["rooms", "room_exits"]  # or "all": copies of silvermere's content tables
//! ```
//!
//! A dependency may also ask for its tables: `{ name = "caravans", tables = "read" }`.
//! Pack tables are designed in silvermere-modules' `systems/pack_tables/design/pack_tables.md`.

use std::path::Path;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The script API this build gives. Bumped when a hook or API call changes in a way that
/// breaks scripts written for the version before; a pack names the versions it works with
/// in `requires`.
pub const API_VERSION: u32 = 1;

/// The folder under the scripts directory that holds packs.
pub const PACKS_DIR: &str = "packs";

/// The pack a script belongs to: `packs/<name>/...` is in pack `name`; any other path
/// (a loose script) is in none.
pub fn pack_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(PACKS_DIR)?.strip_prefix('/')?;
    let (name, file) = rest.split_once('/')?;
    (!name.is_empty() && !file.is_empty()).then_some(name)
}

/// Whether `name` is a good pack name: lower-case letters, digits, `_` and `-`, starting
/// with a letter, at most 48 characters.
pub fn valid_pack_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && name.len() <= 48
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// A pack's `pack.toml`.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub description: String,
    /// The script API versions the pack works with.
    pub requires: Requires,
    /// The packs it needs.
    pub depends: Vec<Depend>,
    /// The repository that publishes the pack, `host/path` (`github.com/owner/repo`), when
    /// the manifest says. Recorded only for now: packs named by their origin are designed in
    /// design/pack-namespaces.md.
    pub origin: Option<String>,
    /// `[settings]`: the pack's own settings, which its scripts read with `sm.settings()`
    /// and a sysop may change.
    pub settings: toml::Table,
    /// `[data]` and `[db]`: the pack's tables, when it asks for a space (`db_support`).
    pub tables: Option<Tables>,
}

/// A pack another one needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Depend {
    /// By name, from the same place the pack came from.
    Name(String),
    /// A table: the name, and where to get it or what of its tables this pack uses.
    Full {
        name: String,
        source: Option<String>,
        tables: Option<TableAccess>,
    },
}

impl Depend {
    pub fn name(&self) -> &str {
        match self {
            Depend::Name(n) | Depend::Full { name: n, .. } => n,
        }
    }

    /// Where to get it, when the manifest says.
    pub fn source(&self) -> Option<&str> {
        match self {
            Depend::Full {
                source: Some(s), ..
            } => Some(s),
            _ => None,
        }
    }

    /// What of its tables this pack uses, when the manifest says.
    pub fn tables(&self) -> Option<TableAccess> {
        match self {
            Depend::Full { tables, .. } => *tables,
            Depend::Name(_) => None,
        }
    }
}

/// `tables = "read"` or `"write"` on a dependency: the access to its stores and tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TableAccess {
    Read,
    Write,
}

/// `database` in `[data]`: the databases the pack's SQL is written for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DatabaseNeed {
    /// PostgreSQL or SQLite.
    #[default]
    Any,
    /// PostgreSQL only.
    Postgres,
}

/// A store's load level: when its rows are in memory. Ordered, so the pack's level is the
/// highest of its stores'.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoadLevel {
    /// Every row, loaded at start.
    #[default]
    Memory,
    /// A character's rows, loaded when they enter and dropped when they leave.
    Character,
}

/// One `[data.stores]` entry: the store is the table of the same name in the pack's schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreSpec {
    /// The columns a row is keyed by, in order (`key = "id"` or `key = ["a", "b"]`). For a
    /// character-level store, within the character.
    pub key: Vec<String>,
    pub load: LoadLevel,
    /// A character-level store's column holding the character (`characters.id`), filled
    /// in by silvermere; `None` at the memory level.
    pub character: Option<String>,
}

/// `[db] echo`: which of silvermere's content tables the pack gets copies of.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Echo {
    #[default]
    None,
    /// The tables named.
    Tables(Vec<String>),
    /// Every table in [`ECHO_TABLES`].
    All,
}

impl Echo {
    /// The tables copied, in [`ECHO_TABLES`]'s order.
    pub fn tables(&self) -> Vec<&'static str> {
        match self {
            Echo::None => Vec::new(),
            Echo::All => ECHO_TABLES.to_vec(),
            Echo::Tables(t) => ECHO_TABLES
                .iter()
                .copied()
                .filter(|e| t.iter().any(|n| n == e))
                .collect(),
        }
    }
}

/// Silvermere's content tables, the ones `[db] echo` may copy: the tables that describe the
/// world, never accounts, characters or live state.
pub const ECHO_TABLES: &[&str] = &[
    "rooms",
    "room_exits",
    "room_placed_items",
    "items",
    "item_abilities",
    "item_classes",
    "item_races",
    "item_negates",
    "monsters",
    "monster_abilities",
    "monster_attacks",
    "monster_items",
    "monster_spells",
    "spells",
    "spell_abilities",
    "classes",
    "class_abilities",
    "races",
    "race_abilities",
    "shops",
    "shop_items",
    "actions",
    "action_texts",
    "messages",
    "text_blocks",
    "help_topics",
];

/// A pack's tables: `[data]` with `db_support = true`, and `[db]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tables {
    /// The PostgreSQL role, `{pack}_db_user` unless set (a `-` in the pack's name is `_`).
    pub username: String,
    /// The PostgreSQL schema, `{pack}` unless set (`-` as `_`).
    pub schema_name: String,
    pub database: DatabaseNeed,
    /// `[data.stores]`, by name.
    pub stores: BTreeMap<String, StoreSpec>,
    pub echo: Echo,
}

impl Tables {
    /// The pack's load level: the highest of its stores', `memory` with none.
    pub fn load(&self) -> LoadLevel {
        self.stores
            .values()
            .map(|s| s.load)
            .max()
            .unwrap_or_default()
    }
}

/// Whether `name` can be a PostgreSQL role, schema, table or column name without quoting:
/// lower-case letters, digits and `_`, starting with a letter or `_`, at most 63 bytes, and
/// not starting `pg_`, which PostgreSQL keeps for itself.
pub fn valid_sql_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c == '_')
        && name.len() <= 63
        && !name.starts_with("pg_")
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// `requires`: the script API versions a pack works with, `">=1"` or `">=1, <3"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requires {
    /// The lowest version, inclusive.
    pub at_least: u32,
    /// The first version it doesn't work with, if any.
    pub below: Option<u32>,
}

impl Requires {
    /// Reads `">=N"`, optionally followed by `", <M"`.
    pub fn parse(text: &str) -> Result<Requires, String> {
        let bad = || format!("requires = \"{text}\": write it like \">=1\" or \">=1, <3\"");
        let mut at_least = None;
        let mut below = None;
        for part in text.split(',').map(str::trim) {
            if let Some(n) = part.strip_prefix(">=") {
                at_least = Some(n.trim().parse::<u32>().map_err(|_| bad())?);
            } else if let Some(n) = part.strip_prefix('<') {
                below = Some(n.trim().parse::<u32>().map_err(|_| bad())?);
            } else {
                return Err(bad());
            }
        }
        let at_least = at_least.ok_or_else(bad)?;
        if below.is_some_and(|b| b <= at_least) {
            return Err(bad());
        }
        Ok(Requires { at_least, below })
    }

    /// Whether `version` is one of them.
    pub fn allows(&self, version: u32) -> bool {
        version >= self.at_least && self.below.is_none_or(|b| version < b)
    }
}

impl std::fmt::Display for Requires {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, ">={}", self.at_least)?;
        if let Some(b) = self.below {
            write!(f, ", <{b}")?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    requires: String,
    #[serde(default)]
    depends: Vec<RawDepend>,
    #[serde(default)]
    origin: Option<String>,
    #[serde(default)]
    settings: toml::Table,
    #[serde(default)]
    data: Option<RawData>,
    #[serde(default)]
    db: Option<RawDb>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawDepend {
    Name(String),
    Full(toml::Table),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawData {
    #[serde(default)]
    db_support: bool,
    username: Option<String>,
    schema_name: Option<String>,
    #[serde(default)]
    database: Option<String>,
    #[serde(default)]
    stores: BTreeMap<String, RawStore>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStore {
    key: RawKey,
    #[serde(default)]
    load: Option<String>,
    #[serde(default)]
    character: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawKey {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDb {
    #[serde(default)]
    echo: Option<toml::Value>,
}

/// One `depends` entry: a name, or `{ name, source, tables }`.
fn depend(raw: RawDepend) -> Result<Depend, String> {
    let mut t = match raw {
        RawDepend::Name(n) => return Ok(Depend::Name(n)),
        RawDepend::Full(t) => t,
    };
    let text = |t: &mut toml::Table, key: &str| -> Result<Option<String>, String> {
        match t.remove(key) {
            None => Ok(None),
            Some(toml::Value::String(s)) => Ok(Some(s)),
            Some(_) => Err(format!("depends: `{key}` is text")),
        }
    };
    let name = text(&mut t, "name")?.ok_or("depends: a table entry needs `name`")?;
    let source = text(&mut t, "source")?;
    let tables = match text(&mut t, "tables")?.as_deref() {
        None => None,
        Some("read") => Some(TableAccess::Read),
        Some("write") => Some(TableAccess::Write),
        Some(other) => {
            return Err(format!(
                "depends: `{name}`: tables = \"{other}\": it's \"read\" or \"write\""
            ));
        }
    };
    if let Some(key) = t.keys().next() {
        return Err(format!(
            "depends: `{name}`: unknown key `{key}` (name, source and tables are known)"
        ));
    }
    Ok(Depend::Full {
        name,
        source,
        tables,
    })
}

/// `[data]` and `[db]`, for the pack `pack`: `None` unless `db_support = true`. Without it
/// the rest is ignored.
fn tables(pack: &str, data: Option<RawData>, db: Option<RawDb>) -> Result<Option<Tables>, String> {
    let Some(data) = data.filter(|d| d.db_support) else {
        return Ok(None);
    };
    let base = pack.replace('-', "_");
    let username = data.username.unwrap_or_else(|| format!("{base}_db_user"));
    let schema_name = data.schema_name.unwrap_or(base);
    for (key, v) in [("username", &username), ("schema_name", &schema_name)] {
        if !valid_sql_name(v) {
            return Err(format!(
                "[data] {key} = \"{v}\": lower-case letters, digits and _, starting with a letter, at most 63, not starting pg_"
            ));
        }
    }
    let database = match data.database.as_deref() {
        None | Some("any") => DatabaseNeed::Any,
        Some("postgres") => DatabaseNeed::Postgres,
        Some(other) => {
            return Err(format!(
                "[data] database = \"{other}\": it's \"any\" or \"postgres\""
            ));
        }
    };
    let mut stores = BTreeMap::new();
    for (name, s) in data.stores {
        if !valid_sql_name(&name) {
            return Err(format!(
                "[data.stores] `{name}`: a store name is lower-case letters, digits and _, starting with a letter"
            ));
        }
        let key = match s.key {
            RawKey::One(k) => vec![k],
            RawKey::Many(ks) => ks,
        };
        if key.is_empty() {
            return Err(format!(
                "[data.stores] {name}: key names at least one column"
            ));
        }
        for (i, k) in key.iter().enumerate() {
            if !valid_sql_name(k) {
                return Err(format!(
                    "[data.stores] {name}: key: \"{k}\" isn't a column name"
                ));
            }
            if key[..i].contains(k) {
                return Err(format!("[data.stores] {name}: key: \"{k}\" is there twice"));
            }
        }
        let load = match s.load.as_deref() {
            None | Some("memory") => LoadLevel::Memory,
            Some("character") => LoadLevel::Character,
            Some(other) => {
                return Err(format!(
                    "[data.stores] {name}: load = \"{other}\": it's \"memory\" or \"character\""
                ));
            }
        };
        let character = match (load, s.character) {
            (LoadLevel::Memory, None) => None,
            (LoadLevel::Memory, Some(_)) => {
                return Err(format!(
                    "[data.stores] {name}: character = only goes with load = \"character\""
                ));
            }
            (LoadLevel::Character, None) => {
                return Err(format!(
                    "[data.stores] {name}: a character-level store names the column holding the character: character = \"character_id\""
                ));
            }
            (LoadLevel::Character, Some(c)) => {
                if !valid_sql_name(&c) {
                    return Err(format!(
                        "[data.stores] {name}: character = \"{c}\" isn't a column name"
                    ));
                }
                if key.contains(&c) {
                    return Err(format!(
                        "[data.stores] {name}: \"{c}\" is the character column, so it isn't part of key (silvermere adds it)"
                    ));
                }
                Some(c)
            }
        };
        stores.insert(
            name,
            StoreSpec {
                key,
                load,
                character,
            },
        );
    }
    let echo = match db.and_then(|d| d.echo) {
        None => Echo::None,
        Some(toml::Value::String(s)) if s == "all" => Echo::All,
        Some(toml::Value::Array(list)) => {
            let mut names = Vec::new();
            for v in list {
                let toml::Value::String(n) = v else {
                    return Err("[db] echo: a list of table names, or \"all\"".into());
                };
                if !ECHO_TABLES.contains(&n.as_str()) {
                    return Err(format!(
                        "[db] echo: `{n}` isn't one of silvermere's content tables, so it can't be copied (see docs/pack-tables.md)"
                    ));
                }
                if !names.contains(&n) {
                    names.push(n);
                }
            }
            Echo::Tables(names)
        }
        Some(_) => return Err("[db] echo: a list of table names, or \"all\"".into()),
    };
    Ok(Some(Tables {
        username,
        schema_name,
        database,
        stores,
        echo,
    }))
}

impl Manifest {
    /// Reads a `pack.toml`'s text.
    pub fn parse(text: &str) -> Result<Manifest, String> {
        let raw: RawManifest = toml::from_str(text).map_err(|e| e.message().to_string())?;
        if !valid_pack_name(&raw.name) {
            return Err(format!(
                "name = \"{}\": a pack name is lower-case letters, digits, _ and -, starting with a letter",
                raw.name
            ));
        }
        let depends = raw
            .depends
            .into_iter()
            .map(depend)
            .collect::<Result<Vec<_>, _>>()?;
        for d in &depends {
            if !valid_pack_name(d.name()) {
                return Err(format!("depends: `{}` is not a pack name", d.name()));
            }
        }
        Ok(Manifest {
            requires: Requires::parse(&raw.requires)?,
            tables: tables(&raw.name, raw.data, raw.db)?,
            name: raw.name,
            version: raw.version,
            description: raw.description,
            depends,
            origin: raw.origin,
            settings: raw.settings,
        })
    }
}

/// Reads every pack under `<dir>/packs/` and checks it can run here: each folder has a
/// `pack.toml` naming the folder, works with [`API_VERSION`], and finds the packs it
/// depends on installed, with no `depends` cycle. Returns the manifests in load order
/// (each after the packs it depends on, otherwise by name), or every problem found. No
/// `packs` folder is no packs.
pub fn read_packs(dir: &Path) -> Result<Vec<Manifest>, Vec<String>> {
    let root = dir.join(PACKS_DIR);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Ok(Vec::new());
    };
    let mut packs = Vec::new();
    let mut problems = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let folder = entry.file_name().to_string_lossy().into_owned();
        if folder.starts_with('.') {
            continue;
        }
        let at = format!("{PACKS_DIR}/{folder}");
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            problems.push(format!("{at}: {PACKS_DIR}/ holds only pack folders"));
            continue;
        }
        names.push(folder.clone());
        let text = match std::fs::read_to_string(entry.path().join("pack.toml")) {
            Ok(t) => t,
            Err(_) => {
                problems.push(format!("{at}: no pack.toml"));
                continue;
            }
        };
        match Manifest::parse(&text) {
            Ok(m) if m.name != folder => problems.push(format!(
                "{at}/pack.toml: name = \"{}\", but the folder is `{folder}`",
                m.name
            )),
            Ok(m) => packs.push(m),
            Err(e) => problems.push(format!("{at}/pack.toml: {e}")),
        }
    }
    for m in &packs {
        if !m.requires.allows(API_VERSION) {
            problems.push(format!(
                "{PACKS_DIR}/{}: needs script API {}, and this silvermere has {API_VERSION}",
                m.name, m.requires
            ));
        }
        for d in &m.depends {
            if !names.iter().any(|n| n == d.name()) {
                problems.push(format!(
                    "{PACKS_DIR}/{}: needs pack `{}`, which isn't installed",
                    m.name,
                    d.name()
                ));
            }
        }
    }
    let packs = match dependency_order(packs) {
        Ok(p) => p,
        Err(cycle) => {
            problems.push(cycle);
            Vec::new()
        }
    };
    problems.sort();
    if problems.is_empty() {
        Ok(packs)
    } else {
        Err(problems)
    }
}

/// `packs` in load order: each after every pack in its `depends`, so a pack that changes
/// what another defined runs after it. Packs with no dependency between them stay in name
/// order. A `depends` naming a pack that isn't there is skipped ([`read_packs`] reports it).
/// A cycle is an error naming it.
fn dependency_order(mut packs: Vec<Manifest>) -> Result<Vec<Manifest>, String> {
    use std::collections::{BTreeMap, BTreeSet};
    packs.sort_by(|a, b| a.name.cmp(&b.name));
    let installed: BTreeSet<String> = packs.iter().map(|p| p.name.clone()).collect();
    // each pack's dependencies still to place
    let mut waiting: BTreeMap<String, BTreeSet<String>> = packs
        .iter()
        .map(|p| {
            let deps = p
                .depends
                .iter()
                .map(|d| d.name().to_string())
                .filter(|d| installed.contains(d) && *d != p.name)
                .collect();
            (p.name.clone(), deps)
        })
        .collect();
    let mut order: Vec<String> = Vec::with_capacity(packs.len());
    // the first pack (by name) with nothing left to wait for, each time: a stable order
    while let Some(next) = waiting
        .iter()
        .find(|(_, deps)| deps.is_empty())
        .map(|(name, _)| name.clone())
    {
        waiting.remove(&next);
        for deps in waiting.values_mut() {
            deps.remove(&next);
        }
        order.push(next);
    }
    if !waiting.is_empty() {
        return Err(cycle_problem(&waiting));
    }
    let mut by_name: BTreeMap<String, Manifest> =
        packs.into_iter().map(|p| (p.name.clone(), p)).collect();
    Ok(order.iter().filter_map(|n| by_name.remove(n)).collect())
}

/// The problem for packs left waiting on each other: one cycle among them, spelled out
/// (`a -> b -> a`), so the sysop sees which `depends` to break.
fn cycle_problem(
    waiting: &std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
) -> String {
    // every pack left waits on another left, so following the first dependency of each
    // must come back to a pack already on the path
    let start = waiting.keys().next().expect("a cycle has packs");
    let mut path: Vec<&String> = vec![start];
    loop {
        let last = path[path.len() - 1];
        let next = waiting[last]
            .iter()
            .next()
            .expect("a pack left waiting has a dependency left");
        if let Some(i) = path.iter().position(|p| *p == next) {
            let mut cycle: Vec<&str> = path[i..].iter().map(|s| s.as_str()).collect();
            cycle.push(next);
            return format!(
                "{PACKS_DIR}/{next}: packs depend on each other ({}), so none of them can load first",
                cycle.join(" -> ")
            );
        }
        path.push(next);
    }
}

/// Each pack's `pack.toml` under `<dir>/packs/`, as a source (`packs/<name>/pack.toml`, its
/// text), so the loader has the packs' settings before any script runs
/// ([`crate::load_sources`]). Folders without one are left out ([`read_packs`] reports them).
pub fn manifest_sources(dir: &Path) -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(dir.join(PACKS_DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let folder = e.file_name().to_string_lossy().into_owned();
            if folder.starts_with('.') {
                return None;
            }
            let text = std::fs::read_to_string(e.path().join(MANIFEST)).ok()?;
            Some((format!("{PACKS_DIR}/{folder}/{MANIFEST}"), text))
        })
        .collect();
    out.sort();
    out
}

/// The name a pack's stores' rows go by among the sources ([`crate::load_sources`]). The
/// server makes it from the database; there's no such file in a pack.
pub const STORED_ROWS: &str = "stored_rows.json";

/// The source that carries `pack`'s stores' rows at the server's start: `rows` is an object by
/// store name, each a list of rows by column name.
pub fn stored_rows_source(pack: &str, rows: &serde_json::Value) -> (String, String) {
    (
        format!("{PACKS_DIR}/{pack}/{STORED_ROWS}"),
        rows.to_string(),
    )
}

/// The pack whose stores' rows `path` carries, if it does.
pub fn stored_rows_of(path: &str) -> Option<&str> {
    let (pack, file) = path
        .strip_prefix(PACKS_DIR)?
        .strip_prefix('/')?
        .split_once('/')?;
    (file == STORED_ROWS).then_some(pack)
}

/// The manifest's file name.
pub const MANIFEST: &str = "pack.toml";

/// The pack whose manifest `path` is (`packs/<name>/pack.toml`), if it is one.
pub fn manifest_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(PACKS_DIR)?.strip_prefix('/')?;
    let name = rest.strip_suffix(MANIFEST)?.strip_suffix('/')?;
    (!name.is_empty() && !name.contains('/')).then_some(name)
}
