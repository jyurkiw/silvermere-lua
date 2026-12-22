//! `sm.define.monster`: a monster kind a pack builds from scratch is in the running world,
//! spawns where a room or a script asks, and dies like a stock one, without the database
//! (which doesn't have it) being asked to keep its kill time.

use std::sync::Arc;

use silvermere_engine::combat::kill_monster::check_kill_monster;
use silvermere_engine::event_loop::EngineOutput;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::{PersistRequest, World};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::{Alignment, MonsterType};
use silvermere_types::ids::{ActiveMonsterId, MonsterNo, RoomKey};

use crate::casting::{ROOM, druid, lines, world};

const THIEF: MonsterNo = MonsterNo(9000);

const PACK: &str = "
    sm.define.monster{
      id = 'orc_thief', name = 'orc thief',
      desc = 'A wiry orc in a patched leather jerkin, its eyes always on your purse.',
      gender = 'he', alignment = 'chaotic evil',
      level = 4, exp = 30, maxhp = 38, energy = 900, ac = 12, dr = 2,
      attacks = { { pct = 100, accuracy = 200, min = 4, max = 4, energy = 300,
                    hitmsg = sm.id.message('stab') } },
      items = { { item = 1, pct = 100, uses = 2 } },
      cash = { silver = 20 },
    }
    sm.define.message{ id = 'stab',
      texts = { '%s stabs you for %d damage!', '%s stabs %s for %s damage!', '' } }
    sm.on('spawn_thief', function(map, room)
      local m = sm.room.spawn(map, room, { monster = sm.id.monster('orc_thief') })
      return m and m.id or false
    end)
";

