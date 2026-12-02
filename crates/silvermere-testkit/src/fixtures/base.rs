//! The base the fixtures build on: a tiny world, the test config and a player put into it.

use std::time::Instant;

use silvermere_engine::player_session::Caps;
use silvermere_engine::world::blank;
use silvermere_engine::{PlayerSession, SessionId, World, WorldSnapshot, clear_player};
use silvermere_types::config::GameConfig;
use silvermere_types::enums::{InGame, MessageLevel, SessionState, StatlineMode};
use silvermere_types::ids::{ClassNo, ItemNo, MapId, MonsterNo, RaceNo, RoomId, RoomKey};

/// The four special rooms of the default config, in order.
pub fn special_rooms() -> [u32; 4] {
    let g = GameConfig::default();
    [g.start_room, g.reinc_room, g.evil_reinc_room, g.jail_room]
}

/// The tiny world as a snapshot.
pub fn tiny_snapshot() -> WorldSnapshot {
    let mut s = WorldSnapshot::default();
    for (i, n) in special_rooms().into_iter().enumerate() {
        let mut r = blank::clear_room(RoomKey::new(1, n));
        r.name = format!("Room {}", i + 1);
        s.rooms.push(r);
    }
    s.items.push(blank::clear_item(ItemNo(1)));
    s.items.push(blank::clear_item(ItemNo(2)));
    s.monsters.push(blank::clear_known_monster(MonsterNo(1)));
    s.monsters.push(blank::clear_known_monster(MonsterNo(2)));
    s.classes.push(blank::clear_class(ClassNo(1)));
    s.races.push(blank::clear_race(RaceNo(1)));
    s
}

/// The module defaults for the periods: the stock `WCCMMUD.MSG` that
/// `GameConfig::default()` follows sets `SECOTH` to 160 (so saves every 120 s after
/// rounding); the tests pin the module's own 60.
pub fn test_config() -> GameConfig {
    GameConfig {
        sec_oth: 60,
        ..GameConfig::default()
    }
}

/// Puts a playing character named `name` into `room` (map 1) on a fresh session and
/// returns its id. The character is `clear_player()` plus the fields given.
pub fn enter(world: &mut World, name: &str, room: u32, msglevel: MessageLevel) -> SessionId {
    let id = world.ids.alloc().expect("a free session id");
    let mut s = PlayerSession::new(id, Caps::default(), Instant::now());
    let mut c = clear_player();
    c.firstname = name.to_string();
    c.userid = name.to_ascii_uppercase();
    c.map = MapId(1);
    c.room = RoomId(room);
    c.msglevel = msglevel;
    c.hp = 10;
    c.maxhp = 10;
    c.class = ClassNo(1);
    c.race = RaceNo(1);
    c.sex = b'M';
    c.statline = StatlineMode::On;
    s.character = Some(c);
    s.state = SessionState::Playing;
    s.ingame = InGame::Realm;
    world.sessions.insert(id, s);
    id
}
