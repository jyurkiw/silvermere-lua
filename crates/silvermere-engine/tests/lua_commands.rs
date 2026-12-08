//! Script commands (`sm.command`), `/scripts`, and the login, logout and round events.

use crate::common;

use std::sync::Arc;

use common::{enter, tiny_world};
use silvermere_engine::commands::input::execute_input;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::tell::palette_of;
use silvermere_engine::{SessionId, World};
use silvermere_script::IdLock;
use silvermere_types::enums::MessageLevel;

const ROOM: u32 = 1;

fn scripted(world: &mut World, sources: &[(&str, &str)]) {
    world.script_setup = Some(Arc::new(ScriptSetup {
        sources: sources
            .iter()
            .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
            .collect(),
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(world).expect("scripts start");
}

fn text_of(world: &mut World, id: SessionId) -> String {
    let palette = palette_of(world, id);
    let s = world.session_mut(id).unwrap();
    let out = s.output.render(palette, b"");
    s.output.clear();
    String::from_utf8_lossy(&silvermere_text::strip_ansi(&out)).into_owned()
}

fn typed(world: &mut World, id: SessionId, line: &str) -> String {
    execute_input(world, id, line, false);
    text_of(world, id)
}

const STOMP: &str = r#"
sm.command{
  word = "stomp", min = 3,
  run = function(p, words, rest)
    p:tell("You stomp" .. (rest ~= "" and (" at " .. rest) or "") .. "!")
    p:say_room(p.name .. " stomps!")
  end,
}
"#;

#[test]
fn a_script_command_runs_by_abbreviation() {
    let mut w = tiny_world(4);
    scripted(&mut w, &[("stomp.lua", STOMP)]);
    let a = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    let b = enter(&mut w, "Brenna", ROOM, MessageLevel::High);
    assert!(typed(&mut w, a, "stomp").contains("You stomp!"));
    assert!(text_of(&mut w, b).contains("Aldric stomps!"));
    assert!(typed(&mut w, a, "sto the rat").contains("You stomp at the rat!"));
    // too short for the command: the stock parser answers instead
    assert!(!typed(&mut w, a, "st").contains("You stomp"));
    lua::stop();
}

#[test]
fn allow_picks_who_gets_a_stock_word() {
    let mut w = tiny_world(4);
    scripted(
        &mut w,
        &[(
            "kick.lua",
            r#"sm.command{ word = "kick", min = 1,
                 allow = function(p) return p.name == "Brenna" end,
                 run = function(p) p:tell("A script kick!") end }"#,
        )],
    );
    let a = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    let b = enter(&mut w, "Brenna", ROOM, MessageLevel::High);
    let stock = typed(&mut w, a, "kick");
    assert!(!stock.contains("A script kick!"), "{stock}");
    assert!(typed(&mut w, b, "kick").contains("A script kick!"));
    lua::stop();
}

#[test]
fn a_command_returning_false_passes_the_word_on() {
    let mut w = tiny_world(4);
    scripted(
        &mut w,
        &[(
            "pass.lua",
            r#"sm.command{ word = "look", run = function(p) p:tell("seen") return false end }"#,
        )],
    );
    let a = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    let with_script = typed(&mut w, a, "look");
    lua::stop();
    let mut w2 = tiny_world(4);
    let a2 = enter(&mut w2, "Aldric", ROOM, MessageLevel::High);
    let stock = typed(&mut w2, a2, "look");
    assert!(with_script.contains("seen"));
    assert!(
        with_script.contains(stock.trim()),
        "{with_script:?} / {stock:?}"
    );
}

#[test]
fn a_failing_command_passes_the_word_on() {
    let mut w = tiny_world(4);
    scripted(
        &mut w,
        &[(
            "bad.lua",
            r#"sm.command{ word = "frob", run = function() error("broken") end }"#,
        )],
    );
    let a = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    let out = typed(&mut w, a, "frob");
    assert!(!out.contains("broken"));
    let h = lua::host().unwrap();
    assert_eq!(
        h.stats.borrow().hooks[&("bad.lua".to_string(), "command:frob".to_string())].errors,
        1
    );
    lua::stop();
}

#[test]
fn without_scripts_words_go_to_the_stock_parser() {
    let mut w = tiny_world(4);
    lua::start(&mut w).unwrap();
    let a = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    assert!(!lua::try_command(
        &mut w,
        a,
        &silvermere_engine::commands::CommandLine::parse("stomp")
    ));
}

#[test]
fn bad_command_specs_fail_the_load() {
    let mut w = tiny_world(4);
    for bad in [
        "sm.command{ word = 'x' }",
        "sm.command{ word = 'two words', run = function() end }",
        "sm.command{ word = '##', run = function() end }",
        "sm.command{ word = 'a#', run = function() end }",
        "sm.command{ word = 'x', min = 5, run = function() end }",
        "sm.command{ word = 'x', allow = 3, run = function() end }",
    ] {
        w.script_setup = Some(Arc::new(ScriptSetup {
            sources: vec![("bad.lua".into(), bad.into())],
            memory: 16 * 1024 * 1024,
            budgets: Default::default(),
            lock: IdLock::default(),
        }));
        assert!(lua::start(&mut w).is_err(), "{bad}");
    }
    lua::stop();
}

#[test]
fn scripts_lists_counts_for_sysops_only() {
    let mut w = tiny_world(4);
    scripted(&mut w, &[("stomp.lua", STOMP)]);
    let a = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    typed(&mut w, a, "stomp");
    // not a sysop: the stock parser's answer, no table
    assert!(!typed(&mut w, a, "/scripts").contains("Script hook"));
    w.session_mut(a).unwrap().flags.sysop = true;
    let out = typed(&mut w, a, "/scripts");
    assert!(out.contains("Script hook"), "{out}");
    assert!(out.contains("stomp.lua command:stomp"), "{out}");
    assert!(out.contains("No script is switched off."), "{out}");
    let out = typed(&mut w, a, "/scripts on stomp.lua");
    assert!(out.contains("stomp.lua was not switched off."), "{out}");
    lua::stop();
}

/// A word may start with `#`, and `p.sysop` lets a command answer operators only: the
/// sysop or a game operator.
#[test]
fn a_hash_word_for_operators_only() {
    let mut w = tiny_world(4);
    scripted(
        &mut w,
        &[(
            "where.lua",
            r##"sm.command{ word = "#where", min = 2, allow = function(p) return p.sysop end,
                 run = function(p) p:tell("Map " .. p.map .. " Room " .. p.room) end }"##,
        )],
    );
    let a = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    let out = typed(&mut w, a, "#where");
    assert!(!out.contains("Map 1"), "not an operator: {out}");
    w.session_mut(a).unwrap().flags.sysop = true;
    assert!(typed(&mut w, a, "#where").contains("Map 1 Room 1"));
    assert!(
        typed(&mut w, a, "#w").contains("Map 1 Room 1"),
        "by abbreviation"
    );
    w.session_mut(a).unwrap().flags.sysop = false;
    w.session_mut(a).unwrap().flags.gameop = true;
    assert!(
        typed(&mut w, a, "#where").contains("Map 1 Room 1"),
        "a game operator too"
    );
    lua::stop();
}

#[test]
fn login_logout_and_round_events_fire() {
    let mut w = tiny_world(4);
    scripted(
        &mut w,
        &[(
            "events.lua",
            r#"
            log = {}
            sm.on('login', function(p) p:tell('Welcome back, ' .. p.name .. '.') sm.session(p).seen = true end)
            sm.on('logout', function(p) log[#log + 1] = 'out:' .. tostring(p.name) end)
            rounds = 0
            sm.on('round_tick', function() rounds = rounds + 1 end)
            "#,
        )],
    );
    let a = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    lua::on_login(&mut w, a);
    assert!(text_of(&mut w, a).contains("Welcome back, Aldric."));
    silvermere_engine::combat::autocombat::background_energy(&mut w);
    silvermere_engine::combat::autocombat::background_energy(&mut w);
    let h = lua::host().unwrap();
    let rounds: i64 = h.global("rounds").unwrap();
    assert_eq!(rounds, 2);
    lua::on_logout(&mut w, a);
    let log: Vec<String> = h.global("log").unwrap();
    assert_eq!(log, vec!["out:Aldric".to_string()]);
    lua::stop();
}
