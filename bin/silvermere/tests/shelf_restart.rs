//! A pack's shop over restarts: a shelf that says what it starts with keeps its count, by
//! item, and the others are full again, as they always were.

use crate::common;

use std::sync::Arc;

use silvermere::bridge::load_snapshot;
use silvermere::config::ScriptsCfg;
use silvermere::script_world;
use silvermere::store::{self, Job};
use silvermere_db::{Db, Persist, PersistConfig};
use silvermere_engine::{
    Engine, EngineInput, EngineOutput, SeededRng, SystemClock, World, WorldSnapshot, shops,
};
use silvermere_types::config::GameConfig;
use silvermere_types::enums::ShopType;
use silvermere_types::ids::{ClassNo, ItemNo, ShopNo};
use silvermere_types::records::{Shop, ShopSlot};
use silvermere_types::sizes::NSHOPITEMS;

/// (item, how many there are, how many it holds) of the pack's shop, by slot.
type Shelves = Vec<(i32, u16, u16)>;

async fn snapshot(db: &Db, scripts: &ScriptsCfg) -> WorldSnapshot {
    let mut s = load_snapshot(db).await.unwrap();
    // a shop for the pack's to be like, and items to put in it
    s.shops.push(Shop {
        number: ShopNo(5),
        name: "General Store".into(),
        desc: Default::default(),
        shop_type: ShopType::General,
        minlevel: 0,
        maxlevel: 0,
        markup: 0,
        ownable: 0,
        expandable: 0,
        trainclass: ClassNo(0),
        stock: [ShopSlot {
            item: ItemNo(0),
            maxqty: 0,
            qty: 0,
            regentime: 0,
            regennum: 0,
            regenpct: 0,
        }; NSHOPITEMS],
    });
    let item = s.items[0].clone();
    for n in 901..=903 {
        let mut i = item.clone();
        i.number = ItemNo(n);
        s.items.push(i);
    }
    let sw = script_world::prepare(scripts, &s, &Default::default())
        .unwrap()
        .unwrap();
    script_world::apply(&sw, &mut s).unwrap();
    s
}

fn smithy(w: &World) -> (ShopNo, Shelves) {
    let shop = w.shops.values().find(|s| s.name == "Smithy").unwrap();
    let on = shop.stock.iter().filter(|s| s.item.0 != 0);
    let list = on.map(|s| (s.item.0, s.qty, s.maxqty)).collect();
    (shop.number, list)
}

/// One start of the server with the pack's shelves as `items`: what's on them, and then
/// `then` in the running game, a content reload, and what it wrote written.
async fn start(
    url: &str,
    scripts: &ScriptsCfg,
    items: &str,
    then: impl FnOnce(&mut World, ShopNo) + Send + 'static,
) -> Shelves {
    std::fs::write(
        scripts.dir.join("smithy.lua"),
        format!(
            "sm.define.shop{{ id = 'smithy', like = 5, name = 'Smithy', items = {{ {items} }} }}"
        ),
    )
    .unwrap();
    let db = Arc::new(Db::connect(url).await.unwrap());
    let first = snapshot(&db, scripts).await;
    let again = snapshot(&db, scripts).await;
    let world = World::load(GameConfig::default(), 8, first, 1_767_225_600).unwrap();
    let (_, found) = smithy(&world);
    let (outputs, from_engine) = std::sync::mpsc::channel();
    let mut engine = Engine::new(world, SystemClock, SeededRng::new(1), outputs);
    engine.handle(EngineInput::Custom {
        session: None,
        run: Box::new(move |w| {
            let (shop, _) = smithy(w);
            then(w, shop);
            let before = smithy(w);
            w.reload_content(&again).unwrap();
            assert_eq!(smithy(w), before, "a reload leaves the shelves");
        }),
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
    found
}

/// Sets how many of `item` the shop has, as a sale or a restock does.
fn put(w: &mut World, shop: ShopNo, item: i32, qty: u16) {
    let stock = &mut w.shops.get_mut(&shop).unwrap().stock;
    stock.iter_mut().find(|s| s.item.0 == item).unwrap().qty = qty;
    shops::persist_stock(w, shop);
}

#[tokio::test]
async fn a_shelf_with_a_start_keeps_its_count_over_a_restart() {
    let (_t, url) = common::seeded(&[]).await;
    let dir = common::Scratch::new("shelf-restart");
    let scripts = ScriptsCfg {
        enabled: true,
        dir: dir.to_path_buf(),
        ..Default::default()
    };
    let items = "{ item = 901, stock = 5, restock = 240, by = 1, start = 0 },
                 { item = 902, stock = 5, restock = 240, by = 1, start = 2 },
                 { item = 903, stock = 5, restock = 240, by = 1 }";
    // the first time, as it says; nothing touched, a second start finds the same
    for _ in 0..2 {
        let found = start(&url, &scripts, items, |_, _| {}).await;
        assert_eq!(found, [(901, 0, 5), (902, 2, 5), (903, 5, 5)]);
    }
    start(&url, &scripts, items, |w, shop| {
        put(w, shop, 901, 4);
        put(w, shop, 902, 0);
        put(w, shop, 903, 1);
    })
    .await;
    // neither filled nor emptied; the one with no `start` is full, as ever
    let found = start(&url, &scripts, items, |_, _| {}).await;
    assert_eq!(found, [(901, 4, 5), (902, 0, 5), (903, 5, 5)]);
    // the pack changes: other slots, a lower `stock`, and a `start` that's too late
    let changed = "{ item = 903, stock = 5, restock = 240, start = 3 },
                   { item = 902, stock = 5, restock = 240, start = 5 },
                   { item = 901, stock = 3, restock = 240, start = 0 }";
    let found = start(&url, &scripts, changed, |_, _| {}).await;
    assert_eq!(found, [(903, 3, 5), (902, 0, 5), (901, 3, 3)]);
    // the lower count is what's kept
    let found = start(&url, &scripts, items, |_, _| {}).await;
    assert_eq!(found, [(901, 3, 5), (902, 0, 5), (903, 5, 5)]);
}

/// With no `restock` time a shelf is topped up at each start, whatever it starts with.
#[tokio::test]
async fn an_untimed_shelf_is_topped_up_at_a_start() {
    let (_t, url) = common::seeded(&[]).await;
    let dir = common::Scratch::new("shelf-untimed");
    let scripts = ScriptsCfg {
        enabled: true,
        dir: dir.to_path_buf(),
        ..Default::default()
    };
    let items =
        "{ item = 901, stock = 5, by = 1, start = 0 }, { item = 902, stock = 5, start = 0 }";
    let found = start(&url, &scripts, items, |_, _| {}).await;
    assert_eq!(found, [(901, 1, 5), (902, 5, 5)]);
    let found = start(&url, &scripts, items, |_, _| {}).await;
    assert_eq!(found, [(901, 2, 5), (902, 5, 5)]);
}
