//! Saved values (`sm.saved`): turning a Lua value into the text kept in the database, and
//! back (design/script-store.md).
//!
//! A value is a type letter and its text: `s` a string, `i` an integer, `f` a float, `b1` or
//! `b0` a boolean, and `j` a table as JSON. A list (keys `1..n`) is a JSON array and a table
//! with string keys a JSON object. Reading gives a new table each time, so changing what was
//! read changes nothing until it's saved again.

use mlua::{Lua, Table, Value};
use serde_json::{Map, Number, Value as Json};

/// The most an encoded value may be by default, in bytes.
pub const MAX_VALUE: usize = 64 * 1024;

/// How much the scripts may save (`[scripts.store]`), in bytes. A total counts each key as
/// stored (with its pack's name) and its encoded value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// One encoded value.
    pub value: usize,
    /// One pack's values for one character (a loose script's bare keys count as one pack).
    pub per_character: usize,
    /// One pack's values for the whole world.
    pub per_world: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            value: MAX_VALUE,
            per_character: 256 * 1024,
            per_world: 4 * 1024 * 1024,
        }
    }
}

/// `bytes` for people: whole KiB when it is, bytes otherwise.
pub fn size_text(bytes: usize) -> String {
    if bytes >= 1024 && bytes.is_multiple_of(1024) {
        format!("{} KiB", bytes / 1024)
    } else {
        format!("{bytes} bytes")
    }
}

/// How deep tables may nest.
pub const MAX_DEPTH: usize = 16;

/// The text for `value`, or `None` for nil (which removes the key). The error says what
/// can't be saved and where in the value it is (`pet.knows[2]`), or that the text would be
/// longer than `max` bytes.
pub fn encode(value: &Value, max: usize) -> Result<Option<String>, String> {
    let text = match value {
        Value::Nil => return Ok(None),
        Value::Boolean(b) => if *b { "b1" } else { "b0" }.to_string(),
        Value::Integer(n) => format!("i{n}"),
        Value::Number(f) => {
            if !f.is_finite() {
                return Err("a number that isn't finite can't be saved".into());
            }
            format!("f{f:?}")
        }
        Value::String(s) => format!("s{}", text_of(s, "")?),
        Value::Table(t) => {
            let mut seen = Vec::new();
            let json = to_json(t, "", 0, &mut seen)?;
            format!("j{json}")
        }
        other => return Err(format!("a {} can't be saved", other.type_name())),
    };
    if text.len() > max {
        return Err(format!(
            "the value is {} bytes, and the most is {} ([scripts.store] value_kb)",
            text.len(),
            size_text(max)
        ));
    }
    Ok(Some(text))
}

/// The value `text` holds, as a new Lua value. Text that isn't a saved value reads as nil.
pub fn decode(lua: &Lua, text: &str) -> mlua::Result<Value> {
    let Some(tag) = text.chars().next() else {
        return Ok(Value::Nil);
    };
    let rest = &text[tag.len_utf8()..];
    Ok(match tag {
        's' => Value::String(lua.create_string(rest)?),
        'b' => Value::Boolean(rest == "1"),
        'i' => rest.parse().map_or(Value::Nil, Value::Integer),
        'f' => rest.parse().map_or(Value::Nil, Value::Number),
        'j' => match serde_json::from_str::<Json>(rest) {
            Ok(json) => from_json(lua, &json)?,
            Err(_) => Value::Nil,
        },
        _ => Value::Nil,
    })
}

/// `value` as JSON, by the same rules as a saved table (lists, string-keyed tables, no
/// handles, cycles or gaps, at most [`MAX_DEPTH`] deep); `at` names where it is in errors
/// (`progress.status_json`). Nil is JSON null.
pub fn lua_to_json(value: &Value, at: &str) -> Result<Json, String> {
    match value {
        Value::Nil => Ok(Json::Null),
        other => item(other, at, 0, &mut Vec::new()),
    }
}

/// `json` as a new Lua value: null is nil, an array a list, an object a table.
pub fn json_to_lua(lua: &Lua, json: &Json) -> mlua::Result<Value> {
    from_json(lua, json)
}

