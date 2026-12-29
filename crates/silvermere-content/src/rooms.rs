//! An area's rooms one by one: `rooms`, beside or in place of a drawing. Each has its own place in
//! the world and its own ways out, so a road may wind as it likes and a room may be anywhere.

use std::collections::BTreeMap;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::value::MapAccessDeserializer;
use serde::de::{Error, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::kinds::{Area, Direction, Place, PlainLair, Room, WayTexts, blocks};
use crate::records::{Define, MonsterType, fields, message, text};
use crate::refs::{Logic, Ref, Text, check_line};

/// What happens at a way out. Each is called with `ctx`, then the player or monster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WayLogic {
    /// Somebody searches for it. `true` finds it, `false` doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_search: Option<Logic>,
    /// Somebody has found it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Logic>,
    /// Somebody is about to go through. `false`, or a line, stops them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_pass: Option<Logic>,
    /// Somebody has gone through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_pass: Option<Logic>,
}

/// How a door is when nobody has touched it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Lock {
    Open,
    Closed,
    Locked,
}

/// A door in a way out. Both rooms have it: the one on the other side gives it too, with the same fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Door {
    /// `closed` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<Lock>,
    /// The item that unlocks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Ref>,
    /// Added to the chance to bash it or pick its lock: -20 is harder, and -250 all but hopeless. One above 0
    /// never locks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bonus: Option<i64>,
    /// How many steps it stays open once somebody has opened it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_steps: Option<i64>,
}

/// Why nobody fights in a room: a line for whoever tries, or `true` for none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Peaceful {
    Yes(bool),
    Told(Text),
}

impl<'de> Deserialize<'de> for Peaceful {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Bool(b) => Ok(Peaceful::Yes(b)),
            v => serde_json::from_value(v).map(Peaceful::Told),
        }
        .map_err(D::Error::custom)
    }
}

/// A way out that's more than a direction: hidden, a door, taken by words of its own, or with lines of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Way {
    /// The room it leads to: a name of the pack's, or a room of the game's own as `1/47`.
    pub to: String,
    /// Nobody sees it until they find it with SEARCH.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Added to the chance that a search finds it, -100 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_bonus: Option<i64>,
    /// There's a door in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door: Option<Door>,
    /// What to type to take it, one to three lines such as `go path`. It's never listed among the ways out,
    /// and it needs `texts`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Lines for taking it, in place of the plain ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texts: Option<WayTexts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<WayLogic>,
}

impl Way {
    /// It as an exit of the room `from`, and in `out` the messages it needs.
    pub(crate) fn exit(
        &self,
        from: &str,
        dir: Direction,
        out: &mut Vec<Define>,
    ) -> Result<Value, String> {
        let dir = dir.word();
        let at = |what: &str| format!("the way {dir} from `{from}`: {what}");
        let more =
            special(self.door.as_ref(), self.hidden, self.search_bonus).map_err(|e| at(&e))?;
        if more.is_some() && (!self.words.is_empty() || self.texts.is_some()) {
            return Err(at("a hidden way, or a door, has no `words` or `texts`"));
        }
        let mut e = more.unwrap_or_else(|| json!({}));
        e["to"] = target(&self.to);
        if self.words.len() > 3 {
            return Err(at("`words` are three at most"));
        }
        if let Some(t) = &self.texts {
            check_line(&at("you"), &t.you, &[])?;
            check_line(&at("leaves"), &t.leaves, &["the player"])?;
            check_line(&at("arrives"), &t.arrives, &["the player"])?;
            let name = format!("{from}_{dir}");
            let way = if self.words.is_empty() {
                e["type"] = json!("action");
                name
            } else {
                let words = format!("{name}_words");
                out.push(Define {
                    what: "message",
                    fields: json!({ "id": words, "texts": self.words }),
                });
                e["type"] = json!("text");
                e["words"] = Ref::Name(words).value("message");
                format!("{name}_way")
            };
            let texts = [t.you.clone(), t.leaves.clone(), t.arrives.clone()];
            e["message"] = message(out, way, texts);
        } else if !self.words.is_empty() {
            return Err(at("one with `words` needs `texts`"));
        }
        if let Some(on) = &self.on {
            e["on"] = Value::Object(blocks(on).into_iter().collect());
            if e.get("type").is_none() {
                e["type"] = json!("normal");
            }
        }
        Ok(e)
    }
}

