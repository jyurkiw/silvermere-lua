//! The memory cap holds.

use silvermere_script::mlua::Function;
use silvermere_script::{Limits, ScriptError, Tier, Vm};

use crate::support::rng;

fn small_vm() -> Vm {
    Vm::new(Limits {
        memory: 4 * 1024 * 1024,
        ..Limits::default()
    })
    .unwrap()
}

#[test]
fn a_script_that_grows_without_end_hits_the_cap() {
    let vm = small_vm();
    vm.load(
        "grow",
        "function grow() local t = {} for i = 1, 10000000 do t[i] = string.rep('x', 100) .. i end end",
        &mut rng(),
    )
    .unwrap();
    let f: Function = vm.lua().globals().get("grow").unwrap();
    let err = vm
        .call::<()>(&f, (), Tier::Load.budget(), &mut rng())
        .unwrap_err();
    assert!(matches!(err, ScriptError::Memory(_)), "{err:?}");
}

#[test]
fn the_state_recovers_after_the_cap() {
    let vm = small_vm();
    let big = vm.load(
        "big",
        "local s = string.rep('x', 8 * 1024 * 1024)",
        &mut rng(),
    );
    assert!(big.is_err());
    vm.load("small", "result = 40 + 2", &mut rng()).unwrap();
    let r: i64 = vm.lua().globals().get("result").unwrap();
    assert_eq!(r, 42);
}
