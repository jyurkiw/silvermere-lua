//! Loading a directory of scripts.
//!
//! Every `*.lua` file under the directory (dot files and dot directories skipped) runs once,
//! in order of its path (a pack's files after the packs it depends on: [`script_files`]),
//! each under the load budget. A pack's records may also be JSON files, `items/<id>.json` and
//! the like ([`silvermere_content`]): those run first, as the definitions they stand for. A file can pull another in first with
//! `sm.require("classes.common")` (dots for slashes, no extension); it runs once and
//! `sm.require` returns what it returned (or `true`), the same value every later time. A
//! file that fails is reported and the rest still run, so `scripts check` lists every
//! problem at once.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use mlua::chunk::ChunkMode;
use mlua::{Function, Table, Value};
use silvermere_rules::rng::Rng;

use crate::{ScriptError, Tier, Vm};

/// The scripts a directory held, in the order they ran.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    /// Each file's path under the directory, with `/` separators.
    pub files: Vec<String>,
}

/// The files that failed, each with its error, in the order they ran.
#[derive(Debug, Default)]
pub struct LoadErrors(pub Vec<(String, ScriptError)>);

impl std::fmt::Display for LoadErrors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, (file, e)) in self.0.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{file}: {e}")?;
        }
        Ok(())
    }
}

impl std::error::Error for LoadErrors {}

/// Why a directory couldn't be read at all.
#[derive(Debug, thiserror::Error)]
#[error("scripts directory {dir}: {source}")]
pub struct DirError {
    pub dir: PathBuf,
    #[source]
    pub source: std::io::Error,
}

/// The `*.lua` files under `dir`, and the packs' records in JSON, in load order, as relative paths with `/` separators:
/// by path, except that the packs' files run pack by pack in the packs' load order
/// ([`crate::read_packs`]), so a pack runs after the packs it depends on. Loose scripts keep
/// their places. Packs that can't be read stay in path order; the start refuses them anyway.
pub fn script_files(dir: &Path) -> Result<Vec<String>, DirError> {
    let mut out = Vec::new();
    walk(dir, dir, &mut out).map_err(|source| DirError {
        dir: dir.to_path_buf(),
        source,
    })?;
    out.sort();
    if let Ok(packs) = crate::read_packs(dir) {
        let names: Vec<&str> = packs.iter().map(|p| p.name.as_str()).collect();
        in_pack_order(&mut out, &names);
    }
    Ok(out)
}

/// Puts the pack files among `files` (sorted by path) in the order of `packs`, each pack's
/// own files still by path, in the places pack files held; other files don't move.
fn in_pack_order(files: &mut [String], packs: &[&str]) {
    let rank = |f: &str| {
        crate::pack::pack_of(f).map(|p| packs.iter().position(|n| *n == p).unwrap_or(usize::MAX))
    };
    let slots: Vec<usize> = (0..files.len())
        .filter(|&i| rank(&files[i]).is_some())
        .collect();
    let mut pack_files: Vec<String> = slots.iter().map(|&i| files[i].clone()).collect();
    // stable: a pack's files keep their path order, its records in JSON before its Lua
    pack_files.sort_by_key(|f| {
        (
            rank(f),
            silvermere_content::Kind::of(f).map_or(u8::MAX, |k| k as u8),
        )
    });
    for (slot, f) in slots.into_iter().zip(pack_files) {
        files[slot] = f;
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            walk(root, &path, out)?;
        } else {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let parts: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            let rel = parts.join("/");
            if rel.ends_with(".lua") || silvermere_content::Kind::of(&rel).is_some() {
                out.push(rel);
            }
        }
    }
    Ok(())
}

/// Reads and runs every script under `dir` into `vm`.
pub fn load_dir(
    vm: &Vm,
    dir: &Path,
    rng: &mut dyn Rng,
) -> Result<Result<Loaded, LoadErrors>, DirError> {
    let files = script_files(dir)?;
    let mut sources = crate::pack::manifest_sources(dir);
    for f in &files {
        let text = std::fs::read_to_string(dir.join(f)).map_err(|source| DirError {
            dir: dir.join(f),
            source,
        })?;
        sources.push((f.clone(), text));
    }
    Ok(load_sources(vm, &sources, rng))
}