fn text_of(s: &mlua::LuaString, at: &str) -> Result<String, String> {
    s.to_str()
        .map(|s| s.to_string())
        .map_err(|_| format!("{}a string that isn't UTF-8 can't be saved", place(at)))
}

/// `at pet.knows[2]: ` for an error inside a table, nothing at the top.
fn place(at: &str) -> String {
    if at.is_empty() {
        String::new()
    } else {
        format!("at {at}: ")
    }
}

fn to_json(t: &Table, at: &str, depth: usize, seen: &mut Vec<usize>) -> Result<Json, String> {
    if depth >= MAX_DEPTH {
        return Err(format!("{}tables nest deeper than {MAX_DEPTH}", place(at)));
    }
    if t.metatable().is_some() {
        return Err(format!(
            "{}a table with a metatable (a player or monster handle, or an object) can't be \
             saved; save its id instead",
            place(at)
        ));
    }
    let ptr = t.to_pointer() as usize;
    if seen.contains(&ptr) {
        return Err(format!(
            "{}a table that contains itself can't be saved",
            place(at)
        ));
    }
    seen.push(ptr);
    let mut ints: Vec<(i64, Value)> = Vec::new();
    let mut strs: Vec<(String, Value)> = Vec::new();
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair.map_err(|e| e.to_string())?;
        match k {
            Value::Integer(n) => ints.push((n, v)),
            Value::String(s) => strs.push((text_of(&s, at)?, v)),
            other => {
                return Err(format!(
                    "{}a {} key can't be saved: keys are strings, or 1, 2, 3... for a list",
                    place(at),
                    other.type_name()
                ));
            }
        }
    }
    let json = match (ints.is_empty(), strs.is_empty()) {
        (true, true) => Json::Array(Vec::new()),
        (false, true) => {
            ints.sort_by_key(|(n, _)| *n);
            if ints
                .iter()
                .enumerate()
                .any(|(i, (n, _))| *n != i as i64 + 1)
            {
                return Err(format!(
                    "{}a list has a gap: its keys must be 1, 2, 3... with none missing",
                    place(at)
                ));
            }
            let mut list = Vec::with_capacity(ints.len());
            for (n, v) in &ints {
                list.push(item(v, &format!("{at}[{n}]"), depth, seen)?);
            }
            Json::Array(list)
        }
        (true, false) => {
            let mut map = Map::new();
            for (k, v) in &strs {
                let inner = if at.is_empty() {
                    k.clone()
                } else {
                    format!("{at}.{k}")
                };
                map.insert(k.clone(), item(v, &inner, depth, seen)?);
            }
            Json::Object(map)
        }
        (false, false) => {
            return Err(format!(
                "{}a table with both string keys and list keys can't be saved",
                place(at)
            ));
        }
    };
    seen.pop();
    Ok(json)
}

fn item(v: &Value, at: &str, depth: usize, seen: &mut Vec<usize>) -> Result<Json, String> {
    Ok(match v {
        Value::Boolean(b) => Json::Bool(*b),
        Value::Integer(n) => Json::Number(Number::from(*n)),
        Value::Number(f) => Json::Number(
            Number::from_f64(*f)
                .ok_or_else(|| format!("{}a number that isn't finite can't be saved", place(at)))?,
        ),
        Value::String(s) => Json::String(text_of(s, at)?),
        Value::Table(t) => to_json(t, at, depth + 1, seen)?,
        other => {
            return Err(format!(
                "{}a {} can't be saved",
                place(at),
                other.type_name()
            ));
        }
    })
}

