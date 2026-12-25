//! `before_attack`: a script sees a player start an attack on a monster, by ATTACK or by a
//! spell, and may give it to another monster or refuse it. The game's own rule, the Guarded
//! ability, runs first and is what the Lua one is held against here.

use std::sync::Arc;

use silvermere_engine::World;
use silvermere_engine::combat::AutoTarget;
use silvermere_engine::combat::autocombat::do_autocombat_for_user;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::monsters::owned;
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::{Ability, Alignment};
use silvermere_types::ids::ActiveMonsterId;

use crate::casting::{KOBOLD, RAT, druid, lines, plr, run, spawn, world};

/// The guard rule written in Lua: a rat's kobolds step in, the last one there.
const GUARDS: &str = "
    sm.on('before_attack', function(p, m, how)
      HOW = (HOW or '') .. how .. ' '
      if m.number ~= RAT then return end
      local guard
      for _, o in ipairs(p:monsters_here()) do
        if o.number == KOBOLD then guard = o end
      end
      return guard
    end)";

fn scripted(w: &mut World, source: &str) {
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![(
            "guards.lua".into(),
            format!("local RAT, KOBOLD = {}, {}\n{source}", RAT.0, KOBOLD.0),
        )],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(w).expect("the script starts");
}

/// What the player reads and whom they end up fighting, and who follows them.
fn attack(w: &mut World, line: &str) -> (Vec<String>, Option<AutoTarget>, Vec<ActiveMonsterId>) {
    let id = druid(w, "Ayla", 5);
    plr(w, id).mana = 20;
    let rat = spawn(w, RAT, 1);
    let (k1, k2) = (spawn(w, KOBOLD, 2), spawn(w, KOBOLD, 3));
    lines(w, id);
    let said = run(w, id, line);
    let following = [rat, k1, k2]
        .into_iter()
        .filter(|&m| w.active_monsters.peek(m).unwrap().following == "Ayla")
        .collect();
    (said, w.autocombat.entry(id).target, following)
}

#[test]
fn the_lua_guard_does_what_the_games_own_does() {
    for (line, how) in [("attack rat", "attack "), ("vine rat", "cast ")] {
        // the game's: the Guarded ability
        let mut w = world();
        w.monsters.get_mut(&RAT).unwrap().abilities[0] = (Ability::Guarded, KOBOLD.0 as i16);
        let (own_said, own_target, _) = attack(&mut w, line);
        assert_eq!(own_target, Some(AutoTarget::Monster(ActiveMonsterId(3))));
        assert!(
            own_said.iter().any(|l| l.contains("to protect")),
            "{own_said:?}"
        );
        // the pack's
        let mut w = world();
        scripted(&mut w, GUARDS);
        let (said, target, following) = attack(&mut w, line);
        assert_eq!(said, own_said, "{line}: the same lines");
        assert_eq!(target, own_target, "{line}: the same guard");
        assert!(
            following.contains(&ActiveMonsterId(1)) && following.contains(&ActiveMonsterId(3)),
            "both come after the player"
        );
        let asked: String = lua::host().unwrap().global("HOW").unwrap();
        assert_eq!(asked, how, "asked once");
        lua::stop();
    }
}

#[test]
fn the_games_guard_steps_in_first() {
    let mut w = world();
    w.monsters.get_mut(&RAT).unwrap().abilities[0] = (Ability::Guarded, KOBOLD.0 as i16);
    scripted(
        &mut w,
        "sm.on('before_attack', function(p, m) SAW = m.number end)",
    );
    let (_, target, _) = attack(&mut w, "attack rat");
    assert_eq!(target, Some(AutoTarget::Monster(ActiveMonsterId(3))));
    let saw: i32 = lua::host().unwrap().global("SAW").unwrap();
    assert_eq!(saw, KOBOLD.0, "the script is asked about the guard");
    lua::stop();
}

#[test]
fn an_attack_is_refused_with_or_without_a_line() {
    for line in ["attack rat", "vine rat"] {
        let mut w = world();
        scripted(
            &mut w,
            "sm.on('before_attack', function() return 'Not in here.' end)",
        );
        let (said, target, _) = attack(&mut w, line);
        assert_eq!(said, ["Not in here."], "{line}");
        assert_eq!(target, None, "{line}: no fight");
        lua::stop();
        let mut w = world();
        // a refusal beats a guard
        scripted(
            &mut w,
            &format!("{GUARDS}\nsm.on('before_attack', function() return false end)"),
        );
        let (said, target, _) = attack(&mut w, line);
        assert!(said.is_empty(), "{line}: {said:?}");
        assert_eq!(target, None, "{line}");
        lua::stop();
    }
}

