//! The records, and the `sm.define` calls each stands for. The doc comments are the help an
//! editor shows beside a field: they go into the JSON Schema.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::refs::{Logic, Ref, Text, check_line};

/// The longest line of an item's description.
const ITEM_DESC_WIDTH: usize = 58;

/// One `sm.define.<what> { fields }`, or one of the few things that aren't: `event`, `quest`,
/// `arena`, `den` and `room_commands` (a library pack's), `hook` (a spell's block), `clause` (an answer's) and `stub` (a record its
/// Lua file defines).
///
/// In the fields, `{"$id": [kind, name]}` stands for the number of a pack's record,
/// `{"$room": [map, name]}` for a room's, `{"$lua": "file.NAME"}` for a value from a Lua file
/// (with `"$function": true` it has to be a function, called with `"$texts"` first),
/// `{"$clause": name}` for what the server calls an answer's function, and `{"$join": [...]}` for texts put
/// together.
#[derive(Debug, Clone, PartialEq)]
pub struct Define {
    pub what: &'static str,
    pub fields: Value,
}

/// What an item or monster does beyond its numbers, by the game's name for it: `{ "name": "MinLevel", "value": 10 }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AbilityValue {
    /// The ability, as the game names it: `MinLevel`, `Quality`, `Dodge`, ...
    #[schemars(extend("enum" = ability_names()))]
    pub name: String,
    /// How much of it. For `LinkSpell` a spell, and for `Guarded` a monster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Ref>,
}

/// Lines about an item, in place of the copied item's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemTexts {
    /// A weapon's words for a blow that hits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit: Option<Verbs>,
    /// A weapon's words for a blow that misses: `lunge at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss: Option<Verbs>,
    /// What's seen as its last use is spent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_up: Option<UsedUp>,
}

/// Words for a blow: "You `jab` the bee", "Aldric `jabs` you", "Aldric `jabs` the bee". Several,
/// with `|` between them, are picked from at random, the same one for everybody: give all three
/// as many.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Verbs {
    pub you: String,
    pub target: String,
    pub room: String,
}

/// What's seen as an item is used up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UsedUp {
    /// `%s`: the item.
    pub you: String,
    /// `%s`: the player, then the item.
    pub room: String,
}

/// An item: `items/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Item {
    /// Where an editor finds this file's schema. The game doesn't read it.
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Its name in the pack, and the file's: `badger_claw` is `badger_claw.json`. Characters'
    /// items are kept by it, so don't change it once the pack is in use.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    /// The item it starts as a copy of. Every field left out keeps that item's value.
    pub like: Ref,
    /// What it's called in the game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What LOOK shows: a string, which is filled into lines, or a list of lines (up to 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<Text>,
    /// More that LOOK shows, after `desc`, as it's laid out here: what's written on it, say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more: Option<Text>,
    /// What a lore spell tells about it, up to 3 lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lore: Option<Text>,
    /// The words for its blows, and its last use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texts: Option<ItemTexts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<i64>,
    /// Its price, in `currency`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<Currency>,
    /// How many there may be in the world; 0 is no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon_type: Option<WeaponType>,
    /// The least one hit does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mindmg: Option<i64>,
    /// The most one hit does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maxdmg: Option<i64>,
    /// The energy one swing costs: lower is faster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy: Option<i64>,
    /// The strength it takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strreq: Option<i64>,
    /// Armour class, ten times what the game shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac: Option<i64>,
    /// Damage resistance, ten times what the game shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dr: Option<i64>,
    /// The classes that may use it, up to 10.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<Ref>,
    /// What it does beyond its numbers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abilities: Vec<AbilityValue>,
    /// Words scripts can find it by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// What a blow looks like to the player it's aimed at, and to everybody else in the room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Seen {
    pub you: String,
    pub room: String,
}