/// Runs `sources` (path, text) into `vm`, in the order given.
pub fn load_sources(
    vm: &Vm,
    sources: &[(String, String)],
    rng: &mut dyn Rng,
) -> Result<Loaded, LoadErrors> {
    let runner = match install_require(vm, sources) {
        Ok(r) => r,
        Err(e) => {
            return Err(LoadErrors(vec![(
                "(loader)".into(),
                ScriptError::from_lua(&e, 0),
            )]));
        }
    };
    let mut loaded = Loaded::default();
    let mut errors = LoadErrors::default();
    // the packs' manifests first: their settings are there before any script runs
    let mut settings = PackSettings::default();
    for (path, text) in sources {
        let Some(pack) = crate::pack::manifest_of(path) else {
            continue;
        };
        match crate::pack::Manifest::parse(text) {
            Ok(m) => {
                settings.0.insert(pack.to_string(), m.settings);
            }
            Err(e) => errors.0.push((
                path.clone(),
                ScriptError::from_lua(&mlua::Error::runtime(e), 0),
            )),
        }
    }
    // and their stores' rows, as the server read them at its start
    let mut rows = RowsAtStart::default();
    for (path, text) in sources {
        let Some(pack) = crate::pack::stored_rows_of(path) else {
            continue;
        };
        match serde_json::from_str(text) {
            Ok(stores) => {
                rows.0.insert(pack.to_string(), stores);
            }
            Err(e) => errors.0.push((
                path.clone(),
                ScriptError::from_lua(&mlua::Error::runtime(e), 0),
            )),
        }
    }
    if let Err(e) = install_rows_at_start(vm, rows) {
        errors
            .0
            .push(("(loader)".into(), ScriptError::from_lua(&e, 0)));
    }
    if let Err(e) = install_area_rooms(vm) {
        errors
            .0
            .push(("(loader)".into(), ScriptError::from_lua(&e, 0)));
    }
    if let Err(e) = install_settings(vm, settings) {
        errors
            .0
            .push(("(loader)".into(), ScriptError::from_lua(&e, 0)));
    }
    for (path, _) in sources {
        if crate::pack::manifest_of(path).is_some() || crate::pack::stored_rows_of(path).is_some() {
            continue;
        }
        match vm.call::<Value>(&runner, path.as_str(), vm.budget(Tier::Load), rng) {
            Ok(_) => loaded.files.push(path.clone()),
            // where in the loader a record's file was refused is no help to its author
            Err(ScriptError::Lua(text)) if path.ends_with(".json") => {
                let text = text.split("\nstack traceback:").next().unwrap_or_default();
                let text = text.trim_start_matches("runtime error: ").to_owned();
                errors.0.push((path.clone(), ScriptError::Lua(text)));
            }
            Err(e) => errors.0.push((path.clone(), e)),
        }
    }
    if errors.0.is_empty() {
        Ok(loaded)
    } else {
        Err(errors)
    }
}

