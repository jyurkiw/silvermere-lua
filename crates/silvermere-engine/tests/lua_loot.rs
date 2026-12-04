//! Loot in Lua: the `lua <name>` clause of text scripts, `sm.loot` weighted tables, giving
//! and dropping items (limited copies honoured), and the `monster_loot` hook at a death.

use crate::combat_flow::{ARENA, RAT, alive, kang, spawn, world};

use std::sync::Arc;

use silvermere_engine::World;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::scripts::{LineResult, perform_matched_action};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::MessageLevel;
use silvermere_types::ids::{ItemNo, RoomKey};

fn scripted(w: &mut World, source: &str) {
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("loot.lua".into(), source.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(w).expect("scripts start");
}

/// Two item numbers the fixture world has.
fn two_items(w: &World) -> (i32, i32) {
    let mut ns: Vec<i32> = w.items.keys().map(|n| n.0).filter(|&n| n > 0).collect();
    ns.sort_unstable();
    (ns[0], ns[1])
}

fn carries(w: &World, id: silvermere_engine::SessionId, n: i32) -> bool {
    w.session(id)
        .and_then(|s| s.player())
        .is_some_and(|p| p.items.contains(&ItemNo(n)))
}

fn on_floor(w: &World, room: RoomKey, n: i32) -> bool {
    w.room_state
        .get(&room)
        .is_some_and(|s| s.items.iter().any(|i| i.item == ItemNo(n)))
}

#[test]
fn kw_lua() {
    let mut w = world();
    scripted(
        &mut w,
        "ran = {}
         sm.clause('yes', function(p) ran[#ran + 1] = 'yes:' .. p.name end)
         sm.clause('no', function(p) ran[#ran + 1] = 'no' return false end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    // a clause that returns nothing lets the line go on; false stops it like a failed check
    assert_eq!(
        perform_matched_action(&mut w, k, "lua yes:lua yes"),
        LineResult::Ok
    );
    assert_eq!(
        perform_matched_action(&mut w, k, "lua no:lua yes"),
        LineResult::Stop
    );
    let ran: Vec<String> = lua::host().unwrap().global("ran").unwrap();
    assert_eq!(ran, vec!["yes:Kasimir", "yes:Kasimir", "no"]);
    // an unknown clause doesn't stop the line
    assert_eq!(
        perform_matched_action(&mut w, k, "lua nobody"),
        LineResult::Ok
    );
    lua::stop();
}

#[test]
fn a_clause_without_scripts_is_a_no_op() {
    let mut w = world();
    lua::start(&mut w).unwrap();
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    assert_eq!(
        perform_matched_action(&mut w, k, "lua anything"),
        LineResult::Ok
    );
}

#[test]
fn a_loot_table_gives_its_item_to_the_player() {
    let mut w = world();
    let (a, _) = two_items(&w);
    scripted(
        &mut w,
        &format!(
            "sm.loot.table('only', {{ {{ 1, item = {a} }} }})
             sm.clause('chest', function(p) sm.loot.give(p, 'only') end)"
        ),
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    assert_eq!(
        perform_matched_action(&mut w, k, "lua chest"),
        LineResult::Ok
    );
    assert!(carries(&w, k, a));
    lua::stop();
}

#[test]
fn rolls_follow_the_weights_and_draw_from_the_world() {
    let roll = |seed: u64| {
        let mut w = world();
        let (a, b) = two_items(&w);
        scripted(
            &mut w,
            &format!(
                "sm.loot.table('t', {{ {{ 3, item = {a} }}, {{ 1, item = {b} }}, {{ 0, nothing = true }} }})
                 sm.on('roll', function()
                   local n = {{}}
                   for i = 1, 400 do local e = sm.loot.roll('t') n[e.item] = (n[e.item] or 0) + 1 end
                   return {{ n[{a}] or 0, n[{b}] or 0 }}
                 end)"
            ),
        );
        w.rng = silvermere_engine::SeededRng::new(seed);
        let k = kang(&mut w, "Kasimir", MessageLevel::High);
        let out = lua::fire(&mut w, "roll", Tier::Event, |h, lua| {
            h.player(k)?.into_lua_multi(lua)
        });
        let Value::Table(t) = &out[0] else {
            panic!("{out:?}")
        };
        let counts = (t.get::<i64>(1).unwrap(), t.get::<i64>(2).unwrap());
        lua::stop();
        counts
    };
    let (a, b) = roll(9);
    assert_eq!(a + b, 400, "a weight of 0 never comes up");
    assert!(a > 2 * b, "three to one: {a} vs {b}");
    assert_eq!(roll(9), roll(9));
}

#[test]
fn a_limited_item_with_no_copy_free_falls_to_otherwise() {
    let mut w = world();
    let (a, b) = two_items(&w);
    if let Some(it) = w.items.get_mut(&ItemNo(a)) {
        it.limit = 1;
        it.active = 1;
    }
    scripted(
        &mut w,
        &format!(
            "sm.loot.table('rare', {{ {{ 1, item = {a}, limited = true, otherwise = {b} }} }})
             sm.clause('chest', function(p) sm.loot.give(p, 'rare') end)"
        ),
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    perform_matched_action(&mut w, k, "lua chest");
    assert!(!carries(&w, k, a));
    assert!(carries(&w, k, b));
    lua::stop();
}

#[test]
fn a_dying_monster_leaves_what_a_script_adds() {
    let mut w = world();
    let (a, _) = two_items(&w);
    scripted(
        &mut w,
        &format!(
            "sm.loot.table('rat_extra', {{ {{ 1, item = {a} }} }})
             seen = ''
             sm.on('monster_loot', function(m, killer)
               seen = m.name .. ' by ' .. tostring(killer and killer.name)
               sm.loot.drop(m, 'rat_extra')
             end)"
        ),
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = spawn(&mut w, RAT, ARENA, 1);
    let room = RoomKey::new(1, ARENA);
    // a kill by Kasimir through the script API, so the death is certain
    let (_, killed) =
        silvermere_engine::lua::combat::damage_monster(&mut w, rat, 30000, None, Some(k), false)
            .unwrap();
    assert!(killed && !alive(&w, rat));
    let seen: String = lua::host().unwrap().global("seen").unwrap();
    assert_eq!(seen, "giant rat by Kasimir");
    assert!(on_floor(&w, room, a));
    lua::stop();
}

#[test]
fn giving_and_dropping_are_action_tier() {
    let mut w = world();
    let (a, _) = two_items(&w);
    scripted(
        &mut w,
        &format!("sm.on('blow_give', function(p) p:give({a}) end)"),
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    lua::fire(&mut w, "blow_give", Tier::Blow, |h, lua| {
        h.player(k)?.into_lua_multi(lua)
    });
    assert!(!carries(&w, k, a));
    lua::stop();
}

#[test]
fn bad_tables_and_clauses_fail_the_load() {
    let mut w = world();
    for bad in [
        "sm.loot.table('t', {})",
        "sm.loot.table('t', { { 1.5, item = 1 } })",
        "sm.loot.table('t', { { 1 } })",
        "sm.loot.table('t', { { 0, item = 1 } })",
        "sm.clause('two words', function() end)",
        "sm.clause('x', function() end) sm.clause('x', function() end)",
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
