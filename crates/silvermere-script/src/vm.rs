//! The Lua state: its sandbox, and calls under a budget with a borrowed random source.

use std::cell::RefCell;
use std::rc::Rc;

use mlua::chunk::ChunkMode;
use mlua::{
    FromLuaMulti, Function, HookTriggers, IntoLuaMulti, Lua, LuaOptions, MultiValue, StdLib, Table,
    Value, VmState,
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
    /// Runs once a slow cycle (30 seconds): `long_tick`, for world events that plan ahead.
    Long,
    /// Running a script file's top level when scripts load.
    Load,
}

impl Tier {
    /// The tier's default budget ([`Budgets::default`]). A running VM's budgets come from
    /// its [`Limits`] ([`Vm::budget`]), which a sysop can raise in `[scripts.budgets]`.
    pub const fn budget(self) -> Budget {
        Budget(match self {
            Tier::Blow => 10_000,
            Tier::Action => 100_000,
            Tier::Event => 1_000_000,
            Tier::Long => 10_000_000,
            Tier::Load => 10_000_000,
        })
    }
}

/// The instruction budget of each tier: what one call may spend before it is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgets {
    /// [`Tier::Blow`].
    pub blow: u64,
    /// [`Tier::Action`].
    pub action: u64,
    /// [`Tier::Event`].
    pub event: u64,
    /// [`Tier::Long`].
    pub long: u64,
    /// [`Tier::Load`].
    pub load: u64,
}

impl Default for Budgets {
    fn default() -> Self {
        Budgets {
            blow: Tier::Blow.budget().0,
            action: Tier::Action.budget().0,
            event: Tier::Event.budget().0,
            long: Tier::Long.budget().0,
            load: Tier::Load.budget().0,
        }
    }
}

impl Budgets {
    /// The budget for `tier`.
    pub fn get(&self, tier: Tier) -> Budget {
        Budget(match tier {
            Tier::Blow => self.blow,
            Tier::Action => self.action,
            Tier::Event => self.event,
            Tier::Long => self.long,
            Tier::Load => self.load,
        })
    }
}

/// Limits on the whole Lua state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most memory the state may hold, in bytes.
    pub memory: usize,
    /// Each tier's instruction budget.
    pub budgets: Budgets,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            memory: 64 * 1024 * 1024,
            budgets: Budgets::default(),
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
    /// The table `math.random` and the world operations read their source from (`f`, `op`);
    /// set only during a call.
    rng_slot: Table,
    /// [`Vm::op_entry`].
    op_entry: Function,
    /// The calls in progress, innermost last.
    frames: Rc<RefCell<Vec<Frame>>>,
    /// Each tier's budget, from the [`Limits`] the state was made with.
    budgets: Budgets,
}

/// What a call lends its script: the random source, and the world's operations.
///
/// The engine implements this over `World`; a plain random source ([`RngHost`]) serves when
/// a call needs no world (loading, tests).
pub trait Host {
    /// The random source `math.random` draws from.
    fn rng(&mut self) -> &mut dyn Rng;
    /// One world operation a script asked for (`op`, its arguments); the result goes back
    /// to the script.
    fn op(&mut self, lua: &Lua, op: &str, args: MultiValue) -> mlua::Result<MultiValue>;
}

/// A [`Host`] with a random source and no world: every operation is refused.
pub struct RngHost<'a>(pub &'a mut dyn Rng);

impl Host for RngHost<'_> {
    fn rng(&mut self) -> &mut dyn Rng {
        self.0
    }
    fn op(&mut self, _lua: &Lua, op: &str, _args: MultiValue) -> mlua::Result<MultiValue> {
        Err(mlua::Error::runtime(format!(
            "`{op}` needs the world, which isn't reachable here"
        )))
    }
}

