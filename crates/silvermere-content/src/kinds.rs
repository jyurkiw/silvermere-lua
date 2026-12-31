//! The kinds beside items and monsters: people and powers (races, classes, spells), places to
//! deal (shops, trainers), help, and what's played: areas, events and quests. The last two are
//! kept by library packs (`events`, `quest_tracker`), not by the server.
//!
//! Anything that decides or does something is a [`Logic`] block: the file says where its Lua
//! is, and the Lua stays Lua.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::drawing::{Drawn, DrawnWay, describe};
use crate::records::{AbilityValue, Define, MonsterType, abilities, fields, message, put_ref};
use crate::refs::{Logic, Ref, Text, check_line};
use crate::rooms::{
    Arena, BudgetLair, Den, Door, Exits, Lair, Peaceful, RoomCommand, Spawn, Way, WaysText, stock,
};

/// A record written in Lua, because it's more than data. It can stand in any of the folders: the
/// pack still says it has the record, where it is, and why it isn't in JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Stub {
    /// Its name in the pack, and the file's.
    pub id: String,
    /// What to call it in lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The Lua file that makes it: `fights.queen` is `fights/queen.lua`.
    pub lua: String,
    /// Why it's in Lua, for whoever finds this file.
    pub notes: Text,
}

/// The heaviest armour a class wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ArmourType {
    Natural,
    Robes,
    Padded,
    SoftLeather,
    SoftStuddedLeather,
    RigidLeather,
    StuddedRigidLeather,
    Chainmail,
    Scalemail,
    Platemail,
}

/// The weapons a class uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum WeaponClass {
    OneHandBlunt,
    TwoHandBlunt,
    OneHandSharp,
    TwoHandSharp,
    AnyOneHand,
    AnyTwoHand,
    AnySharp,
    AnyBlunt,
    All,
    Limited,
}

/// What a spell strikes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Element {
    Cold,
    Hot,
    Stone,
    Lightning,
    Normal,
    Water,
    Poison,
}

/// A race: `races/<id>.json`. Each stat is its least and most, `"40-100"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Race {
    /// Its name in the pack, and the file's.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    pub name: String,
    /// Added to the experience each level takes, in percent.
    pub exp: i64,
    pub strength: String,
    pub agility: String,
    pub health: String,
    pub intellect: String,
    pub willpower: String,
    pub charm: String,
    /// Hit points for each level, on top of the class's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hpbonus: Option<i64>,
    /// The character points a new character has to spend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cp: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abilities: Vec<AbilityValue>,
}

/// A title, and the level it starts at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Title {
    pub from: i64,
    pub title: String,
}

/// A class: `classes/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Class {
    /// Its name in the pack, and the file's.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    pub name: String,
    /// Hit points for a level, `"5-9"`.
    pub hp: String,
    /// The experience a level takes, in percent: 100 is a Warrior's.
    pub exp: i64,
    /// Its school and how deep it goes, `"Mage-1"`, or `"None"`.
    pub magic: String,
    /// How well it fights, 1 to 5.
    pub fighting: i64,
    pub weapons: WeaponClass,
    pub armour: ArmourType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abilities: Vec<AbilityValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<Title>,
}

/// What a spell does that its numbers can't say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpellLogic {
    /// After a player has cast it. Called with the caster, the target or nil, the spell's number and the
    /// result (`outcome`, `damage`, `killed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cast_done: Option<Logic>,
    /// After a weapon blow lands, while the player who struck it has the spell on them. Called with the
    /// player, the monster and the blow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub struck: Option<Logic>,
}

/// What's seen as a spell is cast. The game fills each `%s` and `%d` with the next thing it has,
/// in the order given here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CastTexts {
    /// The spell, the target, the amount.
    pub you: String,
    /// The caster, the spell, the amount. Not seen by a caster who is the target.
    pub target: String,
    /// The caster, the spell, the target, the amount.
    pub room: String,
}

/// A spell's lines, in place of the copied spell's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpellTexts {
    /// As it's cast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cast: Option<CastTexts>,
    /// What the player it's on is told as it starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts: Option<String>,
    /// What LOOK shows on somebody it's on. `%s`: `He`, `She` or `It`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    /// What the player it's on is told as it wears off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<String>,
}

