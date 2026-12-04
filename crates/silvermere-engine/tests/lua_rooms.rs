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