/// One call in progress: instructions used and its budget.
#[derive(Debug, Clone, Copy)]
struct Frame {
    used: u64,
    limit: u64,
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
        let op_entry: Function = lua
            .load(
                "local slot = ...
                 return function(op, ...)
                   local f = slot.op
                   if f == nil then error('the world is not reachable here', 2) end
                   return f(op, ...)
                 end",
            )
            .set_name("=silvermere.op")
            .call(rng_slot.clone())
            .map_err(lua_err)?;
        // One hook for the state's life: every call in progress counts each step, so a call
        // made from inside another (a hook firing from a script's own action) spends both
        // budgets, and the outer call keeps its budget when the inner one returns.
        let frames: Rc<RefCell<Vec<Frame>>> = Rc::new(RefCell::new(Vec::new()));
        let counting = Rc::clone(&frames);
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(HOOK_EVERY),
            move |_lua, _debug| {
                let mut over = false;
                for f in counting.borrow_mut().iter_mut() {
                    f.used += u64::from(HOOK_EVERY);
                    over |= f.used > f.limit;
                }
                if over {
                    Err(mlua::Error::runtime(BUDGET_MARK))
                } else {
                    Ok(VmState::Continue)
                }
            },
        )
        .map_err(lua_err)?;
        Ok(Vm {
            lua,
            rng_slot,
            op_entry,
            frames,
            budgets: limits.budgets,
        })
    }

    /// The budget for a call at `tier`, from the [`Limits`] the state was made with.
    pub fn budget(&self, tier: Tier) -> Budget {
        self.budgets.get(tier)
    }

    /// The Lua state, for registering functions and building values.
    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    /// `function(op, ...)`: the entry a prelude's API functions call to reach the
    /// [`Host`] of the call in progress; an error outside a call.
    pub fn op_entry(&self) -> Function {
        self.op_entry.clone()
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
        self.call(&chunk, (), self.budget(Tier::Load), rng)
    }

    /// Calls `f` with `args` under `budget`, with `math.random` drawing from `rng` for the
    /// length of the call and no world.
    pub fn call<R: FromLuaMulti>(
        &self,
        f: &Function,
        args: impl IntoLuaMulti,
        budget: Budget,
        rng: &mut dyn Rng,
    ) -> Result<Outcome<R>, ScriptError> {
        self.call_host(f, args, budget, &mut RngHost(rng))
    }

    /// Calls `f` with `args` under `budget`, lending `host` (random source and world
    /// operations) for the length of the call. Calls nest: the outer call's source and
    /// operations come back when an inner one returns.
    pub fn call_host<R: FromLuaMulti>(
        &self,
        f: &Function,
        args: impl IntoLuaMulti,
        budget: Budget,
        host: &mut dyn Host,
    ) -> Result<Outcome<R>, ScriptError> {
        let limit = budget.0;
        self.frames.borrow_mut().push(Frame { used: 0, limit });
        let host = RefCell::new(host);
        let result = self.lua.scope(|scope| {
            let source = scope.create_function(|_, (m, n): (Option<i64>, Option<i64>)| {
                let mut h = host.try_borrow_mut().map_err(|_| {
                    mlua::Error::runtime("math.random can't run inside a world operation")
                })?;
                match random(h.rng(), m, n) {
                    Ok(RandomValue::Float(x)) => Ok(Value::Number(x)),
                    Ok(RandomValue::Int(i)) => Ok(Value::Integer(i)),
                    Err(e) => Err(mlua::Error::runtime(e)),
                }
            })?;
            let op = scope.create_function(|lua, (name, args): (String, MultiValue)| {
                let mut h = host.try_borrow_mut().map_err(|_| {
                    mlua::Error::runtime("a world operation can't run inside another")
                })?;
                h.op(lua, &name, args)
            })?;
            let prev_f: Value = self.rng_slot.raw_get("f")?;
            let prev_op: Value = self.rng_slot.raw_get("op")?;
            self.rng_slot.raw_set("f", source)?;
            self.rng_slot.raw_set("op", op)?;
            let r = f.call::<R>(args);
            self.rng_slot.raw_set("f", prev_f)?;
            self.rng_slot.raw_set("op", prev_op)?;
            r
        });
        let frame = self
            .frames
            .borrow_mut()
            .pop()
            .unwrap_or(Frame { used: 0, limit });
        result
            .map(|value| Outcome {
                value,
                instructions: frame.used,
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
