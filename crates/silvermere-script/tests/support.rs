//! Helpers shared by the tests.

use silvermere_rules::rng::SeededRng;
use silvermere_script::{Limits, Vm};

/// A fresh VM with the default limits.
pub fn vm() -> Vm {
    Vm::new(Limits::default()).expect("a new VM")
}

/// A seeded random source.
pub fn rng() -> SeededRng {
    SeededRng::new(7)
}

/// Loads `source` as a chunk and returns what its global `result` holds.
pub fn eval<T: silvermere_script::mlua::FromLua>(vm: &Vm, source: &str) -> T {
    vm.load("test", source, &mut rng()).expect("the chunk runs");
    vm.lua().globals().get("result").expect("a result")
}