/// Puts `sm.require` in place over `sources` and returns the function that runs one file
/// by its path.
fn install_require(vm: &Vm, sources: &[(String, String)]) -> mlua::Result<Function> {
    let lua = vm.lua();
    let src: Table = lua.create_table()?;
    for (path, text) in sources {
        src.raw_set(path.as_str(), text.as_str())?;
    }
    let paths: BTreeSet<String> = sources.iter().map(|(p, _)| p.clone()).collect();
    let compile = lua.create_function(move |lua, (path, text): (String, String)| {
        if silvermere_content::Kind::of(&path).is_some() {
            return records(lua, &path, &text, &paths);
        }
        lua.load(text)
            .set_name(format!("@{path}"))
            .set_mode(ChunkMode::Text)
            .into_function()
    })?;
    let sm: Table = match lua.globals().raw_get::<Value>("sm")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            lua.globals().raw_set("sm", t.clone())?;
            t
        }
    };
    let (require, run): (Function, Function) = lua
        .load(
            "local sources, compile = ...
             local loaded, loading, failed = {}, {}, {}
             local function run(path)
               local v = loaded[path]
               if v ~= nil then return v end
               -- run again, a failed file would redefine what it defined before its error,
               -- and the author would see 'defined twice' instead of the real problem
               local f = failed[path]
               if f ~= nil then error(path .. ' failed to load: ' .. f, 0) end
               if loading[path] then error('scripts require each other: ' .. path, 0) end
               local text = sources[path]
               if text == nil then error('no script ' .. path, 0) end
               loading[path] = true
               local prev = sm.__file
               sm.__file = path
               local ok, r = pcall(function() return compile(path, text)() end)
               sm.__file = prev
               loading[path] = nil
               if not ok and path:sub(-5) == '.json' then
                 -- its line numbers would be the loader's, not the file's
                 r = tostring(r):gsub('\\nstack traceback:.*', ''):gsub('^runtime error: ', '')
                 local at = path .. ':'
                 if r:sub(1, #at) == at then r = r:sub(#at + 1):gsub('^%d+: ', '') end
               end
               if not ok then
                 failed[path] = tostring(r)
                 error(r, 0)
               end
               if r == nil then r = true end
               loaded[path] = r
               return r
             end
             local function require(name)
               if type(name) ~= 'string' or name:find('[/\\\\]') or name:find('%.%.') then
                 error('sm.require takes a name like \"classes.common\"', 2)
               end
               return run((name:gsub('%.', '/')) .. '.lua')
             end
             return require, run",
        )
        .set_name("=silvermere.require")
        .call((src, compile))?;
    sm.raw_set("require", require)?;
    Ok(run)
}

/// A pack's record in JSON as a function that defines it, in the file's own name, so its
/// records are its pack's as a Lua file's are.
fn records(
    lua: &mlua::Lua,
    path: &str,
    text: &str,
    paths: &BTreeSet<String>,
) -> mlua::Result<Function> {
    let pack = crate::pack::pack_of(path).unwrap_or_default();
    let list = lua.create_table()?;
    let rooms = area_rooms(path, text).map_err(mlua::Error::runtime)?;
    if let Some(mut all) = lua.app_data_mut::<AreaRooms>() {
        all.0.entry(pack.to_string()).or_default().extend(rooms);
    }
    keep_shown(lua, path, text, pack);
    for d in silvermere_content::expand(path, text).map_err(mlua::Error::runtime)? {
        let mut fields = d.fields;
        if d.what == "help_page" {
            show_record(lua, &mut fields, pack).map_err(mlua::Error::runtime)?;
        }
        find_lua(&mut fields, pack, paths).map_err(mlua::Error::runtime)?;
        for (what, library) in [
            ("event", "events/events"),
            ("help_page", "help_format/help_format"),
            ("quest", "quest_tracker/tracker"),
            ("arena", "commons/areas"),
            ("den", "commons/areas"),
            ("lair", "commons/areas"),
            ("room_commands", "commons/areas"),
        ] {
            if d.what == what && !paths.contains(&format!("packs/{library}.lua")) {
                let needs = library.split('/').next().unwrap_or_default();
                return Err(mlua::Error::runtime(format!(
                    "needs the pack `{needs}`: add it to `depends` in pack.toml"
                )));
            }
        }
        let e = lua.create_table()?;
        e.raw_set("what", d.what)?;
        e.raw_set("fields", crate::saved::json_to_lua(lua, &fields)?)?;
        list.raw_push(e)?;
    }
    lua.load(include_str!("records.lua"))
        .set_name(format!("@{path}"))
        .call((list, pack))
}

/// The races and classes in JSON as their files say them, by kind, pack and name: what their help
/// pages show. Each is loaded before the topics of its pack.
#[derive(Default)]
struct Shown(std::collections::BTreeMap<(String, String, String), serde_json::Value>);