fn scripted() -> World {
    let mut w = world();
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("packs/thieves/thieves.lua".into(), PACK.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the definitions apply");
    lua::start(&mut w).expect("the pack starts");
    w
}

#[test]
fn a_pack_monster_spawns_and_dies_like_a_stock_one() {
    let mut w = scripted();
    let k = w
        .monsters
        .get(&THIEF)
        .expect("the orc thief is a monster of the world");
    assert_eq!((k.name.as_str(), k.level, k.maxhp), ("orc thief", 4, 38));
    assert!(
        w.monqref.iter().any(|q| q.number == THIEF),
        "in the quick reference"
    );
    assert!(w.script_monsters.contains(&THIEF));

    let id = druid(&mut w, "Ayla", 5);
    w.rooms.get_mut(&RoomKey::new(1, ROOM)).unwrap().maxmonsters = 2;
    let got = lua::fire(&mut w, "spawn_thief", Tier::Action, |_, lua| {
        (1, ROOM).into_lua_multi(lua)
    });
    let Some(Value::Integer(n)) = got.into_iter().next() else {
        panic!("no orc thief spawned")
    };
    let mon = ActiveMonsterId(n as i32);
    let m = w
        .active_monsters
        .peek(mon)
        .expect("an active orc thief")
        .clone();
    assert_eq!(m.knownnum, THIEF);
    assert_eq!((m.name.as_str(), m.hp, m.maxhp), ("orc thief", 38, 38));
    assert_eq!((m.ac, m.dr, m.exp, m.maxenergy), (12, 2, 30, 900));
    assert_eq!(
        (m.alignment, m.montype),
        (Alignment::ChaoticEvil, MonsterType::Lair)
    );
    assert!(w.room_state[&RoomKey::new(1, ROOM)].monsters.contains(&mon));

    w.take_outbox();
    w.active_monsters
        .values_mut()
        .find(|m| m.number == mon)
        .unwrap()
        .hp = 0;
    assert!(check_kill_monster(&mut w, mon, Some(id)));
    assert!(w.active_monsters.peek(mon).is_none(), "the thief is gone");
    let wrote_state = w.take_outbox().into_iter().any(|o| {
        matches!(o, EngineOutput::Persist(PersistRequest::MonsterState { number, .. }) if number == THIEF)
    });
    assert!(
        !wrote_state,
        "a pack monster's kill isn't written to the database"
    );
    lua::stop();
}

#[test]
fn a_pack_monster_attacks_with_its_own_attack_and_words() {
    use silvermere_engine::combat::attack_monster_user;

    let mut w = scripted();
    let id = druid(&mut w, "Ayla", 5);
    w.rooms.get_mut(&RoomKey::new(1, ROOM)).unwrap().maxmonsters = 2;
    let got = lua::fire(&mut w, "spawn_thief", Tier::Action, |_, lua| {
        (1, ROOM).into_lua_multi(lua)
    });
    let Some(Value::Integer(n)) = got.into_iter().next() else {
        panic!("no orc thief spawned")
    };
    let mon = ActiveMonsterId(n as i32);
    lines(&mut w, id);
    // accuracy 200 hits nearly always; a few rounds make sure of one
    let mut seen = Vec::new();
    for _ in 0..10 {
        if let Some(m) = w.active_monsters.values_mut().find(|m| m.number == mon) {
            m.energy = m.maxenergy as u16;
        }
        attack_monster_user(&mut w, mon, id);
        seen.extend(lines(&mut w, id));
        if seen
            .iter()
            .any(|l| *l == "Orc thief stabs you for 4 damage!")
        {
            break;
        }
    }
    assert!(
        seen.iter()
            .any(|l| *l == "Orc thief stabs you for 4 damage!"),
        "{seen:?}"
    );
    lua::stop();
}

#[test]
fn a_pack_monster_carries_and_drops_what_it_was_given() {
    use silvermere_types::ids::ItemNo;

    let mut w = scripted();
    let id = druid(&mut w, "Ayla", 5);
    let key = RoomKey::new(1, ROOM);
    w.rooms.get_mut(&key).unwrap().maxmonsters = 2;
    let got = lua::fire(&mut w, "spawn_thief", Tier::Action, |_, lua| {
        (1, ROOM).into_lua_multi(lua)
    });
    let Some(Value::Integer(n)) = got.into_iter().next() else {
        panic!("no orc thief spawned")
    };
    let mon = ActiveMonsterId(n as i32);
    let m = w.active_monsters.peek(mon).unwrap().clone();
    assert_eq!(m.items[0], (ItemNo(1), 2), "the long dagger, at 100%");
    assert!(m.cash.silver <= 20 && m.cash.gold == 0, "{:?}", m.cash);
    let silver_before = w.room_state[&key].coins.silver;

    w.active_monsters
        .values_mut()
        .find(|m| m.number == mon)
        .unwrap()
        .hp = 0;
    assert!(check_kill_monster(&mut w, mon, Some(id)));
    let st = &w.room_state[&key];
    assert!(
        st.items.iter().any(|i| i.item == ItemNo(1)),
        "the dagger is on the floor"
    );
    assert_eq!(st.coins.silver, silver_before + m.cash.silver);
    lua::stop();
}

#[test]
fn a_pack_monster_arrives_and_dies_in_its_own_words_and_names() {
    let mut w = world();
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![(
            "packs/thieves/thieves.lua".into(),
            "sm.define.monster{ id = 'orc_thief', name = 'orc thief', level = 4, maxhp = 38,
               arrivemsg = sm.id.message('thief_arrives'), deathmsg = sm.id.message('thief_dies'),
               namelist = sm.id.text('thief_names') }
             sm.define.message{ id = 'thief_arrives', texts = { '%s slinks in from %s.', '', '' } }
             sm.define.message{ id = 'thief_dies', texts = { '', '', 'The thief crumples, purse and all.' } }
             sm.define.text{ id = 'thief_names', text = 'B:sly' }
             sm.on('spawn_thief', function(map, room)
               local m = sm.room.spawn(map, room, { monster = sm.id.monster('orc_thief') })
               return m and m.id or false
             end)"
                .into(),
        )],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the definitions apply");
    lua::start(&mut w).expect("the pack starts");
    let id = druid(&mut w, "Ayla", 5);
    w.rooms.get_mut(&RoomKey::new(1, ROOM)).unwrap().maxmonsters = 2;
    lines(&mut w, id);
    let got = lua::fire(&mut w, "spawn_thief", Tier::Action, |_, lua| {
        (1, ROOM).into_lua_multi(lua)
    });
    let Some(Value::Integer(n)) = got.into_iter().next() else {
        panic!("no orc thief spawned")
    };
    let mon = ActiveMonsterId(n as i32);
    assert_eq!(w.active_monsters.peek(mon).unwrap().name, "sly orc thief");
    let seen = lines(&mut w, id);
    assert!(
        seen.iter()
            .any(|l| l == "sly orc thief slinks in from nowhere."),
        "{seen:?}"
    );
    w.active_monsters
        .values_mut()
        .find(|m| m.number == mon)
        .unwrap()
        .hp = 0;
    assert!(check_kill_monster(&mut w, mon, Some(id)));
    let seen = lines(&mut w, id);
    assert!(
        seen.iter()
            .any(|l| l == "The thief crumples, purse and all."),
        "{seen:?}"
    );
    lua::stop();
}

