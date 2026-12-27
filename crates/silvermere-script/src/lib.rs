//! The Lua 5.4 scripting runtime: a sandboxed VM, per-call instruction budgets and a memory
//! cap.
//!
//! Scripts are content: sysops write them, players never do. This crate gives them a Lua
//! state with only the safe parts of the standard library (no `os`, `io`, `package`,
//! `debug`, no loading of source or bytecode), randomness drawn from the caller's seeded
//! [`Rng`](silvermere_rules::rng::Rng) so runs replay exactly, and a budget on every call
//! counted in VM instructions so a runaway script is cut off at the same point on every
//! machine. What scripts may *do* to the game (the API over the world) lives in the
//! engine; this crate knows nothing of `World`.

#![forbid(unsafe_code)]

pub mod define;
mod error;
pub mod ids;
pub mod load;
pub mod pack;
mod rng;
pub mod saved;
pub mod vm;

pub use define::{
    Collector, Definitions, Origin, Record, ScriptedCast, ScriptedLair, StockNames, WorldRecords,
};
pub use error::ScriptError;
pub use ids::{IdLock, Kind};
pub use load::{LoadErrors, Loaded, load_dir, load_sources, script_files};
pub use pack::{API_VERSION, Manifest, read_packs};
pub use vm::{Budget, Budgets, Host, Limits, Outcome, RngHost, Tier, Vm};

/// Re-exported so callers build values and functions without naming the `mlua` version.
pub use mlua;
pub use silvermere_content as content;
