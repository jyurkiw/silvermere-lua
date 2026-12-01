//! Rounds scripts make: `autocombat_round` taking a player's auto-combat round, and the
//! pieces it's built from (`cast_now`, `spend_energy`, `attack_round`, `blow_preview`), with
//! spell handles.

use crate::casting::{KOBOLD, VINE, druid, energy_round, lines, mon_hp, plr, run, spawn, world};

use std::sync::Arc;

use silvermere_engine::World;
use silvermere_engine::combat::autocombat::do_autocombat_for_user;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};

fn scripted(w: &mut World, source: &str) {
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("round.lua".into(), source.into())],
        memory: 16 * 1024 * 1024,
        lock: IdLock::default(),
    }));
    lua::start(w).expect("scripts start");
}

/// A caster through the weapon, in miniature: the cast first with a bonus to its chance,
/// a fixed energy cost, then the round's blows without the after-cast extra.
const STRIKE: &str = r#"
log = {}
sm.on('autocombat_round', function(p, m, spell)
  if spell == nil or not sm.spell(spell).damages then return false end
  local before = p.energy
  local c = p:cast_now{ spell = spell, target = m, chance_add = 100 }
  log[#log + 1] = c.outcome .. ':' .. c.mana_spent .. ':' .. tostring(p.energy == before)
  p:spend_energy(300)
  p:attack_round{ target = m, no_cast_extra = true }
  return true
end)
"#;

#[test]
fn a_script_takes_the_round_casts_then_strikes() {
    let mut w = world();
    scripted(&mut w, STRIKE);
    let id = druid(&mut w, "Thornwyn", 1);
    let kob = spawn(&mut w, KOBOLD, 1);
    assert_eq!(run(&mut w, id, "vine kobold"), vec!["*Combat Engaged*"]);
    energy_round(&mut w, id);
    let (hp, mana) = (mon_hp(&w, kob), plr(&mut w, id).mana);
    assert!(do_autocombat_for_user(&mut w, id));
    let log: Vec<String> = lua::host().unwrap().global("log").unwrap();
    assert_eq!(log.len(), 1);
    assert!(
        log[0].starts_with("cast:1:true"),
        "the cast spent its mana, not the round's energy: {log:?}"
    );
    assert_eq!(plr(&mut w, id).mana, mana - 1);
    assert!(mon_hp(&w, kob) < hp, "the cast and the blows hurt it");
    // the round left one place in the ring and the entry still casting
    assert!(w.autocombat.queued(id));
    let e = w.autocombat.entry(id);
    assert!(e.casting);
    assert_eq!(e.spell, VINE);
    let places = w.autocombat.queue().iter().filter(|&&s| s == id).count();
    assert_eq!(places, 1);
    lines(&mut w, id);
    lua::stop();
}

#[test]
fn a_round_no_script_takes_is_the_stock_round() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('autocombat_round', function(p, m, spell) return false end)",
    );
    let id = druid(&mut w, "Thornwyn", 1);
    let kob = spawn(&mut w, KOBOLD, 1);
    run(&mut w, id, "vine kobold");
    energy_round(&mut w, id);
    plr(&mut w, id).spellcast = 200;
    let mana = plr(&mut w, id).mana;
    do_autocombat_for_user(&mut w, id);
    // the stock casting round: one cast, all the energy
    assert_eq!(plr(&mut w, id).energy, 0);
    assert!(plr(&mut w, id).mana <= mana);
    let _ = kob;
    lua::stop();
}

#[test]
fn blow_preview_and_spell_handles() {
    let mut w = world();
    scripted(
        &mut w,
        &format!(
            "sm.on('look', function(p)
               local b = p:blow_preview()
               local s = sm.spell({})
               return {{ b.energy > 0, b.fast_bonus >= 0, s.name, s.damages, s.mana, s.energy > 0,
                         sm.spell(9999).name == nil, p.spellcast }}
             end)",
            VINE.0
        ),
    );
    let id = druid(&mut w, "Thornwyn", 1);
    let out = lua::fire(&mut w, "look", Tier::Action, |h, lua| {
        h.player(id)?.into_lua_multi(lua)
    });
    let Value::Table(t) = &out[0] else {
        panic!("{out:?}")
    };
    assert!(t.get::<bool>(1).unwrap());
    assert!(t.get::<bool>(2).unwrap());
    assert_eq!(t.get::<String>(3).unwrap(), "vine strike");
    assert!(t.get::<bool>(4).unwrap());
    assert_eq!(t.get::<i64>(5).unwrap(), 1);
    assert!(t.get::<bool>(6).unwrap());
    assert!(t.get::<bool>(7).unwrap());
    assert_eq!(t.get::<i64>(8).unwrap(), 60);
    lua::stop();
}

#[test]
fn a_cast_without_the_mana_does_nothing() {
    let mut w = world();
    scripted(
        &mut w,
        &format!(
            "sm.on('try', function(p, m)
               return p:cast_now{{ spell = {}, target = m }}.mana_spent
             end)",
            VINE.0
        ),
    );
    let id = druid(&mut w, "Thornwyn", 1);
    let kob = spawn(&mut w, KOBOLD, 1);
    plr(&mut w, id).mana = 0;
    lines(&mut w, id);
    let hp = mon_hp(&w, kob);
    let out = lua::fire(&mut w, "try", Tier::Action, |h, lua| {
        (h.player(id)?, h.monster(kob)?).into_lua_multi(lua)
    });
    assert!(matches!(out[0], Value::Integer(0)), "{out:?}");
    assert_eq!(mon_hp(&w, kob), hp);

    lua::stop();
}

#[test]
fn round_pieces_are_action_tier() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('blow_try', function(p) p:spend_energy(10) end)",
    );
    let id = druid(&mut w, "Thornwyn", 1);
    let energy = plr(&mut w, id).energy;
    lua::fire(&mut w, "blow_try", Tier::Blow, |h, lua| {
        h.player(id)?.into_lua_multi(lua)
    });
    assert_eq!(plr(&mut w, id).energy, energy);
    lua::stop();
}
