//! `sm.define.room`: a room a script changes is the room the running world has.

use std::sync::Arc;

use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_script::IdLock;
use silvermere_types::enums::RoomType;
use silvermere_types::ids::RoomKey;

use crate::casting::{ROOM, world};

fn scripted(source: &str) -> silvermere_engine::World {
    let mut w = world();
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("rooms.lua".into(), source.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    w
}

#[test]
fn a_room_change_reaches_the_world() {
    let key = RoomKey::new(1, ROOM);
    let mut w = scripted(&format!(
        "sm.define.room{{ change = {{ map = 1, room = {} }}, name = 'Quiet Hall', room_type = 'Lair', maxmonsters = 3 }}",
        ROOM
    ));
    let before = w.room(key).cloned().unwrap();
    lua::define_into_world(&mut w).expect("the definitions apply");
    let r = w.room(key).unwrap();
    assert_eq!(r.name, "Quiet Hall");
    assert_eq!(r.room_type, RoomType::Lair);
    assert_eq!(r.maxmonsters, 3);
    assert_eq!(r.light, before.light);
    lua::stop();
}

#[test]
fn a_room_the_world_lacks_stops_the_definitions() {
    let mut w = scripted("sm.define.room{ change = { map = 1, room = 999999 }, light = 1 }");
    let e = lua::define_into_world(&mut w).unwrap_err();
    assert!(e.contains("the world has no such room"), "{e}");
    lua::stop();
}

#[test]
fn a_new_room_on_a_new_map_is_walked_into_and_out_of() {
    use silvermere_engine::movement::move_user::move_user;
    use silvermere_types::enums::ExitType;

    let hall = RoomKey::new(1, ROOM);
    let mut w = scripted(&format!(
        "local MAP = sm.id.map('road')
         sm.define.room{{ id = 'road_1', map = MAP, name = 'The Old Trade Road',
           desc = 'A rutted road runs west.', exits = {{ east = {{ map = 1, room = {ROOM} }} }} }}
         sm.define.room{{ change = {{ map = 1, room = {ROOM} }}, room_type = 'Normal',
           exits = {{ west = 'road_1' }} }}"
    ));
    lua::define_into_world(&mut w).expect("the definitions apply");
    // the scripts run again with their rooms in the world, as at every start
    lua::start(&mut w).expect("the scripts start with their rooms in the world");
    let road = RoomKey::new(18, 1);
    assert_eq!(w.room(road).unwrap().name, "The Old Trade Road");
    assert_eq!(w.room(hall).unwrap().exits[3].kind, ExitType::MapChange);
    assert!(
        w.room_state.contains_key(&road),
        "a new room has live state"
    );
    let id = crate::casting::druid(&mut w, "Ayla", 5);
    w.room_state.get_mut(&hall).unwrap().monsters = Default::default();
    assert!(move_user(&mut w, id, 3, 0), "west onto the new map");
    assert_eq!(w.session(id).unwrap().room_key(), Some(road));
    assert!(move_user(&mut w, id, 2, 0), "and east back");
    assert_eq!(w.session(id).unwrap().room_key(), Some(hall));
    lua::stop();
}

#[test]
fn a_script_trainer_trains_and_its_refuse_speaks_first() {
    use silvermere_engine::progression::train::train_level;
    use silvermere_types::enums::ShopType;

    let mut w = scripted(&format!(
        "sm.define.trainer{{ id = 'quest_trainer', name = 'Captain Janus', minlevel = 1,
           maxlevel = 100, refuse = function(p)
             if p.level < 6 then return \"You haven't progressed far enough.\" end
           end }}
         sm.define.room{{ change = {{ map = 1, room = {ROOM} }}, trainer = sm.id.trainer('quest_trainer') }}"
    ));
    lua::define_into_world(&mut w).expect("the definitions apply");
    lua::start(&mut w).expect("the scripts start");
    let room = w.room(RoomKey::new(1, ROOM)).unwrap().clone();
    assert_eq!(room.room_type, RoomType::Shop);
    assert_eq!(w.shops[&room.shopnum].shop_type, ShopType::Training);

    // refused by the script, with its line, before TRAIN's own checks
    let low = crate::casting::druid(&mut w, "Ayla", 5);
    assert!(!train_level(&mut w, low));
    let said = crate::casting::lines(&mut w, low).join("\n");
    assert!(
        said.contains("You haven't progressed far enough."),
        "{said}"
    );
    assert_eq!(w.session(low).unwrap().character.as_ref().unwrap().level, 5);

    // let through: TRAIN goes on to its own checks (here, the experience it lacks)
    let high = crate::casting::druid(&mut w, "Bram", 6);
    train_level(&mut w, high);
    let said = crate::casting::lines(&mut w, high).join("\n");
    assert!(!said.contains("progressed far enough"), "{said}");
    lua::stop();
}

// --- sm.room: players, wild monsters, spawns and casts -------------------------------------

mod api {
    use std::sync::Arc;

    use silvermere_engine::World;
    use silvermere_engine::lua::{self, ScriptSetup};
    use silvermere_engine::monsters::owned;
    use silvermere_script::mlua::{IntoLuaMulti, Value};
    use silvermere_script::{IdLock, Tier};
    use silvermere_types::ids::{ActiveMonsterId, MapId, RoomId, RoomKey};

    use crate::casting::{KOBOLD, RAT, ROOM, VINE, druid, mon_hp, plr, spawn, world};

    const KEY: RoomKey = RoomKey::new(1, ROOM);

    const SCRIPT: &str = "
        sm.on('players', function(map, room)
          local out = {}
          for i, p in ipairs(sm.room.players(map, room)) do out[i] = p.name end
          return out
        end)
        sm.on('monsters', function(map, room)
          local out = {}
          for i, m in ipairs(sm.room.monsters(map, room)) do out[i] = m.id end
          return out
        end)
        sm.on('spawn', function(map, room, spec)
          local m = sm.room.spawn(map, room, spec)
          return m and m.id or false
        end)
        sm.on('cast_at_player', function(map, room, spell, id)
          return sm.room.cast(map, room, spell, sm.player(id))
        end)
        sm.on('cast_at_monster', function(map, room, spell, id)
          return sm.room.cast(map, room, spell, sm.monster(id))
        end)
        sm.on('cast_at_table', function(map, room, spell, id)
          return sm.room.cast(map, room, spell, { id = id })
        end)
    ";

