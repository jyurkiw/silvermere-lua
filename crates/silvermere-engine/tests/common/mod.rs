//! Shared by the integration tests: a hand-driven clock, a tiny world and sessions in it.
//!
//! The world is four rooms on map 1 (the four special rooms of the default config), two
//! items, two known monsters, one class and one race, built from the engine's zeroed
//! records. T-014's testkit (once it can depend on this crate's fixtures) or a follow-up
//! replaces this with the shared fixture world.
#![allow(dead_code)]

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use crate::fixtures::base::{enter, special_rooms, test_config, tiny_snapshot};
use silvermere_engine::scheduler::Clock;
use silvermere_engine::world::blank;
use silvermere_engine::{Engine, EngineInput, EngineOutput, SeededRng, World, WorldSnapshot};
use silvermere_types::ids::RoomKey;

/// A clock that only moves when told to; clones share one timeline.
#[derive(Debug, Clone)]
pub struct TestClock {
    base: Instant,
    offset: Arc<Mutex<Duration>>,
}

impl Default for TestClock {
    fn default() -> Self {
        Self::new()
    }
}

impl TestClock {
    pub fn new() -> Self {
        Self {
            base: Instant::now(),
            offset: Arc::new(Mutex::new(Duration::ZERO)),
        }
    }

    pub fn advance(&self, by: Duration) {
        *self.offset.lock().unwrap() += by;
    }

    /// Advances `n` fast ticks and injects one `Tick` input per tick.
    pub fn advance_ticks(&self, n: u32, engine: &mut Engine<TestClock, SeededRng>) {
        for _ in 0..n {
            self.advance(Duration::from_secs(1));
            engine.handle(EngineInput::Tick);
        }
    }
}

impl Clock for TestClock {
    fn now(&self) -> Instant {
        self.base + *self.offset.lock().unwrap()
    }

    fn today(&self) -> jiff::civil::Date {
        self.wall().to_zoned(jiff::tz::TimeZone::UTC).date()
    }

    fn wall(&self) -> jiff::Timestamp {
        jiff::Timestamp::UNIX_EPOCH
            .checked_add(*self.offset.lock().unwrap())
            .expect("in range")
    }
}

/// Fills map 1's missing room numbers up to `upto` with blank rooms, so the start-up room
/// pass reaches rooms numbered that high. A map is walked through its highest present room
/// and only then ends at 50 missing room numbers; the stock maps have no gaps.
pub fn dense_map1(s: &mut WorldSnapshot, upto: u32) {
    let have: std::collections::BTreeSet<RoomKey> = s.rooms.iter().map(|r| r.key).collect();
    for n in 1..=upto {
        let k = RoomKey::new(1, n);
        if !have.contains(&k) {
            s.rooms.push(blank::clear_room(k));
        }
    }
}

/// The game's long text (help, the creation forms, the long screens) from the stock
/// package, installed for this process as `serve` installs it (T-138). Returns it, for tests
/// that compare against it.
pub fn install_text() -> &'static silvermere_text::package::PackageText {
    silvermere_text::package::load_and_install(&crate::stock::assets_dir())
        .unwrap_or_else(|e| panic!("the stock package's text: {e}"))
}

/// `text` with the package's long text replaced by `[package text]`: snapshots keep their
/// layout and the rest of the output, and hold none of the game's long text (T-138; its bytes
/// are pinned by silvermere-text's package_text tests).
pub fn redact(text: &str) -> String {
    install_text().redact(text)
}

/// The bytes the player receives for the moved catalogue entry `key` (the package's text).
pub fn moved_bytes(key: &str) -> Vec<u8> {
    install_text();
    let msg = silvermere_text::Msg::examples()
        .into_iter()
        .find(|m| m.key() == key)
        .unwrap_or_else(|| panic!("no Msg {key}"));
    silvermere_text::render(&msg, silvermere_text::Palette::default()).bytes
}

/// The non-blank lines of the moved catalogue entry `key` as the player sees them: ANSI
/// removed, trailing blanks trimmed.
pub fn moved_lines(key: &str) -> Vec<String> {
    let bytes = silvermere_text::strip_ansi(&moved_bytes(key));
    silvermere_text::cp437::decode(&bytes)
        .split("\r\n")
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.trim().is_empty())
        .collect()
}

/// Whether `out` holds every non-blank line of the moved entry `key`, in order.
pub fn holds_moved(out: &str, key: &str) -> bool {
    let mut rest = out;
    for line in moved_lines(key) {
        match rest.find(line.as_str()) {
            Some(i) => rest = &rest[i + line.len()..],
            None => return false,
        }
    }
    true
}

/// The tiny world, loaded, with room for `max_sessions` sessions; the stock text installed.
pub fn tiny_world(max_sessions: u16) -> World {
    install_text();
    World::load(test_config(), max_sessions, tiny_snapshot(), 0).expect("tiny world loads")
}

/// An engine over the tiny world, with its clock and the output receiver.
pub fn engine(
    max_sessions: u16,
) -> (
    Engine<TestClock, SeededRng>,
    TestClock,
    Receiver<EngineOutput>,
) {
    let (tx, rx) = channel();
    let clock = TestClock::new();
    let engine = Engine::new(
        tiny_world(max_sessions),
        clock.clone(),
        SeededRng::new(1),
        tx,
    );
    (engine, clock, rx)
}

/// Everything the engine emitted so far.
pub fn drain(rx: &Receiver<EngineOutput>) -> Vec<EngineOutput> {
    let mut out = Vec::new();
    while let Ok(o) = rx.try_recv() {
        out.push(o);
    }
    out
}

/// A sender/receiver pair for a spawned engine.
pub fn channels() -> (Sender<EngineInput>, Receiver<EngineInput>) {
    channel()
}