/// An attack's lines. The game fills each `%s` and `%d` with the next thing it has, in the order
/// given here, and a line may stop early but not skip one.
///
/// A `swing` is the miss words of the weapon the monster holds, and nothing for one with no
/// weapon: that's why such a monster's room lines have `%s%s`, the first for nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttackTexts {
    /// It hits. `you`: monster, damage. `room`: monster, player, damage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit: Option<Seen>,
    /// Armour stops all of it. `you`: monster, swing. `room`: monster, swing, player, `his` or `her`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub armour: Option<Seen>,
    /// The player dodges. `you`: monster, swing, weapon. `room`: monster, swing, player, weapon,
    /// `he` or `she`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dodge: Option<Seen>,
    /// It misses. `you`: monster, swing, weapon. `room`: monster, swing, player, weapon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss: Option<Seen>,
}

/// One way a monster attacks. The `pct` of all of them add up to 100.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Attack {
    /// What it hits with, in one word: it names the attack's messages.
    pub name: String,
    /// The short way to write its lines, for those not in `texts`: `stings` gives "%s stings you
    /// for %d damage!" and the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verb: Option<String>,
    /// With `verb`, what it does when it doesn't hit: `dives at`. `verb` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub miss_verb: Option<String>,
    /// Its lines, word for word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texts: Option<AttackTexts>,
    /// How often it's this attack, in percent.
    #[schemars(range(min = 1, max = 100))]
    pub pct: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accuracy: Option<i64>,
    /// The least one hit does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    /// The most one hit does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    /// The energy one blow costs.
    #[schemars(range(min = 1))]
    pub energy: i64,
    /// A spell each hit casts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hitspell: Option<Ref>,
}

/// A spell a monster casts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cast {
    pub spell: Ref,
    /// The chance it casts it, in percent.
    #[schemars(range(min = 1, max = 100))]
    pub pct: i64,
    /// The level it's cast at: the monster's when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i64>,
}

/// An item a monster may have on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Carried {
    pub item: Ref,
    /// The chance it has it, in percent.
    #[schemars(range(min = 1, max = 100))]
    pub pct: i64,
    /// The charges left in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uses: Option<i64>,
}

/// The most of each coin a monster may have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Coins {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copper: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silver: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gold: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platinum: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runic: Option<i64>,
}

/// Words that make one monster differ from the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Names {
    /// Words put before its name: `angry` gives "angry bee".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    /// Words put after its name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    /// Names used in place of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replace: Vec<String>,
    /// Whether some go by the plain name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
}

/// What it says when ASKed about something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// The word asked about.
    pub keyword: String,
    pub text: Text,
    /// What it does after the text. Called with the player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Logic>,
}

/// A monster: `monsters/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Monster {
    /// Where an editor finds this file's schema. The game doesn't read it.
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Its name in the pack, and the file's: `hive_guard` is `hive_guard.json`.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    /// What it's called in the game, up to 29 letters.
    #[schemars(length(min = 1, max = 29))]
    pub name: String,
    /// What LOOK shows: a string, which is filled into lines, or a list of lines (up to 4 of 70 letters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<Text>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<Gender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment: Option<Alignment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub montype: Option<MonsterType>,
    #[schemars(range(min = 1, max = 1000))]
    pub level: i64,
    /// The experience for killing it is this times its level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exp: Option<i64>,
    #[schemars(range(min = 1, max = 32767))]
    pub maxhp: i64,
    /// The hit points it gets back at a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hpregen: Option<i64>,
    /// What it has to spend on attacks each round: 1000 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy: Option<i64>,
    /// Armour class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ac: Option<i64>,
    /// Damage resistance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dr: Option<i64>,
    /// Magic resistance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magicres: Option<i64>,
    /// Defence against a backstab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bsdefense: Option<i64>,
    /// The chance it follows somebody who leaves, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followpct: Option<i64>,
    /// The level it takes to charm it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charmlvl: Option<i64>,
    /// How well it resists charming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charmres: Option<i64>,
    /// The most alive at once; 0 is no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maxalive: Option<i64>,
    /// Hours until it comes back after dying.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regenhrs: Option<i64>,
    /// The number rooms' spawn groups pick it by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genindex: Option<i64>,
    /// Its part in a group. A leader or follower needs `group`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grouprole: Option<GroupRole>,
    /// The number its group shares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<i64>,
    /// How many follow a leader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maxfollow: Option<i64>,
    /// Whether it counts as undead.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undead: bool,
    /// Whether spells meant for friends work on it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub friendly_spells: bool,
    /// The weapon it holds, and drops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon: Option<Ref>,
    /// What it wears.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wornitem: Option<Ref>,
    /// Up to 5 ways it attacks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attacks: Vec<Attack>,
    /// Up to 5 spells it casts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spells: Vec<Cast>,
    /// The spell cast as it arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub createspell: Option<Ref>,
    /// The spell cast as it dies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deathspell: Option<Ref>,
    /// Up to 10 items it may have on it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Carried>,
    /// The most of each coin it may have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cash: Option<Coins>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abilities: Vec<AbilityValue>,
    /// The line as it walks in, with two %s: with `names`, its name and then where from
    /// ("%s arrives from %s."); without, where from comes first ("From %s, %s arrives.").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrive: Option<String>,
    /// The line as it dies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub death: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Names>,
    /// What it says to GREET.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub greeting: Option<Text>,
    /// What it says to ASK, the first keyword that fits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Answer>,
    /// Words scripts can find it by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// How a weapon is held, and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum WeaponType {
    OneHandBlunt,
    TwoHandBlunt,
    OneHandSharp,
    TwoHandSharp,
}

