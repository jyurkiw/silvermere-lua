//! Scripts on exits and doors (design/exit-scripts.md): `sm.exit.on`, and `on` beside an
//! exit's settings in a room's definition.
//!
//! The world is the casting world with a small house on a map of its own: a hall with a
//! hidden exit east to a cellar, a locked door north to a study and a key exit west to a
//! vault, each with its way back.

use std::sync::Arc;

use silvermere_engine::items::use_item::use_no_target;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::monsters::move_monster::{Refused, WalkOpts, walk_monster};
use silvermere_engine::movement::exits::live_exit;
use silvermere_engine::movement::move_user::{move_user, set_user_location};
use silvermere_engine::movement::timed_exits::revert_exit;
use silvermere_engine::{SessionId, World};
use silvermere_script::IdLock;
use silvermere_types::enums::{Direction, ItemType};
use silvermere_types::ids::{ItemNo, RoomKey};
use silvermere_types::records::Lock;

use crate::casting::{KOBOLD, druid, lines, plr, run, spawn, world};

const HOUSE: &str = "
    MAP = sm.id.map('house')
    LOG, SAY = '', {}
    -- logs the event and answers with SAY[event]
    local function hook(ctx, who)
      LOG = LOG .. table.concat({ ctx.event, ctx.dir, ctx.kind, ctx.how or '-',
        ctx.room.room .. '>' .. ctx.to.room, who and (who.name or '?') or 'nobody' }, ' ') .. '\\n'
      return SAY[ctx.event]
    end
    local every = {}
    for _, e in ipairs({ 'before_search', 'found', 'before_pass', 'after_pass', 'before_open',
                         'unlocked', 'opened', 'closed', 'locked', 'hidden' }) do
      every[e] = hook
    end
    sm.define.room{ id = 'hall', map = MAP, name = 'Hall', desc = 'A long hall.', exits = {
      east = { to = 'cellar', type = 'hidden', search = true, on = every },
      north = { to = 'study', type = 'door', lock = 'locked', open_steps = 1, on = every },
      west = { to = 'vault', type = 'key', key = KEY, lock = 'locked', open_steps = 1, on = every } } }
    sm.define.room{ id = 'cellar', map = MAP, name = 'Cellar', desc = 'A damp cellar.',
      exits = { west = { to = 'hall', type = 'hidden', search = true } } }
    sm.define.room{ id = 'study', map = MAP, name = 'Study', desc = 'A dusty study.',
      exits = { south = { to = 'hall', type = 'door', lock = 'locked', open_steps = 1 } } }
    sm.define.room{ id = 'vault', map = MAP, name = 'Vault', desc = 'A bare vault.',
      exits = { east = { to = 'hall', type = 'key', key = KEY, lock = 'locked', open_steps = 1 } } }
    -- the far sides, hooked from outside the definition
    for _, e in ipairs({ 'opened', 'unlocked', 'closed', 'locked' }) do
      sm.exit.on(e, { map = MAP, room = sm.id.room('study', MAP), dir = 's' }, hook)
      sm.exit.on(e, { map = MAP, room = sm.id.room('vault', MAP), dir = 'east' }, hook)
    end
";

struct House {
    w: World,
    hall: RoomKey,
    study: RoomKey,
    cellar: RoomKey,
    id: SessionId,
    key: ItemNo,
}

fn house(extra: &str) -> House {
    let mut w = world();
    // any item of the fixture will do for a key
    let key = *w.items.keys().next().unwrap();
    w.items.get_mut(&key).unwrap().item_type = ItemType::Key;
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![(
            "house.lua".into(),
            format!("local KEY = {}\n{HOUSE}\n{extra}", key.0),
        )],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::define_into_world(&mut w).expect("the house is defined");
    lua::start(&mut w).expect("the scripts start");
    let find = |w: &World, name: &str| *w.rooms.iter().find(|(_, r)| r.name == name).unwrap().0;
    let (hall, study, cellar) = (find(&w, "Hall"), find(&w, "Study"), find(&w, "Cellar"));
    let id = druid(&mut w, "Ayla", 5);
    set_user_location(&mut w, id, hall, false);
    lines(&mut w, id);
    House {
        w,
        hall,
        study,
        cellar,
        id,
        key,
    }
}

impl House {
    /// What the hooks logged, the events' ends run, since the last call: without the rooms.
    fn log(&mut self) -> Vec<String> {
        lua::rooms::run_queued(&mut self.w);
        let host = lua::host().unwrap();
        let log: String = host.global("LOG").unwrap();
        self.lua("LOG = ''");
        log.lines().map(str::to_owned).collect()
    }

    /// A command typed with no delay left from the last one; what the player reads. (The
    /// game hides some words from triggers with a letter and a backspace: they're dropped.)
    fn cmd(&mut self, text: &str) -> Vec<String> {
        plr(&mut self.w, self.id).delay = 0;
        run(&mut self.w, self.id, text)
            .into_iter()
            .map(|l| {
                l.chars().fold(String::new(), |mut out, c| {
                    match c {
                        '\u{8}' => drop(out.pop()),
                        c => out.push(c),
                    }
                    out
                })
            })
            .collect()
    }