/// Where a way out leads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Exit {
    /// A plain way: a room of the pack's by name, or one of the game's own as `1/47`.
    To(String),
    Way(Box<Way>),
}

impl Exit {
    /// The room it leads to.
    pub fn to(&self) -> &str {
        match self {
            Exit::To(to) => to,
            Exit::Way(w) => &w.to,
        }
    }

    /// Whether the room's description may name it.
    fn listed(&self) -> bool {
        match self {
            Exit::To(_) => true,
            Exit::Way(w) => !w.hidden && w.words.is_empty(),
        }
    }
}

impl<'de> Deserialize<'de> for Exit {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Exit;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a way out: a room's name, a room of the game's own (\"1/47\"), or { \"to\": ... }",
                )
            }
            fn visit_str<E: Error>(self, s: &str) -> Result<Exit, E> {
                Ok(Exit::To(s.to_string()))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Exit, A::Error> {
                Way::deserialize(MapAccessDeserializer::new(map)).map(|w| Exit::Way(Box::new(w)))
            }
        }
        d.deserialize_any(V)
    }
}

/// A room's ways out by direction, in the order the file has them: that's the order its description
/// names them in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Exits(pub Vec<(Direction, Exit)>);

impl Exits {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for Exits {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (dir, exit) in &self.0 {
            m.serialize_entry(dir, exit)?;
        }
        m.end()
    }
}

impl<'de> Deserialize<'de> for Exits {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Exits;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("the ways out, { \"north\": \"a_room\" }")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Exits, A::Error> {
                let mut out: Vec<(Direction, Exit)> = Vec::new();
                while let Some((dir, exit)) = map.next_entry::<Direction, Exit>()? {
                    if out.iter().any(|(d, _)| *d == dir) {
                        return Err(A::Error::custom(format!("two ways {}", dir.word())));
                    }
                    out.push((dir, exit));
                }
                Ok(Exits(out))
            }
        }
        d.deserialize_map(V)
    }
}

impl JsonSchema for Exits {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Exits".into()
    }
    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        BTreeMap::<String, Exit>::json_schema(g)
    }
}

/// The sentence at the end of a description that names the ways out. A hidden way isn't named, nor one
/// taken by words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaysText {
    /// The sentence. The first `%s` is the verb, the second the ways: `The road %s to the %s.`
    pub text: String,
    /// The verb for one way or two, and the one for more.
    pub verbs: [String; 2],
    /// Between two ways: `, the ` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub between: Option<String>,
    /// Before the last: `, and the ` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
}

impl WaysText {
    fn say(&self, ways: &[String]) -> Result<String, String> {
        if self.text.matches("%s").count() != 2 || self.text.matches('%').count() != 2 {
            return Err(format!(
                "`ways`: `{}` needs two %s, the verb and the ways",
                self.text
            ));
        }
        let Some((last, first)) = ways.split_last() else {
            return Ok(String::new());
        };
        let mut list = first.join(self.between.as_deref().unwrap_or(", the "));
        if !first.is_empty() {
            list.push_str(self.last.as_deref().unwrap_or(", and the "));
        }
        list.push_str(last);
        let verb = &self.verbs[usize::from(ways.len() > 2)];
        let said = self.text.replacen("%s", verb, 1).replacen("%s", &list, 1);
        Ok(format!(" {said}"))
    }
}

/// What the game itself spawns in a room, now and then while players are in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Spawn {
    /// The type of monster that spawns here and may wander in.
    pub group: MonsterType,
    /// The least and most `genindex` of those that spawn. Both 0: nothing does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<[i64; 2]>,
    /// The one monster that spawns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monster: Option<Ref>,
    /// The most at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<i64>,
    /// Minutes after a kill until the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<i64>,
}

/// A monster of a list to draw from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Chance {
    pub monster: Ref,
    /// How often it's drawn against the others: 1 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<i64>,
}