fn from_json(lua: &Lua, json: &Json) -> mlua::Result<Value> {
    Ok(match json {
        Json::Null => Value::Nil,
        Json::Bool(b) => Value::Boolean(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Integer(i),
            None => Value::Number(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(s) => Value::String(lua.create_string(s)?),
        Json::Array(list) => {
            let t = lua.create_table_with_capacity(list.len(), 0)?;
            for (i, v) in list.iter().enumerate() {
                t.raw_set(i + 1, from_json(lua, v)?)?;
            }
            Value::Table(t)
        }
        Json::Object(map) => {
            let t = lua.create_table_with_capacity(0, map.len())?;
            for (k, v) in map {
                t.raw_set(k.as_str(), from_json(lua, v)?)?;
            }
            Value::Table(t)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(lua: &Lua, code: &str) -> Result<Option<String>, String> {
        let v: Value = lua.load(code).eval().unwrap();
        encode(&v, MAX_VALUE)
    }

    #[test]
    fn the_value_limit_is_the_callers() {
        let lua = Lua::new();
        let v: Value = lua.load("string.rep('x', 100)").eval().unwrap();
        assert!(encode(&v, 101).is_ok());
        let e = encode(&v, 100).unwrap_err();
        assert!(e.contains("101 bytes") && e.contains("value_kb"), "{e}");
        assert_eq!(size_text(64 * 1024), "64 KiB");
        assert_eq!(size_text(100), "100 bytes");
    }

    #[test]
    fn scalars_keep_todays_letters() {
        let lua = Lua::new();
        assert_eq!(enc(&lua, "'Aegis'").unwrap().as_deref(), Some("sAegis"));
        assert_eq!(enc(&lua, "12").unwrap().as_deref(), Some("i12"));
        assert_eq!(enc(&lua, "0.25").unwrap().as_deref(), Some("f0.25"));
        assert_eq!(enc(&lua, "true").unwrap().as_deref(), Some("b1"));
        assert_eq!(enc(&lua, "nil").unwrap(), None);
        // rows written by the old Lua encoder, `%.17g`, still read
        let v = decode(&lua, "f0.10000000000000001").unwrap();
        assert_eq!(v, Value::Number(0.1));
        assert_eq!(decode(&lua, "x?").unwrap(), Value::Nil);
    }

    #[test]
    fn tables_round_trip_with_lists_maps_ints_and_floats() {
        let lua = Lua::new();
        let text = enc(
            &lua,
            "{ name = 'Grey', hp = 30, speed = 1.0, knows = { 'attack', 'stay' }, \
               nested = { deep = { true, false } }, empty = {} }",
        )
        .unwrap()
        .unwrap();
        assert!(text.starts_with("j{"), "{text}");
        assert!(
            text.contains("\"speed\":1.0") && text.contains("\"hp\":30"),
            "{text}"
        );
        let back = decode(&lua, &text).unwrap();
        lua.globals().set("v", back).unwrap();
        let ok: bool = lua
            .load(
                "return v.name == 'Grey' and math.type(v.hp) == 'integer' and v.hp == 30 \
                 and math.type(v.speed) == 'float' and #v.knows == 2 and v.knows[2] == 'stay' \
                 and v.nested.deep[1] == true and v.nested.deep[2] == false \
                 and next(v.empty) == nil",
            )
            .eval()
            .unwrap();
        assert!(ok);
    }

    #[test]
    fn reading_twice_gives_two_tables() {
        let lua = Lua::new();
        let a = decode(&lua, "j[1,2]").unwrap();
        let b = decode(&lua, "j[1,2]").unwrap();
        let (Value::Table(a), Value::Table(b)) = (a, b) else {
            panic!()
        };
        assert_ne!(a.to_pointer(), b.to_pointer());
    }

    #[test]
    fn what_cant_be_saved_is_named_with_where() {
        let lua = Lua::new();
        let err = |code: &str| enc(&lua, code).unwrap_err();
        assert!(err("print").contains("a function can't be saved"));
        assert!(
            err("{ pet = { knows = { 'a', print } } }").contains("at pet.knows[2]: a function")
        );
        assert!(err("{ 1, 2, [4] = 4 }").contains("a list has a gap"));
        assert!(err("{ 1, x = 2 }").contains("both string keys and list keys"));
        assert!(err("{ [true] = 1 }").contains("a boolean key"));
        assert!(err("setmetatable({}, {})").contains("save its id instead"));
        assert!(
            err("(function() local t = {} t.me = t return t end)()").contains("contains itself")
        );
        assert!(err("0/0").contains("isn't finite"));
        assert!(err("{ x = 1/0 }").contains("at x: a number that isn't finite"));
        let deep = format!("{}1{}", "{".repeat(17), "}".repeat(17));
        assert!(err(&deep).contains("nest deeper than 16"));
        assert!(enc(&lua, &format!("{}1{}", "{".repeat(16), "}".repeat(16))).is_ok());
        assert!(err("string.rep('x', 70000)").contains("and the most is 64 KiB"));
    }
}