    /// Runs a line of Lua.
    fn lua(&mut self, code: &str) {
        lua::host().unwrap().eval(code).unwrap();
    }

    fn lock(&self, room: RoomKey, dir: Direction) -> Lock {
        live_exit(&self.w, room, dir)
            .unwrap()
            .params()
            .lock()
            .unwrap()
            .0
    }
}

#[test]
fn a_search_is_answered_by_the_script_or_rolled() {
    let mut h = house("");
    // the script says there's nothing: the best searcher finds nothing, with the usual line
    plr(&mut h.w, h.id).perception = 200;
    h.lua("SAY.before_search = false");
    for _ in 0..50 {
        assert_eq!(
            h.cmd("search east"),
            ["You notice nothing different to the east."]
        );
    }
    let log = h.log();
    assert_eq!(log.len(), 50, "asked each time, never found");
    let (hall, cellar) = (h.hall.room.0, h.cellar.room.0);
    assert_eq!(
        log[0],
        format!("before_search east hidden - {hall}>{cellar} Ayla")
    );
    // it says it's found: the worst searcher finds it, with no roll
    plr(&mut h.w, h.id).perception = 0;
    h.lua("SAY.before_search = true");
    assert_eq!(h.cmd("search east"), ["You found an exit to the east!"]);
    let log = h.log();
    assert!(log[1].starts_with("found east hidden"), "{log:?}");
    // it hides again when its time is up, and that's heard too
    revert_exit(&mut h.w, h.hall, 2);
    let log = h.log();
    assert_eq!(
        log,
        [format!("hidden east hidden timer {hall}>{cellar} nobody")]
    );
    // no answer: the usual roll
    plr(&mut h.w, h.id).perception = 200;
    h.lua("SAY.before_search = nil");
    assert_eq!(h.cmd("search east"), ["You found an exit to the east!"]);
    lua::stop();
}

#[test]
fn a_player_is_kept_back_or_let_past() {
    let mut h = house("");
    // found, so it can be walked
    h.lua("SAY.before_search = true");
    h.cmd("search east");
    h.log();
    lines(&mut h.w, h.id);
    h.lua("SAY.before_pass = 'The thorns close.'");
    assert!(!move_user(&mut h.w, h.id, 2, 0));
    assert!(
        lines(&mut h.w, h.id)
            .iter()
            .any(|l| l == "The thorns close.")
    );
    h.lua("SAY.before_pass = false");
    assert!(!move_user(&mut h.w, h.id, 2, 0));
    let log = h.log();
    assert_eq!(log.len(), 2, "asked twice, never through: {log:?}");
    h.lua("SAY.before_pass = nil");
    assert!(move_user(&mut h.w, h.id, 2, 0));
    assert_eq!(h.w.session(h.id).unwrap().room_key(), Some(h.cellar));
    let log = h.log();
    assert!(log[1].starts_with("after_pass east hidden"), "{log:?}");
    lua::stop();
}

// `true` is for monsters: a player gets no further than the exit's own rules let them
#[test]
fn a_player_isnt_let_through_a_shut_door() {
    let mut h = house("SAY.before_pass = true");
    assert!(!move_user(&mut h.w, h.id, 0, 0), "locked");
    assert!(!move_user(&mut h.w, h.id, 2, 0), "not found yet");
    assert!(h.log().iter().all(|l| l.starts_with("before_pass")));
    lua::stop();
}

#[test]
fn a_monster_takes_a_hidden_exit_only_when_let() {
    let mut h = house("");
    let k = spawn(&mut h.w, KOBOLD, 1);
    // the helper spawns on map 1: put it in the hall
    silvermere_engine::monsters::active::take_monster_from_room(
        &mut h.w,
        RoomKey::new(1, crate::casting::ROOM),
        k,
    );
    {
        let m = h.w.active_monsters.peek_mut(k).unwrap();
        (m.map, m.room) = (h.hall.map, h.hall.room);
    }
    silvermere_engine::monsters::active::add_monster_to_room(&mut h.w, h.hall, k);
    let opts = WalkOpts {
        any_area: true,
        ..Default::default()
    };
    let walk = |h: &mut House, dir| walk_monster(&mut h.w, k, &[dir], opts);
    // nothing said: a hidden exit isn't for monsters
    assert_eq!(walk(&mut h, Direction::East), Err(Refused::Special));
    // refused
    h.lua("SAY.before_pass = false");
    assert_eq!(walk(&mut h, Direction::East), Err(Refused::Script));
    // let: but a locked door stays locked
    h.lua("SAY.before_pass = true");
    assert_eq!(walk(&mut h, Direction::North), Err(Refused::Locked));
    assert_eq!(walk(&mut h, Direction::West), Err(Refused::Locked));
    h.log();
    assert_eq!(walk(&mut h, Direction::East), Ok(Direction::East));
    let m = h.w.active_monsters.peek(k).unwrap();
    assert_eq!((m.map, m.room), (h.cellar.map, h.cellar.room));
    let log = h.log();
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log[1].starts_with("after_pass east hidden"), "{log:?}");
    // the way back has no script: still not for monsters
    assert_eq!(walk(&mut h, Direction::West), Err(Refused::Special));
    lua::stop();
}