/// The coin a price is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Currency {
    Copper,
    Silver,
    Gold,
    Platinum,
    Runic,
}

/// `it`, `he` or `she`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Gender {
    #[serde(rename = "it")]
    It,
    #[serde(rename = "he")]
    He,
    #[serde(rename = "she")]
    She,
}

/// Where it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Alignment {
    #[serde(rename = "good")]
    Good,
    #[serde(rename = "evil")]
    Evil,
    #[serde(rename = "chaotic evil")]
    ChaoticEvil,
    #[serde(rename = "neutral")]
    Neutral,
    #[serde(rename = "lawful good")]
    LawfulGood,
    #[serde(rename = "neutral evil")]
    NeutralEvil,
    #[serde(rename = "lawful evil")]
    LawfulEvil,
}

/// What the game does with a monster: a `Lair` monster stays home, a `Wanderer` spawns about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum MonsterType {
    Lair,
    Wanderer,
    #[serde(rename = "NPC")]
    Npc,
    Living,
    Random,
    Guard,
    Group1,
    Group2,
    Group3,
    Group4,
    Group5,
    Group6,
    Group7,
    Group8,
    Group9,
    Group10,
    Group11,
    Group12,
    Group13,
    Group14,
    Group15,
    Group16,
    Group17,
    Group18,
    Group19,
    Group20,
    Group21,
    Group22,
    Group23,
    Group24,
    Group25,
    Group26,
    Group27,
    Group28,
    Group29,
    Group30,
    Arena,
    Angel,
    Quest,
}

impl MonsterType {
    /// Its number in the game's records. The types are in their order.
    pub(crate) fn number(self) -> i64 {
        self as i64
    }
}

/// Its part in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum GroupRole {
    #[serde(rename = "solo")]
    Solo,
    #[serde(rename = "leader")]
    Leader,
    #[serde(rename = "follower")]
    Follower,
    #[serde(rename = "stationary")]
    Stationary,
}

fn ability_names() -> Vec<String> {
    silvermere_types::enums::Ability::ALL
        .iter()
        .map(|a| format!("{a:?}"))
        .filter(|a| a != "None")
        .collect()
}

/// The record's fields as they'd go to `sm.define`, without `except`.
pub(crate) fn fields<T: Serialize>(record: &T, except: &[&str]) -> Map<String, Value> {
    let Ok(Value::Object(mut m)) = serde_json::to_value(record) else {
        return Map::new();
    };
    for f in ["$schema", "notes"].iter().chain(except) {
        m.remove(*f);
    }
    m
}

