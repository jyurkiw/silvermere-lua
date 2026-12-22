//! `sm.store`: a pack's tables held in memory, read and changed by its scripts, every
//! change sent to the write behind.

use crate::common;

use std::sync::Arc;

use common::{enter, tiny_world};
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::pack_store::{Cell, ColType, Column, RowOp, Store, StoreDef};
use silvermere_engine::{AccountRef, EngineOutput, PersistRequest, SessionId, World};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::MessageLevel;
use silvermere_types::ids::AccountId;

const ROOM: u32 = 1;

fn col(name: &str, ty: ColType, not_null: bool, default: Option<Cell>) -> Column {
    Column {
        name: name.into(),
        ty,
        sql_type: String::new(),
        not_null,
        default,
        default_unusable: false,
    }
}

const INT: ColType = ColType::Int {
    min: i32::MIN as i64,
    max: i32::MAX as i64,
};
const BIG: ColType = ColType::Int {
    min: i64::MIN,
    max: i64::MAX,
};

fn stores(world: &mut World) {
    // quests: keyed by (pack_id, quest_key), the memory level
    world.pack_stores.insert(Store::new(StoreDef {
        pack: "tracker".into(),
        name: "quests".into(),
        schema: "tracker".into(),
        columns: vec![
            col("pack_id", INT, true, None),
            col(
                "quest_key",
                ColType::Text { max_chars: Some(8) },
                true,
                None,
            ),
            col("quest_name", ColType::Text { max_chars: None }, true, None),
            col("retired", ColType::Bool, true, Some(Cell::Bool(false))),
            col("general", ColType::Json, false, None),
        ],
        key: vec![0, 1],
        character: None,
        row_max: 64 * 1024,
        store_max: 1024 * 1024,
    }));
    // progress: a character's rows, keyed by quest within the character
    world.pack_stores.insert(Store::new(StoreDef {
        pack: "tracker".into(),
        name: "progress".into(),
        schema: "tracker".into(),
        columns: vec![
            col(
                "quest_key",
                ColType::Text { max_chars: Some(8) },
                true,
                None,
            ),
            col("character_id", BIG, true, None),
            col("complete", ColType::Bool, true, Some(Cell::Bool(false))),
            col("status_flags", BIG, true, Some(Cell::Int(0))),
        ],
        key: vec![0],
        character: Some(1),
        row_max: 64 * 1024,
        store_max: 1024 * 1024,
    }));
}