/// Monsters that are here whenever a player is: a shop's keeper, a gate's guards. Each round of combat it
/// fills up from the list, until it holds one for each player, from `least` to `most`. Needs the
/// pack `commons`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Arena {
    /// The type of monster that may wander in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<MonsterType>,
    /// One of each of these is here before any from `monsters`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub always: Vec<Ref>,
    /// What it draws from: those in `always` when left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monsters: Vec<Chance>,
    /// 1 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub least: Option<i64>,
    pub most: i64,
    /// The most that come in one round: 1 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_round: Option<i64>,
    /// Minutes after a kill until the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<i64>,
}

/// A lair drawn anew each time: empty until a player walks in, and drawn again when all it held are
/// dead and `delay` minutes have passed. Needs the pack `commons`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Den {
    /// The type of monster that may wander in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<MonsterType>,
    /// One of each of these is always in it, counted in `count`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub always: Vec<Ref>,
    pub monsters: Vec<Chance>,
    /// At most half of it, rounded up, are of these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub few: Vec<Ref>,
    /// How many it holds, and how often against the others: `{ "2": 1, "3": 2 }` is 2, or twice as often 3.
    pub count: BTreeMap<String, i64>,
    /// Minutes after the last one's death until it may fill again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<i64>,
    /// How often it holds anything, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chance: Option<i64>,
    /// Called with nothing: it fills only when this answers `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<Logic>,
}

/// A monster of a lair with a budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Drawn {
    pub monster: Ref,
    /// How often it's drawn against the others: 1 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<i64>,
    /// What one takes from the budget, in place of what's worked out from its record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<i64>,
    /// The most of them the lair has at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<i64>,
}

/// A monster of a lair with a budget: its name alone, or with more about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum LairMonster {
    One(Ref),
    Drawn(Drawn),
}

impl<'de> Deserialize<'de> for LairMonster {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ Value::Object(_) => serde_json::from_value(v).map(LairMonster::Drawn),
            v => serde_json::from_value(v).map(LairMonster::One),
        }
        .map_err(D::Error::custom)
    }
}

/// The game's own way of naming monsters: a type, and the least and most `genindex`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Band {
    pub group: MonsterType,
    pub levels: [i64; 2],
}

/// How long a lair may add monsters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Window {
    /// Seconds from the first that came.
    Seconds(i64),
    /// `false`: until the cooldown is over.
    Open(bool),
}

/// A lair that grows with the characters who walk in. The first brings `min` to `most` monsters, and each one
/// after that another or more, once, until the budget is spent: a harder monster takes more of it. When the
/// cooldown is over, all of that starts again. Needs the pack `commons`, which has what's left out here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BudgetLair {
    /// What it draws from. Give these, or `band`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monsters: Vec<LairMonster>,
    /// What it draws from, by type and `genindex`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<Band>,
    /// One of each of these comes before any other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub always: Vec<Ref>,
    /// What all its monsters may cost together. Left out: worked out from its monsters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<i64>,
    /// The fewest that come for the first character.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    /// The most that come for the first character.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<i64>,
    /// How much of the budget is open to the first, the second and each later character, in percent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shares: Vec<i64>,
    /// How often the first (0), the second and each later character brings none, in percent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub miss: Vec<i64>,
    /// How often a character brings all that their share pays for, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend: Option<i64>,
    /// Minutes from the first that came until the budget is whole again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown: Option<i64>,
    /// Seconds from the first that came in which more characters bring more. `false`: until the cooldown is
    /// over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<Window>,
    /// How often it fills by itself around those still in it when a cooldown is over, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<i64>,
    /// The most monsters at once, whatever the budget: 15 at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    /// The type of monster that may wander in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<MonsterType>,
    /// Numbers of the sum a monster's cost comes from, in place of the usual ones.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub formula: BTreeMap<String, serde_json::Number>,
    /// Called with nothing: monsters come only when this answers `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<Logic>,
}

/// The monsters that live in a room: one that grows with the characters who walk in, the name of one from the area's `lairs`, or the
/// game's own sort.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Lair {
    Named(String),
    Budget(Box<BudgetLair>),
    Plain(PlainLair),
}

