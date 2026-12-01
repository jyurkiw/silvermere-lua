//! Calls with a host: world operations go to the host of the call in progress, and calls
//! nest without losing the outer call's host or budget.

use std::cell::RefCell;
use std::rc::Rc;

use silvermere_rules::rng::{Rng, SeededRng};
use silvermere_script::mlua::{Function, IntoLuaMulti, Lua, MultiValue};
use silvermere_script::{Budget, Host, ScriptError, Tier, Vm};

use crate::support::{rng, vm};

/// A host that answers `name` with its own name, and `inner` by calling `inner_fn` in a
/// nested call with a second host.
struct Named {
    name: &'static str,
    rng: SeededRng,
    vm: Option<(Rc<Vm>, Function)>,
    log: Rc<RefCell<Vec<String>>>,
}

impl Host for Named {
    fn rng(&mut self) -> &mut dyn Rng {
        &mut self.rng
    }
    fn op(
        &mut self,
        lua: &Lua,
        op: &str,
        _args: MultiValue,
    ) -> silvermere_script::mlua::Result<MultiValue> {
        self.log.borrow_mut().push(format!("{}:{op}", self.name));
        match op {
            "name" => self.name.into_lua_multi(lua),
            "inner" => {
                let (vm, f) = self.vm.clone().expect("a nested function");
                let mut inner = Named {
                    name: "inner",
                    rng: SeededRng::new(2),
                    vm: None,
                    log: Rc::clone(&self.log),
                };
                let r = vm
                    .call_host::<String>(&f, (), Budget(5_000), &mut inner)
                    .map_err(|e| silvermere_script::mlua::Error::runtime(e.to_string()))?;
                r.value.into_lua_multi(lua)
            }
            _ => Err(silvermere_script::mlua::Error::runtime("unknown")),
        }
    }
}

fn setup(source: &str) -> (Rc<Vm>, Function, Function) {
    let vm = Rc::new(vm());
    vm.lua().globals().set("op", vm.op_entry()).unwrap();
    vm.load("t", source, &mut rng()).unwrap();
    let outer: Function = vm.lua().globals().get("outer").unwrap();
    let inner: Function = vm.lua().globals().get("inner").unwrap();
    (vm, outer, inner)
}

#[test]
fn operations_reach_the_host_and_nested_calls_restore_it() {
    let (vm, outer, inner) = setup(
        "function inner() return op('name') end
         function outer() local a = op('name') local b = op('inner') local c = op('name') return a .. ',' .. b .. ',' .. c end",
    );
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut host = Named {
        name: "outer",
        rng: SeededRng::new(1),
        vm: Some((Rc::clone(&vm), inner)),
        log: Rc::clone(&log),
    };
    // a nested call can't borrow the outer host while it's busy, so the outer host's own
    // `inner` op makes it with a second host
    let out = vm.call_host::<String>(&outer, (), Tier::Event.budget(), &mut host);
    // the nested call happens inside the outer host's op; the outer op entry comes back after
    let out = out.unwrap().value;
    assert_eq!(out, "outer,inner,outer");
    assert_eq!(
        *log.borrow(),
        vec!["outer:name", "outer:inner", "inner:name", "outer:name"]
    );
}

#[test]
fn operations_outside_a_call_are_refused() {
    let vm = vm();
    let entry = vm.op_entry();
    let err = entry.call::<()>("name").unwrap_err();
    assert!(err.to_string().contains("not reachable"), "{err}");
}

#[test]
fn the_plain_call_has_no_world() {
    let vm = vm();
    vm.lua().globals().set("op", vm.op_entry()).unwrap();
    vm.load("t", "function f() return op('name') end", &mut rng())
        .unwrap();
    let f: Function = vm.lua().globals().get("f").unwrap();
    let err = vm
        .call::<String>(&f, (), Tier::Event.budget(), &mut rng())
        .unwrap_err();
    assert!(
        matches!(err, ScriptError::Lua(ref t) if t.contains("needs the world")),
        "{err:?}"
    );
}

#[test]
fn a_nested_call_spends_the_outer_budget_too() {
    let (vm, outer, inner) = setup(
        "function inner() local s = 0 for i = 1, 300 do s = s + i end return 'x' end
         function outer() for i = 1, 50 do op('inner') end return 'done' end",
    );
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut host = Named {
        name: "outer",
        rng: SeededRng::new(1),
        vm: Some((Rc::clone(&vm), inner)),
        log,
    };
    // each inner call fits its own 5,000 budget, but fifty of them don't fit the outer 20,000
    let err = vm
        .call_host::<String>(&outer, (), Budget(20_000), &mut host)
        .unwrap_err();
    assert!(err.to_string().contains("budget"), "{err}");
}