/// A spell: `spells/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Spell {
    /// Its name in the pack, and the file's.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    /// The spell it starts as a copy of. Every field left out keeps that spell's value.
    pub like: Ref,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What's typed to cast it, up to 5 letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<String>,
    /// Up to 2 lines of 50 letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<Text>,
    /// Its school and level there, `"Mage-1"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mana: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy: Option<i64>,
    /// How hard it is to cast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<i64>,
    /// Rounds it lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minval: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maxval: Option<i64>,
    /// The level it stops growing at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levelcap: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<Element>,
    /// Its message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msgnum: Option<Ref>,
    /// Lines of its own, in place of the copied spell's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texts: Option<SpellTexts>,
    /// What it does. An empty list takes away the copied spell's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abilities: Option<Vec<AbilityValue>>,
    /// What it does that numbers can't say, in Lua.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<SpellLogic>,
}

/// Something a shop sells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shelf {
    pub item: Ref,
    /// How many are on the shelf, 1 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<i64>,
    /// Minutes until more come; 0 is never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restock: Option<i64>,
    /// How many come.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<i64>,
    /// The chance they come, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chance: Option<i64>,
    /// How many there are at first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
}

/// A shop: `shops/<id>.json`. An area says where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shop {
    /// Its name in the pack, and the file's.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    /// The shop it starts as a copy of, without its goods.
    pub like: Ref,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Shelf>,
}

/// Somebody who trains: `trainers/<id>.json`. An area says where they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Trainer {
    /// Its name in the pack, and the file's.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    pub name: String,
    pub minlevel: i64,
    pub maxlevel: i64,
    /// Added to the fee, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markup: Option<i64>,
    /// The one class trained here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trainclass: Option<Ref>,
    /// Called with the player: the line to refuse them with, or nil.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refuse: Option<Logic>,
}

/// The race or the class a help topic is about: one of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct About {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub race: Option<Ref>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<Ref>,
}

/// A label and what's beside it: `Weapons: One-handed blades`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageStat {
    pub label: String,
    pub value: String,
}

/// A race's or a class's page in the box the game's own have. Its numbers are the record's, so
/// they aren't written here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelpPage {
    /// The name on top, shown in capitals: `Armsmen`. Left out, it's the record's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What it says, a string for each paragraph. The box fills the lines.
    pub text: Vec<String>,
    /// Words of your own for a class's `HP/Level`, `Magic`, `Combat`, `Weapons` or `Armour`, or
    /// more to show after them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stats: Vec<PageStat>,
    /// What to say of its abilities, in place of the record's. A race's has a line for each, of at
    /// most 16 letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abilities: Option<Text>,
}

/// A help topic: `help/<id>.json`. It has a `text`, or a `page`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Help {
    /// The file's name.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    /// The words HELP finds it by.
    pub words: String,
    /// The race or class it belongs with. The game doesn't say so, but the pack editor keeps them
    /// together, and a `page` takes its numbers from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<About>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Text>,
    /// The race's or class's own page. It needs the pack `help_format`, which lays it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<HelpPage>,
}

/// What happens in a room. Each is called with `ctx`, then the player or monster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoomLogic {
    /// Somebody is about to come in. `false`, or a line, keeps them out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_enter: Option<Logic>,
    /// Somebody has come in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_enter: Option<Logic>,
    /// Somebody is about to leave. `false`, or a line, keeps them in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_exit: Option<Logic>,
    /// Somebody has left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_exit: Option<Logic>,
    /// Every medium tick, with players in the room or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick: Option<Logic>,
    /// A monster is about to be made here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_spawn: Option<Logic>,
}

/// The game's own sort of lair: one monster, or whoever the game picks by level, up to so many.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlainLair {
    /// The one monster that lives here. Give this, or `levels`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monster: Option<Ref>,
    /// The least and most `genindex` of those of `group` who live here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<[i64; 2]>,
    /// The most of them at once.
    pub most: i64,
    /// Minutes after a kill until the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<i64>,
    /// The type of monster that may wander in: `Wanderer` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<MonsterType>,
}