fn scripted(world: &mut World, files: &[(&str, &str)]) {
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

fn player(world: &mut World, name: &str, account: i64) -> SessionId {
    let id = enter(world, name, ROOM, MessageLevel::High);
    world.session_mut(id).unwrap().account = Some(AccountRef {
        id: AccountId(account),
        username: name.to_ascii_uppercase(),
        sysop: false,
        gameop: false,
        sex: b'M',
    });
    // what the login does with the gate's read: here, no rows yet
    world
        .pack_stores
        .load_character(AccountId(account), Vec::new());
    id
}

fn fire(world: &mut World, event: &str, tier: Tier, id: SessionId) -> Vec<Value> {
    lua::fire(world, event, tier, |h, lua| {
        h.player(id)?.into_lua_multi(lua)
    })
}

fn changes(world: &mut World) -> Vec<(String, Option<i64>, RowOp)> {
    world
        .take_outbox()
        .into_iter()
        .filter_map(|o| match o {
            EngineOutput::Persist(PersistRequest::PackRow { store, account, op }) => {
                Some((store.name.clone(), account.map(|a| a.0), op))
            }
            _ => None,
        })
        .collect()
}

fn text(v: &[Value]) -> String {
    match v.first() {
        Some(Value::String(s)) => s.to_string_lossy(),
        other => panic!("{other:?}"),
    }
}

const TRACKER: &str = r#"
local quests, progress = sm.store('quests'), sm.store('progress')
sm.on('put', function(p)
  quests:put({ pack_id = 1, quest_key = 'orchole1', quest_name = 'The orc hole',
               general = { kills = 10, monster = 'orc' } })
  quests:put({ pack_id = 1, quest_key = 'athame', quest_name = 'A silver athame' })
  progress:put(p, { quest_key = 'orchole1', status_flags = 5 })
end)
sm.on('read', function(p)
  local q = quests:get(1, 'orchole1')
  q.quest_name = 'changed'          -- a copy: nothing is saved
  local again = quests:get(1, 'orchole1')
  local keys = {}
  for k, row in quests:rows() do keys[#keys + 1] = k[2] .. '=' .. row.quest_name end
  local mine = progress:get(p, 'orchole1')
  return again.quest_name .. '|' .. again.general.kills .. '|' .. tostring(again.retired)
    .. '|' .. table.concat(keys, ',') .. '|' .. mine.status_flags .. '|' .. tostring(mine.complete)
    .. '|' .. tostring(mine.character_id) .. '|' .. tostring(quests:get(9, 'nope'))
end)
sm.on('theirs', function(p)
  local n = 0
  for k, row in progress:rows(p) do n = n + 1 end
  return tostring(progress:get(p, 'orchole1')) .. '|' .. n
end)
sm.on('delete', function(p)
  return tostring(quests:delete(1, 'athame')) .. '|' .. tostring(quests:delete(1, 'athame'))
end)
sm.on('bad', function(p)
  local out = {}
  for _, f in ipairs({
    function() quests:put({ pack_id = 1, quest_key = 'waytoolong', quest_name = 'x' }) end,
    function() quests:put({ pack_id = 1, quest_key = 'a' }) end,
    function() quests:put({ pack_id = 1, quest_key = 'a', quest_name = 'x', colour = 'red' }) end,
    function() quests:get(1) end,
    function() progress:get('orchole1') end,
    function() progress:put(p, { quest_key = 'a', character_id = 9 }) end,
    function() sm.store('nothere'):get(1) end,
  }) do
    local ok, e = pcall(f)
    out[#out + 1] = ok and 'ok' or tostring(e):match('[^\n]*')
  end
  return table.concat(out, '\n')
end)
sm.on('blow_put', function(p) quests:put({ pack_id = 2, quest_key = 'b', quest_name = 'x' }) end)
"#;

#[test]
fn a_pack_reads_and_changes_its_stores_and_every_change_is_written_behind() {
    let mut w = tiny_world(4);
    stores(&mut w);
    scripted(&mut w, &[("packs/tracker/tracker.lua", TRACKER)]);
    let a = player(&mut w, "Aldric", 7);
    let b = player(&mut w, "Bryn", 8);
    w.take_outbox();
    fire(&mut w, "put", Tier::Action, a);
    let got = changes(&mut w);
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[0].0, "quests");
    assert_eq!(got[0].1, None);
    let RowOp::Upsert(row) = &got[0].2 else {
        panic!("{got:?}")
    };
    assert_eq!(row[1], Cell::Text("orchole1".into()));
    assert_eq!(
        row[3],
        Cell::Bool(false),
        "a left-out column takes its default"
    );
    assert_eq!(
        row[4],
        Cell::Json(serde_json::json!({"kills": 10, "monster": "orc"}))
    );
    // the character-level row carries the account, and leaves the character to the server
    assert_eq!(got[2].0, "progress");
    assert_eq!(got[2].1, Some(7));
    assert_eq!(
        got[2].2,
        RowOp::Upsert(vec![
            Cell::Text("orchole1".into()),
            Cell::Null,
            Cell::Bool(false),
            Cell::Int(5)
        ])
    );
    assert_eq!(
        text(&fire(&mut w, "read", Tier::Action, a)),
        "The orc hole|10|false|athame=A silver athame,orchole1=The orc hole|5|false|nil|nil"
    );
    assert!(changes(&mut w).is_empty(), "reading writes nothing");
    // another character sees none of the first one's rows
    assert_eq!(text(&fire(&mut w, "theirs", Tier::Action, b)), "nil|0");
    assert_eq!(text(&fire(&mut w, "delete", Tier::Action, a)), "true|false");
    assert_eq!(
        changes(&mut w),
        vec![(
            "quests".into(),
            None,
            RowOp::Delete(vec![Cell::Int(1), Cell::Text("athame".into())])
        )]
    );
    lua::stop();
}

#[test]
fn what_a_store_refuses_is_named_and_changes_nothing() {
    let mut w = tiny_world(4);
    stores(&mut w);
    scripted(&mut w, &[("packs/tracker/tracker.lua", TRACKER)]);
    let a = player(&mut w, "Aldric", 7);
    w.take_outbox();
    let out = text(&fire(&mut w, "bad", Tier::Action, a));
    let lines: Vec<&str> = out.lines().collect();
    assert!(
        lines[0].contains("`quest_key`: \"waytoolong\" is 10 characters, and the most is 8"),
        "{out}"
    );
    assert!(
        lines[1].contains("`quest_name`: has no value, and it's NOT NULL"),
        "{out}"
    );
    assert!(lines[2].contains("there's no column `colour`"), "{out}");
    assert!(
        lines[3].contains("the key is 2 values (pack_id, quest_key), and 1 was given"),
        "{out}"
    );
    assert!(
        lines[4].contains("it's kept by character, so a player comes first"),
        "{out}"
    );
    assert!(
        lines[5].contains("the character column, which silvermere fills in"),
        "{out}"
    );
    assert!(
        lines[6].contains("pack `tracker` has no store `nothere`"),
        "{out}"
    );
    assert!(changes(&mut w).is_empty());
    // a put is a database write: not in a hook that runs on every blow
    fire(&mut w, "blow_put", Tier::Blow, a);
    assert!(changes(&mut w).is_empty());
    lua::stop();
}

#[test]
fn a_store_is_its_own_packs_alone() {
    let mut w = tiny_world(4);
    stores(&mut w);
    scripted(
        &mut w,
        &[
            ("packs/tracker/tracker.lua", TRACKER),
            (
                "packs/other/other.lua",
                "sm.on('peek', function(p) local ok, e = pcall(function() return sm.store('quests'):get(1, 'a') end) return tostring(e) end)",
            ),
            (
                "loose.lua",
                "sm.on('loose', function(p) local ok, e = pcall(function() return sm.store('quests'):get(1, 'a') end) return tostring(e) end)",
            ),
        ],
    );
    let a = player(&mut w, "Aldric", 7);
    assert!(
        text(&fire(&mut w, "peek", Tier::Action, a)).contains("pack `other` has no store `quests`")
    );
    assert!(text(&fire(&mut w, "loose", Tier::Action, a)).contains("stores belong to packs"));
    lua::stop();
}

fn progress_row(quest: &str, flags: i64) -> Vec<Cell> {
    vec![
        Cell::Text(quest.into()),
        Cell::Int(42),
        Cell::Bool(false),
        Cell::Int(flags),
    ]
}

const READS: &str = r#"
local progress = sm.store('progress')
sm.on('mine', function(p)
  local out = {}
  for k, row in progress:rows(p) do out[#out + 1] = k .. '=' .. row.status_flags end
  return table.concat(out, ',')
end)
sm.on('try', function(p)
  local ok, e = pcall(function() return progress:get(p, 'a') end)
  return ok and 'ok' or tostring(e):match('[^\n]*')
end)
"#;

#[test]
fn a_characters_rows_come_with_its_first_login_and_memory_wins_after() {
    use silvermere_engine::pack_store::CharacterRows;
    let mut w = tiny_world(4);
    stores(&mut w);
    scripted(&mut w, &[("packs/tracker/tracker.lua", READS)]);
    let id = enter(&mut w, "Aldric", ROOM, MessageLevel::High);
    w.session_mut(id).unwrap().account = Some(AccountRef {
        id: AccountId(7),
        username: "ALDRIC".into(),
        sysop: false,
        gameop: false,
        sex: b'M',
    });
    // before the login's read, a character store refuses rather than look empty
    assert!(
        text(&fire(&mut w, "try", Tier::Action, id))
            .contains("this character's rows aren't loaded")
    );
    let read = |rows: Vec<Vec<Cell>>| {
        vec![CharacterRows {
            pack: "tracker".into(),
            store: "progress".into(),
            rows,
        }]
    };
    w.pack_stores.load_character(
        AccountId(7),
        read(vec![progress_row("a", 1), progress_row("b", 2)]),
    );
    assert_eq!(text(&fire(&mut w, "mine", Tier::Action, id)), "a=1,b=2");
    // a later login's read may predate a change still being written: memory wins
    w.pack_stores
        .get_mut("tracker", "progress")
        .unwrap()
        .delete(
            Some(AccountId(7)),
            &[silvermere_engine::pack_store::KeyCell::Text("a".into())],
        );
    w.pack_stores.load_character(
        AccountId(7),
        read(vec![progress_row("a", 1), progress_row("b", 9)]),
    );
    assert_eq!(text(&fire(&mut w, "mine", Tier::Action, id)), "b=2");
    // the character is deleted: its rows go, and a read made before can't bring them back
    silvermere_engine::player::queue_character_delete(&mut w, AccountId(7));
    assert_eq!(text(&fire(&mut w, "mine", Tier::Action, id)), "");
    w.pack_stores
        .load_character(AccountId(7), read(vec![progress_row("b", 2)]));
    assert_eq!(text(&fire(&mut w, "mine", Tier::Action, id)), "");
    lua::stop();
}

#[test]
fn a_character_stores_limit_is_each_characters_own() {
    let mut w = tiny_world(4);
    stores(&mut w);
    let s = w.pack_stores.get_mut("tracker", "progress").unwrap();
    let def = (*s.def).clone();
    let mut small = def.clone();
    small.store_max = 40;
    let mut s = Store::new(small);
    for account in [7, 8] {
        // 1 + 8 + 1 + 8 bytes a row: two fit in 40, a third doesn't, for each character
        s.put(Some(AccountId(account)), progress_row("a", 1))
            .unwrap();
        s.put(Some(AccountId(account)), progress_row("b", 1))
            .unwrap();
        let e = s
            .put(Some(AccountId(account)), progress_row("c", 1))
            .unwrap_err();
        assert!(e.contains("the character's rows would take"), "{e}");
    }
    assert_eq!(s.bytes(Some(AccountId(7))), 36);
}

// `at_start`: the rows the server read at its start, for definitions built from them. The
// same list while the definitions are made, when the scripts load to run and in play,
// whatever the pack has put since.
#[test]
fn a_pack_builds_its_definitions_from_the_rows_at_the_start() {
    let mut w = crate::casting::world();
    stores(&mut w);
    let row = |key: &str, name: &str, general: Cell| {
        vec![
            Cell::Int(1),
            Cell::Text(key.into()),
            Cell::Text(name.into()),
            Cell::Bool(false),
            general,
        ]
    };
    let s = w.pack_stores.get_mut("tracker", "quests").unwrap();
    s.load(None, row("b", "Second Cave", Cell::Null));
    s.load(
        None,
        row(
            "a",
            "First Cave",
            Cell::Json(serde_json::json!({ "lit": true })),
        ),
    );
    let script = "
        ROWS = sm.store('quests'):at_start()
        for _, r in ipairs(ROWS) do
          sm.define.room{ id = 'cave_' .. r.quest_key, map = sm.id.map('caves'),
            name = r.quest_name, desc = 'A cave.' }
        end
        assert(#sm.store('progress'):at_start() == 0, 'kept by character')
        sm.on('later', function(p)
          sm.store('quests'):put{ pack_id = 1, quest_key = 'c', quest_name = 'Third Cave' }
          local now = 0
          for _ in sm.store('quests'):rows() do now = now + 1 end
          local r = sm.store('quests'):at_start()
          return table.concat({ now, #r, r[1].quest_name, tostring(r[1].general.lit),
            tostring(r[2].general), tostring(r[2].retired) }, ' ')
        end)";
    // another pack sees none of it
    let other = "assert(#sm.store('quests'):at_start() == 0)";
    let mut sources = w.pack_stores.at_start_sources();
    sources.push(("packs/tracker/t.lua".into(), script.into()));
    sources.push(("packs/other/o.lua".into(), other.into()));
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources,
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the definitions apply");
    let names: Vec<_> = w
        .rooms
        .values()
        .filter(|r| r.name.ends_with("Cave"))
        .map(|r| r.name.clone())
        .collect();
    assert_eq!(names, ["First Cave", "Second Cave"], "in key order");
    lua::start(&mut w).expect("the scripts start");
    let id = player(&mut w, "Kasimir", 7);
    let v = fire(&mut w, "later", Tier::Action, id);
    assert_eq!(text(&v), "3 2 First Cave true nil false");
    lua::stop();
}

// With no rows given (`scripts check`), the list is empty rather than an error.
#[test]
fn with_no_database_the_rows_at_the_start_are_none() {
    let mut w = crate::casting::world();
    scripted(
        &mut w,
        &[(
            "packs/tracker/t.lua",
            "assert(#sm.store('quests'):at_start() == 0)",
        )],
    );
    lua::stop();
}
