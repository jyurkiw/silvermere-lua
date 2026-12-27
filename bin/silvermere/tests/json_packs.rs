//! The demo packs of `examples/packs`, whose records are JSON files, played on a running
//! server: what the JSON says is in the world, and the Lua it points at runs.
//!
//! `demo_event` and `demo_quest` need the `events`, `debugger` and `quest_tracker` packs of
//! jyurkiw/silvermere-modules, which this repository doesn't have, so the event is played only
//! when `SILVERMERE_LIBRARY_PACKS` is a folder with them in it.

use crate::common;

use std::path::{Path, PathBuf};

use common::m3::{Player, edit_live, place, team_db, tick};
use common::stock::{on_world, start_with};
use silvermere_script::{IdLock, Kind};
use silvermere_types::ids::{ClassNo, ItemNo, MonsterNo, SpellNo};

const DEMOS: [&str; 5] = [
    "demo_monster",
    "demo_people",
    "demo_zone",
    "demo_spell",
    "demo_lua",
];

/// Makes a monster by its name in the packs, where the player is.
const MAKE: &str = "
  sm.command{ word = 'make', run = function(p, words)
    sm.room.spawn(p.map, p.room, { monster = sm.id.monster(words[1]), no_delay = true, crowd = true })
    p:tell('Made.')
  end }";

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        let to = to.join(p.file_name().unwrap());
        if p.is_dir() {
            copy(&p, &to);
        } else {
            std::fs::copy(&p, &to).unwrap();
        }
    }
}

fn demos() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/packs")
}

/// A scripts folder with these packs and the `make` command.
fn scripts(packs: &[PathBuf]) -> common::Scratch {
    let dir = common::Scratch::new("json-packs");
    for p in packs {
        copy(p, &dir.join("packs").join(p.file_name().unwrap()));
    }
    std::fs::write(dir.join("make.lua"), MAKE).unwrap();
    dir
}

async fn server(url: &str, dir: &Path) -> (silvermere::Running, IdLock) {
    let at = dir.to_path_buf();
    let r = start_with(url, move |cfg| {
        cfg.game.sec_fast = 86_400;
        cfg.scripts.enabled = true;
        cfg.scripts.dir = at;
    })
    .await;
    let lock = IdLock::parse(&std::fs::read_to_string(dir.join("ids.lock")).unwrap()).unwrap();
    (r, lock)
}

