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

/// Scripts in more than one file: (path, source).
fn scripted_files(world: &mut World, files: &[(&str, &str)]) {
    world.script_setup = Some(Arc::new(ScriptSetup {
        sources: files
            .iter()
            .map(|(p, s)| (p.to_string(), s.to_string()))
            .collect(),
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(world).expect("scripts start");
}

const ARMSMAN: &str = r#"
sm.on('pack_set', function(p) sm.saved(p).tactic = 'Aggressive' end)
sm.on('pack_get', function(p) return sm.saved(p).tactic end)
sm.on('pack_keys', function(p)
  sm.saved(p).stance = 'low'
  return table.concat(sm.saved(p):keys(), ',')
end)
"#;

const LOOSE: &str = r#"
sm.on('loose_set', function(p) sm.saved(p).tactic = 'Loose' end)
sm.on('loose_get', function(p) return sm.saved(p).tactic end)
sm.on('peek', function(p) return sm.saved(p, 'armsman').tactic end)
sm.on('poke', function(p) sm.saved(p, 'armsman').tactic = 'Stolen' end)
sm.on('colon', function(p) sm.saved(p)['a:b'] = 1 end)
"#;

fn string_of(v: &[Value]) -> Option<String> {
    match v.first() {
        Some(Value::String(s)) => Some(s.to_str().unwrap().to_string()),
        _ => None,
    }
}

#[test]
fn a_packs_keys_are_its_own() {
    let mut w = tiny_world(4);
    scripted_files(
        &mut w,
        &[("packs/armsman/main.lua", ARMSMAN), ("loose.lua", LOOSE)],
    );
    let id = player_with_account(&mut w, "Aldric", 7);
    fire(&mut w, "pack_set", Tier::Action, id);
    fire(&mut w, "loose_set", Tier::Action, id);
    let mut writes = saved_writes(&mut w);
    writes.sort();
    assert_eq!(
        writes,
        vec![
            (7, "armsman:tactic".into(), Some("sAggressive".into())),
            (7, "tactic".into(), Some("sLoose".into())),
        ]
    );
    let pack = fire(&mut w, "pack_get", Tier::Action, id);
    assert_eq!(string_of(&pack).as_deref(), Some("Aggressive"));
    let loose = fire(&mut w, "loose_get", Tier::Action, id);
    assert_eq!(string_of(&loose).as_deref(), Some("Loose"));
    // keys() lists the pack's own, without its name
    let keys = fire(&mut w, "pack_keys", Tier::Action, id);
    assert_eq!(string_of(&keys).as_deref(), Some("stance,tactic"));
    lua::stop();
}

#[test]
fn a_pack_takes_over_a_bare_key_on_first_read() {
    let mut w = tiny_world(4);
    w.script_state
        .entry(AccountId(7))
        .or_default()
        .insert("tactic".into(), "sAegis".into());
    scripted_files(&mut w, &[("packs/armsman/main.lua", ARMSMAN)]);
    let id = player_with_account(&mut w, "Aldric", 7);
    let got = fire(&mut w, "pack_get", Tier::Action, id);
    assert_eq!(string_of(&got).as_deref(), Some("Aegis"));
    let mut writes = saved_writes(&mut w);
    writes.sort();
    assert_eq!(
        writes,
        vec![
            (7, "armsman:tactic".into(), Some("sAegis".into())),
            (7, "tactic".into(), None),
        ]
    );
    assert!(!w.script_state[&AccountId(7)].contains_key("tactic"));
    lua::stop();
}

#[test]
fn a_bare_key_a_loose_script_writes_stays_with_it() {
    let mut w = tiny_world(4);
    scripted_files(
        &mut w,
        &[("packs/armsman/main.lua", ARMSMAN), ("loose.lua", LOOSE)],
    );
    let id = player_with_account(&mut w, "Aldric", 7);
    fire(&mut w, "loose_set", Tier::Action, id);
    w.take_outbox();
    let got = fire(&mut w, "pack_get", Tier::Action, id);
    assert_eq!(string_of(&got), None, "not taken over");
    assert!(saved_writes(&mut w).is_empty());
    let loose = fire(&mut w, "loose_get", Tier::Action, id);
    assert_eq!(string_of(&loose).as_deref(), Some("Loose"));
    lua::stop();
}

#[test]
fn another_packs_values_are_read_only_and_keys_have_no_colon() {
    let mut w = tiny_world(4);
    scripted_files(
        &mut w,
        &[("packs/armsman/main.lua", ARMSMAN), ("loose.lua", LOOSE)],
    );
    let id = player_with_account(&mut w, "Aldric", 7);
    fire(&mut w, "pack_set", Tier::Action, id);
    w.take_outbox();
    let peek = fire(&mut w, "peek", Tier::Action, id);
    assert_eq!(string_of(&peek).as_deref(), Some("Aggressive"));
    fire(&mut w, "poke", Tier::Action, id);
    fire(&mut w, "colon", Tier::Action, id);
    assert!(saved_writes(&mut w).is_empty());
    let h = lua::host().unwrap();
    let stats = h.stats.borrow();
    for hook in ["poke", "colon"] {
        assert_eq!(
            stats.hooks[&("loose.lua".to_string(), hook.to_string())].errors,
            1,
            "{hook}"
        );
    }
    drop(stats);
    lua::stop();
}

const HARVEST: &str = r#"
sm.on('w_set', function(p)
  local w = sm.saved_world()
  w.day = 3
  w.top = { 'Gorin', 'Kai' }
end)
sm.on('w_get', function(p)
  local w = sm.saved_world()
  local top = w.top
  top[1] = 'nobody'   -- a copy
  local after = w:update('day', function(d) return d + 1 end)
  return { w.day, after, w.top[1], table.concat(w:keys(), ',') }
end)
sm.on('w_clear', function(p) sm.saved_world().day = nil end)
"#;

const OTHER: &str = r#"
sm.on('w_peek', function(p) return sm.saved_world('harvest').day end)
sm.on('w_poke', function(p) sm.saved_world('harvest').day = 99 end)
sm.on('w_mine', function(p)
  sm.saved_world().day = 1
  return table.concat(sm.saved_world():keys(), ',')
end)
"#;

fn world_writes(world: &mut World) -> Vec<(String, Option<String>)> {
    world
        .take_outbox()
        .into_iter()
        .filter_map(|o| match o {
            EngineOutput::Persist(PersistRequest::ScriptWorldState { key, value }) => {
                Some((key, value))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn world_values_are_shared_per_pack_and_saved() {
    let mut w = tiny_world(4);
    scripted_files(
        &mut w,
        &[("packs/harvest/main.lua", HARVEST), ("loose.lua", OTHER)],
    );
    let aldric = player_with_account(&mut w, "Aldric", 7);
    let brenna = player_with_account(&mut w, "Brenna", 8);
    fire(&mut w, "w_set", Tier::Action, aldric);
    let mut writes = world_writes(&mut w);
    writes.sort();
    assert_eq!(
        writes,
        vec![
            ("harvest:day".into(), Some("i3".into())),
            ("harvest:top".into(), Some("j[\"Gorin\",\"Kai\"]".into())),
        ]
    );
    // another player sees the same values
    let out = fire(&mut w, "w_get", Tier::Action, brenna);
    let Value::Table(t) = &out[0] else {
        panic!("{out:?}")
    };
    assert_eq!(t.get::<i64>(1).unwrap(), 4);
    assert_eq!(t.get::<i64>(2).unwrap(), 4);
    assert_eq!(
        t.get::<String>(3).unwrap(),
        "Gorin",
        "changing a copy saved nothing"
    );
    assert_eq!(t.get::<String>(4).unwrap(), "day,top");
    assert_eq!(
        world_writes(&mut w),
        vec![("harvest:day".into(), Some("i4".into()))]
    );

    // other scripts read it, can't write it, and have keys of their own
    let peek = fire(&mut w, "w_peek", Tier::Action, aldric);
    assert!(matches!(peek.first(), Some(Value::Integer(4))), "{peek:?}");
    fire(&mut w, "w_poke", Tier::Action, aldric);
    assert!(world_writes(&mut w).is_empty());
    let mine = fire(&mut w, "w_mine", Tier::Action, aldric);
    assert_eq!(string_of(&mine).as_deref(), Some("day"));
    assert_eq!(
        world_writes(&mut w),
        vec![("day".into(), Some("i1".into()))]
    );

    fire(&mut w, "w_clear", Tier::Action, aldric);
    assert_eq!(world_writes(&mut w), vec![("harvest:day".into(), None)]);
    let h = lua::host().unwrap();
    let errors = h.stats.borrow().hooks[&("loose.lua".to_string(), "w_poke".to_string())].errors;
    assert_eq!(errors, 1);
    lua::stop();
}

#[test]
fn world_values_load_from_the_snapshot_and_blow_hooks_cant_write_them() {
    let mut w = tiny_world(4);
    w.script_world_state
        .insert("harvest:day".into(), "i9".into());
    scripted_files(&mut w, &[("packs/harvest/main.lua", HARVEST)]);
    let id = player_with_account(&mut w, "Aldric", 7);
    fire(&mut w, "w_set", Tier::Blow, id);
    assert!(world_writes(&mut w).is_empty());
    assert_eq!(w.script_world_state["harvest:day"], "i9");
    lua::stop();
}

const BAGS: &str = r#"
local function try(fn)
  local ok, e = pcall(fn)
  if ok then return 'ok' end
  return tostring(e)
end
sm.on('l_big', function(p) return try(function() sm.saved(p).a = string.rep('x', 50) end) end)
sm.on('l_a', function(p) return try(function() sm.saved(p).a = string.rep('x', 30) end) end)
sm.on('l_b', function(p) return try(function() sm.saved(p).b = string.rep('x', 30) end) end)
sm.on('l_short', function(p) return try(function() sm.saved(p).a = 'short' end) end)
sm.on('l_wa', function(p) return try(function() sm.saved_world().a = string.rep('x', 30) end) end)
sm.on('l_wb', function(p) return try(function() sm.saved_world().b = string.rep('x', 30) end) end)
"#;

const LOOSE_BAG: &str = r#"
sm.on('l_loose', function(p)
  local ok, e = pcall(function() sm.saved(p).b = string.rep('x', 30) end)
  return ok and 'ok' or tostring(e)
end)
"#;

#[test]
fn the_store_limits_hold_per_value_and_per_pack() {
    let mut w = tiny_world(4);
    w.script_store_limits = silvermere_script::saved::Limits {
        value: 40,
        per_character: 60,
        per_world: 50,
    };
    scripted_files(
        &mut w,
        &[("packs/bags/main.lua", BAGS), ("loose.lua", LOOSE_BAG)],
    );
    let id = player_with_account(&mut w, "Aldric", 7);
    let said = |w: &mut World, event: &str| string_of(&fire(w, event, Tier::Action, id)).unwrap();

    let e = said(&mut w, "l_big");
    assert!(e.contains("51 bytes") && e.contains("value_kb"), "{e}");
    assert!(saved_writes(&mut w).is_empty());

    // `bags:a` and 31 bytes of value: 37 of the pack's 60
    assert_eq!(said(&mut w, "l_a"), "ok");
    let e = said(&mut w, "l_b");
    assert!(
        e.contains("pack `bags`'s values for this character would be 74 bytes")
            && e.contains("character_kb"),
        "{e}"
    );
    assert_eq!(saved_writes(&mut w).len(), 1, "only `a` was saved");
    // a loose script's keys are a total of their own
    assert_eq!(said(&mut w, "l_loose"), "ok");
    // a value saved under a higher limit can still shrink
    w.script_store_limits.per_character = 10;
    assert_eq!(said(&mut w, "l_short"), "ok");
    saved_writes(&mut w);

    assert_eq!(said(&mut w, "l_wa"), "ok");
    let e = said(&mut w, "l_wb");
    assert!(
        e.contains("for the world would be 74 bytes") && e.contains("world_kb"),
        "{e}"
    );
    assert_eq!(world_writes(&mut w).len(), 1);
    lua::stop();
}
