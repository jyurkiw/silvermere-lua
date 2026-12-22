//! A pack's lair over restarts: its room isn't in the database but its monsters' records
//! are, and each start must leave as many of those as the lair holds.

use crate::common;

use std::sync::Arc;

use silvermere::bridge::load_snapshot;
use silvermere::config::ScriptsCfg;
use silvermere::script_world;
use silvermere::store::{self, Job};
use silvermere_db::{Db, Persist, PersistConfig};
use silvermere_engine::{Engine, EngineInput, EngineOutput, SeededRng, SystemClock, World};
use silvermere_types::config::GameConfig;

const LAIR: &str = "
  local MAP = sm.id.map('road')
  sm.define.monster{ id = 'dog', name = 'wild dog', desc = 'A dog.', level = 1, maxhp = 10,
    montype = 'Wanderer' }
  sm.define.room{ id = 'dead_cow', map = MAP, name = 'A Dead Cow', desc = 'Flies.',
    room_type = 'Lair', mongroup = 1, genmonster = sm.id.monster('dog'),
    maxmonsters = 2, exits = {} }";

/// One start of the server on `url`, up to its start-up saves being written. Returns the
/// monsters in the game.
async fn start(url: &str, scripts: &ScriptsCfg) -> usize {
    let db = Arc::new(Db::connect(url).await.unwrap());
    let mut snapshot = load_snapshot(&db).await.unwrap();
    if let Some(sw) = script_world::prepare(scripts, &snapshot, &Default::default()).unwrap() {
        script_world::apply(&sw, &mut snapshot).unwrap();
    }
    let world = World::load(GameConfig::default(), 8, snapshot, 1_767_225_600).unwrap();
    let alive = world.active_monsters.len();
    let (outputs, from_engine) = std::sync::mpsc::channel();
    let mut engine = Engine::new(world, SystemClock, SeededRng::new(1), outputs);
    engine.handle(EngineInput::Custom {
        session: None,
        run: Box::new(|_| {}),
    });
    let (persist, worker) = Persist::spawn(Arc::clone(&db), PersistConfig::default());
    let (jobs, jobs_rx) = tokio::sync::mpsc::unbounded_channel();
    let (to_engine, _answers) = std::sync::mpsc::channel();
    let (flushed, _) = tokio::sync::watch::channel(0u64);
    let store = tokio::spawn(store::run(
        Arc::clone(&db),
        persist,
        worker,
        jobs_rx,
        to_engine,
        flushed,
    ));
    for o in from_engine.try_iter() {
        if let EngineOutput::Persist(r) = o {
            jobs.send(Job::Persist(r)).unwrap();
        }
    }
    drop(jobs);
    store.await.unwrap();
    db.close().await;
    alive
}

async fn rows(url: &str) -> usize {
    let db = Db::connect(url).await.unwrap();
    let n = db.active_monsters().all().await.unwrap().len();
    db.close().await;
    n
}

#[tokio::test]
async fn a_packs_lair_leaves_no_monsters_behind_at_a_restart() {
    let (_t, url) = common::seeded(&[]).await;
    let dir = common::Scratch::new("script-room-restart");
    std::fs::write(dir.join("road.lua"), LAIR).unwrap();
    let mut scripts = ScriptsCfg {
        enabled: true,
        dir: dir.to_path_buf(),
        ..Default::default()
    };
    for n in 1..=3 {
        assert_eq!(start(&url, &scripts).await, 2, "in the game, start {n}");
        assert_eq!(rows(&url).await, 2, "saved, start {n}");
    }
    // the scripts off: the room is gone, and its monsters with it
    scripts.enabled = false;
    assert_eq!(start(&url, &scripts).await, 0);
    assert_eq!(rows(&url).await, 0);
}