#[tokio::test]
async fn the_hollow_oak_is_there_to_walk_into() {
    let dir = scripts(&DEMOS.map(|p| demos().join(p)));
    let (_db, url) = team_db();
    place(&url, "Aldric", 1).await;
    place(&url, "Brynja", 1).await;
    let (r, lock) = server(&url, &dir).await;
    let mut p = Player::enter(&r, "Aldric").await;

    let seen = p.walk_ticking(&r, "d", "Between the Roots").await;
    assert!(seen.contains("Somebody has put up a handrail"), "{seen}");
    assert!(
        seen.contains("east") && seen.contains("south") && seen.contains("up"),
        "{seen}"
    );

    // the drawing's own beekeeper. His talk is data
    let said = p.cmd("ask beekeeper bees").await;
    assert!(said.contains("I said to them, you've got big."), "{said}");

    let shelf = p.walk_ticking(&r, "e", "The Honey Stall").await;
    assert!(shelf.contains("THEY'RE COUNTING"), "{shelf}");
    let list = p.cmd("list").await;
    assert!(
        list.contains("dripping honeycomb") && list.contains("bee stinger"),
        "{list}"
    );

    // a way with lines of its own, and a room where nobody may fight
    let slide = p.walk_ticking(&r, "d", "The Beekeepers' School").await;
    assert!(
        slide.contains("You sit down on a run of set honey, and go."),
        "{slide}"
    );
    p.cmd("make demo_monster:hive_guard").await;
    let told = p.cmd("attack guard").await;
    assert!(
        told.contains("Six stools turn round to look at you."),
        "{told}"
    );
    p.walk_ticking(&r, "u", "The Honey Stall").await;

    // the drawing's ways, corner to corner, and the texts taken in turn
    p.walk_ticking(&r, "w", "Between the Roots").await;
    let comb = p.walk_ticking(&r, "s", "In the Comb").await;
    assert!(comb.contains("Cells go up on both sides"), "{comb}");
    assert!(comb.contains("southeast"), "{comb}");
    p.walk_ticking(&r, "se", "In the Comb").await;
    let nursery = p.walk_ticking(&r, "s", "The Nursery").await;
    assert!(nursery.contains("very warm and very quiet"), "{nursery}");

    // LOOK: the monster and what's on her, the item and what's written on it
    let sergeant = p.cmd("look sergeant").await;
    assert!(sergeant.contains("has three stripes"), "{sergeant}");
    assert!(sergeant.contains("She's been polished."), "{sergeant}");
    let stinger = lock.get(Kind::Item, "demo_monster:bee_stinger").unwrap();
    edit_live(&r, "Aldric", move |c| {
        let free = c.items.iter().position(|i| i.0 == 0).unwrap();
        c.items[free] = ItemNo(stinger as _);
        c.level = 5;
    })
    .await;
    let item = p.cmd("look stinger").await;
    assert!(item.contains("A black barb as long as your hand"), "{item}");
    assert!(item.contains("OUTWARDS"), "{item}");

    // a fight in the pack's own words, both ways, and as somebody else in the room sees it
    let mut watcher = Player::enter(&r, "Brynja").await;
    for (dir, room) in [
        ("d", "Between the Roots"),
        ("s", "In the Comb"),
        ("se", "In the Comb"),
        ("s", "The Nursery"),
    ] {
        watcher.walk_ticking(&r, dir, room).await;
    }
    let from = watcher.c.position();
    p.cmd("wield stinger").await;
    let at = p.c.position();
    p.cmd("attack sergeant").await;
    let (mut fight, mut watched) = (String::new(), String::new());
    let wanted = ["by the numbers!", "jabs at you"];
    let others = ["jabs Aldric for", "jabs at Aldric"];
    let mine = ["You jab", "You prick", "You sting"];
    for _ in 0..80 {
        tick(&r, 5).await;
        edit_live(&r, "Aldric", |c| c.hp = c.maxhp).await;
        p.drain().await;
        fight = p.c.plain_from(at);
        watcher.drain().await;
        watched = watcher.c.plain_from(from);
        if wanted.iter().all(|w| fight.contains(w))
            && mine.iter().any(|w| fight.contains(w))
            && others.iter().all(|w| watched.contains(w))
        {
            break;
        }
    }
    assert!(wanted.iter().all(|w| fight.contains(w)), "{fight}");
    assert!(mine.iter().any(|w| fight.contains(w)), "{fight}");
    assert!(others.iter().all(|w| watched.contains(w)), "{watched}");

    // a script the pack only lists
    let buzz = p.cmd("buzz").await;
    assert!(buzz.contains("You buzz."), "{buzz}");
    r.stop().await.unwrap();
}