pub(crate) fn put_ref(m: &mut Map<String, Value>, field: &str, kind: &str, r: Option<&Ref>) {
    if let Some(r) = r {
        m.insert(field.into(), r.value(kind));
    }
}

pub(crate) fn abilities(list: &[AbilityValue]) -> Result<Value, String> {
    list.iter()
        .map(|a| {
            let kind = match a.name.to_ascii_lowercase().as_str() {
                "linkspell" => Some("spell"),
                "guarded" => Some("monster"),
                _ => None,
            };
            let value = match (&a.value, kind) {
                (None, _) => json!(0),
                (Some(Ref::Name(n)), None) => {
                    return Err(format!(
                        "ability {}: its value is a number, not `{n}`",
                        a.name
                    ));
                }
                (Some(v), k) => v.value(k.unwrap_or_default()),
            };
            Ok(json!({ "name": a.name, "value": value }))
        })
        .collect()
}

/// Adds a message to what's defined, and gives its number's mark.
pub(crate) fn message(out: &mut Vec<Define>, name: String, texts: [String; 3]) -> Value {
    let fields = json!({ "id": name, "texts": texts });
    out.push(Define {
        what: "message",
        fields,
    });
    Ref::Name(name).value("message")
}

/// Adds a text block, and gives its number's mark.
pub(crate) fn text(out: &mut Vec<Define>, name: String, text: String) -> Value {
    let fields = json!({ "id": name, "text": text });
    out.push(Define {
        what: "text",
        fields,
    });
    Ref::Name(name).value("text")
}

impl Attack {
    /// Its three messages, in the slots the game reads each line from: the hit, what armour
    /// stops (and the player's side of a dodge), and the miss (and the room's side of a dodge).
    fn messages(&self, armed: bool) -> Result<[[String; 3]; 3], String> {
        let at = |what: &str| format!("the attack `{}`: texts.{what}", self.name);
        let t = self.texts.clone().unwrap_or(AttackTexts {
            hit: None,
            armour: None,
            dodge: None,
            miss: None,
        });
        // a line that's given, or the one `verb` makes
        let seen = |what: &str,
                    given: Option<Seen>,
                    you: &[&str],
                    room: &[&str],
                    make: &dyn Fn(&str, &str) -> Seen|
         -> Result<Seen, String> {
            if let Some(s) = given {
                check_line(&at(&format!("{what}.you")), &s.you, you)?;
                check_line(&at(&format!("{what}.room")), &s.room, room)?;
                return Ok(s);
            }
            let Some(verb) = &self.verb else {
                return Err(format!(
                    "{} is missing, and there's no `verb` to make it from",
                    at(what)
                ));
            };
            if armed && what != "hit" {
                return Err(format!(
                    "{} is missing: `verb` can't make it for a monster with a `weapon`, whose own \
                     words the game puts in these lines",
                    at(what)
                ));
            }
            Ok(make(verb, self.miss_verb.as_ref().unwrap_or(verb)))
        };
        let line = |you: String, room: String| Seen { you, room };
        let hit = seen(
            "hit",
            t.hit,
            &["the monster", "the damage"],
            &["the monster", "the player", "the damage"],
            &|v, _| {
                line(
                    format!("%s {v} you for %d damage!"),
                    format!("%s {v} %s for %d damage!"),
                )
            },
        )?;
        let armour = seen(
            "armour",
            t.armour,
            &["the monster", "the weapon's miss words"],
            &[
                "the monster",
                "the weapon's miss words",
                "the player",
                "his or her",
            ],
            &|_, v| {
                line(
                    format!("%s {v} you, but your armor turns the blow!"),
                    format!("%s {v} %s%s, but their armor turns the blow!"),
                )
            },
        )?;
        let dodge = seen(
            "dodge",
            t.dodge,
            &["the monster", "the weapon's miss words", "the weapon"],
            &[
                "the monster",
                "the weapon's miss words",
                "the player",
                "the weapon",
                "he or she",
            ],
            &|_, v| {
                line(
                    format!("%s {v} you, but you dodge!"),
                    format!("%s {v} %s%s, who dodges!"),
                )
            },
        )?;
        let miss = seen(
            "miss",
            t.miss,
            &["the monster", "the weapon's miss words", "the weapon"],
            &[
                "the monster",
                "the weapon's miss words",
                "the player",
                "the weapon",
            ],
            &|_, v| {
                line(
                    format!("%s {v} you and misses!"),
                    format!("%s {v} %s%s and misses!"),
                )
            },
        )?;
        Ok([
            [hit.you, hit.room, String::new()],
            [armour.you, armour.room, dodge.you],
            [dodge.room, miss.you, miss.room],
        ])
    }
}

