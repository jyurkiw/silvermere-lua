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
