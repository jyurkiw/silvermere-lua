//! `sm.saved`: values a script keeps with a character, saved through the persistence worker.

use crate::common;

use std::sync::Arc;

use common::{enter, tiny_world};
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::{AccountRef, EngineOutput, PersistRequest, SessionId, World};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::MessageLevel;
use silvermere_types::ids::AccountId;

const ROOM: u32 = 1;

fn scripted(world: &mut World, source: &str) {
    world.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("saved.lua".into(), source.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(world).expect("scripts start");
}

fn player_with_account(world: &mut World, name: &str, account: i64) -> SessionId {
    let id = enter(world, name, ROOM, MessageLevel::High);
    world.session_mut(id).unwrap().account = Some(AccountRef {
        id: AccountId(account),
        username: name.to_ascii_uppercase(),
        sysop: false,
        gameop: false,
        sex: b'M',
    });
    id
}

fn fire(world: &mut World, event: &str, tier: Tier, id: SessionId) -> Vec<Value> {
    lua::fire(world, event, tier, |h, lua| {
        h.player(id)?.into_lua_multi(lua)
    })
}

fn saved_writes(world: &mut World) -> Vec<(i64, String, Option<String>)> {
    world
        .take_outbox()
        .into_iter()
        .filter_map(|o| match o {
            EngineOutput::Persist(PersistRequest::ScriptState {
                account,
                key,
                value,
            }) => Some((account.0, key, value)),
            _ => None,
        })
        .collect()
}

const SCRIPT: &str = r#"
sm.on('set', function(p)
  local s = sm.saved(p)
  s.tactic = 'Defensive'
  s.level_seen = 12
  s.ratio = 0.25
  s.hardy = true
end)
sm.on('get', function(p)
  local s = sm.saved(p)
  return { s.tactic, s.level_seen, s.ratio, s.hardy, s.missing == nil }
end)
sm.on('clear', function(p) sm.saved(p).tactic = nil end)
sm.on('same', function(p) sm.saved(p).tactic = 'Defensive' end)
sm.on('blow_write', function(p) sm.saved(p).tactic = 'Aggressive' end)
sm.on('func', function(p) sm.saved(p).bad = { print } end)
sm.on('pet', function(p)
  local s = sm.saved(p)
  s.pet = { name = 'Grey', hp = 30, knows = { 'attack', 'stay' } }
  s.id = 'a key named id'
end)
sm.on('read_pet', function(p)
  local s = sm.saved(p)
  local pet = s.pet
  pet.hp = 1   -- a copy: not saved
  local again = s.pet
  local after = s:update('pet', function(v) v.hp = v.hp - 5; return v end)
  return { again.hp, after.hp, s.pet.hp, #s.pet.knows, s.id, table.concat(s:keys(), ',') }
end)
sm.on('method_key', function(p) sm.saved(p).keys = 1 end)
"#;

#[test]
fn values_keep_their_type_and_are_saved() {
    let mut w = tiny_world(4);
    scripted(&mut w, SCRIPT);
    let id = player_with_account(&mut w, "Aldric", 7);
    fire(&mut w, "set", Tier::Action, id);
    let mut writes = saved_writes(&mut w);
    writes.sort();
    assert_eq!(
        writes,
        vec![
            (7, "hardy".into(), Some("b1".into())),
            (7, "level_seen".into(), Some("i12".into())),
            (7, "ratio".into(), Some("f0.25".into())),
            (7, "tactic".into(), Some("sDefensive".into())),
        ]
    );
    let out = fire(&mut w, "get", Tier::Action, id);
    let Value::Table(t) = &out[0] else {
        panic!("{out:?}")
    };
    assert_eq!(t.get::<String>(1).unwrap(), "Defensive");
    assert_eq!(t.get::<i64>(2).unwrap(), 12);
    assert!((t.get::<f64>(3).unwrap() - 0.25).abs() < 1e-12);
    assert!(t.get::<bool>(4).unwrap());
    assert!(t.get::<bool>(5).unwrap());
    lua::stop();
}

#[test]
fn an_unchanged_value_is_not_written_again_and_nil_deletes() {
    let mut w = tiny_world(4);
    scripted(&mut w, SCRIPT);
    let id = player_with_account(&mut w, "Aldric", 7);
    fire(&mut w, "set", Tier::Action, id);
    w.take_outbox();
    fire(&mut w, "same", Tier::Action, id);
    assert!(saved_writes(&mut w).is_empty());
    fire(&mut w, "clear", Tier::Action, id);
    assert_eq!(saved_writes(&mut w), vec![(7, "tactic".into(), None)]);
    assert!(!w.script_state[&AccountId(7)].contains_key("tactic"));
    lua::stop();
}

#[test]
fn values_load_from_the_snapshot_and_belong_to_the_account() {
    let mut w = tiny_world(4);
    w.script_state
        .entry(AccountId(7))
        .or_default()
        .insert("tactic".into(), "sAegis".into());
    scripted(&mut w, SCRIPT);
    let aldric = player_with_account(&mut w, "Aldric", 7);
    let brenna = player_with_account(&mut w, "Brenna", 8);
    let out = fire(&mut w, "get", Tier::Action, aldric);
    let Value::Table(t) = &out[0] else { panic!() };
    assert_eq!(t.get::<String>(1).unwrap(), "Aegis");
    let out = fire(&mut w, "get", Tier::Action, brenna);
    let Value::Table(t) = &out[0] else { panic!() };
    assert!(t.get::<Option<String>>(1).unwrap().is_none());
    lua::stop();
}

#[test]
fn tables_are_saved_and_reading_gives_a_copy() {
    let mut w = tiny_world(4);
    scripted(&mut w, SCRIPT);
    let id = player_with_account(&mut w, "Aldric", 7);
    fire(&mut w, "pet", Tier::Action, id);
    let mut writes = saved_writes(&mut w);
    writes.sort();
    assert_eq!(writes[0], (7, "id".into(), Some("sa key named id".into())));
    assert_eq!(writes[1].1, "pet");
    let text = writes[1].2.clone().unwrap();
    assert!(
        text.starts_with("j{") && text.contains("\"knows\":[\"attack\",\"stay\"]"),
        "{text}"
    );

    let out = fire(&mut w, "read_pet", Tier::Action, id);
    let Value::Table(t) = &out[0] else {
        panic!("{out:?}")
    };
    assert_eq!(
        t.get::<i64>(1).unwrap(),
        30,
        "changing a copy saved nothing"
    );
    assert_eq!(t.get::<i64>(2).unwrap(), 25, "update returns what it saved");
    assert_eq!(t.get::<i64>(3).unwrap(), 25, "and it reads back");
    assert_eq!(t.get::<i64>(4).unwrap(), 2);
    assert_eq!(t.get::<String>(5).unwrap(), "a key named id");
    assert_eq!(t.get::<String>(6).unwrap(), "id,pet");
    let writes = saved_writes(&mut w);
    assert_eq!(writes.len(), 1, "only update wrote: {writes:?}");
    lua::stop();
}

#[test]
fn a_blow_hook_cannot_write_and_functions_and_method_names_are_refused() {
    let mut w = tiny_world(4);
    scripted(&mut w, SCRIPT);
    let id = player_with_account(&mut w, "Aldric", 7);
    fire(&mut w, "blow_write", Tier::Blow, id);
    fire(&mut w, "func", Tier::Action, id);
    fire(&mut w, "method_key", Tier::Action, id);
    assert!(saved_writes(&mut w).is_empty());
    let h = lua::host().unwrap();
    let stats = h.stats.borrow();
    assert_eq!(
        stats.hooks[&("saved.lua".to_string(), "blow_write".to_string())].errors,
        1
    );
    assert_eq!(
        stats.hooks[&("saved.lua".to_string(), "func".to_string())].errors,
        1
    );
    assert_eq!(
        stats.hooks[&("saved.lua".to_string(), "method_key".to_string())].errors,
        1
    );
    drop(stats);
    lua::stop();
}
