//! Owned monsters (design/pets.md, step 1): `m:set_owner`, `m:owner`, `p:pets`,
//! `m:despawn`, `sm.spawn` with an owner, and what owning changes: spawn counts, loot and
//! experience at a death, the stored rows, and leaving with the owner.

use crate::combat_flow::{ARENA, RAT, alive, kang, spawn, world};

use std::sync::Arc;

use silvermere_engine::event_loop::{EngineOutput, PersistRequest};
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::monsters::owned;
use silvermere_engine::{SessionId, World};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::MessageLevel;
use silvermere_types::ids::{ActiveMonsterId, RoomKey};
use silvermere_types::records::Coins;

fn scripted(w: &mut World, source: &str) {
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("pets.lua".into(), source.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(w).expect("scripts start");
}

/// Fires `event` at `tier` with the player and the monster; the first hook's answer.
fn call(w: &mut World, event: &str, tier: Tier, k: SessionId, m: ActiveMonsterId) -> Value {
    lua::fire(w, event, tier, |h, lua| {
        (h.player(k)?, h.monster(m)?).into_lua_multi(lua)
    })
    .into_iter()
    .next()
    .unwrap_or(Value::Nil)
}

const ROOM: RoomKey = RoomKey::new(1, ARENA);

/// A rat counted as a spawn would count it: one in the room, one of its kind alive.
fn counted_rat(w: &mut World) -> ActiveMonsterId {
    let rat = spawn(w, RAT, ARENA, 1);
    w.room_state.get_mut(&ROOM).unwrap().nummonsters = 1;
    w.monsters.get_mut(&RAT).unwrap().curalive = 1;
    rat
}

fn counts(w: &World) -> (u16, u16) {
    (
        w.room_state.get(&ROOM).unwrap().nummonsters as u16,
        w.monsters.get(&RAT).unwrap().curalive as u16,
    )
}

const SCRIPT: &str = "
    sm.on('tame', function(p, m)
      local ok = m:set_owner(p)
      return { ok, m:owner() and m:owner().name or 'none', #p:pets() }
    end)
    sm.on('release', function(p, m)
      local ok = m:set_owner(nil)
      return { ok, m:owner() == nil, #p:pets() }
    end)
    sm.on('despawn', function(p, m) return m:despawn('test') end)
    sm.on('level', function(p, m) return m:level_value() end)
";

fn triple(v: &Value) -> (Value, Value, i64) {
    let Value::Table(t) = v else { panic!("{v:?}") };
    (
        t.get::<Value>(1).unwrap(),
        t.get::<Value>(2).unwrap(),
        t.get::<i64>(3).unwrap(),
    )
}

#[test]
fn an_owned_monster_leaves_the_counts_and_carries_nothing() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    w.active_monsters.peek_mut(rat).unwrap().cash = Coins {
        gold: 5,
        ..Coins::default()
    };
    let (ok, owner, pets) = triple(&call(&mut w, "tame", Tier::Action, k, rat));
    assert_eq!(ok, Value::Boolean(true));
    assert_eq!(owner.as_string().unwrap().to_str().unwrap(), "Kasimir");
    assert_eq!(pets, 1);
    // the room spawns another wild one; killing it is worth nothing
    assert_eq!(counts(&w), (0, 0));
    let m = w.active_monsters.peek(rat).unwrap();
    assert_eq!((m.exp, m.cash), (0, Coins::default()));
    // the stock experience value is still there for packs that rank monsters
    let exp = w.monsters.get(&RAT).unwrap().exp;
    assert_eq!(
        call(&mut w, "level", Tier::Blow, k, rat),
        Value::Integer(i64::from(exp))
    );
    lua::stop();
}

#[test]
fn a_released_monster_is_wild_and_counted_again() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    let (ok, wild, pets) = triple(&call(&mut w, "release", Tier::Action, k, rat));
    assert_eq!(
        (ok, wild, pets),
        (Value::Boolean(true), Value::Boolean(true), 0)
    );
    assert_eq!(counts(&w), (1, 1));
    let exp = w.monsters.get(&RAT).unwrap().exp;
    assert_eq!(w.active_monsters.peek(rat).unwrap().exp, exp);
    // releasing a wild monster changes nothing
    let (ok, _, _) = triple(&call(&mut w, "release", Tier::Action, k, rat));
    assert_eq!(ok, Value::Boolean(false));
    assert_eq!(counts(&w), (1, 1));
    lua::stop();
}

#[test]
fn owning_needs_the_action_tier() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    // a blow hook may not: the hook fails and nothing changes
    assert_eq!(call(&mut w, "tame", Tier::Blow, k, rat), Value::Nil);
    assert!(!owned::is_owned(&w, rat));
    lua::stop();
}

