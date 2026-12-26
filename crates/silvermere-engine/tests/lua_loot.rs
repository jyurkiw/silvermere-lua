//! Loot in Lua: the `lua <name>` clause of text scripts, `sm.loot` weighted tables, giving
//! and dropping items (limited copies honoured), and the `monster_loot` hook at a death.

use crate::combat_flow::{ARENA, KOBOLD, RAT, alive, kang, spawn, world};

use std::sync::Arc;

use silvermere_engine::World;
use silvermere_engine::event_loop::{EngineOutput, PersistRequest};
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
fn a_text_race_hook_lets_a_player_past_another_races_line() {
    let mut w = world();
    scripted(
        &mut w,
        "asked = {}
         sm.on('text_race', function(p, race)
           asked[#asked + 1] = p.name .. ':' .. p.race .. ':' .. race
           if race == 2 then return true end
           if race == 3 then return 'yes' end
         end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let own = w.session(k).unwrap().player().unwrap().race.0;
    assert!(own > 4, "none of the races asked for below");
    assert_eq!(perform_matched_action(&mut w, k, "race 2"), LineResult::Ok);
    // only `true` lets them past
    assert_eq!(
        perform_matched_action(&mut w, k, "race 3"),
        LineResult::Stop
    );
    assert_eq!(
        perform_matched_action(&mut w, k, "race 4"),
        LineResult::Stop
    );
    // their own race passes without asking
    assert_eq!(
        perform_matched_action(&mut w, k, &format!("race {own}")),
        LineResult::Ok
    );
    let asked: Vec<String> = lua::host().unwrap().global("asked").unwrap();
    assert_eq!(asked, [2, 3, 4].map(|race| format!("Kasimir:{own}:{race}")));
    lua::stop();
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

/// What a monster's `cash` says, and `m:drop{ ... }` beside what the game drops.
#[test]
fn a_script_reads_a_dead_monsters_coins_and_drops_more() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('monster_loot', function(m)
           CASH = { m.cash.silver, m.cash.gold, m.cash.runic }
           DROPPED = m:drop{ gold = 2 + 2 * m.cash.gold, copper = 7 }
           BAD = { pcall(m.drop, m, { gems = 1 }), pcall(m.drop, m, { gold = -1 }) }
         end)
         sm.on('drop', function(p, m) return m:drop{ gold = 1 } end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let room = RoomKey::new(1, ARENA);
    let rat = spawn(&mut w, RAT, ARENA, 1);
    let m = w.active_monsters.peek_mut(rat).unwrap();
    (m.cash.silver, m.cash.gold) = (4, 3);
    // a pile that's nearly full stays full
    w.room_state.get_mut(&room).unwrap().coins.copper = u32::MAX - 1;
    lua::fire(&mut w, "drop", Tier::Blow, |h, lua| {
        (h.player(k)?, h.monster(rat)?).into_lua_multi(lua)
    });
    assert_eq!(w.room_state[&room].coins.gold, 0, "not in a blow");
    w.take_outbox();
    silvermere_engine::lua::combat::damage_monster(&mut w, rat, 30000, None, Some(k), false)
        .unwrap();
    assert!(!alive(&w, rat));
    let get = |name: &str| -> Vec<i64> { lua::host().unwrap().global(name).unwrap() };
    assert_eq!(get("CASH"), [4, 3, 0]);
    let bad: Vec<Value> = lua::host().unwrap().global("BAD").unwrap();
    assert_eq!(bad[0], Value::Boolean(false));
    assert_eq!(bad[1], Value::Boolean(false));
    assert!(lua::host().unwrap().global::<bool>("DROPPED").unwrap());
    let floor = w.room_state[&room].coins;
    assert_eq!((floor.gold, floor.silver), (3 + 2 + 6, 4));
    assert_eq!(floor.copper, u32::MAX);
    // the room is saved with all of it
    let saved = w.take_outbox().iter().rev().find_map(|o| match o {
        EngineOutput::Persist(PersistRequest::RoomState(s)) => Some(s.coins),
        _ => None,
    });
    assert_eq!(saved, Some(floor));
    // it's gone
    let out = lua::fire(&mut w, "drop", Tier::Action, |h, lua| {
        (h.player(k)?, h.monster(rat)?).into_lua_multi(lua)
    });
    assert_eq!(out, [Value::Boolean(false)]);
    assert_eq!(w.room_state[&room].coins, floor);
    lua::stop();
}

/// `m.undead` is what the kind's record says, and nil for a monster that isn't there.
#[test]
fn a_script_can_ask_whether_a_monster_is_undead() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('ask', function(a, b)
           return { a.undead == true, b.undead == false, sm.monster(9999).undead == nil,
                    pcall(function() b.undead = true end) }
         end)",
    );
    w.monsters.get_mut(&KOBOLD).unwrap().undead = 1;
    w.monsters.get_mut(&RAT).unwrap().undead = 0;
    let (rat, kobold) = (
        spawn(&mut w, RAT, ARENA, 1),
        spawn(&mut w, KOBOLD, ARENA, 2),
    );
    let out = lua::fire(&mut w, "ask", Tier::Blow, |h, l| {
        (h.monster(kobold)?, h.monster(rat)?).into_lua_multi(l)
    });
    let Value::Table(t) = &out[0] else {
        panic!("{out:?}")
    };
    let said: Vec<bool> = (1..=4).map(|i| t.get(i).unwrap()).collect();
    assert_eq!(said, [true, true, true, false], "and it's read-only");
    lua::stop();
}

/// A kill in a fight between two wild monsters with no player in the room: its coins and items
/// drop, `monster_loot` runs with no killer, and a script can drop more there.
#[test]
fn a_death_nobody_sees_drops_what_any_other_does() {
    use silvermere_engine::combat::autocombat::background_energy;
    let mut w = world();
    let (carried, added) = two_items(&w);
    scripted(
        &mut w,
        &format!(
            "SEEN = {{}}
             sm.on('war', function(a, b) a:attack(b, {{ wild = true, unseen = true }}) end)
             sm.on('monster_loot', function(m, killer, pet)
               SEEN[#SEEN + 1] = m.kind_name .. ' ' .. tostring(killer) .. ' ' .. tostring(pet)
                 .. ' ' .. m.room .. ' ' .. sm.tier()
               assert(m:drop({added}) and m:drop{{ gold = 2 }})
               sm.room.spawn(m.map, m.room, {{ monster = m.number, no_delay = true, crowd = true }})
             end)"
        ),
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    w.session_mut(k).unwrap().character.as_mut().unwrap().room =
        silvermere_types::ids::RoomId(ARENA + 1);
    let room = RoomKey::new(1, ARENA);
    let (rat, kobold) = (
        spawn(&mut w, RAT, ARENA, 1),
        spawn(&mut w, KOBOLD, ARENA, 2),
    );
    for m in [rat, kobold] {
        w.active_monsters.pin(m);
    }
    let m = w.active_monsters.peek_mut(rat).unwrap();
    m.hp = 1;
    m.cash.silver = 5;
    m.items[0] = (ItemNo(carried), -1);
    let m = w.active_monsters.peek_mut(kobold).unwrap();
    (m.hp, m.maxhp) = (30_000, 30_000);
    lua::fire(&mut w, "war", Tier::Action, |h, l| {
        (h.monster(kobold)?, h.monster(rat)?).into_lua_multi(l)
    });
    for _ in 0..200 {
        background_energy(&mut w);
        if !lua::host()
            .unwrap()
            .global::<Vec<String>>("SEEN")
            .unwrap()
            .is_empty()
        {
            break;
        }
    }
    let seen: Vec<String> = lua::host().unwrap().global("SEEN").unwrap();
    assert_eq!(seen, [format!("giant rat nil nil {ARENA} event")]);
    assert!(on_floor(&w, room, carried) && on_floor(&w, room, added));
    let floor = w.room_state[&room].coins;
    assert_eq!((floor.gold, floor.silver), (2, 5));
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