#[test]
fn an_answer_that_cant_step_in_changes_nothing() {
    // the player's own handle, the monster itself, a monster that isn't there
    for answer in ["p", "m", "sm.monster(99)", "{ id = 2 }", "true"] {
        let mut w = world();
        scripted(
            &mut w,
            &format!("sm.on('before_attack', function(p, m) return {answer} end)"),
        );
        let (said, target, _) = attack(&mut w, "attack rat");
        assert_eq!(
            target,
            Some(AutoTarget::Monster(ActiveMonsterId(1))),
            "{answer}: {said:?}"
        );
        assert!(!said.iter().any(|l| l.contains("protect")), "{answer}");
        lua::stop();
    }
}

// --- p:attack(m): a script starts the fight ------------------------------------------------

const STARTS: &str = "sm.on('go', function(p, m) return p:attack(m) end)";

/// What `p:attack` answered.
fn go(w: &mut World, id: silvermere_engine::SessionId, m: ActiveMonsterId) -> Option<bool> {
    let v = lua::fire(w, "go", Tier::Action, |h, lua| {
        (h.player(id)?, h.monster(m)?).into_lua_multi(lua)
    });
    v.first().and_then(Value::as_boolean)
}

#[test]
fn a_script_starts_the_fight_a_typed_attack_does() {
    let mut said = Vec::new();
    for typed in [true, false] {
        let mut w = world();
        scripted(&mut w, STARTS);
        let id = druid(&mut w, "Ayla", 5);
        let rat = spawn(&mut w, RAT, 1);
        plr(&mut w, id).hidden = 1;
        lines(&mut w, id);
        if typed {
            said.push(run(&mut w, id, "attack rat"));
        } else {
            assert_eq!(go(&mut w, id, rat), Some(true));
            said.push(lines(&mut w, id));
            // with it already: nothing said, nothing lost
            plr(&mut w, id).energy = 700;
            assert_eq!(go(&mut w, id, rat), Some(true));
            assert!(lines(&mut w, id).is_empty());
            assert_eq!(plr(&mut w, id).energy, 700);
            // the blows come with the next round
            crate::casting::energy_round(&mut w, id);
            assert!(!do_autocombat_for_user(&mut w, id) || !lines(&mut w, id).is_empty());
        }
        assert_eq!(
            w.autocombat.entry(id).target,
            Some(AutoTarget::Monster(rat))
        );
        assert!(w.autocombat.queued(id));
        assert_eq!(plr(&mut w, id).hidden, 0);
        lua::stop();
    }
    assert_eq!(said[0], said[1]);
    assert!(
        said[0].contains(&"*Combat Engaged*".to_string()),
        "{said:?}"
    );
}

#[test]
fn a_script_cant_start_a_fight_the_game_wouldnt() {
    let mut w = world();
    scripted(
        &mut w,
        &format!(
            "{STARTS} sm.on('no', function() NO = true end)
             sm.on('before_attack', function(p, m) if NO then return 'Not now.' end end)"
        ),
    );
    let id = druid(&mut w, "Ayla", 5);
    let (rat, kob) = (spawn(&mut w, RAT, 1), spawn(&mut w, KOBOLD, 2));
    let key = w.session(id).unwrap().room_key().unwrap();
    // another room
    let room = plr(&mut w, id).room;
    plr(&mut w, id).room.0 += 1;
    assert_eq!(go(&mut w, id, rat), Some(false));
    plr(&mut w, id).room = room;
    // down, or afraid
    let hp = std::mem::replace(&mut plr(&mut w, id).hp, 0);
    assert_eq!(go(&mut w, id, rat), Some(false));
    plr(&mut w, id).hp = hp;
    lines(&mut w, id);
    let class = plr(&mut w, id).class;
    let calm = std::mem::replace(
        &mut w.classes.get_mut(&class).unwrap().abilities[0],
        (Ability::Flee, 1),
    );
    assert_eq!(go(&mut w, id, rat), Some(false));
    assert_eq!(lines(&mut w, id), ["You are too afraid!"]);
    w.classes.get_mut(&class).unwrap().abilities[0] = calm;
    // a pet
    assert!(owned::set_owner(&mut w, kob, Some(id)));
    assert_eq!(go(&mut w, id, kob), Some(false));
    assert!(owned::set_owner(&mut w, kob, None));
    // a protected room, even in the middle of another fight
    assert_eq!(go(&mut w, id, kob), Some(true));
    w.room_state.get_mut(&key).unwrap().protection = Some(true);
    assert_eq!(go(&mut w, id, rat), Some(false));
    w.room_state.get_mut(&key).unwrap().protection = None;
    // a hook's refusal, said once; the fight before it is over
    lua::fire(&mut w, "no", Tier::Action, |_, lua| ().into_lua_multi(lua));
    lines(&mut w, id);
    assert_eq!(go(&mut w, id, rat), Some(false));
    let said = lines(&mut w, id);
    assert_eq!(
        said.iter().filter(|l| *l == "Not now.").count(),
        1,
        "{said:?}"
    );
    assert!(!w.autocombat.queued(id));
    // a monster that's gone
    assert_eq!(go(&mut w, id, ActiveMonsterId(99)), Some(false));
    lua::stop();
}

