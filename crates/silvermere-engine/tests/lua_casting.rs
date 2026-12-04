//! The `cast` pre-hook: scripts change a player's cast before it's rolled (its chance, its
//! energy, blows after it in auto-combat) or cancel it; and spell handles.

use crate::casting::{KOBOLD, VINE, druid, energy_round, lines, mon_hp, plr, run, spawn, world};

use std::sync::Arc;

use silvermere_engine::World;
use silvermere_engine::combat::autocombat::do_autocombat_for_user;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::spells::cast::{CastOutcome, restart_cast};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};

fn scripted(w: &mut World, source: &str) {
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("cast.lua".into(), source.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(w).expect("scripts start");
}

/// A druid fighting a kobold with vine strike in auto-combat, a full pool and a sure cast.
fn fighting(
    w: &mut World,
) -> (
    silvermere_engine::SessionId,
    silvermere_types::ids::ActiveMonsterId,
) {
    let id = druid(w, "Thornwyn", 1);
    let kob = spawn(w, KOBOLD, 1);
    assert_eq!(run(w, id, "vine kobold"), vec!["*Combat Engaged*"]);
    energy_round(w, id);
    plr(w, id).spellcast = 200;
    lines(w, id);
    (id, kob)
}

fn log(w: &World) -> Vec<String> {
    let _ = w;
    lua::host().unwrap().global("log").unwrap()
}

#[test]
fn the_hook_sees_the_cast_and_a_hook_that_changes_nothing_leaves_the_stock_round() {
    let mut w = world();
    scripted(
        &mut w,
        "log = {}
         sm.on('cast', function(p, m, spell, c)
           log[#log + 1] = table.concat({ tostring(c.auto), c.at, tostring(spell), m.name,
             tostring(c.energy), tostring(c.blow_energy > 0), tostring(c.chance_add) }, ' ')
         end)",
    );
    let (id, _kob) = fighting(&mut w);
    let mana = plr(&mut w, id).mana;
    assert!(do_autocombat_for_user(&mut w, id));
    // the hand cast that started the fight, then auto-combat's
    assert_eq!(
        log(&w),
        vec![
            format!("false monster {} kobold thief 1000 true 0", VINE.0),
            format!("true monster {} kobold thief 1000 true 0", VINE.0),
        ]
    );
    // the stock casting round: one cast, all the energy, its mana
    assert_eq!(plr(&mut w, id).energy, 0);
    assert_eq!(plr(&mut w, id).mana, mana - 1);
    lua::stop();
}

#[test]
fn a_price_is_charged_instead_of_the_spells_energy() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('cast', function(p, m, spell, c) c.energy = 300 c.energy_if_failed = 100 end)",
    );
    let (id, _kob) = fighting(&mut w);
    let mana = plr(&mut w, id).mana;
    do_autocombat_for_user(&mut w, id);
    assert_eq!(plr(&mut w, id).mana, mana - 1, "cast");
    assert_eq!(plr(&mut w, id).energy, 700);
    lua::stop();
}

#[test]
fn a_failed_cast_is_charged_its_failed_price() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('cast', function(p, m, spell, c)
           c.chance_add = -100 c.energy = 300 c.energy_if_failed = 100
         end)",
    );
    let (id, _kob) = fighting(&mut w);
    plr(&mut w, id).spellcast = 0;
    let mana = plr(&mut w, id).mana;
    do_autocombat_for_user(&mut w, id);
    // a failure: half the mana (of 1, so none) and the failed price
    assert_eq!(plr(&mut w, id).mana, mana);
    assert_eq!(plr(&mut w, id).energy, 900);
    assert_eq!(plr(&mut w, id).spellcast, 0, "the chance is back as it was");
    lua::stop();
}

#[test]
fn a_price_above_the_pool_waits_for_the_next_round() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('cast', function(p, m, spell, c) c.energy = 900 end)",
    );
    let (id, kob) = fighting(&mut w);
    plr(&mut w, id).energy = 500;
    let (mana, hp) = (plr(&mut w, id).mana, mon_hp(&w, kob));
    do_autocombat_for_user(&mut w, id);
    assert_eq!(plr(&mut w, id).energy, 500);
    assert_eq!(plr(&mut w, id).mana, mana);
    assert_eq!(mon_hp(&w, kob), hp);
    assert!(w.autocombat.queued(id), "still in the fight");
    lua::stop();
}

#[test]
fn then_melee_goes_on_with_blows_and_keeps_the_entry_casting() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('cast', function(p, m, spell, c) c.energy = 0 c.then_melee = true end)",
    );
    let (id, kob) = fighting(&mut w);
    if let Some(m) = w.active_monsters.values_mut().find(|m| m.number == kob) {
        m.hp = 30000;
        m.maxhp = 30000;
    }
    let mana = plr(&mut w, id).mana;
    do_autocombat_for_user(&mut w, id);
    assert_eq!(plr(&mut w, id).mana, mana - 1, "cast");
    assert!(
        plr(&mut w, id).energy < 1000,
        "blows spent what the cast left: {}",
        plr(&mut w, id).energy
    );
    // one place in the ring, and the entry still casting vine strike
    assert!(w.autocombat.queued(id));
    let e = w.autocombat.entry(id);
    assert!(e.casting);
    assert_eq!(e.spell, VINE);
    let places = w.autocombat.queue().iter().filter(|&&s| s == id).count();
    assert_eq!(places, 1);
    lua::stop();
}

