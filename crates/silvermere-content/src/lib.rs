//! A pack's records as JSON files: `items/<id>.json`, `monsters/<id>.json`, `areas/<id>.json`
//! and so on, a folder for each [`Kind`].
//!
//! One set of plain types that the server and the pack editor both use, so they can't disagree
//! about what a file may say:
//!
//! - [`File::read`]: a file's text as its record, or what's wrong with it and where.
//! - [`File::write`]: the text again, always laid out the same way, so git shows only what
//!   changed.
//! - [`expand`]: the definitions a file stands for. A monster's attack verbs become its messages
//!   here, and an area's drawing its rooms.
//! - [`schema`]: a JSON Schema, for editors that help with writing the files by hand.
//!
//! **What isn't data stays in Lua, and the JSON says so.** A field that takes a function holds a
//! [`Logic`] block, `{ "lua": "bees.sting", "notes": "..." }`, and so may one that takes a record. A
//! record that's all logic is a [`Stub`], which names its Lua file and says why in its notes.
//!
//! No Lua runs here and there's no world: whether item 68 exists is for the server to say.

mod drawing;
mod kinds;
mod read;
mod records;
mod refs;
mod rooms;
mod write;

pub use drawing::DrawnWay;
pub use kinds::*;
pub use records::{
    AbilityValue, Alignment, Answer, Attack, AttackTexts, Carried, Cast, Coins, Currency, Define,
    Gender, GroupRole, Item, ItemTexts, Monster, MonsterType, Names, Seen, UsedUp, Verbs,
    WeaponType,
};
pub use refs::{Logic, Ref, Text};
pub use rooms::{
    Arena, Band, BudgetLair, Chance, CommandWay, Den, Door, Drawn, Exit, Exits, Lair, LairMonster,
    Landing, Lock, Peaceful, RoomCommand, Spawn, Way, WayLogic, WaysText, Window,
};

macro_rules! kinds {
    ($($kind:ident $folder:literal $lua:expr;)*) => {
        /// The kinds of record a pack may write as JSON, in the order they're defined: one is
        /// defined after those it can name.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Kind { $($kind,)* }

        impl Kind {
            pub const ALL: &[Kind] = &[$(Kind::$kind,)*];

            /// The folder of the pack its files are in.
            pub fn folder(self) -> &'static str {
                match self { $(Kind::$kind => $folder,)* }
            }

            /// What a Lua file defines one with, `sm.define.<this>`, when the server knows it by
            /// name.
            fn lua(self) -> Option<&'static str> {
                match self { $(Kind::$kind => $lua,)* }
            }
        }

        /// A file's record.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum File {
            $($kind(Box<$kind>),)*
            /// Of any kind, but written in Lua.
            Lua(Kind, Stub),
        }

        impl File {
            /// Reads the text of a file of `kind`.
            pub fn read(kind: Kind, text: &str) -> Result<File, String> {
                if read::is_stub(text) {
                    return read::read(text).map(|s| File::Lua(kind, s));
                }
                match kind { $(Kind::$kind => read::read(text).map(File::$kind),)* }
            }

            /// The file's text.
            pub fn write(&self) -> String {
                match self {
                    $(File::$kind(r) => write::write(r),)*
                    File::Lua(_, s) => write::write(s),
                }
            }

            /// Its name in the pack.
            pub fn id(&self) -> &str {
                match self {
                    $(File::$kind(r) => &r.id,)*
                    File::Lua(_, s) => &s.id,
                }
            }

            /// The definitions it stands for, in order.
            pub fn defines(&self) -> Result<Vec<Define>, String> {
                match self {
                    $(File::$kind(r) => r.defines(),)*
                    File::Lua(kind, s) => Ok(s.defines(kind.lua())),
                }
            }
        }

        /// The JSON Schema of a kind's files: the record itself, or a stub.
        pub fn schema(kind: Kind) -> String {
            #[derive(schemars::JsonSchema)]
            #[schemars(untagged)]
            #[allow(dead_code)]
            enum Either<T> { Record(T), Lua(Stub) }
            let schema = match kind { $(Kind::$kind => schemars::schema_for!(Either<$kind>),)* };
            let mut text = serde_json::to_string_pretty(&schema).unwrap_or_default();
            text.push('\n');
            text
        }
    };
}

kinds! {
    Race "races" Some("race");
    Class "classes" Some("class");
    Spell "spells" Some("spell");
    Item "items" Some("item");
    Monster "monsters" Some("monster");
    Shop "shops" Some("shop");
    Trainer "trainers" Some("shop");
    Area "areas" None;
    Quest "quests" None;
    Event "events" Some("event");
    Help "help" None;
    Script "scripts" None;
}

impl Kind {
    /// What the file at `path` holds (`packs/<pack>/items/<...>.json`, with `/` between the
    /// parts); `None` when it isn't a record's file. Folders inside a kind's are the author's
    /// to use.
    pub fn of(path: &str) -> Option<Kind> {
        let (_, inside) = path.strip_prefix("packs/")?.split_once('/')?;
        Self::inside(inside)
    }

    /// As [`Self::of`], with the path given from the pack's own folder.
    pub fn inside(path: &str) -> Option<Kind> {
        let (folder, rest) = path.split_once('/')?;
        if !rest.ends_with(".json") || rest.rsplit('/').next()?.starts_with('.') {
            return None;
        }
        Kind::ALL.iter().copied().find(|k| k.folder() == folder)
    }
}

/// The definitions the file at `path` stands for, in order, or what's wrong with it.
pub fn expand(path: &str, text: &str) -> Result<Vec<Define>, String> {
    let kind = Kind::of(path).ok_or("not a record's file")?;
    let record = File::read(kind, text)?;
    let (file, id) = (path.rsplit('/').next().unwrap_or(path), record.id());
    if file.strip_suffix(".json") != Some(id) {
        return Err(format!(
            "`id` is `{id}`, so the file is called {id}.json, not {file}"
        ));
    }
    record.defines()
}