fn keep_shown(lua: &mlua::Lua, path: &str, text: &str, pack: &str) {
    use silvermere_content::{File, Kind};
    let Some(kind @ (Kind::Race | Kind::Class)) = Kind::of(path) else {
        return;
    };
    let record = match File::read(kind, text) {
        Ok(File::Race(r)) => serde_json::to_value(r),
        Ok(File::Class(c)) => serde_json::to_value(c),
        _ => return,
    };
    if let (Ok(v), Some(mut all)) = (record, lua.app_data_mut::<Shown>()) {
        let kind = if kind == Kind::Race { "race" } else { "class" };
        let id = v["id"].as_str().unwrap_or_default().to_string();
        all.0.insert((kind.into(), pack.into(), id), v);
    }
}

/// Puts the record a help page is about in place of its name.
fn show_record(lua: &mlua::Lua, page: &mut serde_json::Value, pack: &str) -> Result<(), String> {
    let word = |k: &str| page[k].as_str().unwrap_or_default().to_string();
    let (kind, name) = (word("kind"), word("record"));
    let (of, id) = name.split_once(':').unwrap_or((pack, &name));
    let key = (kind.clone(), of.to_string(), id.to_string());
    let found = lua
        .app_data_ref::<Shown>()
        .and_then(|all| all.0.get(&key).cloned());
    page["record"] = found.ok_or_else(|| {
        format!("its page shows the {kind} `{name}`, and there's no such JSON record loaded")
    })?;
    Ok(())
}

/// The rooms of each pack's areas in JSON, by pack: what `sm.area_rooms` gives.
#[derive(Default)]
struct AreaRooms(std::collections::BTreeMap<String, Vec<serde_json::Value>>);

/// The rooms the area at `path` makes; none for a file of another kind.
fn area_rooms(path: &str, text: &str) -> Result<Vec<serde_json::Value>, String> {
    use silvermere_content::{File, Kind};
    if Kind::of(path) != Some(Kind::Area) {
        return Ok(Vec::new());
    }
    let File::Area(area) = File::read(Kind::Area, text)? else {
        return Ok(Vec::new());
    };
    let map = area.map.as_deref().unwrap_or(&area.id);
    let room = |s: silvermere_content::Spot| {
        let mut r = serde_json::json!({
            "id": s.id, "area": area.id, "map": map, "name": s.place.name, "tags": s.place.tags,
        });
        if s.placed || area.at.is_some() {
            r["at"] = serde_json::json!(s.at);
        }
        r
    };
    Ok(area.spots()?.into_iter().map(room).collect())
}

/// `sm.area_rooms([pack])`: the rooms of the calling pack's areas in JSON, or another pack's, as
/// `{ id, area, map, name, tags, at }`. A pack's areas load before its Lua, and a pack it depends
/// on before it.
fn install_area_rooms(vm: &Vm) -> mlua::Result<()> {
    let lua = vm.lua();
    lua.set_app_data(AreaRooms::default());
    lua.set_app_data(Shown::default());
    let f = lua.create_function(|lua, pack: Option<String>| {
        let out = lua.create_table()?;
        if let (Some(pack), Some(all)) = (
            pack.or_else(|| crate::define::script_pack(lua)),
            lua.app_data_ref::<AreaRooms>(),
        ) {
            for room in all.0.get(&pack).into_iter().flatten() {
                out.raw_push(crate::saved::json_to_lua(lua, room)?)?;
            }
        }
        Ok(out)
    })?;
    let sm: Table = lua.globals().raw_get("sm")?;
    sm.raw_set("area_rooms", f)
}

/// Turns the text of each `{"$lua": "bees.sting"}` into the script it names and the names after
/// it: the longest part that is a script is the script.
fn find_lua(v: &mut serde_json::Value, pack: &str, paths: &BTreeSet<String>) -> Result<(), String> {
    use serde_json::{Value, json};
    match v {
        Value::Array(l) => l.iter_mut().try_for_each(|x| find_lua(x, pack, paths)),
        Value::Object(m) => {
            if let Some(Value::String(text)) = m.get("$lua") {
                let (pack, rest) = text.split_once(':').unwrap_or((pack, text));
                let words: Vec<&str> = rest.split('.').collect();
                let Some(n) = (1..=words.len()).rev().find(|&n| {
                    paths.contains(&format!("packs/{pack}/{}.lua", words[..n].join("/")))
                }) else {
                    return Err(format!(
                        "\"lua\": \"{text}\": the pack `{pack}` has no {}.lua",
                        words[..words.len().max(2) - 1].join("/")
                    ));
                };
                let from = json!({
                    "text": text,
                    "file": format!("packs.{pack}.{}", words[..n].join(".")),
                    "fields": words[n..],
                });
                m.insert("$lua".into(), from);
                return Ok(());
            }
            m.values_mut().try_for_each(|x| find_lua(x, pack, paths))
        }
        _ => Ok(()),
    }
}