    fn scripted() -> World {
        let mut w = world();
        w.script_setup = Some(Arc::new(ScriptSetup {
            sources: vec![("rooms.lua".into(), SCRIPT.into())],
            memory: 16 * 1024 * 1024,
            budgets: Default::default(),
            lock: IdLock::default(),
        }));
        lua::start(&mut w).expect("scripts start");
        w
    }

    /// Fires `event` at `tier` with the arguments `args` builds; the first answer.
    fn call(
        w: &mut World,
        event: &str,
        tier: Tier,
        args: impl Fn(
            &lua::Host,
            &silvermere_script::mlua::Lua,
        ) -> silvermere_script::mlua::Result<silvermere_script::mlua::MultiValue>,
    ) -> Option<Value> {
        lua::fire(w, event, tier, args).into_iter().next()
    }

    fn list<T: silvermere_script::mlua::FromLua>(v: Option<Value>) -> Vec<T> {
        let Some(Value::Table(t)) = v else {
            panic!("{v:?}")
        };
        t.sequence_values::<T>().map(Result::unwrap).collect()
    }

    fn spawn_with(w: &mut World, tier: Tier, spec: &str) -> Option<Value> {
        let code = format!("return {spec}");
        call(w, "spawn", tier, move |_, lua| {
            let spec: silvermere_script::mlua::Table = lua.load(code.as_str()).eval()?;
            (1, ROOM, spec).into_lua_multi(lua)
        })
    }

    fn spawned(v: Option<Value>) -> Option<ActiveMonsterId> {
        match v {
            Some(Value::Integer(n)) => Some(ActiveMonsterId(n as i32)),
            Some(Value::Boolean(false)) => None,
            other => panic!("{other:?}"),
        }
    }

    fn in_room(w: &World, n: ActiveMonsterId) -> bool {
        w.room_state.get(&KEY).unwrap().monsters.contains(&n)
    }

    /// The room `key` as a copy of the fixture's room, with its live state.
    fn add_room(w: &mut World, key: RoomKey) {
        let mut r = w.rooms.get(&KEY).unwrap().clone();
        r.key = key;
        w.rooms.insert(key, r);
        let mut st = w.room_state.get(&KEY).unwrap().clone();
        st.monsters = Default::default();
        w.room_state.insert(key, st);
    }

    fn names(w: &mut World, map: u32, room: u32, tier: Tier) -> Vec<String> {
        list(call(w, "players", tier, move |_, lua| {
            (map, room).into_lua_multi(lua)
        }))
    }

    #[test]
    fn players_lists_who_is_in_a_room() {
        let mut w = scripted();
        druid(&mut w, "Ayla", 5);
        druid(&mut w, "Bram", 5);
        let cara = druid(&mut w, "Cara", 5);
        let dov = druid(&mut w, "Dov", 5);
        // Cara a room along, Dov in the same room number on map 2
        add_room(&mut w, RoomKey::new(1, ROOM + 1));
        add_room(&mut w, RoomKey::new(2, ROOM));
        plr(&mut w, cara).room = RoomId(ROOM + 1);
        plr(&mut w, dov).map = MapId(2);
        assert_eq!(names(&mut w, 1, ROOM, Tier::Event), ["Ayla", "Bram"]);
        assert_eq!(names(&mut w, 1, ROOM + 1, Tier::Event), ["Cara"]);
        assert_eq!(names(&mut w, 2, ROOM, Tier::Event), ["Dov"]);
        assert!(names(&mut w, 1, 999_999, Tier::Event).is_empty());
        // reading is allowed in any hook
        assert_eq!(names(&mut w, 1, ROOM, Tier::Blow), ["Ayla", "Bram"]);
        lua::stop();
    }

    #[test]
    fn monsters_leaves_pets_out() {
        let mut w = scripted();
        let id = druid(&mut w, "Ayla", 5);
        let wild = spawn(&mut w, KOBOLD, 1);
        let pet = spawn(&mut w, RAT, 2);
        assert!(owned::set_owner(&mut w, pet, Some(id)));
        let ids: Vec<i64> = list(call(&mut w, "monsters", Tier::Event, |_, lua| {
            (1, ROOM).into_lua_multi(lua)
        }));
        assert_eq!(ids, [i64::from(wild.0)]);
        let none: Vec<i64> = list(call(&mut w, "monsters", Tier::Event, |_, lua| {
            (1, 999_999).into_lua_multi(lua)
        }));
        assert!(none.is_empty());
        lua::stop();
    }

    #[test]
    fn spawn_makes_a_wild_monster_within_the_rooms_rules() {
        let mut w = scripted();
        druid(&mut w, "Ayla", 5);
        w.rooms.get_mut(&KEY).unwrap().maxmonsters = 2;
        let group = w.monsters.get(&KOBOLD).unwrap().montype.code();
        // a named monster
        let a = spawned(spawn_with(
            &mut w,
            Tier::Action,
            &format!("{{ monster = {} }}", RAT.0),
        ))
        .expect("a rat");
        assert!(in_room(&w, a));
        assert_eq!(w.active_monsters.peek(a).unwrap().knownnum, RAT);
        assert!(!owned::is_owned(&w, a));
        // from a group and level band
        let b = spawned(spawn_with(
            &mut w,
            Tier::Action,
            &format!("{{ group = {group}, minlevel = 0, maxlevel = 5 }}"),
        ))
        .expect("one from the group");
        assert!(in_room(&w, b));
        // the room's limit holds
        assert_eq!(
            spawned(spawn_with(
                &mut w,
                Tier::Action,
                &format!("{{ monster = {} }}", RAT.0)
            )),
            None
        );
        lua::stop();
    }

