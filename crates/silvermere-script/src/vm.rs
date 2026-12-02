//! The Lua state: its sandbox, and calls under a budget with a borrowed random source.

use std::cell::Cell;
use std::rc::Rc;

use mlua::chunk::ChunkMode;
use mlua::{
    FromLuaMulti, Function, HookTriggers, IntoLuaMulti, Lua, LuaOptions, StdLib, Table, Value,
    VmState,
};
use silvermere_rules::rng::Rng;

use crate::ScriptError;
use crate::rng::{RandomValue, random};

/// The message the instruction hook raises to stop a call; [`ScriptError::from_lua`]
/// recognises it.
pub(crate) const BUDGET_MARK: &str = "[silvermere: instruction budget spent]";

/// How often the instruction hook runs, in VM instructions. Budgets are counted in steps of
/// this size: a call stops at the first step past its budget.
pub const HOOK_EVERY: u32 = 100;

/// An instruction budget for one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget(pub u64);

/// How often a hook runs decides how much a script may spend in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Runs on every blow: building a fighter, after a blow, a monster's choice of target.
    Blow,
    /// Runs on a player's action: a command, a round's start, a cast, using an item.
    Action,
    /// Runs on world events: ticks, logins, quest steps.
    Event,
    /// Running a script file's top level when scripts load.
    Load,
}

impl Tier {
    /// The starting budget for the tier.
    pub const fn budget(self) -> Budget {
        Budget(match self {
            Tier::Blow => 10_000,
            Tier::Action => 100_000,
            Tier::Event => 1_000_000,
            Tier::Load => 10_000_000,
        })
    }
}

/// Limits on the whole Lua state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most memory the state may hold, in bytes.
    pub memory: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            memory: 64 * 1024 * 1024,
        }
    }
}

/// A finished call: its result and the instructions it used, in steps of [`HOOK_EVERY`].
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome<R> {
    pub value: R,
    pub instructions: u64,
}

/// A sandboxed Lua 5.4 state.
pub struct Vm {
    lua: Lua,
    /// The table `math.random` reads its source from; set only during a call.
    rng_slot: Table,
}

impl Vm {
    /// A new state with the safe libraries, the memory cap and `math.random` over the
    /// caller's random source.
    pub fn new(limits: Limits) -> Result<Self, ScriptError> {
        let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8;
        let lua = Lua::new_with(libs, LuaOptions::default()).map_err(lua_err)?;
        lua.set_memory_limit(limits.memory).map_err(lua_err)?;
        let rng_slot = lua.create_table().map_err(lua_err)?;
        sandbox(&lua, &rng_slot).map_err(lua_err)?;
        Ok(Vm { lua, rng_slot })
    }

    /// The Lua state, for registering functions and building values.
    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    /// Runs a script's source (text only, never bytecode) under the load budget.
    pub fn load(
        &self,
        name: &str,
        source: &str,
        rng: &mut dyn Rng,
    ) -> Result<Outcome<()>, ScriptError> {
        let chunk = self
            .lua
            .load(source)
            .set_name(format!("@{name}"))
            .set_mode(ChunkMode::Text)
            .into_function()
            .map_err(|e| ScriptError::from_lua(&e, 0))?;
        self.call(&chunk, (), Tier::Load.budget(), rng)
    }

    /// Calls `f` with `args` under `budget`, with `math.random` drawing from `rng` for the
    /// length of the call.
    pub fn call<R: FromLuaMulti>(
        &self,
        f: &Function,
        args: impl IntoLuaMulti,
        budget: Budget,
        rng: &mut dyn Rng,
    ) -> Result<Outcome<R>, ScriptError> {
        let used = Rc::new(Cell::new(0u64));
        let counter = Rc::clone(&used);
        let limit = budget.0;
        self.lua
            .set_hook(
                HookTriggers::new().every_nth_instruction(HOOK_EVERY),
                move |_lua, _debug| {
                    let n = counter.get() + u64::from(HOOK_EVERY);
                    counter.set(n);
                    if n > limit {
                        Err(mlua::Error::runtime(BUDGET_MARK))
                    } else {
                        Ok(VmState::Continue)
                    }
                },
            )
            .map_err(lua_err)?;
        let result = self.lua.scope(|scope| {
            let source =
                scope.create_function_mut(|_, (m, n): (Option<i64>, Option<i64>)| match random(
                    &mut *rng, m, n,
                ) {
                    Ok(RandomValue::Float(x)) => Ok(Value::Number(x)),
                    Ok(RandomValue::Int(i)) => Ok(Value::Integer(i)),
                    Err(e) => Err(mlua::Error::runtime(e)),
                })?;
            self.rng_slot.raw_set("f", source)?;
            let r = f.call::<R>(args);
            self.rng_slot.raw_set("f", Value::Nil)?;
            r
        });
        self.lua.remove_hook();
        let instructions = used.get();
        result
            .map(|value| Outcome {
                value,
                instructions,
            })
            .map_err(|e| ScriptError::from_lua(&e, limit))
    }
}

fn lua_err(e: mlua::Error) -> ScriptError {
    ScriptError::from_lua(&e, 0)
}

/// Takes out everything that reaches outside the state or loads code, and puts in
/// `math.random` over the borrowed source and `print` to the log.
fn sandbox(lua: &Lua, rng_slot: &Table) -> mlua::Result<()> {
    let g = lua.globals();
    for name in ["dofile", "loadfile", "load", "collectgarbage"] {
        g.raw_set(name, Value::Nil)?;
    }
    let string: Table = g.raw_get("string")?;
    string.raw_set("dump", Value::Nil)?;
    let math: Table = g.raw_get("math")?;
    math.raw_set("randomseed", Value::Nil)?;
    let random: Function = lua
        .load(
            "local slot = ...
             return function(m, n)
               local f = slot.f
               if f == nil then error('no random source here', 2) end
               return f(m, n)
             end",
        )
        .set_name("=silvermere.random")
        .call(rng_slot.clone())?;
    math.raw_set("random", random)?;
    // A budget stop must reach the caller: `pcall` and `xpcall` pass every other error to
    // the script as usual but raise the stop again.
    let (pcall, xpcall): (Function, Function) = lua
        .load(
            "local MARK = ...
             local raw_pcall, raw_xpcall, tostring, error = pcall, xpcall, tostring, error
             local function stopped(e)
               local s = tostring(e)
               return s ~= nil and s:find(MARK, 1, true) ~= nil
             end
             local function pass(ok, ...)
               if not ok and stopped((...)) then error((...), 0) end
               return ok, ...
             end
             local function safe_pcall(f, ...) return pass(raw_pcall(f, ...)) end
             local function safe_xpcall(f, h, ...)
               return pass(raw_xpcall(f, function(e)
                 if stopped(e) then return e end
                 return h(e)
               end, ...))
             end
             return safe_pcall, safe_xpcall",
        )
        .set_name("=silvermere.pcall")
        .call(BUDGET_MARK)?;
    g.raw_set("pcall", pcall)?;
    g.raw_set("xpcall", xpcall)?;
    let print = lua.create_function(|_, args: mlua::Variadic<Value>| {
        let line: Vec<String> = args
            .iter()
            .map(|v| v.to_string().unwrap_or_else(|_| format!("{v:?}")))
            .collect();
        tracing::info!(target: "silvermere::script", "{}", line.join("\t"));
        Ok(())
    })?;
    g.raw_set("print", print)?;
    Ok(())
}
