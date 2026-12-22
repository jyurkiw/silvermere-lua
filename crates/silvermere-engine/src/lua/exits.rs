//! Exit hooks (design/exit-scripts.md): Lua functions run when an exit is searched for,
//! gone through, opened, unlocked, shut or hidden again.
//!
//! Scripts register them with `sm.exit.on(event, { map, room, dir }, fn)`, or `on = { ... }`
//! beside an exit's other settings in a room's definition. An exit is the way out of one
//! room: a door seen from two rooms has two exits, each with hooks of its own.
//!
//! - `before_search`, `before_pass` and `before_open` run first and may answer.
//! - The rest run once the event is over, with the rooms' after-hooks
//!   ([`super::rooms::run_queued`]).
//!
//! The hooks share the room hooks' nesting limit, so an exit's hook that walks someone
//! through another hooked exit can't go on for ever.

use silvermere_script::Tier;
use silvermere_script::mlua::{Function, IntoLuaMulti, Lua, Table, Value};
use silvermere_text::Msg;
use silvermere_types::enums::Direction;
use silvermere_types::ids::{ActiveMonsterId, RoomKey};
use silvermere_types::records::{Exit, ExitParams};

use super::rooms::{MAX_DEPTH, Who, handle, key_table};
use super::{Host, call_one, host};
use crate::movement::exits::live_exit;
use crate::tell::tell_user;
use crate::{SessionId, World};

/// One of an exit's after-events, waiting for the end of the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitEvent {
    pub event: &'static str,
    pub room: RoomKey,
    pub dir: Direction,
    pub who: Option<Who>,
    /// How a lock changed: `open`, `pick`, `bash`, `key`, `close`, `lock`, `action` or
    /// `timer`; empty for the other events.
    pub how: &'static str,
}

/// What a `before_open` hook said to a try.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAnswer {
    /// Nothing against it.
    Try,
    /// Refused, with the game's own line for a failed try.
    Refused,
    /// Refused, and the script's line has been told.
    Told,
}