impl Item {
    /// The definitions it stands for.
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut out = Vec::new();
        let mut m = fields(self, &["texts", "more", "lore"]);
        put_ref(&mut m, "like", "item", Some(&self.like));
        if let Some(d) = &self.desc {
            m.insert("desc".into(), json!(d.lines(ITEM_DESC_WIDTH)));
        }
        if !self.classes.is_empty() {
            let c: Vec<Value> = self.classes.iter().map(|c| c.value("class")).collect();
            m.insert("classes".into(), json!(c));
        }
        if !self.abilities.is_empty() {
            m.insert("abilities".into(), abilities(&self.abilities)?);
        }
        if let Some(t) = &self.more {
            let n = text(&mut out, format!("{}_more", self.id), t.joined());
            m.insert("textnum".into(), n);
        }
        if let Some(t) = &self.lore {
            m.insert("hiddesc".into(), json!(t.lines(ITEM_DESC_WIDTH)));
        }
        if let Some(t) = &self.texts {
            for (field, what, v) in [("hitmsg", "hit", &t.hit), ("missmsg", "miss", &t.miss)] {
                let Some(v) = v else { continue };
                let n = v.you.split('|').count();
                if [&v.target, &v.room]
                    .iter()
                    .any(|w| w.split('|').count() != n)
                {
                    return Err(format!(
                        "texts.{what}: give `you`, `target` and `room` as many words"
                    ));
                }
                let texts = [v.you.clone(), v.target.clone(), v.room.clone()];
                let n = message(&mut out, format!("{}_{what}", self.id), texts);
                m.insert(field.into(), n);
            }
            if let Some(u) = &t.used_up {
                check_line("texts.used_up.you", &u.you, &["the item"])?;
                check_line("texts.used_up.room", &u.room, &["the player", "the item"])?;
                let texts = [u.you.clone(), u.room.clone(), String::new()];
                let n = message(&mut out, format!("{}_used_up", self.id), texts);
                m.insert("destroymsg".into(), n);
            }
        }
        out.push(Define {
            what: "item",
            fields: Value::Object(m),
        });
        Ok(out)
    }
}

impl Monster {
    /// The definitions it stands for: the messages and text blocks its words make, then the
    /// monster. Their names and order are those of `build_monster` in the commons pack, so a
    /// monster moved from Lua to JSON keeps its records.
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let id = &self.id;
        let mut out = Vec::new();
        let mut m = fields(self, &["arrive", "death", "names", "greeting", "answers"]);
        let block = |out: &mut Vec<Define>, name: String, text: Value, link: Option<Value>| {
            let mut fields = json!({ "id": name, "text": text });
            if let Some(l) = link {
                fields["link"] = l;
            }
            out.push(Define {
                what: "text",
                fields,
            });
            Ref::Name(name).value("text")
        };