#[tokio::test]
async fn a_spells_blocks_and_a_rooms_run_their_lua() {
    let dir = scripts(&DEMOS.map(|p| demos().join(p)));
    let (_db, url) = team_db();
    place(&url, "Aldric", 1).await;
    let (r, lock) = server(&url, &dir).await;
    let n = |kind: Kind, name: &str| lock.get(kind, name).unwrap();
    let edge = n(Kind::Spell, "demo_spell:honeyed_edge");
    let class = n(Kind::Class, "demo_people:beekeeper");
    let comb = n(Kind::Item, "demo_monster:honeycomb");
    let guard = MonsterNo(n(Kind::Monster, "demo_monster:hive_guard") as _);
    let mut p = Player::enter(&r, "Aldric").await;
    edit_live(&r, "Aldric", move |c| {
        c.class = ClassNo(class as _);
        c.level = 5;
        c.spellcast = 300;
        (c.maxmana, c.mana, c.maxhp, c.hp) = (400, 400, 5000, 5000);
        c.spellbook[0] = SpellNo(edge as _);
    })
    .await;
    let mut cast = String::new();
    for _ in 0..12 {
        cast = p.cmd("cast hney").await;
        tick(&r, 30).await;
        if cast.contains("Honey runs down") {
            break;
        }
    }
    assert!(cast.contains("Honey runs down to the point"), "{cast}");
    let on = on_world(&r, move |w| {
        w.session_ids().into_iter().any(|id| {
            w.session_mut(id)
                .and_then(|s| s.character.as_ref())
                .is_some_and(|c| c.spells.contains(&SpellNo(edge as _)))
        })
    })
    .await;
    assert!(on, "honeyed edge is on the caster");
    assert!(cast.contains("You cast honeyed edge."), "{cast}");
    let me = p.cmd("look aldric").await;
    assert!(me.contains("honey up to the elbow"), "{me}");
    // sturdy enough to be stung more than once
    on_world(&r, move |w| {
        w.monsters.get_mut(&guard).unwrap().maxhp = 5000
    })
    .await;
    p.walk_ticking(&r, "d", "Between the Roots").await;
    let made = p.cmd("make demo_monster:hive_guard").await;
    let here = p.cmd("look").await;
    assert!(here.contains("hive guard"), "{made}{here}");
    let at = p.c.position();
    p.cmd("attack guard").await;
    let mut seen = String::new();
    for _ in 0..60 {
        tick(&r, 5).await;
        edit_live(&r, "Aldric", |c| c.hp = c.maxhp).await;
        p.drain().await;
        seen = p.c.plain_from(at);
        if seen.contains("arrives for the honey") {
            break;
        }
    }
    assert!(
        seen.contains("A bee arrives for the honey and stings"),
        "{seen}"
    );
    assert!(seen.contains("hive guard"), "{seen}");

    // the beekeeper's clause buys a honeycomb, and the nursery won't have anybody with one
    edit_live(&r, "Aldric", move |c| {
        let free = c.items.iter().position(|i| i.0 == 0).unwrap();
        c.items[free] = ItemNo(comb as _);
    })
    .await;
    on_world(&r, move |w| {
        let bees: Vec<_> = w
            .active_monsters
            .values()
            .filter(|m| m.knownnum == guard)
            .map(|m| m.number)
            .collect();
        for n in bees {
            silvermere_engine::monsters::active::remove_active_monster(w, n, false);
        }
    })
    .await;
    p.cmd("break").await;
    p.walk_ticking(&r, "s", "In the Comb").await;
    p.walk_ticking(&r, "se", "In the Comb").await;
    let kept_out = p.walk_ticking(&r, "s", "closes up with bees").await;
    assert!(!kept_out.contains("The Nursery"), "{kept_out}");
    p.walk_ticking(&r, "nw", "In the Comb").await;
    p.walk_ticking(&r, "n", "Between the Roots").await;
    let at = p.c.position();
    p.cmd("ask beekeeper honey").await;
    let paid = wait(&r, &mut p, at, "takes a honeycomb out of your pack", 10).await;
    assert!(paid.contains("puts 5 gold in its place"), "{paid}");
    r.stop().await.unwrap();
}

/// Ticks until `text` shows, up to `most` seconds of the game.
async fn wait(r: &silvermere::Running, p: &mut Player, at: usize, text: &str, most: u32) -> String {
    for _ in 0..most {
        tick(r, 1).await;
        p.drain().await;
        if p.c.plain_from(at).contains(text) {
            break;
        }
    }
    let seen = p.c.plain_from(at);
    assert!(seen.contains(text), "never saw {text:?}: {seen}");
    seen
}

#[tokio::test]
async fn the_swarm_runs_by_its_file() {
    let Some(libraries) = std::env::var_os("SILVERMERE_LIBRARY_PACKS").map(PathBuf::from) else {
        eprintln!("skipped: SILVERMERE_LIBRARY_PACKS isn't set");
        return;
    };
    let mut packs = DEMOS.map(|p| demos().join(p)).to_vec();
    packs.push(demos().join("demo_event"));
    packs.extend(["events", "debugger"].map(|p| libraries.join(p)));
    let dir = scripts(&packs);
    std::fs::write(
        dir.join("start.lua"),
        "local events = sm.require('packs.events.events')
         sm.command{ word = 'swarm', run = function(p)
           local ok, why = events.ask_start('oak_swarm')
           p:tell(ok and 'Asked.' or why)
         end }
         sm.command{ word = 'smite', run = function(p)
           for _, m in ipairs(sm.room.monsters(p.map, p.room)) do m:damage{ amount = 1000, by = p } end
           p:tell('Smitten.')
         end }",
    )
    .unwrap();
    let (_db, url) = team_db();
    place(&url, "Aldric", 1).await;
    let (r, _) = server(&url, &dir).await;
    let mut p = Player::enter(&r, "Aldric").await;
    p.walk_ticking(&r, "d", "Between the Roots").await;
    let at = p.c.position();
    assert!(p.cmd("swarm").await.contains("Asked."));
    wait(&r, &mut p, at, "goes up a note", 20).await;
    // `ticks` and `next` move it on
    wait(&r, &mut p, at, "lets go of its bees, all at once", 100).await;
    for _ in 0..12 {
        p.cmd("smite").await;
        tick(&r, 30).await;
        if p.drain().await.contains("think better of it") {
            break;
        }
    }
    let seen = p.c.plain_from(at);
    assert!(
        seen.contains("The rest of them think better of it."),
        "{seen}"
    );
    r.stop().await.unwrap();
}