impl<'de> Deserialize<'de> for Lair {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(name) => Ok(Lair::Named(name)),
            v if ["budget", "monsters", "band"]
                .iter()
                .any(|k| v.get(k).is_some()) =>
            {
                serde_json::from_value(v).map(|l| Lair::Budget(Box::new(l)))
            }
            v => serde_json::from_value(v).map(Lair::Plain),
        }
        .map_err(D::Error::custom)
    }
}

impl BudgetLair {
    /// What `commons` is told of it.
    fn told(&self) -> Value {
        let list: Vec<Value> = self
            .monsters
            .iter()
            .map(|m| match m {
                LairMonster::One(r) => json!({ "monster": r.value("monster") }),
                LairMonster::Drawn(d) => given(json!({
                    "monster": d.monster.value("monster"), "weight": d.weight, "cost": d.cost,
                    "most": d.most,
                })),
            })
            .collect();
        json!({
            "monsters": (!list.is_empty()).then_some(list),
            "band": self.band.as_ref().map(|b| json!({
                "group": b.group.number(), "minlevel": b.levels[0], "maxlevel": b.levels[1],
            })),
            "always": monsters(&self.always), "budget": self.budget, "min": self.min,
            "most": self.most, "cooldown": self.cooldown, "window": self.window, "auto": self.auto,
            "shares": (!self.shares.is_empty()).then_some(&self.shares),
            "miss": (!self.miss.is_empty()).then_some(&self.miss), "spend": self.spend,
            "limit": self.limit, "formula": (!self.formula.is_empty()).then_some(&self.formula),
            "when": self.when.as_ref().map(Logic::block),
        })
    }
}

/// A room a command may lead to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Landing {
    /// A name of the pack's on this map, or a room of the game's own as `1/2377`.
    pub room: String,
    /// How often against the others: 1 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<i64>,
}

/// What a room's command does with the word after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommandWay {
    /// Where it takes them. Left out, it only tells them something.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<Landing>,
    /// What the player sees.
    pub you: Text,
    /// What the room sees. `%s`: the player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    /// What the room they come to sees. `%s`: the player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrive: Option<String>,
    /// What the player sees once they're there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub land: Option<String>,
    /// The least and most hit points it costs them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damage: Option<[i64; 2]>,
}

/// A command of a room's own, such as JUMP. Needs the pack `commons`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoomCommand {
    /// The fewest letters of it to type: all of them when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    /// What's said when the word after it is missing or none of these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<String>,
    /// By the word after it: `east`, `sign`.
    pub ways: BTreeMap<String, CommandWay>,
}

/// A room of the game's own, written `1/47`.
pub(crate) fn stock(room: &str) -> Option<(i64, i64)> {
    let (map, room) = room.split_once('/')?;
    Some((map.parse().ok()?, room.parse().ok()?))
}

/// Another room, for an exit.
pub(crate) fn target(to: &str) -> Value {
    match stock(to) {
        Some((map, room)) => json!({ "map": map, "room": room }),
        None => json!(to),
    }
}

/// A way that's hidden or has a door, without where it leads: `None` for a plain one.
pub(crate) fn special(
    door: Option<&Door>,
    hidden: bool,
    search_bonus: Option<i64>,
) -> Result<Option<Value>, String> {
    if search_bonus.is_some() && !hidden {
        return Err("`search_bonus` is for a `hidden` one".into());
    }
    let Some(d) = door else {
        let way = json!({ "type": "hidden", "search": true, "search_bonus": search_bonus });
        return Ok(hidden.then(|| given(way)));
    };
    if hidden {
        return Err("it's `hidden` or a `door`, not both".into());
    }
    if d.lock == Some(Lock::Locked) && d.bonus.is_some_and(|b| b > 0) {
        return Err("a door with a `bonus` above 0 never locks".into());
    }
    Ok(Some(given(json!({
        "type": "door", "lock": d.lock.unwrap_or(Lock::Closed), "bonus": d.bonus,
        "open_steps": d.open_steps, "key": d.key.as_ref().map(|k| k.value("item")),
    }))))
}