/// A record with the fields of its own, and then those every sort of room has.
macro_rules! looks {
    ($(#[$doc:meta])* $name:ident { $($own:tt)* }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            $($own)*
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub desc: Option<Text>,
            /// More about this one room, after `desc`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub detail: Option<Text>,
            /// The sentence naming the ways out, after that. For the rooms of `rooms`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub ways: Option<WaysText>,
            /// Nobody may fight here. A text is what somebody who tries is told; `true` leaves it to the
            /// game.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub peaceful: Option<Peaceful>,
            /// Words of the pack's own about the room: `cold`, `street`. The game doesn't read them. Lua finds
            /// a pack's rooms by them, with `sm.area_rooms`.
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub tags: Vec<String>,
            /// Descriptions to share out, for a letter of many rooms. Rooms next to each other don't get the
            /// same one while there's another.
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub texts: Vec<Text>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub light: Option<i64>,
            /// The monsters that live here.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub lair: Option<Lair>,
            /// What the game itself spawns here.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub spawn: Option<Spawn>,
            /// Monsters that are here whenever a player is.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub arena: Option<Arena>,
            /// The lair here, by its name in the area's `dens`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub den: Option<String>,
            /// The most monsters at once, when it isn't what the lair says.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub most: Option<i64>,
            /// Somebody who is always here.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub npc: Option<Ref>,
            /// The shop that's here.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub shop: Option<Ref>,
            /// The trainer who is here.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub trainer: Option<Ref>,
            /// Commands of the room's own, by their word: `jump`, `read`.
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            pub commands: BTreeMap<String, RoomCommand>,
            /// What happens here, in Lua.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub on: Option<RoomLogic>,
        }
    };
}

looks! {
    /// What a letter of the drawing is, or a kind of room in `rooms`.
    Place {
        /// Another letter of the legend, or another of the `kinds`. What this one doesn't say, that one does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub like: Option<String>,
        /// The room's name in the pack. A letter with one is drawn once; the others' rooms are named after
        /// the area and where they are, `hive_2_4`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub id: Option<String>,
        /// What the room is called. Only a letter that's `like` another may leave it out.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        pub name: String,
        /// Sentences to put after `texts`, shared out the same way: a pool of them makes many rooms of a few
        /// texts.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub details: Vec<Text>,
        /// How many of the rooms have one of the `details`, in percent: 67 when left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub detail_pct: Option<i64>,
    }
}

looks! {
    /// A room on its own, with its place in the world and its ways out. What it doesn't say, its `kind`
    /// does.
    Room {
        /// The room's name in the pack.
        pub id: String,
        /// Where it is in the world, for maps: x to the east, y to the north, z up. The game doesn't
        /// read it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub at: Option<Point>,
        /// A room of the game's own to change, `1/47`, in place of making one. It keeps what isn't given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub stock: Option<String>,
        /// The ways out, one way each: the other room gives the way back.
        #[serde(default, skip_serializing_if = "Exits::is_empty")]
        pub exits: Exits,
        /// Its name in the area's `kinds`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub kind: Option<String>,
        /// What the room is called.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub name: Option<String>,
    }
}

/// A way in from a room of the game's own, and back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Join {
    pub map: i64,
    pub room: i64,
    /// The way to go from there.
    pub dir: Direction,
    /// The room of this area it leads to.
    pub to: String,
}

/// What's seen as somebody takes a way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WayTexts {
    pub you: String,
    /// The room they leave. `%s`: the player.
    pub leaves: String,
    /// The room they come to. `%s`: the player.
    pub arrives: String,
}

/// A way the drawing can't show, both ways: up, down, or round a corner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub from: String,
    pub dir: Direction,
    /// The room it leads to. One that isn't in this drawing gives the way back itself: a room of another of the
    /// pack's areas by name, one of another pack's as `pack:room`, or one of the game's own as `1/47`.
    pub to: String,
    /// There's a door in it, seen from both sides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door: Option<Door>,
    /// Nobody sees it until they find it with SEARCH. The way back is plain.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Added to the chance that a search finds it, -100 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_bonus: Option<i64>,
    /// What to type to go this way, one to three lines such as `go path`. It's never listed among the ways out,
    /// and it needs `texts`. The way back is plain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Lines for going this way, in place of the plain ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texts: Option<WayTexts>,
    /// And for coming back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<WayTexts>,
}

