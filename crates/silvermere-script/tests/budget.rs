//! Calls stop at their instruction budget, at the same point every run.

use silvermere_script::mlua::Function;
use silvermere_script::vm::HOOK_EVERY;
use silvermere_script::{Budget, Budgets, Limits, ScriptError, Tier, Vm};

use crate::support::{rng, vm};

fn spin(vm: &Vm) -> Function {
    vm.load(
        "spin",
        "count = 0 function spin() while true do count = count + 1 end end",
        &mut rng(),
    )
    .unwrap();
    vm.lua().globals().get("spin").unwrap()
}

fn summer(vm: &Vm) -> Function {
    vm.load(
        "f",
        "function f(n) local s = 0 for i = 1, n do s = s + i end return s end",
        &mut rng(),
    )
    .unwrap();
    vm.lua().globals().get("f").unwrap()
}

#[test]
fn an_endless_loop_is_stopped() {
    let vm = vm();
    let f = spin(&vm);
    let err = vm
        .call::<()>(&f, (), Budget(10_000), &mut rng())
        .unwrap_err();
    assert!(
        matches!(err, ScriptError::Budget { budget: 10_000 }),
        "{err:?}"
    );
}

#[test]
fn the_stop_comes_at_the_same_instruction_every_run() {
    let mut counts = Vec::new();
    for _ in 0..3 {
        let vm = vm();
        let f = spin(&vm);
        let _ = vm.call::<()>(&f, (), Budget(25_000), &mut rng());
        let n: i64 = vm.lua().globals().get("count").unwrap();
        counts.push(n);
    }
    assert!(counts[0] > 0);
    assert!(counts.iter().all(|&c| c == counts[0]), "{counts:?}");
}

#[test]
fn a_small_call_finishes_and_reports_its_cost() {
    let vm = vm();
    let f = summer(&vm);
    let out = vm
        .call::<i64>(&f, 1000, Tier::Action.budget(), &mut rng())
        .unwrap();
    assert_eq!(out.value, 500_500);
    assert!(
        out.instructions >= u64::from(HOOK_EVERY),
        "{}",
        out.instructions
    );
    assert!(out.instructions < Tier::Action.budget().0);
}

#[test]
fn a_bigger_budget_lets_more_run() {
    let vm = vm();
    let f = summer(&vm);
    assert!(
        vm.call::<i64>(&f, 20_000, Tier::Blow.budget(), &mut rng())
            .is_err()
    );
    assert!(
        vm.call::<i64>(&f, 20_000, Tier::Event.budget(), &mut rng())
            .is_ok()
    );
}

#[test]
fn the_state_still_works_after_a_stop() {
    let vm = vm();
    let f = spin(&vm);
    let _ = vm.call::<()>(&f, (), Budget(1_000), &mut rng());
    let g: Function = vm.lua().load("return 1 + 1").into_function().unwrap();
    assert_eq!(
        vm.call::<i64>(&g, (), Budget(1_000), &mut rng())
            .unwrap()
            .value,
        2
    );
}

#[test]
fn pcall_cannot_swallow_the_stop() {
    let vm = vm();
    vm.load(
        "escape",
        "function escape()
           while true do
             pcall(function() while true do end end)
             xpcall(function() while true do end end, function(e) return e end)
           end
         end
         function caught() return pcall(error, 'ordinary') end",
        &mut rng(),
    )
    .unwrap();
    let f: Function = vm.lua().globals().get("escape").unwrap();
    let err = vm
        .call::<()>(&f, (), Budget(20_000), &mut rng())
        .unwrap_err();
    assert!(matches!(err, ScriptError::Budget { .. }), "{err:?}");
    // ordinary errors are still caught as usual
    let g: Function = vm.lua().globals().get("caught").unwrap();
    let ok = vm
        .call::<bool>(&g, (), Budget(20_000), &mut rng())
        .unwrap()
        .value;
    assert!(!ok);
}

#[test]
fn tiers_rise_with_rarity() {
    assert!(Tier::Blow.budget().0 < Tier::Action.budget().0);
    assert!(Tier::Action.budget().0 < Tier::Event.budget().0);
    assert!(Tier::Event.budget().0 < Tier::Long.budget().0);
    assert!(Tier::Event.budget().0 < Tier::Load.budget().0);
}

/// A state's budgets come from its limits: a lower Blow budget stops a call the default
/// lets through, and the other tiers keep theirs.
#[test]
fn budgets_come_from_the_limits() {
    let tight = Vm::new(Limits {
        budgets: Budgets {
            blow: 1_000,
            ..Budgets::default()
        },
        ..Limits::default()
    })
    .unwrap();
    assert_eq!(tight.budget(Tier::Blow), Budget(1_000));
    assert_eq!(tight.budget(Tier::Action), Tier::Action.budget());
    tight
        .load(
            "spin",
            "function spin(n) local x = 0 for i = 1, n do x = x + i end return x end",
            &mut rng(),
        )
        .unwrap();
    let f: silvermere_script::mlua::Function = tight.lua().globals().get("spin").unwrap();
    assert!(
        tight
            .call::<i64>(&f, 1_000, tight.budget(Tier::Blow), &mut rng())
            .is_err()
    );
    let vm = Vm::new(Limits::default()).unwrap();
    vm.load(
        "spin",
        "function spin(n) local x = 0 for i = 1, n do x = x + i end return x end",
        &mut rng(),
    )
    .unwrap();
    let f: silvermere_script::mlua::Function = vm.lua().globals().get("spin").unwrap();
    assert!(
        vm.call::<i64>(&f, 1_000, vm.budget(Tier::Blow), &mut rng())
            .is_ok()
    );
}
