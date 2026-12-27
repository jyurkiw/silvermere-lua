//! The values that aren't plain numbers and words: Lua, another record, and a text.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::de::value::MapAccessDeserializer;
use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

/// Something written in Lua because it isn't just data: a function that decides or does
/// something, or a value that's worked out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Logic {
    /// The Lua file and the name in what it returns: `bees.sting` is `sting` of `bees.lua`, and
    /// `fights.queen.enter` is `enter` of `fights/queen.lua`. `commons:bees.sting` is another pack's.
    pub lua: String,
    /// Why it's in Lua, or what it does, for whoever reads the JSON. The game doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    /// The lines it says, by names of your own. The function is called with these first, as a
    /// table, and then with what it's always called with. A `%s` or `%d` is for the Lua to fill.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, Text>,
}

impl Logic {
    /// The value of a field that takes a function.
    pub(crate) fn block(&self) -> Value {
        json!({ "$lua": self.lua, "$function": true, "$texts": self.texts })
    }
}

/// Another record. A stock one is its number (`68`). A pack's is its name: `"honeycomb"` for
/// this pack's own, `"commons:honeycomb"` for another pack's. `{ "lua": "venom.STING" }` is one
/// that Lua works out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Ref {
    Number(i64),
    Name(String),
    Lua(Logic),
}

impl Ref {
    /// The value for a definition: a number, or a mark the server turns into one.
    pub(crate) fn value(&self, kind: &str) -> Value {
        match self {
            Ref::Number(n) => json!(n),
            Ref::Lua(l) => json!({ "$lua": l.lua }),
            Ref::Name(n) => json!({ "$id": [kind, n] }),
        }
    }
}

const RECORD: &str = "a record: a stock number (68), a pack record's name (\"honeycomb\", \
                      \"commons:honeycomb\") or { \"lua\": \"file.NAME\" }";

impl<'de> Deserialize<'de> for Ref {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Ref;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(RECORD)
            }
            fn visit_i64<E: Error>(self, n: i64) -> Result<Ref, E> {
                Ok(Ref::Number(n))
            }
            fn visit_u64<E: Error>(self, n: u64) -> Result<Ref, E> {
                i64::try_from(n).map(Ref::Number).map_err(E::custom)
            }
            fn visit_str<E: Error>(self, s: &str) -> Result<Ref, E> {
                let word = |w: &str, more: &str| {
                    !w.is_empty()
                        && w.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || more.contains(c))
                };
                let good = match s.split_once(':') {
                    Some((pack, name)) => word(pack, "-") && word(name, ""),
                    None => word(s, ""),
                };
                if good {
                    Ok(Ref::Name(s.to_string()))
                } else {
                    Err(E::custom(format!("`{s}` isn't {RECORD}")))
                }
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Ref, A::Error> {
                let l = Logic::deserialize(MapAccessDeserializer::new(map))?;
                if !l.texts.is_empty() {
                    return Err(A::Error::custom(
                        "`texts` are for a function: this is a record",
                    ));
                }
                Ok(Ref::Lua(l))
            }
        }
        d.deserialize_any(V)
    }
}

/// A text: one string, or a list of lines to keep as they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Text {
    One(String),
    Lines(Vec<String>),
}

impl Text {
    pub(crate) fn joined(&self) -> String {
        match self {
            Text::One(s) => s.clone(),
            Text::Lines(l) => l.join("\n"),
        }
    }

    /// Its lines: a list's as they are, a string's words filled into lines of `width`.
    pub(crate) fn lines(&self, width: usize) -> Vec<String> {
        let one = match self {
            Text::Lines(l) => return l.clone(),
            Text::One(s) => s,
        };
        let mut lines: Vec<String> = Vec::new();
        for word in one.split_whitespace() {
            match lines.last_mut() {
                Some(l) if l.len() + 1 + word.len() <= width => {
                    l.push(' ');
                    l.push_str(word);
                }
                _ => lines.push(word.to_string()),
            }
        }
        lines
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Text;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a text: a string, or a list of lines")
            }
            fn visit_str<E: Error>(self, s: &str) -> Result<Text, E> {
                Ok(Text::One(s.to_string()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Text, A::Error> {
                let mut lines = Vec::new();
                while let Some(l) = seq.next_element()? {
                    lines.push(l);
                }
                Ok(Text::Lines(lines))
            }
        }
        d.deserialize_any(V)
    }
}

/// Whether a line asks for no more than the game gives it. One `%s` too many prints nothing,
/// and nobody would be told. `args` is what the game fills them with, in order.
pub(crate) fn check_line(at: &str, line: &str, args: &[&str]) -> Result<(), String> {
    let asked = line.replace("%%", "").matches('%').count();
    if asked <= args.len() {
        return Ok(());
    }
    Err(format!(
        "{at} asks for {asked} things (%s or %d), and the game has {}: {}",
        args.len(),
        args.join(", ")
    ))
}
