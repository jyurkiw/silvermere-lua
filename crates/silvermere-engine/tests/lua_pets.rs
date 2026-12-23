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
        w.monsters.get(&RAT).unwrap().curalive,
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
fn a_rooms_own_monster_that_is_despawned_can_be_made_again() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('despawn', function(p, m) return m:despawn('test') end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let mut room = w.room(ROOM).unwrap().clone();
    room.specmon = RAT;
    w.rooms.insert(ROOM, room);
    // another monster is in the room too, and is still counted afterwards
    let rat = spawn(&mut w, RAT, ARENA, 1);
    w.monsters.get_mut(&RAT).unwrap().curalive = 1;
    let state = w.room_state.get_mut(&ROOM).unwrap();
    (state.specalive, state.nummonsters) = (true, 1);
    call(&mut w, "despawn", Tier::Action, k, rat);
    assert!(!w.room_state.get(&ROOM).unwrap().specalive);
    assert_eq!(counts(&w), (1, 0));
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
        silvermere_engine::lua::combat::damage_monster(&mut w, rat, 30000, None, Some(k), false)
            .unwrap();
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

// ---- following (step 2) ----

/// A room north of the arena (exit 0), and the arena south of it.
const YARD: u32 = 9001;

fn with_yard(w: &mut World) -> RoomKey {
    use silvermere_types::enums::ExitType;
    use silvermere_types::ids::RoomId;
    let key = RoomKey::new(1, YARD);
    let mut yard = silvermere_engine::world::blank::clear_room(key);
    yard.name = "Yard".into();
    yard.exits[1].target = RoomId(ARENA);
    yard.exits[1].kind = ExitType::Normal;
    w.room_state
        .insert(key, silvermere_engine::world::RoomState::of(&yard));
    w.rooms.insert(key, yard);
    let arena = w.rooms.get_mut(&ROOM).unwrap();
    arena.exits[0].target = RoomId(YARD);
    arena.exits[0].kind = ExitType::Normal;
    key
}

fn room_of(w: &World, m: ActiveMonsterId) -> u32 {
    w.active_monsters.peek(m).unwrap().room.0
}

#[test]
fn a_pet_follows_its_owner_through_an_exit() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    with_yard(&mut w);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let watcher = kang(&mut w, "Bors", MessageLevel::High);
    let rat = counted_rat(&mut w);
    let wild = spawn(&mut w, RAT, ARENA, 2);
    call(&mut w, "tame", Tier::Action, k, rat);
    crate::combat_flow::lines(&mut w, watcher);
    assert!(silvermere_engine::movement::move_user(&mut w, k, 0, 0));
    assert_eq!(room_of(&w, rat), YARD);
    assert!(
        w.room_state
            .get(&RoomKey::new(1, YARD))
            .unwrap()
            .monsters
            .contains(&rat)
    );
    assert!(!w.room_state.get(&ROOM).unwrap().monsters.contains(&rat));
    // a wild monster stays
    assert_eq!(room_of(&w, wild), ARENA);
    // the room left sees it go the stock way
    let seen = crate::combat_flow::lines(&mut w, watcher).join("\n");
    assert!(seen.contains("giant rat just left to the "), "{seen}");
    lua::stop();
}

#[test]
fn a_pet_catches_up_after_a_teleport() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let yard = with_yard(&mut w);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    silvermere_engine::movement::move_user::set_user_location(&mut w, k, yard, false);
    crate::combat_flow::lines(&mut w, k);
    owned::catch_up(&mut w);
    assert_eq!(room_of(&w, rat), YARD);
    let seen = crate::combat_flow::lines(&mut w, k).join("\n");
    assert!(
        seen.contains("giant rat follows Kasimir into the room"),
        "{seen}"
    );
    // nothing more to do
    owned::catch_up(&mut w);
    assert_eq!(room_of(&w, rat), YARD);
    lua::stop();
}

/// Fills every free monster place in `room` with wild rats.
fn fill(w: &mut World, room: RoomKey) {
    let free = w
        .room_state
        .get(&room)
        .unwrap()
        .monsters
        .iter()
        .filter(|m| m.0 == 0)
        .count();
    for i in 0..free {
        spawn(w, RAT, room.room.0, 100 + i as u16);
    }
}

#[test]
fn a_pet_left_behind_leaves_by_default() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let yard = with_yard(&mut w);
    fill(&mut w, yard);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    assert!(silvermere_engine::movement::move_user(&mut w, k, 0, 0));
    assert!(!alive(&w, rat));
    lua::stop();
}

#[test]
fn a_hook_can_keep_a_pet_left_behind() {
    let mut w = world();
    scripted(
        &mut w,
        &format!(
            "{SCRIPT}
             heard = 0
             sm.on('pet_left_behind', function(pet, owner)
               heard = heard + 1
               return owner ~= nil and pet:owner() == owner
             end)"
        ),
    );
    let yard = with_yard(&mut w);
    fill(&mut w, yard);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    silvermere_engine::movement::move_user::set_user_location(&mut w, k, yard, false);
    owned::catch_up(&mut w);
    owned::catch_up(&mut w);
    // kept where it was, and heard about once while its owner stays put
    assert_eq!(room_of(&w, rat), ARENA);
    let heard: i64 = lua::host().unwrap().global("heard").unwrap();
    assert_eq!(heard, 1);
    // its owner comes back: it's with them again
    silvermere_engine::movement::move_user::set_user_location(&mut w, k, ROOM, false);
    owned::catch_up(&mut w);
    assert!(owned::is_owned(&w, rat) && room_of(&w, rat) == ARENA);
    assert!(w.owned_left_behind.is_empty());
    lua::stop();
}

// ---- pinning (step 3) ----

#[test]
fn an_owned_monster_stays_in_the_cache() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    // a cache of 4 + 1 slots
    *w.active_monsters.cache_mut() = silvermere_engine::monsters::cache::MonsterCache::new(4);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    assert!(w.active_monsters.is_pinned(rat));
    assert!(w.active_monsters.cache().slot_of(rat).is_some());
    // a wild monster in the cache too
    let wild = spawn(&mut w, RAT, ARENA, 2);
    w.active_monsters.touch(wild);
    // more live monsters than the cache holds pass through it
    let free = w
        .room_state
        .get(&ROOM)
        .unwrap()
        .monsters
        .iter()
        .filter(|m| m.0 == 0)
        .count();
    for i in 0..free {
        let m = spawn(&mut w, RAT, ARENA, 3 + i as u16);
        w.active_monsters.touch(m);
    }
    assert!(w.active_monsters.cache().slot_of(rat).is_some());
    // the wild one was pushed out
    assert!(w.active_monsters.cache().slot_of(wild).is_none());
    // made wild again it comes and goes like any other
    call(&mut w, "release", Tier::Action, k, rat);
    assert!(!w.active_monsters.is_pinned(rat));
    lua::stop();
}