/// Part of a zone: `areas/<id>.json`. Its rooms are drawn as text, or listed in `rooms`. In a drawing
/// they're at every other letter of every other row. Between them `-`, `|`, `/`, `\\` and `X` are the
/// ways.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Area {
    /// Its name in the pack, and the file's.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    /// The map it's on, by a name of the pack's own: the area's name when left out. Areas that share a
    /// map give the same one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
    /// What the map is called.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where the drawing's top left corner is in the world, for maps: x to the east, y to the north, z
    /// up. A room is a step further for each letter of a room, so the drawing places them all. The Town
    /// Gates (1/1) are at 0, 0, 0. The game doesn't read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Point>,
    /// The drawing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<String>,
    /// What each letter is.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub legend: BTreeMap<String, Place>,
    /// Letters of ways that are more than a way, to draw where a `-` or a `|` would be: `#` for a door.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ways: BTreeMap<char, DrawnWay>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub join: Vec<Join>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    /// Rooms that are somewhere else in the world than the drawing has them: up a ladder, say. By the
    /// room's name, and with the whole place, not one from `at`. Two rooms may be in one place.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, Point>,
    /// Lairs with a budget that rooms name in `lair`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lairs: BTreeMap<String, BudgetLair>,
    /// The lairs that rooms name in `den`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dens: BTreeMap<String, Den>,
    /// What rooms of `rooms` share, by a name of its own: a stretch of road, a cornfield.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, Place>,
    /// Rooms one by one, each with its place in the world and its ways out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<Room>,
}

/// A place in the world: x to the east, y to the north, z up.
pub type Point = [i64; 3];

/// A room of an area, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    /// The room's name in the pack.
    pub id: String,
    /// What it is. One from `rooms` has its kind's fields too.
    pub place: Place,
    /// Where it is, or where it is from the drawing's corner when the area has no `at`.
    pub at: Point,
    /// Whether `places` or its own `at` puts it there. It's in the world then, the area's `at` or not.
    pub placed: bool,
    /// The ways out, each to a room of the pack's by name, or to one of the game's own as `1/47`. Those
    /// of the area's `join` aren't among them.
    pub exits: Vec<(Direction, String)>,
}

/// A way out of a room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    North,
    South,
    East,
    West,
    Northeast,
    Northwest,
    Southeast,
    Southwest,
    Up,
    Down,
}

impl Direction {
    pub fn word(self) -> String {
        format!("{self:?}").to_lowercase()
    }

    /// One step this way.
    pub fn step(self) -> Point {
        use Direction::*;
        match self {
            North => [0, 1, 0],
            South => [0, -1, 0],
            East => [1, 0, 0],
            West => [-1, 0, 0],
            Northeast => [1, 1, 0],
            Northwest => [-1, 1, 0],
            Southeast => [1, -1, 0],
            Southwest => [-1, -1, 0],
            Up => [0, 0, 1],
            Down => [0, 0, -1],
        }
    }

    pub fn back(self) -> Self {
        use Direction::*;
        match self {
            North => South,
            South => North,
            East => West,
            West => East,
            Northeast => Southwest,
            Southwest => Northeast,
            Northwest => Southeast,
            Southeast => Northwest,
            Up => Down,
            Down => Up,
        }
    }
}

/// When an event starts. `every` or `chance`, or neither for one that a script starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct When {
    /// The least and most minutes between one and the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<[i64; 2]>,
    /// The least and most minutes from the server's start to the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<[i64; 2]>,
    /// What `every` counts from: `end` (when left out) or `start`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The chance it starts at each long tick, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chance: Option<i64>,
    /// How many players must be on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub players: Option<i64>,
}