    #[test]
    fn no_delay_skips_only_the_regeneration_delay() {
        let mut w = scripted();
        druid(&mut w, "Ayla", 5);
        w.rooms.get_mut(&KEY).unwrap().maxmonsters = 2;
        w.rooms.get_mut(&KEY).unwrap().regendelay = 30;
        // an hour into the day, a kill a minute ago
        w.minute = w.boot_minute + 60;
        let now = w.minute_stamp();
        w.room_state.get_mut(&KEY).unwrap().lastkill = now - 1;
        let rat = format!("{{ monster = {} }}", RAT.0);
        assert_eq!(spawned(spawn_with(&mut w, Tier::Action, &rat)), None);
        let n = spawned(spawn_with(
            &mut w,
            Tier::Action,
            &format!("{{ monster = {}, no_delay = true }}", RAT.0),
        ));
        assert!(n.is_some_and(|n| in_room(&w, n)));
        // the room's limit still holds without the delay
        w.room_state.get_mut(&KEY).unwrap().nummonsters = 2;
        assert_eq!(
            spawned(spawn_with(
                &mut w,
                Tier::Action,
                &format!("{{ monster = {}, no_delay = true }}", RAT.0),
            )),
            None
        );
        lua::stop();
    }

    #[test]
    fn crowd_skips_only_the_rooms_limit() {
        let mut w = scripted();
        druid(&mut w, "Ayla", 5);
        w.rooms.get_mut(&KEY).unwrap().maxmonsters = 1;
        w.rooms.get_mut(&KEY).unwrap().regendelay = 30;
        let rat = format!("{{ monster = {} }}", RAT.0);
        let crowd = format!("{{ monster = {}, crowd = true }}", RAT.0);
        let first = spawned(spawn_with(&mut w, Tier::Action, &rat));
        assert!(first.is_some());
        assert_eq!(spawned(spawn_with(&mut w, Tier::Action, &rat)), None);
        let second = spawned(spawn_with(&mut w, Tier::Action, &crowd)).expect("one more");
        assert!(in_room(&w, second));
        // an ordinary wild monster, with its experience, and counted in the room
        assert_eq!(
            w.active_monsters.peek(second).unwrap().exp,
            w.active_monsters.peek(first.unwrap()).unwrap().exp
        );
        assert_eq!(w.room_state.get(&KEY).unwrap().nummonsters, 2);
        // the regeneration delay still holds
        w.minute = w.boot_minute + 60;
        w.room_state.get_mut(&KEY).unwrap().lastkill = w.minute_stamp() - 1;
        assert_eq!(spawned(spawn_with(&mut w, Tier::Action, &crowd)), None);
        w.room_state.get_mut(&KEY).unwrap().lastkill = 0;
        // and the kind's own limit
        w.monsters.get_mut(&RAT).unwrap().maxalive = 2;
        w.monsters.get_mut(&RAT).unwrap().curalive = 2;
        assert_eq!(spawned(spawn_with(&mut w, Tier::Action, &crowd)), None);
        w.monsters.get_mut(&RAT).unwrap().maxalive = 0;
        // until there's no place left
        let mut made = 2;
        while spawned(spawn_with(&mut w, Tier::Action, &crowd)).is_some() {
            made += 1;
            assert!(made < 100);
        }
        assert!(w.room_state[&KEY].monsters.iter().all(|m| m.0 != 0));
        lua::stop();
    }

    #[test]
    fn a_spawn_is_an_action_not_a_blow() {
        let mut w = scripted();
        druid(&mut w, "Ayla", 5);
        w.rooms.get_mut(&KEY).unwrap().maxmonsters = 2;
        let before = w.room_state.get(&KEY).unwrap().monsters;
        assert_eq!(
            spawn_with(&mut w, Tier::Blow, &format!("{{ monster = {} }}", RAT.0)),
            None
        );
        assert_eq!(w.room_state.get(&KEY).unwrap().monsters, before);
        lua::stop();
    }

    #[test]
    fn spawn_wants_a_monster_or_a_level_band() {
        let mut w = scripted();
        druid(&mut w, "Ayla", 5);
        w.rooms.get_mut(&KEY).unwrap().maxmonsters = 2;
        // an error (the hook gives nothing back), not a spawn that found nothing
        for spec in ["{}", "{ group = 1 }", "{ maxlevel = 0 }", "{ monster = 0 }"] {
            assert_eq!(spawn_with(&mut w, Tier::Action, spec), None, "{spec}");
        }
        for spec in ["{ monster = 1.5 }", "{ monster = 1, group = 'x' }"] {
            assert_eq!(spawn_with(&mut w, Tier::Action, spec), None, "{spec}");
        }
        assert!(
            w.room_state
                .get(&KEY)
                .unwrap()
                .monsters
                .iter()
                .all(|m| m.0 == 0)
        );
        lua::stop();
    }