#[test]
fn a_cancelled_auto_combat_cast_is_a_melee_round() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('cast', function(p, m, spell, c) if c.auto then return false end end)",
    );
    let (id, kob) = fighting(&mut w);
    if let Some(m) = w.active_monsters.values_mut().find(|m| m.number == kob) {
        m.hp = 30000;
        m.maxhp = 30000;
    }
    let mana = plr(&mut w, id).mana;
    do_autocombat_for_user(&mut w, id);
    assert_eq!(plr(&mut w, id).mana, mana, "nothing cast");
    assert!(plr(&mut w, id).energy < 1000, "blows instead");
    let e = w.autocombat.entry(id);
    assert!(e.casting, "the next round tries the spell again");
    let places = w.autocombat.queue().iter().filter(|&&s| s == id).count();
    assert_eq!(places, 1);
    lua::stop();
}

#[test]
fn a_cancelled_cast_by_hand_is_refused_and_says_nothing() {
    let mut w = world();
    scripted(
        &mut w,
        "log = {}
         sm.on('cast', function(p, m, spell, c) log[#log + 1] = tostring(c.auto) return false end)",
    );
    let id = druid(&mut w, "Thornwyn", 1);
    let kob = spawn(&mut w, KOBOLD, 1);
    lines(&mut w, id);
    let r = restart_cast(
        &mut w,
        id,
        VINE,
        Some(silvermere_engine::combat::AutoTarget::Monster(kob)),
    );
    assert_eq!(r.outcome, CastOutcome::Refused);
    assert!(
        !r.cancelled,
        "only auto-combat turns a cancelled cast into melee"
    );
    assert_eq!(log(&w), vec!["false"]);
    assert!(lines(&mut w, id).is_empty());
    lua::stop();
}

#[test]
fn spell_handles() {
    let mut w = world();
    scripted(
        &mut w,
        &format!(
            "sm.on('look', function(p)
               local s = sm.spell({})
               return {{ s.name, s.damages, s.mana, s.energy > 0, sm.spell(9999).name == nil,
                         p.spellcast }}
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
    assert_eq!(t.get::<String>(1).unwrap(), "vine strike");
    assert!(t.get::<bool>(2).unwrap());
    assert_eq!(t.get::<i64>(3).unwrap(), 1);
    assert!(t.get::<bool>(4).unwrap());
    assert!(t.get::<bool>(5).unwrap());
    assert_eq!(t.get::<i64>(6).unwrap(), 60);
    lua::stop();
}

/// A spell a script defines (`sm.define.spell`), put into the world as the start would, is
/// learnt, cast and runs out like a stock one, with the ending line its message gives.
#[test]
fn a_defined_spell_is_cast_and_ends_with_its_own_line() {
    let mut w = world();
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![(
            "glow.lua".into(),
            "sm.define.message{ id = 'glow_end', texts = { 'Your glow fades.', '', '' } }
             sm.define.spell{
               id = 'glow', like = sm.stock.spell('starlight'), name = 'glow', short = 'glow',
               duration = 5, mana = 2, minval = 0, maxval = 0,
               -- a lasting spell needs an effect to hold its slot: a dodge of nothing
               abilities = { { name = 'Dodge' }, { name = 'DescMsg', value = sm.id.message('glow_end') } },
             }
             sm.on('which', function() return sm.id.spell('glow') end)"
            .into(),
        )],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the definitions apply");
    lua::start(&mut w).expect("scripts start");
    let glow = *w
        .spells
        .keys()
        .find(|n| w.spells[n].shortnm == "glow")
        .expect("the spell is in the world");
    assert!(glow.0 >= 2000);
    // the scripts running in the game name it by the same number
    let which = lua::fire(&mut w, "which", Tier::Event, |_, lua| {
        ().into_lua_multi(lua)
    });
    assert_eq!(which, vec![Value::Integer(i64::from(glow.0))]);
    let id = druid(&mut w, "Thornwyn", 1);
    plr(&mut w, id).spellbook[3] = glow;
    plr(&mut w, id).spellcast = 200;
    let mana = plr(&mut w, id).mana;
    let said = run(&mut w, id, "cast glow");
    assert_eq!(plr(&mut w, id).mana, mana - 2, "{said:?}");
    let slot = plr(&mut w, id)
        .spells
        .iter()
        .position(|&s| s == glow)
        .unwrap_or_else(|| panic!("the spell is on the caster: {said:?}"));
    assert_eq!(plr(&mut w, id).spellrnds[slot], 5);
    lines(&mut w, id);
    for _ in 0..5 {
        silvermere_engine::spells::active::tick_player_spells(&mut w, id);
    }
    assert!(!plr(&mut w, id).spells.contains(&glow));
    assert!(
        lines(&mut w, id)
            .iter()
            .any(|l| l.contains("Your glow fades.")),
        "the ending line"
    );
    lua::stop();
}