/// The `event dir kind how` of each line.
fn short(log: &[String]) -> Vec<String> {
    log.iter()
        .map(|l| l.split(' ').take(4).collect::<Vec<_>>().join(" "))
        .collect()
}

#[test]
fn every_way_of_opening_a_door_says_how_on_both_sides() {
    let mut h = house("");
    let (hall, study) = (h.hall, h.study);
    // picked: unlocked, both sides
    plr(&mut h.w, h.id).picklocks = 200;
    h.cmd("picklock north");
    assert_eq!(h.lock(hall, Direction::North), Lock::Closed);
    assert_eq!(
        short(&h.log()),
        [
            "before_open north door pick",
            "unlocked north door pick",
            "unlocked south door pick"
        ]
    );
    h.cmd("open north");
    assert_eq!(h.lock(study, Direction::South), Lock::Open);
    assert_eq!(
        short(&h.log()),
        [
            "before_open north door open",
            "opened north door open",
            "opened south door open"
        ]
    );
    h.cmd("close north");
    h.cmd("lock north");
    assert_eq!(
        short(&h.log()),
        [
            "closed north door close",
            "closed south door close",
            "locked north door lock",
            "locked south door lock"
        ]
    );
    // bashed
    plr(&mut h.w, h.id).str = 200;
    h.cmd("bash north");
    assert_eq!(h.lock(hall, Direction::North), Lock::Open);
    assert_eq!(
        short(&h.log()),
        [
            "before_open north door bash",
            "opened north door bash",
            "opened south door bash"
        ]
    );
    // its time is up
    revert_exit(&mut h.w, hall, 0);
    assert_eq!(short(&h.log()), ["locked north door timer"]);
    // and a key exit's key, whose far side unlocks too
    let key = h.w.items[&h.key].clone();
    assert!(use_no_target(&mut h.w, h.id, &key, Some(Direction::West)));
    assert_eq!(
        short(&h.log()),
        [
            "before_open west key key",
            "unlocked west key key",
            "unlocked east key key"
        ]
    );
    lua::stop();
}

#[test]
fn a_script_keeps_a_door_shut() {
    let mut h = house("");
    let hall = h.hall;
    plr(&mut h.w, h.id).picklocks = 200;
    plr(&mut h.w, h.id).str = 200;
    let key = h.w.items[&h.key].clone();
    lines(&mut h.w, h.id);
    // `false`: the game's own line for a failed try
    h.lua("SAY.before_open = false");
    let mut said = h.cmd("picklock north");
    // (a bash that fails may hurt; a refused one never does)
    said.extend(h.cmd("bash north"));
    assert!(!use_no_target(&mut h.w, h.id, &key, Some(Direction::West)));
    said.extend(lines(&mut h.w, h.id));
    assert_eq!(said.len(), 3, "a line each: {said:?}");
    // a line of the script's own in its place
    h.lua("SAY.before_open = 'The thorns hold.'");
    let mut said = h.cmd("picklock north");
    // (a bash that fails may hurt; a refused one never does)
    said.extend(h.cmd("bash north"));
    assert!(!use_no_target(&mut h.w, h.id, &key, Some(Direction::West)));
    said.extend(lines(&mut h.w, h.id));
    assert_eq!(said, ["The thorns hold."; 3]);
    assert_eq!(h.lock(hall, Direction::North), Lock::Locked);
    assert_eq!(h.lock(hall, Direction::West), Lock::Locked);
    assert!(h.log().iter().all(|l| l.starts_with("before_open")));
    lua::stop();
}

#[test]
fn a_mistake_is_an_error_that_says_what_to_write() {
    let fails = |code: &str| {
        let mut w = world();
        w.script_setup = Some(Arc::new(ScriptSetup {
            sources: vec![("bad.lua".into(), code.into())],
            memory: 16 * 1024 * 1024,
            budgets: Default::default(),
            lock: IdLock::default(),
        }));
        let e = lua::define_into_world(&mut w)
            .and_then(|_| lua::start(&mut w))
            .unwrap_err();
        lua::stop();
        e
    };
    let room = "sm.define.room{ id = 'a', map = sm.id.map('m'), name = 'A', desc = 'A.', exits = { east = { to = 'a', on = ON } } }";
    let e = fails(&room.replace("ON", "{ before_serch = function() end }"));
    assert!(e.contains("`on` takes before_search, found"), "{e}");
    let e = fails(&room.replace("ON", "{ found = 5 }"));
    assert!(e.contains("on.found is a function"), "{e}");
    let e = fails("sm.exit.on('found', { map = 1, room = 1, dir = 'sideways' }, function() end)");
    assert!(e.contains("dir is a direction, not sideways"), "{e}");
    let e = fails("sm.exit.on('fund', { map = 1, room = 1, dir = 'n' }, function() end)");
    assert!(e.contains("the events are before_search"), "{e}");
}
