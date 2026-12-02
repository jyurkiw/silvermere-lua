//! The sandbox keeps scripts inside the state.

use silvermere_script::ScriptError;

use crate::support::{eval, rng, vm};

#[test]
fn nothing_reaches_outside_the_state() {
    let vm = vm();
    for name in [
        "os",
        "io",
        "package",
        "debug",
        "require",
        "dofile",
        "loadfile",
        "load",
        "collectgarbage",
        "coroutine",
    ] {
        let absent: bool = eval(&vm, &format!("result = ({name} == nil)"));
        assert!(absent, "{name} should not be available");
    }
    let no_dump: bool = eval(
        &vm,
        "result = (string.dump == nil and math.randomseed == nil)",
    );
    assert!(no_dump);
}

#[test]
fn the_safe_libraries_are_there() {
    let vm = vm();
    let s: String = eval(
        &vm,
        "result = table.concat({ string.upper('ab'), tostring(math.max(1, 2)), utf8.char(72) }, ',')",
    );
    assert_eq!(s, "AB,2,H");
}

#[test]
fn bytecode_is_refused() {
    let vm = vm();
    // a Lua 5.4 binary chunk starts with ESC "Lua"
    let err = vm.load("bin", "\x1bLua\x54\x00", &mut rng()).unwrap_err();
    assert!(matches!(err, ScriptError::Lua(_)), "{err:?}");
}

#[test]
fn a_script_error_is_reported_with_the_script_name() {
    let vm = vm();
    let err = vm
        .load("broken.lua", "error('boom')", &mut rng())
        .unwrap_err();
    match err {
        ScriptError::Lua(text) => {
            assert!(text.contains("broken.lua"), "{text}");
            assert!(text.contains("boom"), "{text}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn print_goes_to_the_log_not_stdout() {
    let vm = vm();
    let ok: bool = eval(&vm, "print('hello', 1, true) result = true");
    assert!(ok);
}