/// Puts a room's or a letter's own fields in the place of those of what it's like.
fn put(all: &mut serde_json::Map<String, Value>, own: serde_json::Map<String, Value>) {
    // what lives here is one thing: its own takes the place of the other's
    let homes = ["lair", "spawn", "arena", "den"];
    if homes.iter().any(|h| own.contains_key(*h)) {
        homes.iter().for_each(|h| _ = all.remove(*h));
    }
    // and so is what it says, with all that goes with that
    if own.contains_key("desc") || own.contains_key("texts") {
        for f in ["desc", "ways", "texts", "details", "detail_pct"] {
            all.remove(f);
        }
    }
    all.extend(own);
}

/// The look `name` in `looks`, with the fields of what it's `like` under its own. `have` begins what's said
/// when there's none.
pub(crate) fn look(
    looks: &BTreeMap<String, Place>,
    name: &str,
    have: &str,
) -> Result<Place, String> {
    let find = |n: &str| looks.get(n).ok_or_else(|| format!("{have} no `{n}`"));
    let mut place = find(name)?.clone();
    let mut seen = vec![name.to_string()];
    while let Some(like) = place.like.take() {
        if seen.contains(&like) {
            return Err(format!("`{name}` is `like` itself, by way of `{like}`"));
        }
        let mut all = fields(find(&like)?, &["id"]);
        put(&mut all, fields(&place, &["like"]));
        place = serde_json::from_value(all.into()).map_err(|e| e.to_string())?;
        seen.push(like);
    }
    Ok(place)
}

/// `v` without the fields that weren't given.
fn given(v: Value) -> Value {
    match v {
        Value::Object(m) => m.into_iter().filter(|(_, v)| !v.is_null()).collect(),
        v => v,
    }
}

fn group(g: Option<MonsterType>) -> Option<i64> {
    g.map(MonsterType::number)
}

fn draws(list: &[Chance]) -> Vec<Value> {
    list.iter()
        .map(|c| json!({ "monster": c.monster.value("monster"), "weight": c.weight.unwrap_or(1) }))
        .collect()
}

fn monsters(list: &[Ref]) -> Vec<Value> {
    list.iter().map(|r| r.value("monster")).collect()
}

/// Puts what lives in a room in its fields `f`. The game's own spawning is only fields; what's
/// left is told to `commons` once the room is made, as `where_` says it: its map and its number.
fn residents(
    area: &Area,
    p: &Place,
    map: &str,
    where_: &Value,
    f: &mut Value,
    after: &mut Vec<Define>,
) -> Result<(), String> {
    let homes = [
        p.lair.is_some(),
        p.spawn.is_some(),
        p.arena.is_some(),
        p.den.is_some(),
    ];
    if homes.iter().filter(|h| **h).count() > 1 {
        return Err("give one of `lair`, `spawn`, `arena` and `den`".into());
    }
    let mut put = |more: Value| {
        if let (Value::Object(f), Value::Object(more)) = (&mut *f, given(more)) {
            f.extend(more);
        }
    };
    let budget = match &p.lair {
        Some(Lair::Budget(b)) => Some(&**b),
        Some(Lair::Named(name)) => Some(
            area.lairs
                .get(name)
                .ok_or_else(|| format!("the area's `lairs` have no `{name}`"))?,
        ),
        _ => None,
    };
    if let Some(b) = budget {
        // the game itself makes nothing here
        put(json!({
            "mongroup": group(b.group), "minlevel": 0, "maxlevel": 0,
            "maxmonsters": b.limit.unwrap_or(15),
        }));
    }
    if let Some(Lair::Plain(l)) = &p.lair {
        if l.monster.is_some() == l.levels.is_some() {
            return Err("a `lair` needs a `monster`, or `levels`".into());
        }
        put(json!({
            "room_type": "Lair", "mongroup": group(l.group).unwrap_or(1),
            "genmonster": l.monster.as_ref().map(|m| m.value("monster")), "maxmonsters": l.most,
            "minlevel": l.levels.map(|l| l[0]), "maxlevel": l.levels.map(|l| l[1]),
            "regendelay": l.delay,
        }));
    }
    if let Some(s) = &p.spawn {
        put(json!({
            "mongroup": s.group.number(), "minlevel": s.levels.map(|l| l[0]),
            "maxlevel": s.levels.map(|l| l[1]), "maxmonsters": s.most, "regendelay": s.delay,
            "genmonster": s.monster.as_ref().map(|m| m.value("monster")),
        }));
    }
    let mut tell = |what, more: Value| {
        let mut fields = where_.clone();
        if let (Value::Object(f), Value::Object(more)) = (&mut fields, given(more)) {
            f.extend(more);
        }
        after.push(Define { what, fields });
    };
    if let Some(b) = budget {
        tell("lair", b.told());
    }
    if let Some(a) = &p.arena {
        put(json!({
            "mongroup": group(a.group), "minlevel": 0, "maxlevel": 0,
            "maxmonsters": a.most, "regendelay": a.delay,
        }));
        let list = if a.monsters.is_empty() {
            let one = |r: &Ref| json!({ "monster": r.value("monster"), "weight": 1 });
            a.always.iter().map(one).collect()
        } else {
            draws(&a.monsters)
        };
        tell(
            "arena",
            json!({
                "always": monsters(&a.always), "monsters": list, "min": a.least, "max": a.most,
                "per_round": a.per_round, "delay": a.delay.is_some(),
            }),
        );
    }
    if let Some(name) = &p.den {
        let d = area
            .dens
            .get(name)
            .ok_or_else(|| format!("the area's `dens` have no `{name}`"))?;
        let mut count = Vec::new();
        for (n, weight) in &d.count {
            let n: i64 = n.parse().map_err(|_| {
                format!("the den `{name}`: `count` has `{n}`, which isn't a number")
            })?;
            count.push([n, *weight]);
        }
        let most = count.iter().map(|c| c[0]).max().unwrap_or(0);
        put(json!({
            "mongroup": group(d.group), "minlevel": 0, "maxlevel": 0, "maxmonsters": most,
        }));
        tell(
            "den",
            json!({
                "always": monsters(&d.always), "monsters": draws(&d.monsters),
                "few": monsters(&d.few), "count": count, "delay": d.delay, "chance": d.chance,
                "when": d.when.as_ref().map(Logic::block),
            }),
        );
    }
    if !p.commands.is_empty() {
        tell("room_commands", json!({ "commands": commands(p, map)? }));
    }
    Ok(())
}