#[test]
fn a_script_pins_and_unpins_a_monster() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('pin', function(p, m) local ok = m:pin() return { ok, m.pinned } end)
         sm.on('unpin', function(p, m) local ok = m:unpin() return { ok, m.pinned } end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    let pair = |v: Value| {
        let Value::Table(t) = v else { panic!("{v:?}") };
        (t.get::<bool>(1).unwrap(), t.get::<bool>(2).unwrap())
    };
    assert_eq!(
        pair(call(&mut w, "pin", Tier::Action, k, rat)),
        (true, true)
    );
    assert!(w.active_monsters.cache().slot_of(rat).is_some());
    assert_eq!(
        pair(call(&mut w, "unpin", Tier::Action, k, rat)),
        (true, false)
    );
    // a blow hook may not
    assert_eq!(call(&mut w, "pin", Tier::Blow, k, rat), Value::Nil);
    assert!(!w.active_monsters.is_pinned(rat));
    // gone, it's unpinned
    call(&mut w, "pin", Tier::Action, k, rat);
    silvermere_engine::monsters::owned::despawn(&mut w, rat);
    assert!(!w.active_monsters.is_pinned(rat));
    lua::stop();
}

// ---- fighting (step 4) ----

use crate::combat_flow::KOBOLD;
use silvermere_engine::combat::attack::monster_round_on_monster;