/// A stage of an event. Its blocks are called with `ev`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    pub id: String,
    /// What happens in it, for whoever edits this file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    /// As it begins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enter: Option<Logic>,
    /// Each long tick, 30 seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick: Option<Logic>,
    /// As it ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave: Option<Logic>,
    /// Long ticks until it goes on to `next` by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticks: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Whether the event's `limit` waits while it's in this stage.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_limit: bool,
}

/// Something that happens on its own, in stages: `events/<id>.json`. Needs the `events` pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Event {
    /// Its name, and the file's.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    /// The most long ticks (30 seconds) it lasts.
    pub limit: i64,
    /// The most monsters it has out at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monsters: Option<i64>,
    /// The stage it begins in.
    pub first: String,
    pub stages: Vec<Stage>,
    /// As it's over: called with `ev` and how, `won`, `lost`, `time` or `stopped`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<Logic>,
    /// As it goes on after a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Logic>,
    /// Events that can't go on beside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_with: Vec<String>,
    /// Events it doesn't start during.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_during: Vec<String>,
}

/// Rooms of an area.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Where {
    /// The area's map.
    pub map: String,
    /// The whole map when left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<String>,
}

/// What an objective counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveKind {
    /// Kills of any of `monsters`.
    Kill,
    /// The death of one `monster`.
    KillNamed,
}

/// Something a quest asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Objective {
    pub id: String,
    pub kind: ObjectiveKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monsters: Vec<Ref>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monster: Option<Ref>,
    /// Where it counts: anywhere when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#where: Option<Where>,
    /// The line the player sees.
    pub text: String,
}

/// A quest: `quests/<id>.json`. Needs the `quest_tracker` pack. Giving it out and paying for it is
/// logic: an answer's `clause`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Quest {
    /// Its name, up to 8 letters, and the file's. Players' progress is kept by it.
    pub id: String,
    /// Notes for whoever edits this file. The game doesn't read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Text>,
    pub name: String,
    /// A name of up to 27 letters, when `name` is longer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<i64>,
    pub objectives: Vec<Objective>,
}

/// The blocks of an `on`, by event.
pub(crate) fn blocks<T: Serialize>(on: &T) -> Vec<(String, Value)> {
    fields(on, &[])
        .into_iter()
        .filter_map(|(event, l)| {
            let l: Logic = serde_json::from_value(l).ok()?;
            Some((event, l.block()))
        })
        .collect()
}

fn one(what: &'static str, fields: serde_json::Map<String, Value>) -> Vec<Define> {
    vec![Define {
        what,
        fields: Value::Object(fields),
    }]
}

impl Stub {
    /// `what`: the kind of record its Lua file must define, when the server can tell.
    pub(crate) fn defines(&self, what: Option<&str>) -> Vec<Define> {
        let fields = json!({ "id": self.id, "what": what, "file": { "$lua": self.lua } });
        let mut fields = fields;
        if what.is_none() {
            fields.as_object_mut().map(|m| m.remove("what"));
        }
        vec![Define {
            what: "stub",
            fields,
        }]
    }
}

impl Race {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut m = fields(self, &[]);
        m.insert("abilities".into(), abilities(&self.abilities)?);
        Ok(one("race", m))
    }
}

impl Class {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut m = fields(self, &[]);
        m.insert("abilities".into(), abilities(&self.abilities)?);
        Ok(one("class", m))
    }
}