fn commands(p: &Place, map: &str) -> Result<Value, String> {
    let mut out = serde_json::Map::new();
    for (word, c) in &p.commands {
        let mut ways = serde_json::Map::new();
        for (way, w) in &c.ways {
            let at = |what: &str| format!("the command {word} {way}: {what}");
            for (what, line) in [("room", &w.room), ("arrive", &w.arrive)] {
                if let Some(l) = line {
                    check_line(&at(what), l, &["the player"])?;
                }
            }
            let to: Vec<Value> =
                w.to.iter()
                    .map(|l| {
                        let mut v = target(&l.room);
                        if !v.is_object() {
                            let on = Ref::Name(map.to_string()).value("map");
                            v = json!({ "map": on, "room": { "$room": [map, l.room] } });
                        }
                        v["weight"] = json!(l.weight.unwrap_or(1));
                        v
                    })
                    .collect();
            let more = json!({
                "to": (!to.is_empty()).then_some(to), "you": w.you, "room": w.room,
                "arrive": w.arrive, "land": w.land, "damage": w.damage,
            });
            ways.insert(way.clone(), given(more));
        }
        out.insert(
            word.clone(),
            given(json!({ "min": c.min, "usage": c.usage, "ways": ways })),
        );
    }
    Ok(Value::Object(out))
}

impl Room {
    /// What the room is: its kind's fields, with its own in place of them.
    pub(crate) fn place(&self, area: &Area) -> Result<Place, String> {
        let own = fields(self, &["id", "kind", "at", "stock", "exits"]);
        let mut all = match &self.kind {
            Some(kind) => {
                let mut kind = fields(
                    &look(&area.kinds, kind, "the area's `kinds` have")?,
                    &["id"],
                );
                put(&mut kind, own);
                kind
            }
            None => own,
        };
        // one of the game's own keeps the name it has
        all.entry("name").or_insert(json!(""));
        let place: Place = serde_json::from_value(all.into()).map_err(|e| e.to_string())?;
        if place.name.is_empty() && self.stock.is_none() {
            return Err("it has no `name`, and no `kind` with one".into());
        }
        Ok(place)
    }