/// The orc thief of phase 6, whole: a player fights it, it fights back with its own attack,
/// and it dies, dropping its loot and giving its experience (`exp` x `level`).
#[test]
fn a_player_kills_the_orc_thief_and_takes_its_experience_and_loot() {
    use silvermere_engine::combat::{Mode, attack_user_monster};
    use silvermere_rules::combat::Move;
    use silvermere_types::ids::ItemNo;

    let mut w = scripted();
    // a short dagger that cuts through the thief's armour
    let dagger = w.items.get_mut(&ItemNo(2)).unwrap();
    dagger.item_type = silvermere_types::enums::ItemType::Weapon;
    dagger.mindmg = 10;
    dagger.maxdmg = 12;
    dagger.speed = 1000;
    let id = druid(&mut w, "Ayla", 5);
    w.session_mut(id)
        .unwrap()
        .character
        .as_mut()
        .unwrap()
        .weapon = ItemNo(2);
    let key = RoomKey::new(1, ROOM);
    w.rooms.get_mut(&key).unwrap().maxmonsters = 2;
    let got = lua::fire(&mut w, "spawn_thief", Tier::Action, |_, lua| {
        (1, ROOM).into_lua_multi(lua)
    });
    let Some(Value::Integer(n)) = got.into_iter().next() else {
        panic!("no orc thief spawned")
    };
    let mon = ActiveMonsterId(n as i32);
    // a few hit points left, so the fight is short
    w.active_monsters
        .values_mut()
        .find(|m| m.number == mon)
        .unwrap()
        .hp = 3;
    let exp_before = w.session(id).unwrap().player().unwrap().exp;
    lines(&mut w, id);
    let mut seen = Vec::new();
    for _ in 0..40 {
        if w.active_monsters.peek(mon).is_none() {
            break;
        }
        w.session_mut(id)
            .unwrap()
            .character
            .as_mut()
            .unwrap()
            .energy = 1000;
        attack_user_monster(&mut w, id, mon, Move::Attack, Move::Attack, Mode::Auto);
        seen.extend(lines(&mut w, id));
    }
    assert!(
        w.active_monsters.peek(mon).is_none(),
        "the thief died: {seen:?}"
    );
    assert!(
        seen.iter().any(|l| l == "You gain 120 experience."),
        "{seen:?}"
    );
    assert_eq!(
        w.session(id).unwrap().player().unwrap().exp,
        exp_before + 120
    );
    assert!(
        w.room_state[&key].items.iter().any(|i| i.item == ItemNo(1)),
        "its dagger is on the floor"
    );
    lua::stop();
}

// issue #81: a hidden exit's search bonus reaches the world beside the room's record
#[test]
fn a_defined_hidden_exits_search_bonus_reaches_the_world() {
    let mut w = world();
    let pack = format!(
        "sm.define.room{{ change = {{ map = 1, room = {ROOM} }}, exits = {{
           up = {{ to = {{ map = 1, room = {ROOM} }}, type = 'hidden', search = true,
                   search_bonus = -40 }} }} }}"
    );
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("packs/attic/attic.lua".into(), pack)],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the definitions apply");
    assert_eq!(
        w.exit_search_bonus.into_iter().collect::<Vec<_>>(),
        [((RoomKey::new(1, ROOM), 8), -40)]
    );
}

const SHAMAN: &str = "
    sm.define.spell{ id = 'rot_bolt', like = 25, name = 'rot bolt', short = 'rotb',
      magic = 'Mon-0' }
    sm.define.monster{
      id = 'orc_shaman', name = 'orc shaman', level = 6, maxhp = 40, energy = 1000,
      spells = { { spell = sm.id.spell('rot_bolt'), pct = 100, level = 10 } },
    }
    sm.on('spawn_shaman', function(map, room)
      local m = sm.room.spawn(map, room, { monster = sm.id.monster('orc_shaman') })
      return m and m.id or false
    end)
