//! `before_attack`: a script sees a player start an attack on a monster, by ATTACK or by a
//! spell, and may give it to another monster or refuse it. The game's own rule, the Guarded
//! ability, runs first and is what the Lua one is held against here.

use std::sync::Arc;

use silvermere_engine::World;
use silvermere_engine::combat::AutoTarget;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_script::IdLock;
use silvermere_types::enums::Ability;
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