        let mut attacks = Vec::new();
        for (i, a) in self.attacks.iter().enumerate() {
            if self.attacks[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "two attacks are named `{}`: their messages would clash",
                    a.name
                ));
            }
            let mut f = fields(a, &["name", "verb", "miss_verb", "texts"]);
            let name = format!("{id}_{}", a.name);
            let [own, turned, missed] = a.messages(self.weapon.is_some())?;
            f.insert("hitmsg".into(), message(&mut out, name.clone(), own));
            f.insert(
                "defmsg".into(),
                message(&mut out, format!("{name}_turned"), turned),
            );
            f.insert(
                "missmsg".into(),
                message(&mut out, format!("{name}_missed"), missed),
            );
            put_ref(&mut f, "hitspell", "spell", a.hitspell.as_ref());
            attacks.push(Value::Object(f));
        }
        if !attacks.is_empty() {
            m.insert("attacks".into(), json!(attacks));
        }
        let none = String::new;
        if let Some(line) = &self.arrive {
            check_line("arrive", line, &["its name", "where from"])?;
            let n = message(
                &mut out,
                format!("{id}_arrives"),
                [line.clone(), none(), none()],
            );
            m.insert("arrivemsg".into(), n);
        }
        if let Some(line) = &self.death {
            check_line("death", line, &[])?;
            let n = message(
                &mut out,
                format!("{id}_dies"),
                [none(), none(), line.clone()],
            );
            m.insert("deathmsg".into(), n);
        }
        if let Some(n) = &self.names {
            // B: a word before the name, A: after it, F: in its place, N: the plain name
            let mut lines: Vec<String> = Vec::new();
            for (mark, words) in [("B", &n.before), ("A", &n.after), ("F", &n.replace)] {
                lines.extend(words.iter().map(|w| format!("{mark}:{w}")));
            }
            if n.keep {
                lines.push("N:".into());
            }
            let n = block(
                &mut out,
                format!("{id}_names"),
                json!(lines.join("\n")),
                None,
            );
            m.insert("namelist".into(), n);
        }
        if self.greeting.is_some() || !self.answers.is_empty() {
            // the talk block names each answer's block by number, so the server writes it: a
            // list of texts and marks, put together once the marks are numbers
            let mut talk = Vec::new();
            for (i, a) in self.answers.iter().enumerate() {
                let name = format!("{id}_answer_{}", i + 1);
                let link = a.run.as_ref().map(|run| {
                    let fields = json!({ "name": { "$clause": name }, "run": run.block() });
                    out.push(Define {
                        what: "clause",
                        fields,
                    });
                    let text = json!({ "$join": ["lua ", { "$clause": name }] });
                    block(&mut out, format!("{name}_lua"), text, None)
                });
                let n = block(&mut out, name, json!(a.text.joined()), link);
                let line = if i == 0 { "" } else { "\n" };
                talk.push(json!(format!("{line}{}:", a.keyword.to_uppercase())));
                talk.push(n);
            }
            let greeting = self
                .greeting
                .as_ref()
                .map(|g| block(&mut out, format!("{id}_greeting"), json!(g.joined()), None));
            let mut fields = json!({ "id": format!("{id}_talk"), "text": { "$join": talk } });
            if let Some(g) = greeting {
                fields["link"] = g;
            }
            out.push(Define {
                what: "text",
                fields,
            });
            m.insert(
                "talktext".into(),
                Ref::Name(format!("{id}_talk")).value("text"),
            );
        }

        for (f, kind, r) in [
            ("weapon", "item", &self.weapon),
            ("wornitem", "item", &self.wornitem),
            ("createspell", "spell", &self.createspell),
            ("deathspell", "spell", &self.deathspell),
        ] {
            put_ref(&mut m, f, kind, r.as_ref());
        }
        for (list, field, kind) in [("items", "item", "item"), ("spells", "spell", "spell")] {
            let refs: Vec<&Ref> = match list {
                "items" => self.items.iter().map(|c| &c.item).collect(),
                _ => self.spells.iter().map(|c| &c.spell).collect(),
            };
            if let Some(Value::Array(l)) = m.get_mut(list) {
                for (e, r) in l.iter_mut().zip(refs) {
                    e[field] = r.value(kind);
                }
            }
        }
        if !self.abilities.is_empty() {
            m.insert("abilities".into(), abilities(&self.abilities)?);
        }
        out.push(Define {
            what: "monster",
            fields: Value::Object(m),
        });
        Ok(out)
    }
}