";

/// A pack monster casts a pack spell of the Monster school at a player through the stock
/// monster casting; no player can hold or cast that spell.
#[test]
fn a_pack_monster_casts_a_monster_school_spell_no_player_can_have() {
    use silvermere_engine::items::equip::equip_apply_item_abilities;
    use silvermere_engine::monsters::cast::cast_random;
    use silvermere_engine::spells::spellbook::user_can_use_spell;
    use silvermere_types::enums::Magery;

    let mut w = world();
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("packs/orcs/orcs.lua".into(), SHAMAN.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the definitions apply");
    lua::start(&mut w).expect("the pack starts");
    let rot = w
        .spells
        .values()
        .find(|s| s.name == "rot bolt")
        .expect("the pack's spell")
        .clone();
    assert_eq!((rot.magery, rot.magelvl), (Magery::Monster, 0));

    let id = druid(&mut w, "Ayla", 5);
    w.rooms.get_mut(&RoomKey::new(1, ROOM)).unwrap().maxmonsters = 2;
    let got = lua::fire(&mut w, "spawn_shaman", Tier::Action, |_, lua| {
        (1, ROOM).into_lua_multi(lua)
    });
    let Some(Value::Integer(n)) = got.into_iter().next() else {
        panic!("no orc shaman spawned")
    };
    let mon = ActiveMonsterId(n as i32);
    // its one spell at 100%: each round's cast goes for the player (a cast can fail or be
    // resisted, so over a few rounds one lands)
    let hp_of = |w: &World| w.session(id).unwrap().player().unwrap().hp;
    let mut landed = false;
    for _ in 0..30 {
        let p = w.session_mut(id).unwrap().character.as_mut().unwrap();
        (p.hp, p.maxhp) = (500, 500);
        if let Some(m) = w.active_monsters.peek_mut(mon) {
            m.energy = 1000;
        }
        cast_random(&mut w, mon, id);
        if hp_of(&w) < 500 {
            landed = true;
            break;
        }
    }
    assert!(landed, "the shaman's rot bolt never landed");
    lines(&mut w, id);

    // a druid may not cast it, nor be given it by an item
    let plr = w.session(id).unwrap().player().unwrap().clone();
    assert!(user_can_use_spell(&w, &plr, &rot).is_err());
    let mut gift = silvermere_engine::world::blank::clear_item(silvermere_types::ids::ItemNo(1));
    gift.abilities[0] = (
        silvermere_rules::abilities::Ability::GiveSpell,
        rot.number.0,
    );
    equip_apply_item_abilities(&mut w, id, &gift);
    let book = &w.session(id).unwrap().player().unwrap().spellbook;
    assert!(
        !book.contains(&rot.number),
        "a Monster spell in a player's book"
    );
    lua::stop();
}

/// `m:cast`: a script makes a monster cast, through the stock monster casting and its
/// `monster_cast` hooks (`c.kind == 'script'`), at a player in its room, on itself, or not
/// at all; a monster target and a bad spell are errors.
#[test]
fn a_script_makes_a_monster_cast_at_a_player_a_monster_or_itself() {
    use crate::casting::{KOBOLD, spawn};
    use silvermere_types::ids::RoomId;

    let mut w = world();
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![(
            "cast.lua".into(),
            "KINDS = {}
             sm.on('monster_cast', function(m, p, spell, c) KINDS[#KINDS + 1] = c.kind end)
             sm.on('make_cast', function(mon, spell, pid, level)
               local ok, how = sm.monster(mon):cast(spell, pid and sm.player(pid) or nil, level)
               return tostring(ok) .. ' ' .. how
             end)
             sm.on('cast_at_monster', function(mon, other, spell)
               local ok, how = sm.monster(mon):cast(spell, sm.monster(other))
               return tostring(ok) .. ' ' .. how
             end)
             sm.on('bad_cast', function(mon)
               local m = sm.monster(mon)
               local _, at_item = pcall(m.cast, m, 25, {})
               local _, no_spell = pcall(m.cast, m, 4444)
               local _, too_high = pcall(m.cast, m, 26, nil, 200)
               return tostring(at_item) .. '|' .. tostring(no_spell) .. '|' .. tostring(too_high)
             end)"
                .into(),
        )],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(&mut w).expect("the scripts start");
    let id = druid(&mut w, "Ayla", 5);
    let kob = spawn(&mut w, KOBOLD, 1);
    let other = spawn(&mut w, KOBOLD, 2);
    let cast = |w: &mut World, spell: i64, at: Option<i64>, level: Option<i64>| -> String {
        let got = lua::fire(w, "make_cast", Tier::Action, |_, lua| {
            (i64::from(kob.0), spell, at, level).into_lua_multi(lua)
        });
        match got.into_iter().next() {
            Some(Value::String(s)) => s.to_string_lossy(),
            other => panic!("make_cast gave {other:?}"),
        }
    };

    // vine strike at the player: a spell-list cast never fails its roll, but can be
    // resisted, so over a few tries one lands and the player loses hit points
    let pid = Some(i64::from(id.0));
    let mut landed = false;
    for _ in 0..30 {
        let p = w.session_mut(id).unwrap().character.as_mut().unwrap();
        (p.hp, p.maxhp) = (500, 500);
        let said = cast(&mut w, 25, pid, None);
        assert!(said == "true applied" || said == "false resisted", "{said}");
        if said == "true applied" {
            landed = true;
            assert!(w.session(id).unwrap().player().unwrap().hp < 500);
            break;
        }
    }
    assert!(landed, "vine strike never landed");
    lines(&mut w, id);

    // starlight is the monster's own (its target kind decides; a player given is passed over)
    assert_eq!(cast(&mut w, 26, None, Some(3)), "true applied");
    // a single-target spell with nobody: nothing cast
    assert_eq!(cast(&mut w, 25, None, None), "false nothing");
    let kinds: Vec<String> = lua::host().unwrap().global("KINDS").unwrap();
    assert!(kinds.iter().all(|k| k == "script"), "{kinds:?}");
    assert!(!kinds.is_empty());

    // a player in another room is out of reach
    w.active_monsters.peek_mut(kob).unwrap().room = RoomId(ROOM + 1);
    assert_eq!(cast(&mut w, 25, pid, None), "false not here");
    w.active_monsters.peek_mut(kob).unwrap().room = RoomId(ROOM);

    let got = lua::fire(&mut w, "bad_cast", Tier::Action, |_, lua| {
        i64::from(kob.0).into_lua_multi(lua)
    });
    let Some(Value::String(s)) = got.into_iter().next() else {
        panic!("bad_cast gave nothing")
    };
    let s = s.to_string_lossy();
    assert!(s.contains("player, monster or nil"), "{s}");
    assert!(s.contains("m:cast: no spell 4444"), "{s}");
    assert!(s.contains("the level is 0 to 127, not 200"), "{s}");

    // at another monster: it lands or is resisted, the room hears which
    lines(&mut w, id);
    let at_monster = |w: &mut World, spell: i64| -> String {
        let got = lua::fire(w, "cast_at_monster", Tier::Action, |_, lua| {
            (i64::from(kob.0), i64::from(other.0), spell).into_lua_multi(lua)
        });
        match got.into_iter().next() {
            Some(Value::String(s)) => s.to_string_lossy(),
            other => panic!("cast_at_monster gave {other:?}"),
        }
    };
    let mut landed = false;
    for _ in 0..30 {
        let o = w.active_monsters.peek_mut(other).unwrap();
        (o.hp, o.maxhp) = (500, 500);
        let said = at_monster(&mut w, 25);
        let heard = lines(&mut w, id).join("\n");
        if said == "true applied" {
            landed = true;
            assert!(w.active_monsters.peek(other).unwrap().hp < 500);
            assert!(heard.contains("cast vine strike at"), "{heard}");
            break;
        }
        assert_eq!(said, "false resisted");
        assert!(heard.contains("resisted vine strike from"), "{heard}");
    }
    assert!(landed, "vine strike never landed on the other kobold");
    // itself, and a monster in another room
    let got = lua::fire(&mut w, "cast_at_monster", Tier::Action, |_, lua| {
        (i64::from(kob.0), i64::from(kob.0), 25).into_lua_multi(lua)
    });
    assert!(
        matches!(got.first(), Some(Value::String(s)) if s.to_string_lossy() == "false not here")
    );
    w.active_monsters.peek_mut(other).unwrap().room = RoomId(ROOM + 1);
    assert_eq!(at_monster(&mut w, 25), "false not here");
    w.active_monsters.peek_mut(other).unwrap().room = RoomId(ROOM);

    // a pet's kill is its owner's: the druid gets the experience
    assert!(silvermere_engine::monsters::owned::set_owner(
        &mut w,
        kob,
        Some(id)
    ));
    let exp = w.session(id).unwrap().player().unwrap().exp;
    let mut killed = false;
    for _ in 0..30 {
        w.active_monsters.peek_mut(other).unwrap().hp = 1;
        let said = at_monster(&mut w, 25);
        if said == "true killed" {
            killed = true;
            break;
        }
        assert_eq!(said, "false resisted");
    }
    assert!(killed, "vine strike never killed the other kobold");
    assert!(w.active_monsters.peek(other).is_none());
    assert!(lines(&mut w, id).join("\n").contains("just killed"));
    assert!(w.session(id).unwrap().player().unwrap().exp > exp);
    lua::stop();
}

const TOAD: &str = "
    sm.define.spell{ id = 'toad_venom', like = 25, name = 'toad venom', short = 'tven',
      magic = 'Mon-0', element = 'poison', duration = 7, minval = 0, maxval = 0,
      abilities = { { name = 'Poison', value = 0 } } }
    sm.define.monster{
      id = 'cane_toad', name = 'cane toad', level = 2, maxhp = 40, energy = 1000,
      attacks = { { pct = 100, min = 2, max = 4, energy = 1000,
                    hitspell = sm.id.spell('toad_venom') } },
    }
    VENOM = sm.id.spell('toad_venom')
    LET_IT, CURE, DEALT = false, false, 0
    KINDS, OUTCOMES = {}, {}
    sm.on('monster_cast', function(m, p, spell, c)
      KINDS[#KINDS + 1] = c.kind
      if spell == VENOM and c.kind == 'hit' and not LET_IT then return false end
    end)
    sm.on('monster_cast_done', function(m, p, spell, r)
      OUTCOMES[#OUTCOMES + 1] = r.outcome
    end)
    sm.on('round_tick', function()
      for _, p in ipairs(sm.players()) do
        if p:has_spell(VENOM) then
          local dealt = p:damage{ amount = 2, element = 'poison' }
          DEALT = DEALT + dealt
          if CURE then p:end_spell(VENOM) end
        end
      end
    end)
    sm.on('set_flag', function(k, v) _G[k] = v end)
    sm.on('poison_first', function(amount)
      local p = sm.players()[1]
      -- one answer: the resistance, and the damage dealt in the units
      return p:resist('poison') * 1000 + (p:damage{ amount = amount, element = 'poison' })
    end)
    sm.on('spawn_toad', function(map, room)
      local m = sm.room.spawn(map, room, { monster = sm.id.monster('cane_toad') })
      return m and m.id or false
    end)
";

/// A hit spell a pack's Lua decides on: `monster_cast` cancels it, or lets it land; the
/// lasting venom is ticked from `round_tick` with `p:damage` and ended with `p:end_spell`;
/// Poison Immunity (a kang's) keeps both the spell and the damage off.
#[test]
fn a_hit_spell_runs_through_the_monster_cast_hooks_and_scripted_poison() {
    use silvermere_engine::combat::monster_cast;
    use silvermere_rules::abilities::Ability;

    let mut w = world();
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("packs/toads/toads.lua".into(), TOAD.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the definitions apply");
    lua::start(&mut w).expect("the pack starts");
    let venom = *w
        .spells
        .keys()
        .find(|n| w.spells[n].name == "toad venom")
        .unwrap();
    let id = druid(&mut w, "Ayla", 5);
    w.rooms.get_mut(&RoomKey::new(1, ROOM)).unwrap().maxmonsters = 2;
    let got = lua::fire(&mut w, "spawn_toad", Tier::Action, |_, lua| {
        (1, ROOM).into_lua_multi(lua)
    });
    let Some(Value::Integer(n)) = got.into_iter().next() else {
        panic!("no toad spawned")
    };
    let mon = ActiveMonsterId(n as i32);
    let has = |w: &World| {
        w.session(id)
            .unwrap()
            .player()
            .unwrap()
            .spells
            .contains(&venom)
    };
    let flag = |w: &mut World, k: &'static str, v: bool| {
        lua::fire(w, "set_flag", Tier::Action, |_, lua| {
            (k, v).into_lua_multi(lua)
        });
    };
    // the hook says no: nothing is cast
    assert_eq!(monster_cast(&mut w, mon, None, id, i32::from(venom.0)), 0);
    assert!(!has(&w));
    let firsts = lua::host()
        .unwrap()
        .global::<silvermere_script::mlua::Table>("KINDS")
        .unwrap()
        .get::<String>(1)
        .unwrap();
    assert_eq!(firsts, "hit");
    let outcome = lua::host()
        .unwrap()
        .global::<silvermere_script::mlua::Table>("OUTCOMES")
        .unwrap()
        .get::<String>(1)
        .unwrap();
    assert_eq!(outcome, "nothing");

    // let through: over a few tries one lands (the cast roll and the resistance)
    flag(&mut w, "LET_IT", true);
    for _ in 0..40 {
        if let Some(m) = w.active_monsters.peek_mut(mon) {
            m.energy = 1000;
        }
        monster_cast(&mut w, mon, None, id, i32::from(venom.0));
        if has(&w) {
            break;
        }
    }
    assert!(has(&w), "the venom never landed");

    // each round the script's tick does its damage
    let hp_of = |w: &World| w.session(id).unwrap().player().unwrap().hp;
    let hp = hp_of(&w);
    lua::fire(&mut w, "round_tick", Tier::Action, |_, lua| {
        ().into_lua_multi(lua)
    });
    assert_eq!(hp_of(&w), hp - 2);

    // the script ends it early
    flag(&mut w, "CURE", true);
    lua::fire(&mut w, "round_tick", Tier::Action, |_, lua| {
        ().into_lua_multi(lua)
    });
    assert!(!has(&w), "p:end_spell left the venom on");
    assert_eq!(hp_of(&w), hp - 4);

    // a kang: racial Poison Immunity 100 keeps the spell off, and poison damage
    let race = w.session(id).unwrap().player().unwrap().race;
    w.races.get_mut(&race).unwrap().abilities[0] = (Ability::PoisonImmune, 100);
    for _ in 0..40 {
        if let Some(m) = w.active_monsters.peek_mut(mon) {
            m.energy = 1000;
        }
        monster_cast(&mut w, mon, None, id, i32::from(venom.0));
    }
    assert!(!has(&w), "a poison-immune player took the venom");
    let hp = hp_of(&w);
    let got = lua::fire(&mut w, "poison_first", Tier::Action, |_, lua| {
        5.into_lua_multi(lua)
    });
    assert_eq!(
        got,
        [Value::Integer(100_000)],
        "resistance 100, nothing dealt"
    );
    assert_eq!(hp_of(&w), hp, "poison damage got through immunity");
    lua::stop();
}

const HEXER: &str = "
    sm.define.spell{ id = 'shadow_bolt', like = 25, name = 'shadow bolt', short = 'shbo',
      magic = 'Mon-0' }
    sm.define.monster{
      id = 'goblin_hexer', name = 'goblin hexer', level = 6, maxhp = 500, energy = 1000,
      spells = { { spell = sm.id.spell('shadow_bolt'), pct = 100, level = 10 } },
    }
    -- the mute rule a pack gives monsters (the original lets a muted monster cast as
    -- before): its Spellcasting penalty, tripled, counts against its cast roll
    sm.on('monster_cast', function(m, p, spell, c)
      local _, muted = m:ability('Mute')
      if muted then
        c.chance_add = c.chance_add + 3 * m:ability('Spellcasting')
      end
    end)
    FAILED, CAST = 0, 0
    sm.on('monster_cast_done', function(m, p, spell, r)
      CAST = CAST + 1
      if r.outcome == 'failed' then FAILED = FAILED + 1 end
    end)
    sm.on('spawn_hexer', function(map, room)
      local m = sm.room.spawn(map, room, { monster = sm.id.monster('goblin_hexer') })
      return m and m.id or false
    end)
";

/// A mage mutes a pack monster that casts a pack Mon-0 spell: the monster's casts fail far
/// more often, by the mute spell's Spellcasting penalty through a pack's `monster_cast` rule.
#[test]
fn a_muted_pack_caster_fails_its_lua_spells() {
    use crate::fixtures::casting::{MAGE, spell};
    use silvermere_engine::monsters::cast::cast_random;
    use silvermere_engine::spells::cast::{CastOpts, CastTarget, Caster, cast};
    use silvermere_rules::abilities::Ability;
    use silvermere_types::enums::{Magery, SpellTarget, SpellType};
    use silvermere_types::ids::SpellNo;

    let mut w = world();
    // the stock mute: Mage, at one monster or player, Spellcasting -20 to -40 and Mute
    const MUTE: SpellNo = SpellNo(68);
    w.spells.insert(
        MUTE,
        spell(
            68,
            "mute",
            "mute",
            SpellType::from_code(3),
            SpellTarget::MonsterOrSingle,
            Magery::Mage,
            10,
            400,
            8,
            (-40, -20),
            (0, 0, 0, 0),
            -15,
            20,
            0,
            &[(Ability::Spellcasting, 0), (Ability::Mute, 0)],
        ),
    );
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("packs/hexers/hexers.lua".into(), HEXER.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the definitions apply");
    lua::start(&mut w).expect("the pack starts");

    let id = druid(&mut w, "Merlin", 15);
    {
        let c = w.session_mut(id).unwrap().character.as_mut().unwrap();
        c.class = MAGE;
        c.spellbook[3] = MUTE;
        (c.mana, c.maxmana) = (500, 500);
        c.spellcast = 300;
    }
    w.rooms.get_mut(&RoomKey::new(1, ROOM)).unwrap().maxmonsters = 2;
    let got = lua::fire(&mut w, "spawn_hexer", Tier::Action, |_, lua| {
        (1, ROOM).into_lua_multi(lua)
    });
    let Some(Value::Integer(n)) = got.into_iter().next() else {
        panic!("no goblin hexer spawned")
    };
    let mon = ActiveMonsterId(n as i32);

    // `casts` rounds of the hexer's spell at the player: its failure rate
    let failure_rate = |w: &mut World, casts: i64| -> f64 {
        let count = |k: &str| lua::host().unwrap().global::<i64>(k).unwrap();
        let (f0, c0) = (count("FAILED"), count("CAST"));
        for _ in 0..casts {
            let p = w.session_mut(id).unwrap().character.as_mut().unwrap();
            (p.hp, p.maxhp) = (500, 500);
            if let Some(m) = w.active_monsters.peek_mut(mon) {
                m.energy = 1000;
            }
            cast_random(w, mon, id);
        }
        let (f, c) = (count("FAILED") - f0, count("CAST") - c0);
        assert_eq!(c, casts, "every round cast its one spell");
        f as f64 / c as f64
    };

    let before = failure_rate(&mut w, 200);
    assert!(before < 0.05, "an unmuted hexer fails {before}");

    // the mage mutes it
    for _ in 0..20 {
        {
            let c = w.session_mut(id).unwrap().character.as_mut().unwrap();
            (c.mana, c.energy) = (500, 1000);
            // one cast a round: a new round each try
            c.settings |= silvermere_types::flags::PlayerSettings::CANCAST;
        }
        let r = cast(
            &mut w,
            Caster::Player(id),
            MUTE,
            CastTarget::Monster(mon),
            CastOpts::default(),
        );
        let _ = (r, lines(&mut w, id));
        if w.active_monsters
            .peek(mon)
            .is_some_and(|m| m.spells.iter().any(|s| s.spell == MUTE))
        {
            break;
        }
    }
    let m = w.active_monsters.peek(mon).unwrap().clone();
    assert!(
        m.spells.iter().any(|s| s.spell == MUTE),
        "the mute never took"
    );
    assert!(silvermere_engine::combat::monster_has(
        &w,
        &m,
        Ability::Mute
    ));
    let penalty = silvermere_engine::combat::monster_ability(&w, &m, Ability::Spellcasting);
    assert!(
        (-40..=-20).contains(&penalty),
        "mute's Spellcasting is {penalty}"
    );

    let after = failure_rate(&mut w, 200);
    assert!(
        after > 0.5,
        "a muted hexer still casts: {after} failed (before {before}, Spellcasting {penalty})"
    );
    lua::stop();
}