    #[test]
    fn cast_casts_from_the_room_on_someone_in_it() {
        let mut w = scripted();
        let id = druid(&mut w, "Ayla", 5);
        let kobold = spawn(&mut w, KOBOLD, 1);
        w.monsters.get_mut(&KOBOLD).unwrap().magicres = 0;
        let hp = mon_hp(&w, kobold);
        let mut hit = false;
        for _ in 0..5 {
            let r = call(&mut w, "cast_at_monster", Tier::Action, move |_, lua| {
                (1, ROOM, i64::from(VINE.0), i64::from(kobold.0)).into_lua_multi(lua)
            });
            assert_eq!(r, Some(Value::Boolean(true)));
            if mon_hp(&w, kobold) < hp {
                hit = true;
                break;
            }
        }
        assert!(hit, "the room's vine strike never hurt the kobold");
        let at_player = |w: &mut World, room: u32, spell: i16| {
            call(w, "cast_at_player", Tier::Action, move |_, lua| {
                (1, room, i64::from(spell), i64::from(id.0)).into_lua_multi(lua)
            })
        };
        // the player, here; a spell the world doesn't have; a room that isn't there
        assert_eq!(at_player(&mut w, ROOM, VINE.0), Some(Value::Boolean(true)));
        assert_eq!(at_player(&mut w, ROOM, 9_999), Some(Value::Boolean(false)));
        assert_eq!(
            at_player(&mut w, 999_999, VINE.0),
            Some(Value::Boolean(false))
        );
        // a player or a monster in another room
        add_room(&mut w, RoomKey::new(1, ROOM + 1));
        plr(&mut w, id).room = RoomId(ROOM + 1);
        assert_eq!(at_player(&mut w, ROOM, VINE.0), Some(Value::Boolean(false)));
        let rs = w.room_state.get_mut(&KEY).unwrap();
        *rs.monsters.iter_mut().find(|m| **m == kobold).unwrap() = ActiveMonsterId(0);
        let r = call(&mut w, "cast_at_monster", Tier::Action, move |_, lua| {
            (1, ROOM, i64::from(VINE.0), i64::from(kobold.0)).into_lua_multi(lua)
        });
        assert_eq!(r, Some(Value::Boolean(false)));
        // a target that is neither a player nor a monster is an error
        let r = call(&mut w, "cast_at_table", Tier::Action, move |_, lua| {
            (1, ROOM + 1, i64::from(VINE.0), i64::from(id.0)).into_lua_multi(lua)
        });
        assert_eq!(r, None);
        lua::stop();
    }
}

// --- room hooks: before and after entering and leaving, and the tick -----------------------

mod hooks {
    use std::sync::Arc;

    use silvermere_engine::SessionId;
    use silvermere_engine::World;
    use silvermere_engine::lua::{self, ScriptSetup, rooms};
    use silvermere_engine::movement::move_user::{move_user, set_user_location};
    use silvermere_script::mlua::{IntoLuaMulti, Value};
    use silvermere_script::{IdLock, Tier};
    use silvermere_types::enums::{ExitType, RoomType};
    use silvermere_types::ids::{RoomId, RoomKey};
    use silvermere_types::records::Exit;

    use crate::casting::{KOBOLD, ROOM, druid, lines, plr, spawn, world};

    const HALL: RoomKey = RoomKey::new(1, ROOM);
    const NEXT: RoomKey = RoomKey::new(1, ROOM + 1);

    /// The log the scripts below keep, and the hook that hands it over.
    const LOG: &str = "
        local log = {}
        function note(s) log[#log + 1] = s end
        sm.on('log', function() local s = table.concat(log, ';') log = {} return s end)
        sm.on('try', function(which, id) return TRY[which](id) end)
        TRY = {}
    ";

    fn north(target: u32) -> Exit {
        Exit {
            target: RoomId(target),
            kind: ExitType::Normal,
            par1: 0,
            par2: 0,
            par3: 0,
            par4: 0,
        }
    }

    /// The fixture's room (a Normal one) and the room north of it, with `source` running.
    fn hooked(source: &str) -> World {
        let mut w = world();
        let mut r = w.rooms.get(&HALL).unwrap().clone();
        r.room_type = RoomType::Normal;
        r.exits = std::array::from_fn(|_| north(0));
        r.exits[0] = north(ROOM + 1);
        w.rooms.insert(HALL, r.clone());
        let mut n = r;
        n.key = NEXT;
        n.exits = std::array::from_fn(|_| north(0));
        n.exits[1] = north(ROOM);
        w.rooms.insert(NEXT, n);
        let mut st = w.room_state.get(&HALL).unwrap().clone();
        st.monsters = Default::default();
        w.room_state.insert(NEXT, st);
        w.script_setup = Some(Arc::new(ScriptSetup {
            sources: vec![("hooks.lua".into(), format!("{LOG}\n{source}"))],
            memory: 16 * 1024 * 1024,
            budgets: Default::default(),
            lock: IdLock::default(),
        }));
        lua::start(&mut w).expect("scripts start");
        w
    }

    fn log(w: &mut World) -> String {
        match lua::fire(w, "log", Tier::Event, |_, lua| ().into_lua_multi(lua))
            .into_iter()
            .next()
        {
            Some(Value::String(s)) => s.to_string_lossy(),
            other => panic!("{other:?}"),
        }
    }

    fn try_(w: &mut World, which: &str, id: SessionId) -> Option<Value> {
        let which = which.to_owned();
        lua::fire(w, "try", Tier::Action, move |_, lua| {
            (which.as_str(), i64::from(id.0)).into_lua_multi(lua)
        })
        .into_iter()
        .next()
    }

    fn at(w: &World, id: SessionId) -> RoomKey {
        w.session(id).unwrap().room_key().unwrap()
    }

    /// Walks north (or south, `dir` 1); the hooks the walk queued run as the event ends.
    fn walk(w: &mut World, id: SessionId, dir: i16) -> bool {
        let moved = move_user(w, id, dir, 0);
        rooms::run_queued(w);
        moved
    }

    const TRACE: &str = "
        local function where(k) return k and (k.map .. '/' .. k.room) or '-' end
        local function trace(ctx, p)
          note(ctx.event .. ' ' .. where(ctx.room) .. ' ' .. (ctx.how or '') .. ' '
               .. tostring(ctx.forced) .. ' from ' .. where(ctx.from) .. ' to ' .. where(ctx.to)
               .. ' ' .. ctx.who.kind .. ' ' .. p.name .. (ctx.dir and (' ' .. ctx.dir) or ''))
        end
        for _, e in ipairs({ 'before_enter', 'after_enter', 'before_exit', 'after_exit' }) do
          sm.room.on(e, { map = 1 }, trace)
        end
    ";

    #[test]
    fn a_walk_runs_each_hook_once_and_the_after_hooks_as_the_event_ends() {
        let mut w = hooked(TRACE);
        let id = druid(&mut w, "Ayla", 5);
        assert!(move_user(&mut w, id, 0, 0));
        assert_eq!(at(&w, id), NEXT);
        let (h, n) = (ROOM, ROOM + 1);
        assert_eq!(
            log(&mut w),
            format!(
                "before_exit 1/{h} walk false from - to 1/{n} player Ayla north;\
                 before_enter 1/{n} walk false from 1/{h} to - player Ayla"
            ),
            "the after-hooks wait for the end of the event"
        );
        rooms::run_queued(&mut w);
        assert_eq!(
            log(&mut w),
            format!(
                "after_exit 1/{h} walk false from - to 1/{n} player Ayla;\
                 after_enter 1/{n} walk false from 1/{h} to - player Ayla"
            )
        );
        rooms::run_queued(&mut w);
        assert_eq!(log(&mut w), "", "each runs once");
        lua::stop();
    }

    #[test]
    fn a_teleport_runs_before_enter_forced_and_the_answer_is_ignored() {
        let mut w = hooked(&format!(
            "{TRACE}
             sm.room.on('before_enter', {{ map = 1 }}, function() return false end)"
        ));
        let id = druid(&mut w, "Ayla", 5);
        set_user_location(&mut w, id, NEXT, false);
        assert_eq!(at(&w, id), NEXT, "a teleport can't be refused");
        rooms::run_queued(&mut w);
        let (h, n) = (ROOM, ROOM + 1);
        assert_eq!(
            log(&mut w),
            format!(
                "before_enter 1/{n} teleport true from 1/{h} to - player Ayla;\
                 after_exit 1/{h} teleport false from - to 1/{n} player Ayla;\
                 after_enter 1/{n} teleport true from 1/{h} to - player Ayla"
            )
        );
        lua::stop();
    }

    #[test]
    fn before_enter_refuses_a_walk_with_false_or_a_line() {
        let mut w = hooked(&format!(
            "sm.room.on('before_enter', {{ map = 1, rooms = {{ {} }} }}, function(ctx, p)
               note('asked')
               if p.level > 3 then return 'A wall of force bars the way.' end
               if p.level > 1 then return false end
             end)
             sm.room.on('after_enter', {{ map = 1 }}, function() note('entered') end)",
            ROOM + 1
        ));
        let big = druid(&mut w, "Ayla", 5);
        let mid = druid(&mut w, "Bram", 2);
        let small = druid(&mut w, "Cara", 1);
        lines(&mut w, big);
        lines(&mut w, mid);
        assert!(!walk(&mut w, big, 0));
        assert_eq!(at(&w, big), HALL);
        assert!(
            lines(&mut w, big).contains(&"A wall of force bars the way.".to_owned()),
            "the refusal's line"
        );
        assert!(!walk(&mut w, mid, 0));
        assert_eq!(at(&w, mid), HALL);
        assert!(
            !lines(&mut w, mid)
                .iter()
                .any(|l| l.contains("wall of force")),
            "false refuses without the line"
        );
        assert_eq!(
            log(&mut w),
            "asked;asked",
            "a refused walk runs no after-hooks"
        );
        assert!(walk(&mut w, small, 0));
        assert_eq!(at(&w, small), NEXT);
        assert_eq!(
            log(&mut w),
            "asked;entered",
            "a walk let in isn't asked again"
        );
        lua::stop();
    }

