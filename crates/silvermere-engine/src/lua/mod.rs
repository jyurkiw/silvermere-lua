//! The Lua scripts at run time: the VM on the engine thread, the world API scripts call,
//! and the hooks the engine fires.
//!
//! `bin` hands the world a [`ScriptSetup`] (the script sources and the names `ids.lock`
//! gives); [`start`] builds the VM on the engine thread, runs the scripts' top levels again
//! (their `sm.define` calls are harmless now: the records are already in the world) and
//! keeps the hooks they registered with `sm.on`. [`fire`] calls an event's hooks, each under
//! its tier's budget, lending the world for the length of the call.
//!
//! The VM lives in a thread-local on the engine thread: it can't move between threads, and
//! every engine function reaches the hooks through `&mut World` alone. With no setup (scripts
//! off) [`fire`] returns at once and nothing changes.

mod api;
mod stats;

use std::cell::RefCell;
use std::rc::Rc;

use silvermere_rules::rng::SeededRng;
use silvermere_script::mlua::{Function, Lua, MultiValue, Table, Value};
use silvermere_script::{IdLock, Kind, Limits, StockNames, Tier, Vm, load_sources};

pub use stats::{HookStats, ScriptStats, TRIP_AFTER};

/// Budget stops in a row that switch a script off.
pub const fn stats_trip_after() -> u32 {
    TRIP_AFTER
}

use crate::World;

/// What the engine needs to run the scripts: handed over by `bin` with the world.
#[derive(Debug, Clone, Default)]
pub struct ScriptSetup {
    /// Each script's path and text, in load order.
    pub sources: Vec<(String, String)>,
    /// The memory cap, in bytes.
    pub memory: usize,
    /// `ids.lock` after the definitions, so `sm.id` gives the same numbers at run time.
    pub lock: IdLock,
}

/// The running scripts.
pub struct Host {
    pub(crate) vm: Vm,
    /// `sm.__hooks`: event name to a list of `{ fn, file }`.
    hooks: Table,
    /// `sm.player`: a player handle from a session id.
    pub(crate) player_ctor: Function,
    /// `sm.__forget`: drops a session's `sm.session` table.
    forget: Function,
    pub stats: RefCell<ScriptStats>,
}

thread_local! {
    static HOST: RefCell<Option<Rc<Host>>> = const { RefCell::new(None) };
}

/// The running scripts on this thread, if any.
pub fn host() -> Option<Rc<Host>> {
    HOST.with(|h| h.borrow().clone())
}

/// Stops the scripts on this thread (the engine's end; tests).
pub fn stop() {
    HOST.with(|h| *h.borrow_mut() = None);
}

/// The world's stock names, for `sm.stock` at run time.
fn stock_names(world: &World) -> StockNames {
    let mut s = StockNames::default();
    for c in world.classes.values() {
        s.add(Kind::Class, i64::from(c.number.0), &c.name);
    }
    for i in world.items.values() {
        s.add(Kind::Item, i64::from(i.number.0), &i.name);
    }
    for sh in world.shops.values() {
        s.add(Kind::Shop, i64::from(sh.number.0), &sh.name);
    }
    s
}

/// Builds the VM from `world.script_setup` on this thread and runs the scripts. With no
/// setup, stops any scripts left on this thread. A script error here is a bug the load at
/// start would have caught; it's returned so the engine can log it.
pub fn start(world: &mut World) -> Result<(), String> {
    stop();
    let Some(setup) = world.script_setup.clone() else {
        return Ok(());
    };
    let vm = Vm::new(Limits {
        memory: setup.memory,
    })
    .map_err(|e| e.to_string())?;
    let lua = vm.lua();
    // sm.define, sm.id and sm.stock as at start; what they collect now is dropped
    silvermere_script::define::install(lua, setup.lock.clone(), stock_names(world))
        .map_err(|e| e.to_string())?;
    let prelude: Table = lua
        .load(api::PRELUDE)
        .set_name("=silvermere.prelude")
        .call(vm.op_entry())
        .map_err(|e| e.to_string())?;
    let hooks: Table = prelude.get("hooks").map_err(|e| e.to_string())?;
    let player_ctor: Function = prelude.get("player").map_err(|e| e.to_string())?;
    let forget: Function = prelude.get("forget").map_err(|e| e.to_string())?;
    // the top levels draw from a fixed seed, as at start
    let mut rng = SeededRng::new(0);
    load_sources(&vm, &setup.sources, &mut rng).map_err(|e| e.to_string())?;
    let host = Host {
        vm,
        hooks,
        player_ctor,
        forget,
        stats: RefCell::new(ScriptStats::default()),
    };
    HOST.with(|h| *h.borrow_mut() = Some(Rc::new(host)));
    Ok(())
}

impl Host {
    /// A player handle (`sm.player(id)`) for a hook's arguments.
    pub fn player(&self, id: crate::SessionId) -> silvermere_script::mlua::Result<Value> {
        self.player_ctor.call(i64::from(id.0))
    }
}

/// Whether any script registered for `event`.
pub fn has_hooks(event: &str) -> bool {
    host().is_some_and(|h| {
        h.hooks
            .raw_get::<Option<Table>>(event)
            .ok()
            .flatten()
            .is_some_and(|t| t.raw_len() > 0)
    })
}

/// Calls every hook registered for `event`, in the order they registered, each under the
/// budget of `tier`, with the arguments `args` builds. Returns what each hook returned (a
/// hook that failed, ran out of budget or is switched off returns nothing). With no scripts,
/// or none for `event`, returns at once.
pub fn fire(
    world: &mut World,
    event: &str,
    tier: Tier,
    args: impl Fn(&Host, &Lua) -> silvermere_script::mlua::Result<MultiValue>,
) -> Vec<Value> {
    let Some(host) = host() else {
        return Vec::new();
    };
    let Ok(Some(list)) = host.hooks.raw_get::<Option<Table>>(event) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in list.sequence_values::<Table>().flatten() {
        let (Ok(f), Ok(file)) = (
            entry.raw_get::<Function>("fn"),
            entry.raw_get::<String>("file"),
        ) else {
            continue;
        };
        if host.stats.borrow().is_off(&file) {
            continue;
        }
        let Ok(a) = args(&host, host.vm.lua()) else {
            continue;
        };
        let mut api = api::EngineHost {
            world: &mut *world,
            tier,
        };
        let result = host.vm.call_host::<Value>(&f, a, tier.budget(), &mut api);
        let tripped = host.stats.borrow_mut().record(&file, event, &result);
        match result {
            Ok(o) => out.push(o.value),
            Err(e) => {
                tracing::warn!(target: "silvermere::script", file, event, "script hook failed: {e}")
            }
        }
        if tripped {
            tracing::error!(
                target: "silvermere::script",
                file,
                "script switched off after running past its budget repeatedly; /scripts on {file} switches it back on"
            );
        }
    }
    out
}

/// Drops a session's script state (`sm.session`) when it leaves the game.
pub fn forget_session(id: crate::SessionId) {
    if let Some(h) = host() {
        let _ = h.forget.call::<()>(i64::from(id.0));
    }
}