impl Spell {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut m = fields(self, &["on", "texts"]);
        put_ref(&mut m, "like", "spell", Some(&self.like));
        put_ref(&mut m, "msgnum", "message", self.msgnum.as_ref());
        let lasts = self.on.as_ref().is_some_and(|o| o.struck.is_some());
        if lasts && self.abilities.as_ref().is_some_and(Vec::is_empty) {
            return Err(
                "`on.struck` runs while the spell is on a player, and the game keeps none on without \
                 an ability. With nothing for one to do, give it { \"name\": \"Dodge\" } and \
                 `minval` and `maxval` 0"
                    .into(),
            );
        }
        if let Some(a) = &self.abilities {
            m.insert("abilities".into(), abilities(a)?);
        }
        if let Some(d) = &self.desc {
            m.insert("desc".into(), json!(d.lines(50)));
        }
        let mut out = Vec::new();
        if let Some(t) = &self.texts {
            if let Some(c) = &t.cast {
                if self.msgnum.is_some() {
                    return Err("`texts.cast` and `msgnum` are the same thing: give one".into());
                }
                let (spell, amount) = ("the spell", "the amount");
                check_line("texts.cast.you", &c.you, &[spell, "the target", amount])?;
                check_line(
                    "texts.cast.target",
                    &c.target,
                    &["the caster", spell, amount],
                )?;
                let room = ["the caster", spell, "the target", amount];
                check_line("texts.cast.room", &c.room, &room)?;
                let texts = [c.you.clone(), c.target.clone(), c.room.clone()];
                let n = message(&mut out, format!("{}_cast", self.id), texts);
                m.insert("msgnum".into(), n);
            }
            if t.starts.is_some() || t.look.is_some() || t.ends.is_some() {
                let line = |l: &Option<String>| l.clone().unwrap_or_default();
                check_line("texts.starts", &line(&t.starts), &[])?;
                check_line("texts.look", &line(&t.look), &["He, She or It"])?;
                check_line("texts.ends", &line(&t.ends), &[])?;
                let texts = [line(&t.ends), line(&t.look), line(&t.starts)];
                let n = message(&mut out, format!("{}_lines", self.id), texts);
                match m.get_mut("abilities") {
                    Some(Value::Array(l)) => l.push(json!({ "name": "DescMsg", "value": n })),
                    _ => {
                        return Err("`texts.starts`, `look` and `ends` need the spell's \
                                    `abilities` given"
                            .into());
                    }
                }
            }
        }
        out.extend(one("spell", m));
        for (event, run) in self.on.as_ref().map(blocks).unwrap_or_default() {
            let spell = Ref::Name(self.id.clone()).value("spell");
            let fields = json!({ "event": event, "spell": spell, "run": run });
            out.push(Define {
                what: "hook",
                fields,
            });
        }
        Ok(out)
    }
}

impl Shop {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut m = fields(self, &[]);
        put_ref(&mut m, "like", "shop", Some(&self.like));
        if let Some(Value::Array(l)) = m.get_mut("items") {
            for (e, s) in l.iter_mut().zip(&self.items) {
                e["item"] = s.item.value("item");
            }
        }
        Ok(one("shop", m))
    }
}

impl Trainer {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut m = fields(self, &[]);
        put_ref(&mut m, "trainclass", "class", self.trainclass.as_ref());
        if let Some(l) = &self.refuse {
            m.insert("refuse".into(), l.block());
        }
        Ok(one("trainer", m))
    }
}

impl Help {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let about = match &self.about {
            None => None,
            Some(About {
                race: Some(r),
                class: None,
            }) => Some(("race", r)),
            Some(About {
                race: None,
                class: Some(c),
            }) => Some(("class", c)),
            Some(_) => return Err("`about` is one race or one class".into()),
        };
        match (&self.text, &self.page, about) {
            (Some(t), None, _) => Ok(one(
                "help",
                fields(&json!({ "words": self.words, "text": t.joined() }), &[]),
            )),
            (None, Some(p), Some((kind, Ref::Name(name)))) => {
                let mut m = fields(p, &[]);
                if let Some(a) = &p.abilities {
                    // a list's lines, or one
                    let lines = match a {
                        Text::One(s) => vec![s.clone()],
                        Text::Lines(l) => l.clone(),
                    };
                    m.insert("abilities".into(), json!(lines));
                }
                m.insert("words".into(), json!(self.words));
                m.insert("kind".into(), json!(kind));
                m.insert("record".into(), json!(name));
                Ok(one("help_page", m))
            }
            (None, Some(_), None) => Err("a `page` needs its `about`: whose it is".into()),
            (None, Some(_), Some((kind, _))) => Err(format!(
                "a `page` is about a {kind} that's a JSON record, by its name"
            )),
            (Some(_), Some(_), _) => Err("it has a `text` or a `page`, not both".into()),
            (None, None, _) => Err("it needs a `text`, or a `page`".into()),
        }
    }
}

