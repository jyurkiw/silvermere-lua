//! What each script's hooks cost, and the circuit breaker.
//!
//! Every hook call is counted per script file and event: calls, instructions, the worst
//! single call, errors and budget stops. A script whose hooks run past their budget
//! [`TRIP_AFTER`] times in a row is switched off: its hooks are skipped (the game carries on
//! as without them) until a sysop switches it back on.

use std::collections::{BTreeMap, BTreeSet};

use silvermere_script::mlua::Value;
use silvermere_script::{Outcome, ScriptError};

/// Budget stops in a row that switch a script off.
pub const TRIP_AFTER: u32 = 3;

/// One script file's counts for one event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HookStats {
    pub calls: u64,
    pub instructions: u64,
    pub worst: u64,
    pub errors: u64,
    pub budget_stops: u64,
}

/// Every script's counts, and which scripts are switched off.
#[derive(Debug, Clone, Default)]
pub struct ScriptStats {
    pub hooks: BTreeMap<(String, String), HookStats>,
    /// Budget stops in a row, per file.
    streak: BTreeMap<String, u32>,
    off: BTreeSet<String>,
}

impl ScriptStats {
    /// Counts one call of `file`'s hook for `event`; true when this call switched the
    /// script off.
    pub fn record(
        &mut self,
        file: &str,
        event: &str,
        result: &Result<Outcome<Value>, ScriptError>,
    ) -> bool {
        let s = self
            .hooks
            .entry((file.to_string(), event.to_string()))
            .or_default();
        s.calls += 1;
        let streak = self.streak.entry(file.to_string()).or_default();
        match result {
            Ok(o) => {
                s.instructions += o.instructions;
                s.worst = s.worst.max(o.instructions);
                *streak = 0;
            }
            Err(ScriptError::Budget { budget }) => {
                s.instructions += budget;
                s.worst = s.worst.max(*budget);
                s.budget_stops += 1;
                *streak += 1;
                if *streak >= TRIP_AFTER && self.off.insert(file.to_string()) {
                    return true;
                }
            }
            Err(_) => {
                s.errors += 1;
                *streak = 0;
            }
        }
        false
    }

    /// Whether `file` is switched off.
    pub fn is_off(&self, file: &str) -> bool {
        self.off.contains(file)
    }

    /// Switches `file` back on; false when it wasn't off.
    pub fn switch_on(&mut self, file: &str) -> bool {
        self.streak.remove(file);
        self.off.remove(file)
    }

    /// The files switched off.
    pub fn off(&self) -> impl Iterator<Item = &str> {
        self.off.iter().map(String::as_str)
    }
}