    #[test]
    fn before_exit_refuses_a_walk_out() {
        let mut w = hooked(&format!(
            "sm.room.on('before_exit', {{ map = 1, rooms = {{ {ROOM} }} }}, function(ctx, p)
               note(ctx.dir .. ' ' .. ctx.to.room)
               if p.level > 1 then return 'The door will not open.' end
             end)"
        ));
        let big = druid(&mut w, "Ayla", 5);
        let small = druid(&mut w, "Bram", 1);
        lines(&mut w, big);
        assert!(!walk(&mut w, big, 0));
        assert_eq!(at(&w, big), HALL);
        assert!(lines(&mut w, big).contains(&"The door will not open.".to_owned()));
        assert!(walk(&mut w, small, 0));
        assert_eq!(at(&w, small), NEXT);
        // leaving the other room asks nobody
        assert!(walk(&mut w, small, 1));
        let n = ROOM + 1;
        assert_eq!(log(&mut w), format!("north {n};north {n}"));
        lua::stop();
    }

    #[test]
    fn a_death_leaves_by_death_and_arrives_by_respawn() {
        let mut w = hooked(TRACE);
        // the hall's own death room is the room north
        w.rooms.get_mut(&HALL).unwrap().deathroom = RoomId(ROOM + 1);
        let id = druid(&mut w, "Ayla", 5);
        plr(&mut w, id).lives = 3;
        plr(&mut w, id).hp = (w.config.death_hp - 1) as i16;
        silvermere_engine::combat::check_kill_user(&mut w, id);
        assert_eq!(at(&w, id), NEXT);
        rooms::run_queued(&mut w);
        let (h, n) = (ROOM, ROOM + 1);
        assert_eq!(
            log(&mut w),
            format!(
                "before_enter 1/{n} respawn true from 1/{h} to - player Ayla;\
                 after_exit 1/{h} death false from - to 1/{n} player Ayla;\
                 after_enter 1/{n} respawn true from 1/{h} to - player Ayla"
            )
        );
        lua::stop();
    }

    #[test]
    fn a_hook_runs_only_where_its_filter_takes_the_room() {
        let mut w = hooked(&format!(
            "local n = {next}
             sm.room.on('after_enter', {{ map = 1, rooms = {{ n }} }}, function() note('room') end)
             sm.room.on('after_enter', {{ map = 1, rooms = {{ n + 1 }} }}, function() note('other room') end)
             sm.room.on('after_enter', {{ map = 2, rooms = {{ n }} }}, function() note('map 2') end)
             sm.room.on('after_enter', {{ maps = {{ 2, 1 }} }}, function() note('maps') end)
             sm.room.on('after_enter', {{ map = 1, room_type = 'normal' }}, function() note('normal') end)
             sm.room.on('after_enter', {{ map = 1, room_type = 'Lair' }}, function() note('lair') end)
             sm.room.on('after_enter', {{ map = 1, who = 'player' }}, function() note('player') end)
             sm.room.on('after_enter', {{ map = 1, who = 'monster' }}, function() note('monster') end)",
            next = ROOM + 1
        ));
        let id = druid(&mut w, "Ayla", 5);
        assert!(walk(&mut w, id, 0));
        assert_eq!(log(&mut w), "room;maps;normal;player");
        lua::stop();
    }

    #[test]
    fn the_tick_runs_once_a_round_for_each_room_with_someone_in_it() {
        let mut w = hooked(&format!(
            "sm.room.on('tick', {{ map = 1, rooms = {{ {h} }} }}, function(ctx, p)
               note('hall ' .. tostring(p))
             end)
             sm.room.on('tick', {{ map = 1, rooms = {{ {h} }}, who = 'player' }}, function() note('hall players') end)
             sm.room.on('tick', {{ map = 1, rooms = {{ {h} }}, who = 'monster' }}, function() note('hall monsters') end)
             sm.room.on('tick', {{ map = 1, rooms = {{ {n} }} }}, function() note('next') end)",
            h = ROOM,
            n = ROOM + 1
        ));
        rooms::tick(&mut w);
        assert_eq!(log(&mut w), "", "nobody anywhere: no tick");
        let a = druid(&mut w, "Ayla", 5);
        druid(&mut w, "Bram", 5);
        rooms::tick(&mut w);
        assert_eq!(log(&mut w), "hall nil;hall players", "once for two players");
        spawn(&mut w, KOBOLD, 1);
        lua::on_round(&mut w);
        assert_eq!(log(&mut w), "hall nil;hall players;hall monsters");
        plr(&mut w, a).room = RoomId(ROOM + 1);
        let b = w.session_ids()[1];
        plr(&mut w, b).room = RoomId(ROOM + 1);
        rooms::tick(&mut w);
        assert_eq!(log(&mut w), "hall nil;hall monsters;next");
        lua::stop();
    }

    #[test]
    fn a_room_definitions_on_hooks_that_room() {
        let mut w = hooked(&format!(
            "sm.define.room{{ change = {{ map = 1, room = {} }}, on = {{
               before_enter = function(ctx, p) return 'Closed for repairs.' end,
               after_exit = function(ctx, p) note('left') end,
             }} }}",
            ROOM + 1
        ));
        let id = druid(&mut w, "Ayla", 5);
        lines(&mut w, id);
        assert!(!walk(&mut w, id, 0));
        assert!(lines(&mut w, id).contains(&"Closed for repairs.".to_owned()));
        set_user_location(&mut w, id, NEXT, false);
        set_user_location(&mut w, id, HALL, false);
        rooms::run_queued(&mut w);
        assert_eq!(log(&mut w), "left", "only that room's");
        lua::stop();
    }

    #[test]
    fn a_top_level_sm_room_on_loads_with_the_definitions_and_hooks_when_running() {
        let source = format!(
            "{LOG}
             sm.define.room{{ change = {{ map = 1, room = {ROOM} }}, light = 1 }}
             sm.room.on('after_enter', {{ map = 1 }}, function() note('in') end)"
        );
        let mut w = world();
        w.script_setup = Some(Arc::new(ScriptSetup {
            sources: vec![("rooms.lua".into(), source)],
            memory: 16 * 1024 * 1024,
            budgets: Default::default(),
            lock: IdLock::default(),
        }));
        lua::define_into_world(&mut w).expect("the definitions load");
        lua::start(&mut w).expect("scripts start");
        let id = druid(&mut w, "Ayla", 5);
        set_user_location(&mut w, id, RoomKey::new(1, ROOM), false);
        rooms::run_queued(&mut w);
        assert_eq!(log(&mut w), "in");
        lua::stop();
    }

    #[test]
    fn a_rooms_on_must_name_events_and_functions() {
        for (on, wanted) in [
            ("{ enter = function() end }", "`on` takes before_enter"),
            ("{ tick = 5 }", "on.tick is a function"),
        ] {
            let mut w = world();
            w.script_setup = Some(Arc::new(ScriptSetup {
                sources: vec![(
                    "rooms.lua".into(),
                    format!("sm.define.room{{ change = {{ map = 1, room = {ROOM} }}, on = {on} }}"),
                )],
                memory: 16 * 1024 * 1024,
                budgets: Default::default(),
                lock: IdLock::default(),
            }));
            let e = lua::define_into_world(&mut w).unwrap_err();
            assert!(e.contains(wanted), "{on}: {e}");
            lua::stop();
        }
    }

    #[test]
    fn sm_room_on_checks_its_filter() {
        let mut w = hooked(
            "local f = function() end
             local cases = {
               { 'enter', { map = 1 }, f },
               { 'tick', {}, f },
               { 'tick', { map = 1.5 }, f },
               { 'tick', { maps = { 1, 'x' } }, f },
               { 'tick', { map = 1, rooms = { 'x' } }, f },
               { 'tick', { map = 1, room_type = 'Castle' }, f },
               { 'tick', { map = 1, who = 'gods' }, f },
               { 'tick', { map = 1 }, 5 },
             }
             TRY.bad = function()
               local out = {}
               for i, c in ipairs(cases) do
                 local ok, e = pcall(sm.room.on, c[1], c[2], c[3])
                 out[i] = ok and 'ok' or tostring(e)
               end
               return table.concat(out, '|')
             end",
        );
        let id = druid(&mut w, "Ayla", 5);
        let Some(Value::String(s)) = try_(&mut w, "bad", id) else {
            panic!()
        };
        let s = s.to_string_lossy();
        let got: Vec<&str> = s.split('|').collect();
        let wanted = [
            "the events are",
            "name the map",
            "map is a map number",
            "maps is a list",
            "rooms is a list",
            "no room type \"Castle\"",
            "who is \"player\" or \"monster\"",
            "sm.room.on(event",
        ];
        assert_eq!(got.len(), wanted.len(), "{s}");
        for (g, w) in got.iter().zip(wanted) {
            assert!(g.contains(w), "{g} lacks {w}");
        }
        lua::stop();
    }

    #[test]
    fn an_after_enter_hook_can_send_a_player_back() {
        let mut w = hooked(&format!(
            "sm.room.on('after_enter', {{ map = 1, rooms = {{ {n} }} }}, function(ctx, p)
               if p.level > 3 then note(tostring(sm.room.move({h_map}, {h}, p))) end
             end)
             sm.room.on('before_enter', {{ map = 1, rooms = {{ {n} }} }}, function(ctx, p)
               local ok, e = pcall(sm.room.move, {h_map}, {h}, p)
               if not ok then note(tostring(e)) end
             end)",
            n = ROOM + 1,
            h = ROOM,
            h_map = 1
        ));
        let big = druid(&mut w, "Ayla", 5);
        let small = druid(&mut w, "Bram", 1);
        w.rooms.get_mut(&HALL).unwrap().name = "Hall of Returns".into();
        lines(&mut w, big);
        set_user_location(&mut w, big, NEXT, false);
        rooms::run_queued(&mut w);
        assert_eq!(at(&w, big), HALL, "sent back");
        assert!(
            lines(&mut w, big)
                .iter()
                .any(|l| l.contains("Hall of Returns")),
            "and shown the room"
        );
        let l = log(&mut w);
        assert!(
            l.contains("not in a before_enter or before_exit hook"),
            "{l}"
        );
        assert!(l.ends_with(";true"), "{l}");
        assert!(walk(&mut w, small, 0));
        assert_eq!(at(&w, small), NEXT, "a low level stays");
        lua::stop();
    }

    #[test]
    fn rooms_that_bounce_a_player_between_them_stop() {
        let mut w = hooked(&format!(
            "sm.room.on('after_enter', {{ map = 1 }}, function(ctx, p)
               note('in')
               local to = ctx.room.room == {h} and {n} or {h}
               sm.room.move(1, to, p)
             end)",
            h = ROOM,
            n = ROOM + 1
        ));
        let id = druid(&mut w, "Ayla", 5);
        set_user_location(&mut w, id, NEXT, false);
        rooms::run_queued(&mut w);
        let n = log(&mut w).split(';').count() as u32;
        assert!(
            (2..=rooms::MAX_DEPTH).contains(&n),
            "{n} entries before the bouncing stopped"
        );
        assert!(w.room_hooks.queued.is_empty());
        lua::stop();
    }
}