impl Event {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut m = fields(self, &[]);
        let mut stages = serde_json::Map::new();
        for s in &self.stages {
            let mut f = fields(s, &["id"]);
            for (k, l) in [("enter", &s.enter), ("tick", &s.tick), ("leave", &s.leave)] {
                if let Some(l) = l {
                    f.insert(k.into(), l.block());
                }
            }
            if stages.insert(s.id.clone(), Value::Object(f)).is_some() {
                return Err(format!("two stages are named `{}`", s.id));
            }
        }
        m.insert("stages".into(), Value::Object(stages));
        for (k, l) in [("finish", &self.finish), ("resume", &self.resume)] {
            if let Some(l) = l {
                m.insert(k.into(), l.block());
            }
        }
        Ok(one("event", m))
    }
}

impl Quest {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut m = fields(self, &["id"]);
        m.insert("key".into(), json!(self.id));
        if let Some(Value::Array(l)) = m.get_mut("objectives") {
            for (e, o) in l.iter_mut().zip(&self.objectives) {
                if let Some(r) = &o.monster {
                    e["monster"] = r.value("monster");
                }
                if !o.monsters.is_empty() {
                    let kinds: Vec<Value> = o.monsters.iter().map(|r| r.value("monster")).collect();
                    e["monsters"] = json!(kinds);
                }
                if let Some(w) = &o.r#where {
                    let rooms: Vec<Value> = w
                        .rooms
                        .iter()
                        .map(|r| json!({ "$room": [w.map, r] }))
                        .collect();
                    e["where"] = json!({ "map": { "$id": ["map", w.map] } });
                    if !rooms.is_empty() {
                        e["where"]["rooms"] = json!(rooms);
                    }
                }
            }
        }
        Ok(one("quest", m))
    }
}

impl Link {
    /// The way there, and the way back.
    fn ways(&self) -> (Way, Way) {
        let there = Way {
            to: self.to.clone(),
            hidden: self.hidden,
            search_bonus: self.search_bonus,
            door: self.door.clone(),
            words: self.words.clone(),
            texts: self.texts.clone(),
            on: None,
        };
        let back = Way {
            to: self.from.clone(),
            hidden: false,
            search_bonus: None,
            door: self.door.clone(),
            words: Vec::new(),
            texts: self.back.clone(),
            on: None,
        };
        (there, back)
    }
}

impl Area {
    /// Where every room is, in the drawing's order.
    pub fn spots(&self) -> Result<Vec<Spot>, String> {
        let corner = self.at.unwrap_or_default();
        let mut spots: Vec<Spot> = self
            .drawn()?
            .into_iter()
            .map(|((row, col), r)| {
                let given = self.places.get(&r.id).copied();
                let drawn = [
                    corner[0] + (col / 2) as i64,
                    corner[1] - (row / 2) as i64,
                    corner[2],
                ];
                Spot {
                    at: given.unwrap_or(drawn),
                    placed: given.is_some(),
                    place: r.place,
                    exits: r.ways,
                    id: r.id,
                }
            })
            .collect();
        for l in &self.links {
            for (from, dir, to) in [(&l.from, l.dir, &l.to), (&l.to, l.dir.back(), &l.from)] {
                if let Some(s) = spots.iter_mut().find(|s| s.id == *from) {
                    s.exits.push((dir, to.clone()));
                }
            }
        }
        for r in self.rooms.iter().filter(|r| r.stock.is_none()) {
            let at = |e: String| format!("the room `{}`: {e}", r.id);
            let ways = r.exits.0.iter();
            spots.push(Spot {
                id: r.id.clone(),
                place: r.place(self).map_err(at)?,
                at: r
                    .at
                    .ok_or_else(|| at("it needs `at`, its place in the world".into()))?,
                placed: true,
                exits: ways.map(|(d, e)| (*d, e.to().to_string())).collect(),
            });
        }
        Ok(spots)
    }

