//! Scripts in the fight: `fighter` shapes a blow's sides, `blow` changes its result,
//! `monster_choice` weighs who a monster attacks, `p:set_mod` changes standing numbers. With
//! no scripts a fight is the game's, roll for roll.

use crate::combat_flow::{ARENA, RAT, alive, hp, kang, lines, monster_round, round, spawn, world};

use std::sync::Arc;

use silvermere_engine::World;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::MessageLevel;
use silvermere_types::ids::ActiveMonsterId;

fn scripted(w: &mut World, source: &str) {
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("fight.lua".into(), source.into())],
        memory: 16 * 1024 * 1024,
        lock: IdLock::default(),
    }));
    lua::start(w).expect("scripts start");
}

fn rat_hp(w: &World, rat: ActiveMonsterId) -> i16 {
    w.active_monsters
        .values()
        .find(|m| m.number == rat)
        .map_or(0, |m| m.hp)
}

/// Rounds of player and rat in turn, the player's hp and the rat's after each.
fn fight(w: &mut World, rounds: usize) -> Vec<(i16, i16)> {
    let k = kang(w, "Kasimir", MessageLevel::High);
    let rat = spawn(w, RAT, ARENA, 1);
    let mut out = Vec::new();
    for _ in 0..rounds {
        round(w, k, rat);
        if !alive(w, rat) {
            out.push((hp(w, k), 0));
            break;
        }
        monster_round(w, rat, k);
        out.push((hp(w, k), rat_hp(w, rat)));
        lines(w, k);
    }
    out
}

#[test]
fn hooks_that_change_nothing_leave_the_fight_roll_for_roll() {
    let mut stock = world();
    stock.rng = silvermere_engine::SeededRng::new(42);
    let a = fight(&mut stock, 12);
    let mut w = world();
    w.rng = silvermere_engine::SeededRng::new(42);
    scripted(
        &mut w,
        "seen = 0
         sm.on('fighter', function(att, def, a, d, mv) seen = seen + 1 end)
         sm.on('blow', function(att, def, b, mv) seen = seen + 1 end)",
    );
    let b = fight(&mut w, 12);
    assert_eq!(a, b, "a hook that changes nothing changes no roll");
    let seen: i64 = lua::host().unwrap().global("seen").unwrap();
    assert!(seen > 0);
    lua::stop();
}

#[test]
fn a_blow_hook_sets_the_damage_of_a_players_hits() {
    let mut w = world();
    scripted(
        &mut w,
        "hits = 0
         sm.on('fighter', function(att, def, a, d, mv)
           if att.name == 'Kasimir' then a.hit_pct = 1000 end   -- as sure as a blow gets
         end)
         sm.on('blow', function(att, def, b, mv)
           if att.name == 'Kasimir' and b.outcome == 'hit' then
             b.damage = 1
             hits = hits + 1
           end
         end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = spawn(&mut w, RAT, ARENA, 1);
    let before = rat_hp(&w, rat);
    round(&mut w, k, rat);
    let hits: i64 = lua::host().unwrap().global("hits").unwrap();
    assert!(hits >= 1);
    assert_eq!(i64::from(before - rat_hp(&w, rat)), hits, "each hit did 1");
    lua::stop();
}

#[test]
fn a_blow_hook_can_stop_a_monsters_damage() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('blow', function(att, def, b, mv)
           if def.name == 'Kasimir' and b.outcome == 'hit' then b.damage = 0 end
         end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = spawn(&mut w, RAT, ARENA, 1);
    let start = hp(&w, k);
    for _ in 0..15 {
        monster_round(&mut w, rat, k);
    }
    assert_eq!(hp(&w, k), start);
    lua::stop();
}

#[test]
fn a_fighter_hook_sees_both_sides_and_the_move() {
    let mut w = world();
    scripted(
        &mut w,
        "log = {}
         sm.on('fighter', function(att, def, a, d, mv)
           log[#log + 1] = tostring(att.name) .. '>' .. tostring(def.name) .. ':' .. mv
             .. ':' .. tostring(a.energy > 0) .. ':' .. tostring(d.dv ~= nil)
         end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = spawn(&mut w, RAT, ARENA, 1);
    round(&mut w, k, rat);
    monster_round(&mut w, rat, k);
    let log: Vec<String> = lua::host().unwrap().global("log").unwrap();
    assert!(
        log.iter()
            .any(|l| l == "Kasimir>giant rat:attack:true:true"),
        "{log:?}"
    );
    assert!(
        log.iter()
            .any(|l| l == "giant rat>Kasimir:attack:true:true"),
        "{log:?}"
    );
    lua::stop();
}

#[test]
fn a_taunt_draws_the_monsters_attack() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('monster_choice', function(mon, p)
           if p.name == 'Brenna' then return 1000 end
           return -1000
         end)",
    );
    let a = kang(&mut w, "Kasimir", MessageLevel::High);
    let b = kang(&mut w, "Brenna", MessageLevel::High);
    let rat = spawn(&mut w, RAT, ARENA, 1);
    let (ha, hb) = (hp(&w, a), hp(&w, b));
    for _ in 0..10 {
        if let Some(m) = w.active_monsters.values_mut().find(|m| m.number == rat) {
            m.energy = m.maxenergy as u16;
        }
        silvermere_engine::monsters::combat_ai::do_monster_combat(&mut w);
    }
    assert_eq!(hp(&w, a), ha, "the rat never turned on Kasimir");
    assert!(hp(&w, b) < hb, "the rat went for Brenna");
    lua::stop();
}

#[test]
fn standing_modifiers_are_set_by_actions_and_read_anywhere() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('cover', function(p) p:set_mod('resist', 25) return p:mod('resist') end)
         sm.on('too_much', function(p) p:set_mod('resist', 500) return p:mod('resist') end)
         sm.on('blow_try', function(p) p:set_mod('resist', 5) end)
         sm.on('nope', function(p) p:set_mod('speed', 5) end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let fire = |w: &mut World, e: &str, t: Tier| {
        lua::fire(w, e, t, |h, lua| h.player(k)?.into_lua_multi(lua))
    };
    assert!(matches!(
        fire(&mut w, "cover", Tier::Action)[0],
        Value::Integer(25)
    ));
    let userid = w.session(k).unwrap().player().unwrap().userid.clone();
    assert_eq!(w.script_mods[&userid].resist, 25);
    assert!(matches!(
        fire(&mut w, "too_much", Tier::Action)[0],
        Value::Integer(100)
    ));
    // a blow hook may not change standing numbers; an unknown one is an error
    assert!(fire(&mut w, "blow_try", Tier::Blow).is_empty());
    assert!(fire(&mut w, "nope", Tier::Action).is_empty());
    assert_eq!(w.script_mods[&userid].resist, 100);
    lua::stop();
}