/// Each pack's `[settings]`, by pack name, from the manifests among the sources.
#[derive(Default)]
struct PackSettings(std::collections::BTreeMap<String, toml::Table>);

/// `sm.settings([pack])`: a copy of the calling pack's `[settings]` (another pack's when
/// named), an empty table for a loose script or a pack without any. Kept on the Rust side,
/// so no script can change what another reads.
fn install_settings(vm: &Vm, settings: PackSettings) -> mlua::Result<()> {
    let lua = vm.lua();
    lua.set_app_data(settings);
    let f = lua.create_function(|lua, pack: Option<String>| {
        let pack = pack.or_else(|| crate::define::script_pack(lua));
        let table = pack.and_then(|p| {
            lua.app_data_ref::<PackSettings>()
                .and_then(|s| s.0.get(&p).cloned())
        });
        match table {
            Some(t) => toml_to_lua(lua, &toml::Value::Table(t)),
            None => lua.create_table().map(Value::Table),
        }
    })?;
    let sm: Table = lua.globals().raw_get("sm")?;
    sm.raw_set("settings", f)
}

/// Each pack's stores' rows as they were at the server's start: by pack, then by store, a
/// list of rows by column name.
#[derive(Default)]
struct RowsAtStart(
    std::collections::BTreeMap<String, std::collections::BTreeMap<String, Vec<serde_json::Value>>>,
);

/// `sm.__rows_at_start(name)`: what `sm.store(name):at_start()` gives, a copy of the rows the
/// calling pack's store held when the server started. The same at every load of the scripts in
/// one run, so what a definition builds from them doesn't change under a running world. An
/// empty list where there's no database to read (`scripts check`).
fn install_rows_at_start(vm: &Vm, rows: RowsAtStart) -> mlua::Result<()> {
    let lua = vm.lua();
    lua.set_app_data(rows);
    let f = lua.create_function(|lua, store: String| {
        let out = lua.create_table()?;
        let list = crate::define::script_pack(lua).and_then(|p| {
            lua.app_data_ref::<RowsAtStart>()
                .and_then(|r| r.0.get(&p).and_then(|s| s.get(&store)).cloned())
        });
        for row in list.unwrap_or_default() {
            out.raw_push(crate::saved::json_to_lua(lua, &row)?)?;
        }
        Ok(out)
    })?;
    let sm: Table = lua.globals().raw_get("sm")?;
    sm.raw_set("__rows_at_start", f)
}

/// A TOML value as Lua: strings, integers, floats and booleans as themselves, a date as its
/// text, an array as a list and a table as a table.
fn toml_to_lua(lua: &mlua::Lua, v: &toml::Value) -> mlua::Result<Value> {
    Ok(match v {
        toml::Value::String(s) => Value::String(lua.create_string(s)?),
        toml::Value::Integer(n) => Value::Integer(*n),
        toml::Value::Float(f) => Value::Number(*f),
        toml::Value::Boolean(b) => Value::Boolean(*b),
        toml::Value::Datetime(d) => Value::String(lua.create_string(d.to_string())?),
        toml::Value::Array(a) => {
            let t = lua.create_table()?;
            for (i, x) in a.iter().enumerate() {
                t.raw_set(i + 1, toml_to_lua(lua, x)?)?;
            }
            Value::Table(t)
        }
        toml::Value::Table(m) => {
            let t = lua.create_table()?;
            for (k, x) in m {
                t.raw_set(k.as_str(), toml_to_lua(lua, x)?)?;
            }
            Value::Table(t)
        }
    })
}