#[test]
fn an_owned_monster_never_reaches_the_store() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    w.take_outbox();
    call(&mut w, "tame", Tier::Action, k, rat);
    // its row is deleted
    let out = w.take_outbox();
    assert!(out.iter().any(|o| matches!(
        o,
        EngineOutput::Persist(PersistRequest::ActiveMonsterDelete(n)) if *n == rat
    )));
    // and left out of whatever would be written while it's owned
    silvermere_engine::monsters::active::save_active_monster(&mut w, rat);
    silvermere_engine::monsters::active::save_room(&mut w, ROOM);
    let out: Vec<EngineOutput> = w
        .take_outbox()
        .into_iter()
        .filter_map(|o| owned::strip_owned(&w, o))
        .collect();
    assert!(
        !out.iter()
            .any(|o| matches!(o, EngineOutput::Persist(PersistRequest::ActiveMonster(_)))),
        "{out:?}"
    );
    let rooms: Vec<_> = out
        .iter()
        .filter_map(|o| match o {
            EngineOutput::Persist(PersistRequest::RoomState(s)) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(rooms.len(), 1);
    assert!(!rooms[0].monsters.contains(&rat));
    // in play, the room still has it
    assert!(w.room_state.get(&ROOM).unwrap().monsters.contains(&rat));
    lua::stop();
}

#[test]
fn despawning_takes_a_monster_out_with_nothing_left() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    assert_eq!(
        call(&mut w, "despawn", Tier::Action, k, rat),
        Value::Boolean(true)
    );
    assert!(!alive(&w, rat));
    assert!(!owned::is_owned(&w, rat));
    assert!(!w.room_state.get(&ROOM).unwrap().monsters.contains(&rat));
    assert_eq!(counts(&w), (0, 0));
    assert_eq!(w.room_state.get(&ROOM).unwrap().coins, Coins::default());
    // a wild one leaves its counts as if it had wandered off
    let wild = counted_rat(&mut w);
    assert_eq!(
        call(&mut w, "despawn", Tier::Action, k, wild),
        Value::Boolean(true)
    );
    assert_eq!(counts(&w), (0, 0));
    // one that isn't there
    assert_eq!(
        call(&mut w, "despawn", Tier::Action, k, wild),
        Value::Boolean(false)
    );
    lua::stop();
}

#[test]
fn killing_an_owned_monster_gives_nothing() {
    let mut w = world();
    scripted(
        &mut w,
        &format!(
            "{SCRIPT}
             looted = false
             sm.on('monster_loot', function() looted = true end)"
        ),
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let other = kang(&mut w, "Bors", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, other, rat);
    let exp_before = w.session(k).unwrap().player().unwrap().exp;
    let (_, killed) =
        silvermere_engine::lua::combat::damage_monster(&mut w, rat, 30000, None, Some(k)).unwrap();
    assert!(killed && !alive(&w, rat));
    assert!(!owned::is_owned(&w, rat));
    let looted: bool = lua::host().unwrap().global("looted").unwrap();
    assert!(!looted, "no monster_loot for an owned monster");
    assert_eq!(w.session(k).unwrap().player().unwrap().exp, exp_before);
    assert_eq!(counts(&w), (0, 0));
    assert_eq!(w.room_state.get(&ROOM).unwrap().coins, Coins::default());
    lua::stop();
}

#[test]
fn a_spawned_monster_arrives_owned() {
    let mut w = world();
    scripted(
        &mut w,
        &format!(
            "sm.on('bring', function(p, m)
               local pet = sm.spawn{{ monster = {rat}, owner = p, hp = 3 }}
               return {{ pet.hp, pet:owner().name, pet.room }}
             end)
             sm.on('too_many', function(p, m)
               return sm.spawn{{ monster = {rat}, owner = p, hp = 99999 }}.hp
             end)
             sm.on('nothing', function(p, m)
               return sm.spawn{{ monster = 30000, owner = p }} == nil
             end)
             sm.on('elsewhere', function(p, m)
               return sm.spawn{{ monster = {rat}, owner = p, map = 1, room = {ARENA} }} ~= nil
             end)",
            rat = RAT.0
        ),
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let any = counted_rat(&mut w);
    let Value::Table(t) = call(&mut w, "bring", Tier::Action, k, any) else {
        panic!()
    };
    assert_eq!(t.get::<i64>(1).unwrap(), 3);
    assert_eq!(t.get::<String>(2).unwrap(), "Kasimir");
    assert_eq!(t.get::<i64>(3).unwrap(), i64::from(ARENA));
    // hit points stop at the maximum
    let max = w.monsters.get(&RAT).unwrap().maxhp;
    assert_eq!(
        call(&mut w, "too_many", Tier::Action, k, any),
        Value::Integer(i64::from(max))
    );
    // an unknown kind makes nothing
    assert_eq!(
        call(&mut w, "nothing", Tier::Action, k, any),
        Value::Boolean(true)
    );
    assert_eq!(
        call(&mut w, "elsewhere", Tier::Action, k, any),
        Value::Boolean(true)
    );
    // the spawned ones count toward nothing
    assert_eq!(counts(&w), (1, 1));
    assert_eq!(owned::owned_by(&w, k).len(), 3);
    lua::stop();
}

#[test]
fn owned_monsters_leave_with_their_owner() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let other = kang(&mut w, "Bors", MessageLevel::High);
    let mine = counted_rat(&mut w);
    let theirs = spawn(&mut w, RAT, ARENA, 2);
    call(&mut w, "tame", Tier::Action, k, mine);
    call(&mut w, "tame", Tier::Action, other, theirs);
    silvermere_engine::session::on_logoff(&mut w, k);
    assert!(!alive(&w, mine));
    assert!(alive(&w, theirs) && owned::is_owned(&w, theirs));
    lua::stop();
}

#[test]
fn a_content_reload_leaves_an_owned_monster_worth_nothing() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    let old = w.monsters.clone();
    w.monsters.get_mut(&RAT).unwrap().exp += 10;
    silvermere_engine::monsters::active::refresh_from_known(&mut w, &old);
    assert_eq!(w.active_monsters.peek(rat).unwrap().exp, 0);
    lua::stop();
}
