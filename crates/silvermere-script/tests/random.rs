//! `math.random` draws from the caller's seeded source.

use proptest::prelude::*;
use silvermere_rules::rng::SeededRng;
use silvermere_script::mlua::{Function, Table};
use silvermere_script::{Tier, Vm};

use crate::support::{rng, vm};

fn function(vm: &Vm, source: &str, name: &str) -> Function {
    vm.load("r", source, &mut rng()).unwrap();
    vm.lua().globals().get(name).unwrap()
}

fn rolls(seed: u64) -> Vec<i64> {
    let vm = vm();
    let f = function(
        &vm,
        "function rolls() local t = {} for i = 1, 20 do t[i] = math.random(1, 6) end return t end",
        "rolls",
    );
    let mut source = SeededRng::new(seed);
    vm.call::<Vec<i64>>(&f, (), Tier::Action.budget(), &mut source)
        .unwrap()
        .value
}

#[test]
fn the_same_seed_gives_the_same_rolls() {
    assert_eq!(rolls(11), rolls(11));
    assert_ne!(rolls(11), rolls(12));
}

#[test]
fn random_outside_a_call_is_an_error() {
    let vm = vm();
    let math: Table = vm.lua().globals().get("math").unwrap();
    let f: Function = math.get("random").unwrap();
    // called directly, not through Vm::call: no source is lent
    assert!(f.call::<i64>((1, 6)).is_err());
}

#[test]
fn a_stored_random_still_works_in_a_later_call() {
    let vm = vm();
    let f = function(
        &vm,
        "local r = math.random function roll() return r(1, 6) end",
        "roll",
    );
    let v = vm
        .call::<i64>(&f, (), Tier::Blow.budget(), &mut rng())
        .unwrap()
        .value;
    assert!((1..=6).contains(&v));
}

#[test]
fn an_empty_interval_is_an_error() {
    let vm = vm();
    let f = function(&vm, "function bad() return math.random(5, 1) end", "bad");
    assert!(
        vm.call::<i64>(&f, (), Tier::Blow.budget(), &mut rng())
            .is_err()
    );
}

proptest! {
    #[test]
    fn rolls_stay_in_their_range(seed in 0u64..1000, lo in -100_000i64..100_000, span in 0i64..200_000) {
        let hi = lo + span;
        let vm = vm();
        let f = function(&vm, "function roll(a, b) return math.random(a, b) end", "roll");
        let v = vm.call::<i64>(&f, (lo, hi), Tier::Blow.budget(), &mut SeededRng::new(seed)).unwrap().value;
        prop_assert!(lo <= v && v <= hi);
    }

    #[test]
    fn floats_are_below_one(seed in 0u64..1000) {
        let vm = vm();
        let f = function(&vm, "function roll() return math.random() end", "roll");
        let v = vm.call::<f64>(&f, (), Tier::Blow.budget(), &mut SeededRng::new(seed)).unwrap().value;
        prop_assert!((0.0..1.0).contains(&v));
    }
}