// --- what lies in a room: seen, left and taken by a script --------------------------------

mod floor {
    use std::sync::Arc;

    use silvermere_engine::World;
    use silvermere_engine::lua::{self, ScriptSetup};
    use silvermere_script::mlua::{IntoLuaMulti, Value};
    use silvermere_script::{IdLock, Tier};
    use silvermere_types::ids::{ItemNo, RoomKey};
    use silvermere_types::sizes::{NHIDITEMS, NROOMITEMS};

    use crate::casting::{ROOM, druid, plr, run, world};

    const KEY: RoomKey = RoomKey::new(1, ROOM);
    const LONG: ItemNo = ItemNo(1);
    const SHORT: ItemNo = ItemNo(2);

    const SCRIPT: &str = "
        local function told(list)
          local out = {}
          for _, i in ipairs(list) do
            out[#out + 1] = i.item .. 'x' .. i.count .. (i.uses and ' uses ' .. i.uses or '')
              .. (i.found == nil and '' or i.found and ' found' or ' unfound')
          end
          return table.concat(out, ', ')
        end
        sm.on('see', function(room) return told(sm.room.items(1, room)) end)
        sm.on('see_hidden', function(room) return told(sm.room.hidden_items(1, room)) end)
        sm.on('coins', function(room)
          local a, b = sm.room.coins(1, room), sm.room.hidden_coins(1, room)
          return a.gold .. ' ' .. a.copper .. ' / ' .. b.gold .. ' ' .. b.runic
        end)
        sm.on('drop', function(room, item, count, hidden, uses)
          return sm.room.drop(1, room, item, { count = count, hidden = hidden, uses = uses })
        end)
        sm.on('take', function(room, item, count, hidden)
          return sm.room.take(1, room, item, { count = count, hidden = hidden })
        end)
        sm.on('one', function(room, item) return sm.room.drop(1, room, item) end)";

    fn scripted() -> World {
        let mut w = world();
        for n in [LONG, SHORT] {
            let i = w.items.get_mut(&n).unwrap();
            (i.charges, i.gettable) = (-1, 1);
        }
        w.script_setup = Some(Arc::new(ScriptSetup {
            sources: vec![("floor.lua".into(), SCRIPT.into())],
            memory: 16 * 1024 * 1024,
            budgets: Default::default(),
            lock: IdLock::default(),
        }));
        lua::start(&mut w).expect("scripts start");
        w
    }

    /// What `event` says about a room, from a blow hook: looking is allowed there.
    fn see(w: &mut World, event: &str, room: u32) -> String {
        let v = lua::fire(w, event, Tier::Blow, |_, lua| room.into_lua_multi(lua));
        match &v[..] {
            [Value::String(s)] => s.to_str().unwrap().to_string(),
            v => panic!("{event}: {v:?}"),
        }
    }

    fn put(w: &mut World, item: ItemNo, count: i64, hidden: bool, uses: Option<i64>) -> i64 {
        let v = lua::fire(w, "drop", Tier::Action, |_, lua| {
            (ROOM, item.0, count, hidden, uses).into_lua_multi(lua)
        });
        v[0].as_integer().unwrap()
    }

    fn take(w: &mut World, item: ItemNo, count: i64, hidden: bool) -> i64 {
        let v = lua::fire(w, "take", Tier::Action, |_, lua| {
            (ROOM, item.0, count, hidden).into_lua_multi(lua)
        });
        v[0].as_integer().unwrap()
    }

    #[test]
    fn an_item_left_there_is_seen_and_picked_up() {
        let mut w = scripted();
        let id = druid(&mut w, "Ayla", 5);
        plr(&mut w, id).str = 50;
        assert_eq!(see(&mut w, "see", ROOM), "");
        assert_eq!(put(&mut w, LONG, 2, false, None), 2);
        assert_eq!(put(&mut w, SHORT, 1, false, None), 1);
        assert_eq!(see(&mut w, "see", ROOM), "1x2, 2x1", "copies share a slot");
        assert_eq!(see(&mut w, "see_hidden", ROOM), "");
        let said = run(&mut w, id, "get long dagger").join(" ");
        assert_eq!(see(&mut w, "see", ROOM), "1x1, 2x1", "{said}");
        run(&mut w, id, "drop long dagger");
        assert_eq!(
            see(&mut w, "see", ROOM),
            "1x2, 2x1",
            "a player's counts too"
        );
        // taking one leaves the other, and no more are taken than are there
        assert_eq!(take(&mut w, LONG, 1, false), 1);
        assert_eq!(see(&mut w, "see", ROOM), "1x1, 2x1");
        assert_eq!(take(&mut w, LONG, 5, false), 1);
        assert_eq!(see(&mut w, "see", ROOM), "2x1");
        assert_eq!(take(&mut w, LONG, 1, false), 0);
        lua::stop();
    }

    #[test]
    fn a_hidden_item_is_found_by_a_search_and_not_by_looking() {
        let mut w = scripted();
        let id = druid(&mut w, "Ayla", 5);
        assert_eq!(put(&mut w, LONG, 1, true, None), 1);
        assert_eq!(see(&mut w, "see", ROOM), "");
        for _ in 0..2 {
            assert_eq!(see(&mut w, "see_hidden", ROOM), "1x1 unfound");
        }
        assert_eq!(w.room_state[&KEY].searchers, 0);
        plr(&mut w, id).perception = 200;
        let said = run(&mut w, id, "search").join(" ");
        assert!(said.contains("long dagger"), "{said}");
        assert_eq!(see(&mut w, "see_hidden", ROOM), "1x1 found");
        // taken, and what's hidden there next isn't found already
        assert_eq!(take(&mut w, LONG, 1, true), 1);
        assert_eq!(put(&mut w, SHORT, 1, true, None), 1);
        assert_eq!(see(&mut w, "see_hidden", ROOM), "2x1 unfound");
        // one nobody has found, that nobody could pick up, comes away too
        w.items.get_mut(&SHORT).unwrap().gettable = 0;
        assert_eq!(take(&mut w, SHORT, 1, false), 0, "it isn't on the floor");
        assert_eq!(take(&mut w, SHORT, 1, true), 1);
        assert_eq!(see(&mut w, "see_hidden", ROOM), "");
        lua::stop();
    }

    #[test]
    fn uses_are_kept_and_a_full_floor_says_how_many_were_left() {
        let mut w = scripted();
        w.items.get_mut(&LONG).unwrap().charges = 9;
        assert_eq!(put(&mut w, LONG, 1, false, Some(4)), 1);
        assert_eq!(put(&mut w, LONG, 1, false, None), 1);
        // an item with none to count has none, whatever is asked
        assert_eq!(put(&mut w, SHORT, 1, false, Some(4)), 1);
        assert_eq!(see(&mut w, "see", ROOM), "1x1 uses 4, 1x1 uses 9, 2x1");
        // each with uses has a slot of its own
        let free = NROOMITEMS as i64 - 3;
        assert_eq!(put(&mut w, LONG, 100, false, None), free);
        assert_eq!(put(&mut w, LONG, 1, false, None), 0);
        assert_eq!(put(&mut w, LONG, 100, true, None), NHIDITEMS as i64);
        assert_eq!(take(&mut w, LONG, 100, false), free + 2);
        assert_eq!(see(&mut w, "see", ROOM), "2x1");
        lua::stop();
    }

    #[test]
    fn a_limited_item_needs_a_free_copy_and_gives_it_back() {
        let mut w = scripted();
        let i = w.items.get_mut(&LONG).unwrap();
        (i.limit, i.active) = (1, 0);
        assert_eq!(put(&mut w, LONG, 2, false, None), 1);
        assert_eq!(put(&mut w, LONG, 1, true, None), 0);
        assert_eq!(take(&mut w, LONG, 1, false), 1);
        assert_eq!(w.items[&LONG].active, 0);
        assert_eq!(put(&mut w, LONG, 1, true, None), 1);
        lua::stop();
    }

    #[test]
    fn coins_and_places_that_dont_exist() {
        let mut w = scripted();
        let st = w.room_state.get_mut(&KEY).unwrap();
        (st.coins.gold, st.coins.copper) = (5, 7);
        (st.hidcoins.gold, st.hidcoins.runic) = (3, 1);
        assert_eq!(see(&mut w, "coins", ROOM), "5 7 / 3 1");
        assert_eq!(see(&mut w, "coins", 999_999), "0 0 / 0 0");
        assert_eq!(see(&mut w, "see", 999_999), "");
        assert_eq!(see(&mut w, "see_hidden", 999_999), "");
        assert_eq!(put(&mut w, ItemNo(9999), 1, false, None), 0);
        assert_eq!(put(&mut w, ItemNo(0), 1, false, None), 0);
        assert_eq!(take(&mut w, ItemNo(0), 1, false), 0);
        for (room, n) in [(ROOM, 1), (999_999, 0)] {
            let v = lua::fire(&mut w, "one", Tier::Action, |_, lua| {
                (room, LONG.0).into_lua_multi(lua)
            });
            assert_eq!(v[0].as_integer(), Some(n));
        }
        // leaving things is more than a blow hook may do, and a count has to be sensible
        assert!(
            lua::fire(&mut w, "one", Tier::Blow, |_, lua| (ROOM, 1)
                .into_lua_multi(lua))
            .is_empty()
        );
        assert!(
            lua::fire(&mut w, "drop", Tier::Action, |_, lua| (ROOM, 1, 0)
                .into_lua_multi(lua))
            .is_empty()
        );
        lua::stop();
    }
}
