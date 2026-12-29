//! Writing a record: fields in the types' order, and a list or object on one line where it fits.

use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

/// The longest line, when there's a way to break it.
const WIDTH: usize = 100;

/// JSON that keeps its fields' order.
enum Tree {
    Leaf(String),
    List(Vec<Tree>),
    Map(Vec<(String, Tree)>),
}

pub(crate) fn write<T: Serialize>(record: &T) -> String {
    let tree: Tree = serde_json::to_string(record)
        .and_then(|s| serde_json::from_str(&s))
        .expect("a record is always JSON");
    let mut out = String::new();
    // the record itself is always opened out, a field to a line
    open(&tree, 0, &mut out);
    out.push('\n');
    out
}

fn quoted(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn flat(t: &Tree) -> String {
    let join = |parts: Vec<String>| parts.join(", ");
    match t {
        Tree::Leaf(s) => s.clone(),
        Tree::List(l) => format!("[{}]", join(l.iter().map(flat).collect())),
        Tree::Map(m) if m.is_empty() => "{}".into(),
        Tree::Map(m) => format!(
            "{{ {} }}",
            join(
                m.iter()
                    .map(|(k, v)| format!("{}: {}", quoted(k), flat(v)))
                    .collect()
            )
        ),
    }
}

/// `t` where `used` columns of its line are taken.
fn put(t: &Tree, indent: usize, used: usize, out: &mut String) {
    let line = flat(t);
    // a list of objects always gets a line for each: they're what's compared in a change
    let rows = matches!(t, Tree::List(l) if l.iter().any(|x| matches!(x, Tree::Map(_))));
    if matches!(t, Tree::Leaf(_)) || (!rows && used + line.chars().count() < WIDTH) {
        out.push_str(&line);
    } else {
        open(t, indent, out);
    }
}

fn open(t: &Tree, indent: usize, out: &mut String) {
    let (ends, parts): (_, Vec<(String, &Tree)>) = match t {
        Tree::Leaf(s) => return out.push_str(s),
        Tree::List(l) => (['[', ']'], l.iter().map(|v| (String::new(), v)).collect()),
        Tree::Map(m) => (
            ['{', '}'],
            m.iter()
                .map(|(k, v)| (format!("{}: ", quoted(k)), v))
                .collect(),
        ),
    };
    let pad = "  ".repeat(indent + 1);
    out.push(ends[0]);
    for (i, (key, v)) in parts.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        out.push_str(&pad);
        out.push_str(key);
        if key == "\"rows\": " && matches!(v, Tree::List(l) if l.len() > 1) {
            // it's only a drawing with its rows under each other
            open(v, indent + 1, out);
        } else {
            put(v, indent + 1, pad.len() + key.chars().count(), out);
        }
    }
    out.push('\n');
    out.push_str(&"  ".repeat(indent));
    out.push(ends[1]);
}

impl<'de> Deserialize<'de> for Tree {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Tree;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_bool<E>(self, b: bool) -> Result<Tree, E> {
                Ok(Tree::Leaf(b.to_string()))
            }
            fn visit_i64<E>(self, n: i64) -> Result<Tree, E> {
                Ok(Tree::Leaf(n.to_string()))
            }
            fn visit_u64<E>(self, n: u64) -> Result<Tree, E> {
                Ok(Tree::Leaf(n.to_string()))
            }
            fn visit_f64<E>(self, n: f64) -> Result<Tree, E> {
                Ok(Tree::Leaf(serde_json::json!(n).to_string()))
            }
            fn visit_str<E>(self, s: &str) -> Result<Tree, E> {
                Ok(Tree::Leaf(quoted(s)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Tree, A::Error> {
                let mut l = Vec::new();
                while let Some(v) = a.next_element()? {
                    l.push(v);
                }
                Ok(Tree::List(l))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Tree, A::Error> {
                let mut m = Vec::new();
                while let Some(e) = a.next_entry()? {
                    m.push(e);
                }
                Ok(Tree::Map(m))
            }
        }
        d.deserialize_any(V)
    }
}