const FIGHT: &str = "
    sm.on('tame', function(p, m) return m:set_owner(p) end)
    sm.on('sic', function(p, m)
      local pet = p:pets()[1]
      local ok = pet:attack(m)
      return { ok, pet:target() == m }
    end)
    sm.on('stop', function(p, m) local pet = p:pets()[1] pet:stop() return pet:target() == nil end)
    sm.on('set', function(p, m) return m:attack(p:pets()[1]) end)
    loot = {}
    sm.on('monster_loot', function(m, killer, pet)
      loot = { killer and killer.name or 'none', pet and pet.name or 'none' }
    end)
    died = {}
    sm.on('pet_died', function(pet, killer)
      died = { pet.name, killer and killer.name or 'none' }
    end)
    heard = {}
    local function note(what) heard[#heard + 1] = what end
    sm.on('pet_attacked', function(pet, attacker) note('pet_attacked:' .. attacker.name) end)
    sm.on('owner_attacks', function(owner, target) note('owner_attacks:' .. target.name) end)
    sm.on('owner_attacked', function(owner, attacker) note('owner_attacked:' .. attacker.name) end)
    sm.on('owner_died', function(owner, pets) note('owner_died:' .. #pets) end)
";

fn heard(w: &World) -> Vec<String> {
    let _ = w;
    lua::host().unwrap().global("heard").unwrap()
}

/// Kasimir with a pet rat, and a wild kobold in the room.
fn pet_and_kobold(w: &mut World) -> (SessionId, ActiveMonsterId, ActiveMonsterId) {
    scripted(w, FIGHT);
    let k = kang(w, "Kasimir", MessageLevel::High);
    let pet = counted_rat(w);
    call(w, "tame", Tier::Action, k, pet);
    let kobold = spawn(w, KOBOLD, ARENA, 2);
    (k, pet, kobold)
}

fn refill(w: &mut World, m: ActiveMonsterId) {
    if let Some(m) = w.active_monsters.peek_mut(m) {
        m.energy = m.maxenergy as _;
    }
}

/// Rounds of `a` on `t` until `t` is gone or 200 rounds pass.
fn fight_to_the_end(w: &mut World, a: ActiveMonsterId, t: ActiveMonsterId) {
    for _ in 0..200 {
        if !alive(w, t) {
            return;
        }
        refill(w, a);
        monster_round_on_monster(w, a, t);
    }
}

#[test]
fn a_pet_attacks_what_its_script_sets_it_on() {
    let mut w = world();
    let (k, pet, kobold) = pet_and_kobold(&mut w);
    let Value::Table(t) = call(&mut w, "sic", Tier::Action, k, kobold) else {
        panic!()
    };
    assert!(t.get::<bool>(1).unwrap() && t.get::<bool>(2).unwrap());
    let before = w.active_monsters.peek(kobold).unwrap().hp;
    for _ in 0..30 {
        refill(&mut w, pet);
        silvermere_engine::monsters::combat_ai::do_monster_combat(&mut w);
        if w.active_monsters.peek(kobold).is_none_or(|m| m.hp < before) {
            break;
        }
    }
    assert!(
        w.active_monsters.peek(kobold).is_none_or(|m| m.hp < before),
        "the pet's blows land in the combat round"
    );
    assert_eq!(
        call(&mut w, "stop", Tier::Action, k, kobold),
        Value::Boolean(true)
    );
    lua::stop();
}

#[test]
fn a_pets_kill_is_its_owners() {
    let mut w = world();
    let (k, pet, kobold) = pet_and_kobold(&mut w);
    call(&mut w, "sic", Tier::Action, k, kobold);
    let exp_before = w.session(k).unwrap().player().unwrap().exp;
    fight_to_the_end(&mut w, pet, kobold);
    assert!(!alive(&w, kobold));
    let loot: Vec<String> = lua::host().unwrap().global("loot").unwrap();
    assert_eq!(loot, vec!["Kasimir", "giant rat"]);
    assert!(w.session(k).unwrap().player().unwrap().exp > exp_before);
    // nothing is left set on the dead kobold
    assert!(w.monster_targets.is_empty());
    lua::stop();
}

#[test]
fn sides_decide_who_may_attack_whom() {
    let mut w = world();
    let (k, pet, kobold) = pet_and_kobold(&mut w);
    let other = spawn(&mut w, KOBOLD, ARENA, 3);
    let try_attack = owned::set_target;
    // two wild monsters are on one side
    assert!(!try_attack(&mut w, kobold, other));
    // a monster never attacks itself
    assert!(!try_attack(&mut w, pet, pet));
    // a wild monster may be set on a pet
    assert_eq!(
        call(&mut w, "set", Tier::Action, k, kobold),
        Value::Boolean(true)
    );
    // a second pet of the same owner is on the pet's side
    let pet2 = spawn(&mut w, RAT, ARENA, 4);
    call(&mut w, "tame", Tier::Action, k, pet2);
    assert!(!try_attack(&mut w, pet, pet2));
    // a blow hook may not set targets
    assert_eq!(call(&mut w, "sic", Tier::Blow, k, kobold), Value::Nil);
    lua::stop();
}

// Two wild monsters a script set on each other fight in the combat round, leave the player
// there alone while they do, and the kill is nobody's.
#[test]
fn two_wild_monsters_fight_when_a_script_sets_them() {
    let mut w = world();
    scripted(&mut w, FIGHT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let (rat, kobold) = (
        spawn(&mut w, RAT, ARENA, 1),
        spawn(&mut w, KOBOLD, ARENA, 2),
    );
    // enough hit points that neither falls to the first blow
    for m in [rat, kobold] {
        let a = w.active_monsters.peek_mut(m).unwrap();
        (a.hp, a.maxhp) = (300, 300);
    }
    assert!(owned::set_wild_target(&mut w, rat, kobold));
    assert!(owned::set_wild_target(&mut w, kobold, rat));
    let (exp, hp) = {
        let p = w.session(k).unwrap().player().unwrap();
        (p.exp, p.hp)
    };
    let mut hurt = std::collections::BTreeSet::new();
    for _ in 0..500 {
        for m in [rat, kobold] {
            refill(&mut w, m);
        }
        silvermere_engine::monsters::combat_ai::do_monster_combat(&mut w);
        for m in [rat, kobold] {
            if w.active_monsters.peek(m).is_none_or(|a| a.hp < a.maxhp) {
                hurt.insert(m);
            }
        }
        if !alive(&w, rat) || !alive(&w, kobold) {
            break;
        }
        assert_eq!(w.session(k).unwrap().player().unwrap().hp, hp, "left alone");
    }
    assert_eq!(hurt.len(), 2, "blows both ways");
    assert!(alive(&w, rat) != alive(&w, kobold), "one of them won");
    assert_eq!(w.session(k).unwrap().player().unwrap().exp, exp, "nobody's");
    assert!(w.monster_targets.is_empty(), "nothing left set");
    lua::stop();
}

// `unseen = true`: the fight goes on with no player in the room, at the same pace as in front
// of one; without it both wait for somebody.
#[test]
fn an_unseen_fight_goes_on_with_nobody_there() {
    use silvermere_engine::combat::autocombat::background_energy;
    for (unseen, watched) in [(true, false), (true, true), (false, false)] {
        let mut w = world();
        scripted(
            &mut w,
            "sm.on('war', function(a, b, unseen)
               a:attack(b, { wild = true, unseen = unseen }) b:attack(a, { wild = true, unseen = unseen })
             end)
             sm.on('peace', function(a, b) a:stop() b:stop() end)
             BLOWS = 0
             sm.on('hit_roll', function() BLOWS = BLOWS + 1 end)",
        );
        let k = kang(&mut w, "Kasimir", MessageLevel::High);
        let (rat, kobold) = (
            spawn(&mut w, RAT, ARENA, 1),
            spawn(&mut w, KOBOLD, ARENA, 2),
        );
        for m in [rat, kobold] {
            let a = w.active_monsters.peek_mut(m).unwrap();
            (a.hp, a.maxhp) = (30_000, 30_000);
        }
        if !watched {
            w.session_mut(k).unwrap().character.as_mut().unwrap().room =
                silvermere_types::ids::RoomId(ARENA + 1);
        }
        lua::fire(&mut w, "war", Tier::Action, |h, l| {
            (h.monster(rat)?, h.monster(kobold)?, unseen).into_lua_multi(l)
        });
        let blows = || lua::host().unwrap().global::<i64>("BLOWS").unwrap();
        for _ in 0..20 {
            background_energy(&mut w);
        }
        let some = blows();
        assert_eq!(
            some > 0,
            unseen,
            "unseen {unseen} watched {watched}: {some}"
        );
        // two monsters, 20 rounds: no more than a round each a round
        assert!(some <= 2 * 20 * 6, "{some}");
        lua::fire(&mut w, "peace", Tier::Action, |h, l| {
            (h.monster(rat)?, h.monster(kobold)?).into_lua_multi(l)
        });
        background_energy(&mut w);
        // called off in front of a player, they turn on them
        assert!(watched || blows() == some, "called off");
        assert!(w.unseen_fights.is_empty());
        lua::stop();
    }
}

// `exp = false`: a kill between the two pays no player, whoever strikes it; without it the
// players fighting the dead one are paid.
#[test]
fn an_unpaid_fight_pays_nobody_either_way() {
    // (exp = false?, does the monster set on the other kill, or the one hitting back?)
    for (unpaid, hits_back) in [(false, false), (true, false), (true, true)] {
        let mut w = world();
        scripted(
            &mut w,
            "
            sm.on('war', function(p, m, unpaid)
              for _, o in ipairs(sm.room.monsters(p.map, p.room)) do
                if o.id ~= m.id then
                  return m:attack(o, { wild = true, exp = not unpaid })
                end
              end
            end)
        ",
        );
        let k = kang(&mut w, "Kasimir", MessageLevel::High);
        let (rat, kobold) = (
            spawn(&mut w, RAT, ARENA, 1),
            spawn(&mut w, KOBOLD, ARENA, 2),
        );
        let set = lua::fire(&mut w, "war", Tier::Action, |h, lua| {
            (h.player(k)?, h.monster(rat)?, unpaid).into_lua_multi(lua)
        });
        assert_eq!(set, [Value::Boolean(true)]);
        let (killer, victim) = if hits_back {
            (kobold, rat)
        } else {
            (rat, kobold)
        };
        w.active_monsters.peek_mut(victim).unwrap().hp = 1;
        w.active_monsters.peek_mut(victim).unwrap().exp = 100;
        silvermere_engine::combat::engage_autocombat(
            &mut w,
            k,
            silvermere_engine::combat::AutoTarget::Monster(victim),
            silvermere_rules::combat::Move::Attack,
        );
        let exp = w.session(k).unwrap().player().unwrap().exp;
        for _ in 0..200 {
            refill(&mut w, killer);
            silvermere_engine::combat::attack::monster_round_on_monster(&mut w, killer, victim);
            if !alive(&w, victim) {
                break;
            }
        }
        assert!(!alive(&w, victim));
        let after = w.session(k).unwrap().player().unwrap().exp;
        assert_eq!(after == exp, unpaid, "{unpaid} {hits_back}");
        assert!(w.unpaid_fights.is_empty(), "nothing left over");
        lua::stop();
    }
}

// Wild monsters leave each other alone unless a script names two of them with
// `{ wild = true }`: not by themselves, not when a script tries a plain `m:attack` on every
// pair, and not beside two that are at war.
#[test]
fn ordinary_wild_monsters_never_fight_each_other() {
    let mut w = world();
    scripted(
        &mut w,
        "
        sm.on('everyone', function(p)
          local all, set = sm.room.monsters(p.map, p.room), 0
          for _, a in ipairs(all) do
            for _, b in ipairs(all) do
              if a:attack(b) or a:attack(b, {}) or a:attack(b, { wild = false }) then
                set = set + 1
              end
            end
          end
          return { #all, set }
        end)
        sm.on('war', function(p, m)
          for _, o in ipairs(sm.room.monsters(p.map, p.room)) do
            if o.number == m.number and o.id ~= m.id then
              return m:attack(o, { wild = true }) and o:attack(m, { wild = true })
            end
          end
        end)
    ",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    // one of every kind in the fixture, evil and good, and a second rat
    let kinds: Vec<_> = w.monsters.keys().copied().collect();
    let crowd: Vec<_> = kinds
        .into_iter()
        .chain([RAT])
        .take(12)
        .zip(1..)
        .map(|(kind, i)| spawn(&mut w, kind, ARENA, i))
        .collect();
    for (&m, evil) in crowd.iter().zip([true, false].into_iter().cycle()) {
        let a = w.active_monsters.peek_mut(m).unwrap();
        (a.hp, a.maxhp) = (20_000, 20_000);
        if evil {
            a.alignment = silvermere_types::enums::Alignment::ChaoticEvil;
        }
    }
    let rounds = |w: &mut World| {
        for _ in 0..100 {
            for &m in &crowd {
                refill(w, m);
            }
            let p = w.session_mut(k).unwrap().character.as_mut().unwrap();
            (p.hp, p.maxhp) = (20_000, 20_000);
            silvermere_engine::monsters::combat_ai::do_monster_combat(w);
        }
        crowd
            .iter()
            .copied()
            .filter(|&m| w.active_monsters.peek(m).unwrap().hp < 20_000)
            .collect::<Vec<_>>()
    };
    assert!(rounds(&mut w).is_empty(), "left alone by the game");

    let rat = crowd[crowd.len() - 1];
    let Value::Table(t) = call(&mut w, "everyone", Tier::Action, k, rat) else {
        panic!()
    };
    assert_eq!(t.get::<usize>(1).unwrap(), crowd.len());
    assert_eq!(t.get::<i64>(2).unwrap(), 0, "a plain attack sets nobody");
    assert!(w.monster_targets.is_empty());
    assert!(rounds(&mut w).is_empty(), "nor does anybody fight");

    // two at war: they alone are hurt
    assert_eq!(
        call(&mut w, "war", Tier::Action, k, rat),
        Value::Boolean(true)
    );
    let mut hurt = rounds(&mut w);
    hurt.sort();
    let mut rats: Vec<_> = w.monster_targets.keys().copied().collect();
    rats.sort();
    assert_eq!(rats.len(), 2);
    assert_eq!(hurt, rats, "nobody else is drawn in");
    lua::stop();
}

// `medium_tick` runs once a medium cycle, at a tier that may set targets and walk monsters.
#[test]
fn medium_tick_runs_once_a_medium_cycle() {
    let mut w = world();
    scripted(
        &mut w,
        "
        TICKS, TIER = 0, ''
        sm.on('medium_tick', function(...)
          TICKS, TIER = TICKS + 1, sm.tier() .. select('#', ...)
        end)
    ",
    );
    for _ in 0..3 {
        w.medium_cycle();
    }
    let host = lua::host().unwrap();
    assert_eq!(host.global::<i64>("TICKS").unwrap(), 3);
    assert_eq!(host.global::<String>("TIER").unwrap(), "event0");
    lua::stop();
}

// `sm.monster_list` counts the places of the active-monster list and its pinned monsters;
// `sm.log` takes three levels, above the Blow tier.
#[test]
fn a_script_sees_the_monster_list_and_writes_to_the_log() {
    let mut w = world();
    let (k, _, kobold) = pet_and_kobold(&mut w);
    scripted(
        &mut w,
        "
        sm.on('list', function() local l = sm.monster_list() return { l.size, l.pinned } end)
        sm.on('pin', function(p, m) m:pin() end)
        sm.on('log', function()
          sm.log('warn', 'two\\nlines')
          return { pcall(sm.log, 'loud', 'x') }
        end)
        sm.on('logs', function() return { pcall(sm.log, 'info', 'x') } end)
    ",
    );
    let list = |w: &mut World| match call(w, "list", Tier::Blow, k, kobold) {
        Value::Table(t) => (t.get::<usize>(1).unwrap(), t.get::<usize>(2).unwrap()),
        other => panic!("{other:?}"),
    };
    let (size, pinned) = list(&mut w);
    assert_eq!(size, w.active_monsters.cache().monsbuf());
    call(&mut w, "pin", Tier::Action, k, kobold);
    assert_eq!(list(&mut w), (size, pinned + 1));
    let ok = |v: Value| match v {
        Value::Table(t) => t.get::<bool>(1).unwrap(),
        other => panic!("{other:?}"),
    };
    assert!(
        !ok(call(&mut w, "log", Tier::Action, k, kobold)),
        "no such level"
    );
    assert!(
        !ok(call(&mut w, "logs", Tier::Blow, k, kobold)),
        "not on a blow"
    );
    assert!(ok(call(&mut w, "logs", Tier::Long, k, kobold)));
    lua::stop();
}

// `long_tick` runs once a slow cycle, last of all, at a tier of its own that may do whatever
// the Event tier may.
#[test]
fn long_tick_runs_once_a_slow_cycle() {
    let mut w = world();
    scripted(
        &mut w,
        "
        TICKS, TIER, SAVED = 0, '', 0
        sm.on('long_tick', function(...)
          TICKS, TIER = TICKS + 1, sm.tier() .. select('#', ...)
          local s = sm.saved_world()
          s.ticks = (s.ticks or 0) + 1
          SAVED = s.ticks
        end)
    ",
    );
    for n in 1..=3 {
        w.slow_cycle();
        let host = lua::host().unwrap();
        assert_eq!(host.global::<i64>("TICKS").unwrap(), n - 1, "not yet");
        w.slow_cycle_end();
    }
    let host = lua::host().unwrap();
    assert_eq!(host.global::<i64>("TICKS").unwrap(), 3);
    assert_eq!(host.global::<String>("TIER").unwrap(), "long0");
    assert_eq!(host.global::<i64>("SAVED").unwrap(), 3);
    lua::stop();
}

// The same work is stopped on the medium tick and finishes on the long one; past the long
// budget it's stopped there too.
#[test]
fn long_tick_has_a_budget_of_its_own() {
    let mut w = world();
    scripted(
        &mut w,
        "
        N, MEDIUM, LONG = 1000000, 0, 0
        local function work() local x = 0 for i = 1, N do x = x + i end end
        sm.on('medium_tick', function() work() MEDIUM = MEDIUM + 1 end)
        sm.on('long_tick', function() work() LONG = LONG + 1 end)
        sm.on('login', function() N = 10000000 end)
    ",
    );
    let count = |name: &str| lua::host().unwrap().global::<i64>(name).unwrap();
    w.medium_cycle();
    w.slow_cycle_end();
    assert_eq!((count("MEDIUM"), count("LONG")), (0, 1));
    lua::fire(&mut w, "login", Tier::Event, |_, lua| {
        use silvermere_script::mlua::IntoLuaMulti;
        ().into_lua_multi(lua)
    });
    w.slow_cycle_end();
    assert_eq!(count("LONG"), 1, "stopped");
    lua::stop();
}

// A monster someone comes to own is on its owner's side: a fight it was in with another
// owner's pet ends, both ways.
#[test]
fn a_monster_becoming_owned_ends_its_monster_fights() {
    let mut w = world();
    let (k, pet, kobold) = pet_and_kobold(&mut w);
    call(&mut w, "sic", Tier::Action, k, kobold);
    call(&mut w, "set", Tier::Action, k, kobold);
    assert_eq!(owned::target_of(&w, pet), Some(kobold));
    assert_eq!(owned::target_of(&w, kobold), Some(pet));
    let b = kang(&mut w, "Bors", MessageLevel::High);
    assert_eq!(
        call(&mut w, "tame", Tier::Action, b, kobold),
        Value::Boolean(true)
    );
    assert_eq!(owned::target_of(&w, pet), None);
    assert_eq!(owned::target_of(&w, kobold), None);
    // and the pet's next round does nothing to it
    let before = w.active_monsters.peek(kobold).unwrap().hp;
    refill(&mut w, pet);
    silvermere_engine::monsters::combat_ai::do_monster_combat(&mut w);
    assert_eq!(w.active_monsters.peek(kobold).unwrap().hp, before);
    lua::stop();
}

#[test]
fn a_pet_attacked_and_killed_is_heard_and_leaves_nothing() {
    let mut w = world();
    let (k, pet, kobold) = pet_and_kobold(&mut w);
    call(&mut w, "set", Tier::Action, k, kobold);
    let exp_before = w.session(k).unwrap().player().unwrap().exp;
    fight_to_the_end(&mut w, kobold, pet);
    assert!(!alive(&w, pet));
    assert!(heard(&w).iter().any(|h| h == "pet_attacked:kobold thief"));
    let died: Vec<String> = lua::host().unwrap().global("died").unwrap();
    assert_eq!(died, vec!["giant rat", "kobold thief"]);
    // no loot hook, no experience for anyone
    let loot: Vec<String> = lua::host().unwrap().global("loot").unwrap();
    assert!(loot.is_empty());
    assert_eq!(w.session(k).unwrap().player().unwrap().exp, exp_before);
    lua::stop();
}

#[test]
fn a_wild_monster_fights_back_at_a_pet() {
    let mut w = world();
    let (k, pet, kobold) = pet_and_kobold(&mut w);
    call(&mut w, "sic", Tier::Action, k, kobold);
    // the kobold can't see Kasimir: the pet is all it can choose
    w.session_mut(k).unwrap().character.as_mut().unwrap().hidden = 1;
    let before = w.active_monsters.peek(pet).unwrap().hp;
    for _ in 0..60 {
        refill(&mut w, kobold);
        // the pet stays out of it, so only the kobold's blows count
        w.active_monsters.peek_mut(pet).unwrap().energy = 0;
        silvermere_engine::monsters::combat_ai::do_monster_combat(&mut w);
        if w.active_monsters.peek(pet).is_none_or(|m| m.hp < before) {
            break;
        }
    }
    assert!(w.active_monsters.peek(pet).is_none_or(|m| m.hp < before));
    lua::stop();
}

#[test]
fn a_monster_given_a_dead_ones_number_is_a_new_target() {
    use silvermere_engine::combat::{AutoTarget, engage_autocombat};
    use silvermere_engine::monsters::active::remove_active_monster;
    use silvermere_rules::combat::Move;
    let mut w = world();
    let (k, _pet, first) = pet_and_kobold(&mut w);
    engage_autocombat(&mut w, k, AutoTarget::Monster(first), Move::Attack);
    remove_active_monster(&mut w, first, true);
    // the next monster takes the freed number, and the entry still has it
    let second = spawn(&mut w, KOBOLD, ARENA, 2);
    assert_eq!(second, first, "the fixture hands the number out again");
    assert_eq!(
        w.autocombat.entry(k).target,
        Some(AutoTarget::Monster(first))
    );
    engage_autocombat(&mut w, k, AutoTarget::Monster(second), Move::Attack);
    let h = heard(&w);
    assert_eq!(
        h.iter()
            .filter(|x| *x == "owner_attacks:kobold thief")
            .count(),
        2,
        "{h:?}"
    );
    lua::stop();
}

#[test]
fn a_session_given_out_again_starts_with_nothing_heard() {
    use silvermere_engine::combat::autocombat::forget;
    use silvermere_engine::combat::{AutoTarget, engage_autocombat};
    use silvermere_rules::combat::Move;
    let mut w = world();
    let (k, _pet, kobold) = pet_and_kobold(&mut w);
    engage_autocombat(&mut w, k, AutoTarget::Monster(kobold), Move::Attack);
    // the session leaves for good; the next player on its id fights the same monster
    forget(&mut w, k);
    engage_autocombat(&mut w, k, AutoTarget::Monster(kobold), Move::Attack);
    let h = heard(&w);
    assert_eq!(
        h.iter()
            .filter(|x| *x == "owner_attacks:kobold thief")
            .count(),
        2,
        "{h:?}"
    );
    lua::stop();
}

#[test]
fn owners_hear_their_fights() {
    use silvermere_engine::combat::{AutoTarget, engage_autocombat};
    use silvermere_rules::combat::Move;
    let mut w = world();
    let (k, _pet, kobold) = pet_and_kobold(&mut w);
    engage_autocombat(&mut w, k, AutoTarget::Monster(kobold), Move::Attack);
    // the same target again is no news
    engage_autocombat(&mut w, k, AutoTarget::Monster(kobold), Move::Attack);
    refill(&mut w, kobold);
    silvermere_engine::combat::attack_monster_user(&mut w, kobold, k);
    let h = heard(&w);
    assert_eq!(
        h.iter()
            .filter(|x| *x == "owner_attacks:kobold thief")
            .count(),
        1,
        "{h:?}"
    );
    assert!(
        h.iter().any(|x| x == "owner_attacked:kobold thief"),
        "{h:?}"
    );
    // death
    w.session_mut(k).unwrap().character.as_mut().unwrap().hp = -500;
    silvermere_engine::combat::check_kill_user(&mut w, k);
    assert!(heard(&w).iter().any(|x| x == "owner_died:1"));
    lua::stop();
}

// ---- players and pets (step 5) ----

use crate::combat_flow::QUARTERSTAFF;
use silvermere_engine::combat::is_inside_autocombat;
use silvermere_engine::commands::input::execute_input;

/// Kasimir owns a rat; Bors stands beside him.
fn pet_and_stranger(w: &mut World, script: &str) -> (SessionId, SessionId, ActiveMonsterId) {
    scripted(w, script);
    let k = kang(w, "Kasimir", MessageLevel::High);
    let b = kang(w, "Bors", MessageLevel::High);
    let pet = counted_rat(w);
    call(w, "tame", Tier::Action, k, pet);
    crate::combat_flow::lines(w, k);
    crate::combat_flow::lines(w, b);
    (k, b, pet)
}

fn said(w: &mut World, id: SessionId, line: &str) -> String {
    execute_input(w, id, line, false);
    crate::combat_flow::lines(w, id).join("\n")
}

#[test]
fn players_cant_attack_a_pet() {
    let mut w = world();
    let (k, b, _pet) = pet_and_stranger(&mut w, SCRIPT);
    let out = said(&mut w, b, "attack rat");
    assert!(out.contains("Giant rat is Kasimir's pet."), "{out}");
    assert!(!is_inside_autocombat(&w, b));
    let out = said(&mut w, k, "attack rat");
    assert!(out.contains("Giant rat is your pet."), "{out}");
    assert!(!is_inside_autocombat(&w, k));
    let out = said(&mut w, b, "rob rat");
    assert!(out.contains("Giant rat is Kasimir's pet."), "{out}");
    lua::stop();
}

#[test]
fn an_attack_passes_over_a_pet_to_a_wild_monster() {
    let mut w = world();
    let (_k, b, pet) = pet_and_stranger(&mut w, SCRIPT);
    let wild = spawn(&mut w, RAT, ARENA, 2);
    said(&mut w, b, "attack rat");
    assert!(is_inside_autocombat(&w, b));
    assert_eq!(
        w.autocombat.entry(b).target,
        Some(silvermere_engine::combat::AutoTarget::Monster(wild))
    );
    assert_ne!(wild, pet);
    lua::stop();
}

#[test]
fn a_pet_takes_no_gifts() {
    let mut w = world();
    let (k, _b, _pet) = pet_and_stranger(&mut w, SCRIPT);
    w.session_mut(k)
        .unwrap()
        .character
        .as_mut()
        .unwrap()
        .items
        .push(QUARTERSTAFF);
    let out = said(&mut w, k, "give quarterstaff to rat");
    assert!(out.contains("Giant rat has no use for that."), "{out}");
    assert!(
        w.session(k)
            .unwrap()
            .player()
            .unwrap()
            .items
            .contains(&QUARTERSTAFF)
    );
    lua::stop();
}

#[test]
fn a_pack_sets_the_refusal_lines() {
    let mut w = world();
    let (_k, b, _pet) = pet_and_stranger(
        &mut w,
        &format!(
            "{SCRIPT}
             sm.on('pet_refuses', function(p, pet, action)
               return 'Fang bares its teeth at you (' .. action .. ').'
             end)"
        ),
    );
    let out = said(&mut w, b, "attack rat");
    assert!(
        out.contains("Fang bares its teeth at you (attack)."),
        "{out}"
    );
    lua::stop();
}

#[test]
fn taming_ends_fights_against_the_monster() {
    let mut w = world();
    scripted(&mut w, SCRIPT);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let b = kang(&mut w, "Bors", MessageLevel::High);
    let rat = counted_rat(&mut w);
    said(&mut w, b, "attack rat");
    assert!(is_inside_autocombat(&w, b));
    call(&mut w, "tame", Tier::Action, k, rat);
    assert!(!is_inside_autocombat(&w, b));
    lua::stop();
}

#[test]
fn area_spells_never_reach_a_pet() {
    use silvermere_types::enums::SpellTarget;
    let mut w = world();
    let (_k, b, pet) = pet_and_stranger(&mut w, SCRIPT);
    let wild = spawn(&mut w, RAT, ARENA, 2);
    let spell = crate::fixtures::casting::spells()
        .into_iter()
        .find(|s| s.target == SpellTarget::FullAttack)
        .expect("the casting fixture has an area attack");
    let valid = |w: &World, m| silvermere_engine::spells::area::valid_monster(w, b, m, &spell);
    assert!(valid(&w, wild).is_some(), "a wild rat is in reach");
    assert!(valid(&w, pet).is_none(), "the pet isn't");
    lua::stop();
}

#[test]
fn spells_pass_over_a_pet() {
    use crate::fixtures::casting as c;
    let mut w = c::world();
    scripted(&mut w, SCRIPT);
    let dana = c::druid(&mut w, "Dana", 5);
    let rat = c::spawn(&mut w, c::RAT, 1);
    call(&mut w, "tame", Tier::Action, dana, rat);
    crate::combat_flow::lines(&mut w, dana);
    let out = said(&mut w, dana, "cast vine rat");
    assert!(out.contains("Giant rat is your pet."), "{out}");
    // a wild rat beside it is the target instead
    let wild = c::spawn(&mut w, c::RAT, 2);
    let out = said(&mut w, dana, "cast vine rat");
    assert!(!out.contains("is your pet"), "{out}");
    let _ = wild;
    lua::stop();
}

#[test]
fn a_heal_reaches_a_pet() {
    use crate::fixtures::casting as c;
    let mut w = c::world();
    scripted(&mut w, SCRIPT);
    let dana = c::druid(&mut w, "Dana", 5);
    let rat = c::spawn(&mut w, c::RAT, 1);
    call(&mut w, "tame", Tier::Action, dana, rat);
    w.active_monsters.by_number_mut(rat).unwrap().hp = 1;
    // a sure caster
    w.session_mut(dana)
        .unwrap()
        .character
        .as_mut()
        .unwrap()
        .spellcast = 200;
    crate::combat_flow::lines(&mut w, dana);
    let out = said(&mut w, dana, "cast mend rat");
    assert!(!out.contains("is your pet"), "{out}");
    let m = w.active_monsters.by_number(rat).unwrap();
    assert!(
        m.hp > 1 && m.hp <= m.maxhp,
        "the pet was healed: {} {out}",
        m.hp
    );
    lua::stop();
}

// A kind defined with `friendly_spells = true`: helpful spells land on it, wild as it is, and
// start no fight. Harmful ones are unchanged, and so are other wild monsters.
#[test]
fn helpful_spells_reach_a_friendly_kind() {
    use crate::fixtures::casting as c;
    // a new round: another spell may be cast
    let next_round = |w: &mut World| {
        for s in w.sessions.values_mut() {
            let p = s.character.as_mut().unwrap();
            p.energy = 1000;
            p.settings
                .insert(silvermere_types::flags::PlayerSettings::CANCAST);
        }
    };
    for friendly in [true, false] {
        let mut w = c::world();
        scripted(&mut w, SCRIPT);
        if friendly {
            w.friendly_kinds.insert(c::RAT);
        }
        // a blessing Dana can cast
        w.spells.get_mut(&c::BLESS).unwrap().magery = silvermere_types::enums::Magery::Druid;
        let dana = c::druid(&mut w, "Dana", 5);
        let rat = c::spawn(&mut w, c::RAT, 1);
        w.active_monsters.by_number_mut(rat).unwrap().hp = 1;
        {
            let p = w.session_mut(dana).unwrap().character.as_mut().unwrap();
            p.spellcast = 200;
            p.spellbook[3] = c::BLESS;
        }
        crate::combat_flow::lines(&mut w, dana);
        let out = said(&mut w, dana, "cast mend rat");
        let hp = w.active_monsters.by_number(rat).unwrap().hp;
        assert_eq!(hp > 1, friendly, "{hp} {out}");
        next_round(&mut w);
        let out = said(&mut w, dana, "cast bless rat");
        let m = w.active_monsters.by_number(rat).unwrap();
        assert_eq!(
            m.spells.iter().any(|s| s.spell == c::BLESS),
            friendly,
            "{out}"
        );
        assert!(!w.autocombat.queued(dana), "no fight");
        // it can still be fought
        next_round(&mut w);
        let out = said(&mut w, dana, "cast vine rat");
        assert!(!out.contains("is your pet"), "{out}");
        assert!(
            w.active_monsters
                .by_number(rat)
                .is_none_or(|m| m.hp < m.maxhp),
            "{out}"
        );
        lua::stop();
    }
}

#[test]
fn only_harmful_spells_pass_over_pets() {
    use crate::fixtures::casting as c;
    let spells = c::spells();
    let harms = |n| owned::spell_harms(spells.iter().find(|s| s.number == n).unwrap());
    assert!(harms(c::VINE), "vine strike harms");
    assert!(harms(c::FBAL), "fireball harms");
    assert!(!harms(c::MEND), "mend heals");
    assert!(!harms(c::BLESS), "bless helps");
}

const NAMING: &str = "
    sm.on('tame', function(p, m) return m:set_owner(p) end)
    sm.on('name', function(p, m) return m:set_display_name('Fang') end)
    sm.on('odd_name', function(p, m) return m:set_display_name('  Gr' .. string.char(27) .. 'im' .. string.char(10) .. '  ') end)
    sm.on('unname', function(p, m) return m:set_display_name(nil) end)
    sm.on('blank', function(p, m) return m:set_display_name('   ') end)
    sm.on('names', function(p, m) return { m.name, m.kind_name } end)
";

fn names(w: &mut World, k: SessionId, m: ActiveMonsterId) -> (String, String) {
    let Value::Table(t) = call(w, "names", Tier::Blow, k, m) else {
        panic!("names")
    };
    (t.get(1).unwrap(), t.get(2).unwrap())
}

#[test]
fn a_script_names_a_monster() {
    let mut w = world();
    let (k, b, pet) = pet_and_stranger(&mut w, NAMING);
    assert_eq!(
        call(&mut w, "name", Tier::Action, k, pet),
        Value::Boolean(true)
    );
    assert_eq!(names(&mut w, k, pet), ("Fang".into(), "giant rat".into()));
    // shown in the room, and named by targeting commands
    let out = said(&mut w, b, "look");
    assert!(out.contains("Fang"), "{out}");
    let out = said(&mut w, b, "attack fang");
    assert!(out.contains("Fang is Kasimir's pet."), "{out}");
    // the kind's record is unchanged
    assert_eq!(w.monsters.get(&RAT).unwrap().name, "giant rat");
    // nil gives back the kind's name
    assert_eq!(
        call(&mut w, "unname", Tier::Action, k, pet),
        Value::Boolean(true)
    );
    assert_eq!(names(&mut w, k, pet).0, "giant rat");
    lua::stop();
}

#[test]
fn a_display_name_is_cleaned() {
    let mut w = world();
    let (k, _b, pet) = pet_and_stranger(&mut w, NAMING);
    call(&mut w, "odd_name", Tier::Action, k, pet);
    assert_eq!(names(&mut w, k, pet).0, "Grim");
    // an empty name is refused, and a blow hook may not name
    assert_eq!(
        call(&mut w, "blank", Tier::Action, k, pet),
        Value::Boolean(false)
    );
    assert_eq!(call(&mut w, "name", Tier::Blow, k, pet), Value::Nil);
    assert_eq!(names(&mut w, k, pet).0, "Grim");
    lua::stop();
}

const BONUS: &str = "
    sm.on('tame', function(p, m) return m:set_owner(p) end)
    sm.on('strong', function(p, m) return m:set_bonus{ hp_pct = 50, damage_pct = 100, damage = 1, accuracy = 4, ac_pct = 10, ac = 2 } end)
    sm.on('tough', function(p, m) return m:set_bonus{ hp = 10 } end)
    sm.on('plain', function(p, m) return m:set_bonus(nil) end)
    sm.on('bad', function(p, m) return m:set_bonus{ hp = 1.5 } end)
    sm.on('bonus', function(p, m) local b = m:bonus(); return { b.hp_pct, b.hp, b.accuracy, b.ac } end)
";

fn hp(w: &World, m: ActiveMonsterId) -> (i16, i16) {
    let m = w.active_monsters.peek(m).unwrap();
    (m.hp, m.maxhp)
}

#[test]
fn a_bonus_changes_hit_points_in_proportion() {
    let mut w = world();
    let (k, _b, pet) = pet_and_stranger(&mut w, BONUS);
    {
        let m = w.active_monsters.peek_mut(pet).unwrap();
        (m.hp, m.maxhp) = (10, 20);
    }
    assert_eq!(
        call(&mut w, "strong", Tier::Action, k, pet),
        Value::Boolean(true)
    );
    assert_eq!(hp(&w, pet), (15, 30));
    let Value::Table(t) = call(&mut w, "bonus", Tier::Blow, k, pet) else {
        panic!("bonus")
    };
    let read: Vec<i64> = (1..=4).map(|i| t.get(i).unwrap()).collect();
    assert_eq!(read, [50, 0, 4, 2]);
    // a new bonus replaces the last, from the hit points it had without one
    call(&mut w, "tough", Tier::Action, k, pet);
    assert_eq!(hp(&w, pet), (15, 30), "15/30 is 15/30 of 20 + 10");
    // nil takes it away
    call(&mut w, "plain", Tier::Action, k, pet);
    assert_eq!(hp(&w, pet), (10, 20));
    assert!(w.monster_bonuses.is_empty());
    lua::stop();
}

#[test]
fn a_bonus_changes_the_monsters_blows() {
    use silvermere_engine::combat::monster_side;
    use silvermere_rules::combat::{AlignGroup, Move};
    let mut w = world();
    let (k, _b, pet) = pet_and_stranger(&mut w, BONUS);
    let side = |w: &World| {
        let m = w.active_monsters.peek(pet).unwrap().clone();
        monster_side(w, &m, 0, Move::Attack, AlignGroup::Neutral)
            .unwrap()
            .0
    };
    let before = side(&w);
    call(&mut w, "strong", Tier::Action, k, pet);
    let after = side(&w);
    assert_eq!(after.av, before.av + 4);
    assert_eq!(after.dv, before.dv * 110 / 100 + 2);
    assert_eq!(after.mindmg, before.mindmg * 2 + 1);
    assert_eq!(after.maxdmg, before.maxdmg * 2 + 1);
    lua::stop();
}

#[test]
fn a_bonus_goes_with_its_monster_and_needs_whole_numbers() {
    let mut w = world();
    let (k, _b, pet) = pet_and_stranger(&mut w, BONUS);
    // a fraction is an error, and a blow hook may not set one
    assert_eq!(call(&mut w, "bad", Tier::Action, k, pet), Value::Nil);
    assert_eq!(call(&mut w, "strong", Tier::Blow, k, pet), Value::Nil);
    assert!(w.monster_bonuses.is_empty());
    call(&mut w, "strong", Tier::Action, k, pet);
    assert_eq!(w.monster_bonuses.len(), 1);
    owned::despawn(&mut w, pet);
    assert!(w.monster_bonuses.is_empty());
    lua::stop();
}

#[test]
fn a_bonus_stays_on_top_of_a_reloaded_kind() {
    let mut w = world();
    let (k, _b, pet) = pet_and_stranger(&mut w, BONUS);
    {
        let m = w.active_monsters.peek_mut(pet).unwrap();
        (m.hp, m.maxhp) = (20, 20);
    }
    w.monsters.get_mut(&RAT).unwrap().maxhp = 20;
    call(&mut w, "strong", Tier::Action, k, pet);
    assert_eq!(hp(&w, pet), (30, 30));
    // the kind's maximum goes to 40: the pet, at its maximum, goes to 60
    let old = w.monsters.clone();
    w.monsters.get_mut(&RAT).unwrap().maxhp = 40;
    silvermere_engine::monsters::active::refresh_from_known(&mut w, &old);
    silvermere_engine::monsters::bonus::after_reload(&mut w, &old);
    assert_eq!(hp(&w, pet), (60, 60));
    lua::stop();
}

#[test]
fn a_script_reads_a_monsters_armour() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('armour', function(p, m) return { m.ac, m.dr } end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    {
        let m = w.active_monsters.peek_mut(rat).unwrap();
        (m.ac, m.dr) = (7, 3);
    }
    let Value::Table(t) = call(&mut w, "armour", Tier::Blow, k, rat) else {
        panic!("armour")
    };
    assert_eq!((t.get::<i64>(1).unwrap(), t.get::<i64>(2).unwrap()), (7, 3));
    lua::stop();
}

// ---- anger (the Warden's failed taming) ----

const ANGER: &str = "
    sm.on('anger', function(p, m) return { m:anger(p), m.charm_level } end)
    sm.on('tame', function(p, m) return m:set_owner(p) end)
";

fn anger(w: &mut World, k: SessionId, m: ActiveMonsterId) -> (bool, i64) {
    let Value::Table(t) = call(w, "anger", Tier::Action, k, m) else {
        panic!("a table")
    };
    (t.get(1).unwrap(), t.get(2).unwrap())
}

// m:anger(p): a wild monster turns on the player, as one they attacked would, and goes for
// them in the monsters' rounds.
#[test]
fn an_angered_monster_attacks_the_player() {
    let mut w = world();
    scripted(&mut w, ANGER);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    w.monsters.get_mut(&RAT).unwrap().charmlvl = 3;
    // a neutral rat never starts a fight of its own
    w.active_monsters.peek_mut(rat).unwrap().alignment =
        silvermere_types::enums::Alignment::Neutral;
    let hp = |w: &World| w.session(k).unwrap().player().unwrap().hp;
    let before = hp(&w);
    // left alone, the rat leaves Kasimir be
    for _ in 0..20 {
        refill(&mut w, rat);
        silvermere_engine::monsters::combat_ai::do_monster_combat(&mut w);
    }
    assert_eq!(hp(&w), before);
    assert_eq!(anger(&mut w, k, rat), (true, 3));
    for _ in 0..60 {
        refill(&mut w, rat);
        silvermere_engine::monsters::combat_ai::do_monster_combat(&mut w);
        if hp(&w) < before {
            break;
        }
    }
    assert!(hp(&w) < before, "the rat goes for Kasimir");
    lua::stop();
}

// Not a pet, and not from another room; and only where an Action may change things.
#[test]
fn only_a_wild_monster_here_can_be_angered() {
    let mut w = world();
    scripted(&mut w, ANGER);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    assert!(!anger(&mut w, k, rat).0);
    assert!(w.active_monsters.peek(rat).unwrap().following.is_empty());
    let yard = with_yard(&mut w);
    let far = spawn(&mut w, RAT, yard.room.0, 1);
    assert!(!anger(&mut w, k, far).0);
    let near = spawn(&mut w, RAT, ARENA, 2);
    assert_eq!(call(&mut w, "anger", Tier::Blow, k, near), Value::Nil);
    assert!(w.active_monsters.peek(near).unwrap().following.is_empty());
    lua::stop();
}

// ---- resting (a Warden's pet heals as its owner rests) ----

const REST: &str = "
    sm.on('tame', function(p, m) return m:set_owner(p) end)
    rests, healed = 0, {}
    sm.on('rested', function(p)
      rests = rests + 1
      local pet = p:pets()[1]
      if pet then healed[#healed + 1] = pet:heal(pet.hpregen * 3) end
    end)
";

fn rests() -> i64 {
    lua::host().unwrap().global("rests").unwrap()
}

// `rested(p)` fires on a resting player's heal tick, every 21st fast tick, whether or not
// they're hurt; m:heal heals up to the maximum and says how much.
#[test]
fn a_rest_tick_fires_rested_and_a_pet_can_be_healed() {
    use silvermere_engine::cycles::fast::fast_update_character;
    use silvermere_types::flags::PlayerStatus;
    let mut w = world();
    scripted(&mut w, REST);
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    call(&mut w, "tame", Tier::Action, k, rat);
    {
        let m = w.active_monsters.peek_mut(rat).unwrap();
        (m.maxhp, m.hp, m.hpregen) = (20, 10, 2);
    }
    // not resting: nothing
    for _ in 0..42 {
        fast_update_character(&mut w, k);
    }
    assert_eq!(rests(), 0);
    w.session_mut(k)
        .unwrap()
        .character
        .as_mut()
        .unwrap()
        .status
        .insert(PlayerStatus::RESTING);
    for _ in 0..42 {
        fast_update_character(&mut w, k);
    }
    assert_eq!(rests(), 2, "two rest ticks in 42 fast ticks");
    assert_eq!(
        w.active_monsters.peek(rat).unwrap().hp,
        20,
        "6 and 4: up to its maximum"
    );
    let healed: Vec<i64> = lua::host().unwrap().global("healed").unwrap();
    assert_eq!(healed, [6, 4]);
    lua::stop();
}

#[test]
fn heal_needs_a_whole_number_and_the_action_tier() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('heal', function(p, m) return m:heal(5) end)
         sm.on('bad', function(p, m) return pcall(m.heal, m, 1.5) end)",
    );
    let k = kang(&mut w, "Kasimir", MessageLevel::High);
    let rat = counted_rat(&mut w);
    w.active_monsters.peek_mut(rat).unwrap().hp = 1;
    assert_eq!(call(&mut w, "heal", Tier::Blow, k, rat), Value::Nil);
    assert_eq!(w.active_monsters.peek(rat).unwrap().hp, 1);
    assert_eq!(
        call(&mut w, "heal", Tier::Action, k, rat),
        Value::Integer(5)
    );
    assert_eq!(
        call(&mut w, "bad", Tier::Action, k, rat),
        Value::Boolean(false)
    );
    lua::stop();
}

// --- monster_may_attack: a pack holds a monster back --------------------------------------

mod may_attack {
    use crate::combat_flow::{ARENA, kang, spawn, world};

    use silvermere_engine::World;
    use silvermere_engine::combat::monster_could_attack;
    use silvermere_engine::lua;
    use silvermere_engine::monsters::owned::set_owner;
    use silvermere_engine::movement::move_user::give_monsters_a_free_attack;
    use silvermere_types::enums::{Alignment, MessageLevel};
    use silvermere_types::ids::{ActiveMonsterId, SessionId};

    use super::{RAT, scripted};

    /// Pets are held back, and each question is noted. Another pack's hook lets everything
    /// through: one `false` is enough.
    const PACK: &str = "
        asked = {}
        sm.on('monster_may_attack', function(m, p, why)
          asked[#asked + 1] = why .. ':' .. p.name
          if m:owner() ~= nil then return false end
        end)
        sm.on('monster_may_attack', function() return true end)
    ";

    fn asked() -> Vec<String> {
        lua::host().unwrap().global("asked").unwrap()
    }

    /// An evil rat that always takes its swing, owned by `owner` when given.
    fn rat(w: &mut World, n: u16, owner: Option<SessionId>) -> ActiveMonsterId {
        let m = spawn(w, RAT, ARENA, n);
        let mon = w.active_monsters.peek_mut(m).unwrap();
        mon.followpct = 100;
        mon.alignment = Alignment::ChaoticEvil;
        mon.friendly = 0;
        if owner.is_some() {
            assert!(set_owner(w, m, owner));
        }
        m
    }

    fn attackers(w: &World, id: SessionId) -> i32 {
        w.session(id).unwrap().player().unwrap().attackers
    }

    #[test]
    fn with_no_hook_an_evil_pet_takes_the_free_swing_at_its_owner() {
        let mut w = world();
        let k = kang(&mut w, "Kasimir", MessageLevel::High);
        rat(&mut w, 1, Some(k));
        give_monsters_a_free_attack(&mut w, k);
        assert_eq!(attackers(&w, k), 1, "the stock rules alone");
    }

    #[test]
    fn a_monster_held_back_takes_no_free_swing_and_the_next_may() {
        let mut w = world();
        scripted(&mut w, PACK);
        let k = kang(&mut w, "Kasimir", MessageLevel::High);
        let other = kang(&mut w, "Devin", MessageLevel::High);
        rat(&mut w, 1, Some(k));
        rat(&mut w, 2, Some(other));
        give_monsters_a_free_attack(&mut w, k);
        assert_eq!(attackers(&w, k), 0, "neither pet swings");
        assert_eq!(asked(), ["free:Kasimir", "free:Kasimir"]);
        // a wild one after them still does
        rat(&mut w, 3, None);
        give_monsters_a_free_attack(&mut w, k);
        assert_eq!(attackers(&w, k), 1);
        lua::stop();
    }

    #[test]
    fn a_monster_held_back_doesnt_count_for_hide_and_sneak() {
        let mut w = world();
        let k = kang(&mut w, "Kasimir", MessageLevel::High);
        rat(&mut w, 1, Some(k));
        assert!(monster_could_attack(&mut w, k), "the stock rules alone");
        scripted(&mut w, PACK);
        assert!(!monster_could_attack(&mut w, k));
        assert_eq!(asked(), ["watching:Kasimir"]);
        rat(&mut w, 2, None);
        assert!(monster_could_attack(&mut w, k), "a wild one would");
        lua::stop();
    }
}