/// The hooks for `event` on the exit, in the order they registered.
fn hooks_of(host: &Host, event: &str, room: RoomKey, dir: Direction) -> Vec<(Function, String)> {
    let table = |t: &Table, k: i64| t.raw_get::<Option<Table>>(k).ok().flatten();
    host.exit_hooks
        .raw_get::<Option<Table>>(event)
        .ok()
        .flatten()
        .and_then(|t| table(&t, i64::from(room.map.0)))
        .and_then(|t| table(&t, i64::from(room.room.0)))
        .and_then(|t| table(&t, i64::from(dir.code())))
        .map(|list| {
            list.sequence_values::<Table>()
                .flatten()
                .filter_map(|e| Some((e.raw_get("fn").ok()?, e.raw_get("file").ok()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// The exit type's name as scripts have it (`hidden`, `door`, `key`).
pub(super) fn kind_name(exit: &Exit) -> String {
    exit.kind
        .name()
        .unwrap_or("unknown")
        .to_ascii_lowercase()
        .replace(' ', "_")
}

/// Where the exit of `room` leads.
fn leads_to(room: RoomKey, exit: &Exit) -> RoomKey {
    RoomKey {
        map: match exit.params() {
            ExitParams::MapChange { map } => map,
            _ => room.map,
        },
        room: exit.target,
    }
}

fn ctx_table(lua: &Lua, e: &ExitEvent, exit: &Exit) -> silvermere_script::mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("event", e.event)?;
    t.set("room", key_table(lua, e.room)?)?;
    t.set("to", key_table(lua, leads_to(e.room, exit))?)?;
    t.set("dir", super::api::direction_name(e.dir))?;
    t.set("kind", kind_name(exit))?;
    if !e.how.is_empty() {
        t.set("how", e.how)?;
    }
    Ok(t)
}

/// Runs the exit's hooks for `e`; each one's answer.
fn run(world: &mut World, e: &ExitEvent) -> Vec<Value> {
    let Some(h) = host() else {
        return Vec::new();
    };
    let hooks = hooks_of(&h, e.event, e.room, e.dir);
    if hooks.is_empty() {
        return Vec::new();
    }
    let Some(exit) = live_exit(world, e.room, e.dir) else {
        return Vec::new();
    };
    if world.room_hooks.depth >= MAX_DEPTH {
        tracing::warn!(
            target: "silvermere::script",
            event = e.event,
            map = e.room.map.0,
            room = e.room.room.0,
            "exit hooks nested {MAX_DEPTH} deep: this one is skipped"
        );
        return Vec::new();
    }
    let event = format!("exit:{}", e.event);
    let before = e.event.starts_with("before_");
    world.room_hooks.depth += 1;
    world.room_hooks.before += u32::from(before);
    let mut out = Vec::new();
    for (f, file) in hooks {
        if let Some(v) = call_one(world, &file, &event, Tier::Action, &f, |h, lua| {
            (ctx_table(lua, e, &exit)?, handle(h, e.who)?).into_lua_multi(lua)
        }) {
            out.push(v);
        }
    }
    world.room_hooks.depth -= 1;
    world.room_hooks.before -= u32::from(before);
    out
}

/// A player searches `dir`: `Some(false)` nothing is found, `Some(true)` it's found with no
/// roll, `None` the usual roll. One hook's `false` beats another's `true`.
pub fn before_search(
    world: &mut World,
    id: SessionId,
    room: RoomKey,
    dir: Direction,
) -> Option<bool> {
    let e = ExitEvent {
        event: "before_search",
        room,
        dir,
        who: Some(Who::Player(id)),
        how: "",
    };
    let mut answer = None;
    for v in run(world, &e) {
        match v {
            Value::Boolean(false) => answer = Some(false),
            Value::Boolean(true) if answer.is_none() => answer = Some(true),
            _ => {}
        }
    }
    answer
}

/// Tells the player a refusal's lines. Whether anything refused, and whether a line said so.
fn refusals(world: &mut World, id: SessionId, answers: Vec<Value>) -> (bool, bool) {
    let (mut refused, mut told) = (false, false);
    for v in answers {
        match v {
            Value::Boolean(false) => refused = true,
            Value::String(s) => {
                (refused, told) = (true, true);
                let text = s.to_string_lossy();
                tell_user(world, id, Msg::ScriptText { text });
            }
            _ => {}
        }
    }
    (refused, told)
}

/// A player about to go through the exit, before its own checks: whether the hooks let them.
pub fn before_player_passes(
    world: &mut World,
    id: SessionId,
    room: RoomKey,
    dir: Direction,
) -> bool {
    let e = ExitEvent {
        event: "before_pass",
        room,
        dir,
        who: Some(Who::Player(id)),
        how: "",
    };
    let answers = run(world, &e);
    !refusals(world, id, answers).0
}

/// A monster about to go through the exit: `Some(false)` refused, `Some(true)` let through a
/// type of exit monsters can't otherwise take, `None` the usual rules.
pub fn before_monster_passes(
    world: &mut World,
    n: ActiveMonsterId,
    room: RoomKey,
    dir: Direction,
) -> Option<bool> {
    let e = ExitEvent {
        event: "before_pass",
        room,
        dir,
        who: Some(Who::Monster(n)),
        how: "",
    };
    let mut answer = None;
    for v in run(world, &e) {
        match v {
            Value::Boolean(false) | Value::String(_) => answer = Some(false),
            Value::Boolean(true) if answer.is_none() => answer = Some(true),
            _ => {}
        }
    }
    answer
}

/// A player tries to open the exit (`how`: `open`, `pick`, `bash` or `key`).
pub fn before_open(
    world: &mut World,
    id: SessionId,
    room: RoomKey,
    dir: Direction,
    how: &'static str,
) -> OpenAnswer {
    let e = ExitEvent {
        event: "before_open",
        room,
        dir,
        who: Some(Who::Player(id)),
        how,
    };
    let answers = run(world, &e);
    match refusals(world, id, answers) {
        (false, _) => OpenAnswer::Try,
        (true, false) => OpenAnswer::Refused,
        (true, true) => OpenAnswer::Told,
    }
}

/// Something happened to the exit: its hooks for `event` wait for the end of the event.
/// Nothing is kept for an exit without any.
pub fn happened(
    world: &mut World,
    event: &'static str,
    room: RoomKey,
    dir: Direction,
    who: Option<Who>,
    how: &'static str,
) {
    if host().is_some_and(|h| !hooks_of(&h, event, room, dir).is_empty()) {
        world.room_hooks.exits.push(ExitEvent {
            event,
            room,
            dir,
            who,
            how,
        });
    }
}

/// Runs the exits' after-events that wait. Whether there were any.
pub(super) fn run_queued(world: &mut World) -> bool {
    let queued = std::mem::take(&mut world.room_hooks.exits);
    let any = !queued.is_empty();
    for e in queued {
        run(world, &e);
    }
    any
}