    /// Its description: the text, its own detail, and the ways out.
    fn desc(&self, p: &Place) -> Result<Option<String>, String> {
        let Some(d) = p.desc.as_ref() else {
            return Ok(None);
        };
        if p.detail.is_none() && p.ways.is_none() {
            return Ok(Some(d.joined()));
        }
        let mut all = d.joined();
        if let Some(more) = &p.detail {
            all.push(' ');
            all.push_str(&more.joined());
        }
        if let Some(w) = &p.ways {
            let listed = self.exits.0.iter().filter(|(_, e)| e.listed());
            let ways: Vec<String> = listed.map(|(d, _)| d.word()).collect();
            all.push_str(&w.say(&ways)?);
        }
        Ok(Some(all))
    }

    fn exits(&self, out: &mut Vec<Define>) -> Result<Value, String> {
        let mut exits = serde_json::Map::new();
        for (dir, exit) in &self.exits.0 {
            let to = match exit {
                Exit::To(to) => target(to),
                Exit::Way(w) => w.exit(&self.id, *dir, out)?,
            };
            exits.insert(dir.word(), to);
        }
        Ok(Value::Object(exits))
    }

    /// The room's definition, and what's told of it once it's made. `map` is the area's.
    pub(crate) fn defines(
        &self,
        area: &Area,
        map: &str,
        out: &mut Vec<Define>,
    ) -> Result<(), String> {
        let p = self.place(area)?;
        let map_no = Ref::Name(map.to_string()).value("map");
        let exits = self.exits(out)?;
        let (mut f, at) = match &self.stock {
            Some(s) => {
                let (m, r) = stock(s).ok_or_else(|| {
                    format!("`stock` is a room's map and number, `1/47`, not `{s}`")
                })?;
                let at = json!({ "map": m, "room": r });
                (json!({ "change": at, "exits": exits }), at)
            }
            None => {
                if self.at.is_none() {
                    return Err("it needs `at`, its place in the world".into());
                }
                let at = json!({ "map": map_no, "room": { "$room": [map, self.id] } });
                (json!({ "id": self.id, "map": map_no, "exits": exits }), at)
            }
        };
        if !p.name.is_empty() {
            f["name"] = json!(p.name);
        }
        match self.desc(&p)? {
            Some(d) => f["desc"] = json!(d),
            None if self.stock.is_none() => return Err("it has no `desc`".into()),
            None => {}
        }
        let mut after = Vec::new();
        p.fill(area, map, &self.id, &at, &mut f, out, &mut after)?;
        out.push(Define {
            what: "room",
            fields: f,
        });
        out.append(&mut after);
        Ok(())
    }
}

impl Place {
    /// The fields of a room of this look, but its name, description and ways.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fill(
        &self,
        area: &Area,
        map: &str,
        id: &str,
        at: &Value,
        f: &mut Value,
        out: &mut Vec<Define>,
        after: &mut Vec<Define>,
    ) -> Result<(), String> {
        match &self.peaceful {
            None | Some(Peaceful::Yes(false)) => {}
            Some(Peaceful::Yes(true)) => f["flags"] = json!(["Protected"]),
            Some(Peaceful::Told(t)) => {
                f["flags"] = json!(["Protected"]);
                f["protmsg"] = text(out, format!("{id}_peaceful"), t.joined());
            }
        }
        if let Some(l) = self.light {
            f["light"] = json!(l);
        }
        residents(area, self, map, at, f, after)?;
        if let Some(n) = &self.npc {
            f["specmon"] = n.value("monster");
            if f.get("maxmonsters").is_none() {
                f["maxmonsters"] = json!(1);
            }
        }
        if let Some(n) = self.most {
            f["maxmonsters"] = json!(n);
        }
        if let Some(s) = &self.shop {
            f["room_type"] = json!("Shop");
            f["shopnum"] = s.value("shop");
        }
        if let Some(t) = &self.trainer {
            f["trainer"] = t.value("shop");
        }
        let on = self.on.as_ref().map(blocks).unwrap_or_default();
        if !on.is_empty() {
            f["on"] = Value::Object(on.into_iter().collect());
        }
        Ok(())
    }
}