    /// The ways in from the game's own rooms: the map and room, the way, and the room it leads to.
    pub fn ways_in(&self) -> Vec<(i64, i64, Direction, &str)> {
        let joins = self
            .join
            .iter()
            .map(|j| (j.map, j.room, j.dir, j.to.as_str()));
        let changed = self.rooms.iter().filter_map(|r| {
            let (map, room) = stock(r.stock.as_deref()?)?;
            Some(r.exits.0.iter().map(move |(d, e)| (map, room, *d, e.to())))
        });
        joins.chain(changed.flatten()).collect()
    }

    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        let mut rooms: Vec<Drawn> = self.drawn()?.into_values().collect();
        if let Some(id) = self
            .places
            .keys()
            .find(|id| !rooms.iter().any(|r| r.id == **id))
        {
            return Err(format!(
                "`places` has `{id}`, and there's no such room in the drawing"
            ));
        }
        // whether it's in the drawing
        let mut add = |from: &str, dir: Direction, to: Value| -> Result<bool, String> {
            let Some(room) = rooms.iter_mut().find(|r| r.id == from) else {
                return Ok(false);
            };
            match room.exits.insert(dir.word(), to) {
                None => Ok(true),
                Some(_) => Err(format!("`{from}` has two ways {}", dir.word())),
            }
        };
        let missing = |id: &str| format!("there's no room `{id}` in the drawing");
        let mut out = Vec::new();
        for l in &self.links {
            let (there, back) = l.ways();
            for (from, dir, way, first) in [
                (&l.from, l.dir, there, true),
                (&l.to, l.dir.back(), back, false),
            ] {
                let exit = way.exit(from, dir, &mut out)?;
                // a room that isn't here is another area's, and has its own way back
                if !add(from, dir, exit)? && (first || l.back.is_some()) {
                    return Err(missing(from));
                }
            }
        }
        for j in &self.join {
            if !add(&j.to, j.dir.back(), json!({ "map": j.map, "room": j.room }))? {
                return Err(missing(&j.to));
            }
            let mut exits = serde_json::Map::new();
            exits.insert(j.dir.word(), json!(j.to));
            let change = json!({ "map": j.map, "room": j.room });
            out.push(Define {
                what: "room",
                fields: json!({ "change": change, "exits": exits }),
            });
        }
        let map_name = self.map.as_deref().unwrap_or(&self.id);
        let map = Ref::Name(map_name.to_string()).value("map");
        if let Some(name) = &self.name {
            out.push(Define {
                what: "map",
                fields: json!({ "map": map, "name": name }),
            });
        }
        let descs = describe(&rooms);
        for (r, desc) in rooms.iter().zip(descs) {
            let p = &r.place;
            let in_room = |e: String| format!("the room `{}`: {e}", r.id);
            let mut f = json!({ "id": r.id, "map": map, "name": p.name, "exits": r.exits });
            f["desc"] = desc.ok_or_else(|| format!("`{}` has no `desc` or `texts`", r.id))?;
            if p.ways.is_some() {
                return Err(in_room("`ways` is for the rooms of `rooms`".into()));
            }
            let at = json!({ "map": map, "room": { "$room": [map_name, r.id] } });
            let mut after = Vec::new();
            p.fill(self, map_name, &r.id, &at, &mut f, &mut out, &mut after)
                .map_err(in_room)?;
            out.push(Define {
                what: "room",
                fields: f,
            });
            out.append(&mut after);
        }
        for (i, r) in self.rooms.iter().enumerate() {
            let in_room = |e: String| format!("the room `{}`: {e}", r.id);
            let same = |id: &str| id == r.id;
            if rooms.iter().any(|d| same(&d.id)) || self.rooms[..i].iter().any(|o| same(&o.id)) {
                return Err(in_room("it's here twice".into()));
            }
            r.defines(self, map_name, &mut out).map_err(in_room)?;
        }
        Ok(out)
    }
}

/// Lua that isn't a record: a system, a command, a hook of its own. Always a [`Stub`]:
/// `scripts/<id>.json` only says it's there and what it's for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Script(Stub);

impl std::ops::Deref for Script {
    type Target = Stub;
    fn deref(&self) -> &Stub {
        &self.0
    }
}

impl Script {
    pub(crate) fn defines(&self) -> Result<Vec<Define>, String> {
        Ok(self.0.defines(None))
    }
}
