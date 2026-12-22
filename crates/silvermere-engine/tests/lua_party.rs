//! `p:group()`: a player's group from Lua, as PARTY counts it.

use crate::common;

use std::sync::Arc;

use common::{enter, install_text, special_rooms, test_config, tiny_snapshot};
use silvermere_engine::commands::input::execute_input;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::{SessionId, World};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::MessageLevel;

const GROUP: &str = r#"
sm.on('group', function(p)
  local names = {}
  for i, m in ipairs(p:group()) do names[i] = m.name end
  return table.concat(names, ',')
end)
"#;

fn world() -> World {
    install_text();
    let mut w = World::load(test_config(), 8, tiny_snapshot(), 0).expect("world loads");
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("party.lua".into(), GROUP.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(&mut w).expect("scripts start");
    w
}

fn group_of(w: &mut World, id: SessionId) -> String {
    let out = lua::fire(w, "group", Tier::Blow, |h, lua| {
        h.player(id)?.into_lua_multi(lua)
    });
    match out.into_iter().next() {
        Some(Value::String(s)) => s.to_str().unwrap().to_owned(),
        other => panic!("{other:?}"),
    }
}

fn say(w: &mut World, id: SessionId, line: &str) {
    execute_input(w, id, line, false);
}

/// Alone, a player is their own group; in a party, everyone who follows the leader, leader
/// first, from any member; an invitation not taken up isn't membership.
#[test]
fn group_is_the_party_leader_first() {
    let mut w = world();
    let room = special_rooms()[0];
    let ann = enter(&mut w, "Ann", room, MessageLevel::High);
    let bob = enter(&mut w, "Bob", room, MessageLevel::High);
    let cat = enter(&mut w, "Cat", room, MessageLevel::High);
    let dan = enter(&mut w, "Dan", room, MessageLevel::High);
    assert_eq!(group_of(&mut w, ann), "Ann");
    say(&mut w, ann, "invite bob");
    say(&mut w, ann, "invite cat");
    say(&mut w, ann, "invite dan");
    // invited, but nobody follows yet
    assert_eq!(group_of(&mut w, ann), "Ann");
    assert_eq!(group_of(&mut w, bob), "Bob");
    say(&mut w, bob, "follow ann");
    say(&mut w, cat, "follow ann");
    for id in [ann, bob, cat] {
        assert_eq!(group_of(&mut w, id), "Ann,Bob,Cat");
    }
    // Dan was invited but never followed
    assert_eq!(group_of(&mut w, dan), "Dan");
    lua::stop();
}