#[test]
fn a_guard_steps_in_for_a_scripts_attack_too() {
    let mut w = world();
    w.monsters.get_mut(&RAT).unwrap().abilities[0] = (Ability::Guarded, KOBOLD.0 as i16);
    scripted(&mut w, STARTS);
    let id = druid(&mut w, "Ayla", 5);
    let (rat, kob) = (spawn(&mut w, RAT, 1), spawn(&mut w, KOBOLD, 2));
    // whether or not the player fights the guard already
    for _ in 0..2 {
        assert_eq!(go(&mut w, id, rat), Some(true));
        assert_eq!(
            w.autocombat.entry(id).target,
            Some(AutoTarget::Monster(kob))
        );
    }
    lua::stop();
}

#[test]
fn a_good_monster_costs_evil_points_unless_its_after_the_player() {
    for (first, points) in [("", 10), ("m:anger(p)", 0)] {
        let mut w = world();
        scripted(
            &mut w,
            &format!("sm.on('go', function(p, m) {first} return p:attack(m) end)"),
        );
        let id = druid(&mut w, "Ayla", 5);
        let rat = spawn(&mut w, RAT, 1);
        w.active_monsters
            .set_quietly(rat, |m| m.alignment = Alignment::Good);
        let before = plr(&mut w, id).evil;
        assert_eq!(go(&mut w, id, rat), Some(true), "{first}");
        assert_eq!(plr(&mut w, id).evil - before, points, "{first}");
        lua::stop();
    }
}

#[test]
fn a_before_attack_hook_cant_start_another() {
    let mut w = world();
    scripted(
        &mut w,
        &format!(
            "{STARTS} sm.on('before_attack', function(p, m) N = (N or 0) + 1 p:attack(m) end)"
        ),
    );
    let id = druid(&mut w, "Ayla", 5);
    let rat = spawn(&mut w, RAT, 1);
    assert_eq!(
        go(&mut w, id, rat),
        Some(true),
        "the hook fails, the attack goes on"
    );
    let asked: i64 = lua::host().unwrap().global("N").unwrap();
    assert_eq!(asked, 1);
    lua::stop();
}

/// From the player's own round: `swing` ends it and the new fight stands; a blow hook hands
/// it to `sm.after_blow`.
#[test]
fn a_fight_started_in_a_round_stands() {
    for hook in [
        "sm.on('swing', function(p, m) p:attack(sm.monster(2)) return false end)",
        "sm.on('blow', function(p, m)
           if m.id == 1 then sm.after_blow(function() p:attack(sm.monster(2)) end) end
         end)",
    ] {
        let mut w = world();
        scripted(&mut w, &format!("{STARTS} {hook}"));
        let id = druid(&mut w, "Ayla", 5);
        let (rat, kob) = (spawn(&mut w, RAT, 1), spawn(&mut w, KOBOLD, 2));
        for m in [rat, kob] {
            w.active_monsters.set_quietly(m, |m| m.hp = 500);
        }
        assert_eq!(go(&mut w, id, rat), Some(true));
        crate::casting::energy_round(&mut w, id);
        do_autocombat_for_user(&mut w, id);
        assert_eq!(
            w.autocombat.entry(id).target,
            Some(AutoTarget::Monster(kob)),
            "{hook}"
        );
        assert_eq!(w.autocombat.queue(), [id], "queued once: {hook}");
        lua::stop();
    }
}
