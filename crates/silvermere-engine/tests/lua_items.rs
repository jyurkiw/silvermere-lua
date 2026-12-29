//! Items and scripts: the `can_use` hook refusing what a class may not wear or wield, the
//! `equip_changed` event, item handles and script tags.

use crate::common;

use std::sync::Arc;

use common::{enter, install_text, test_config, tiny_snapshot};
use silvermere_engine::items::equip::{ready_weapon, remove_armour, wear_armour};
use silvermere_engine::items::inventory::add_item_to_inventory;
use silvermere_engine::lua::{self, ScriptSetup};
use silvermere_engine::tell::palette_of;
use silvermere_engine::world::blank;
use silvermere_engine::{SessionId, World};
use silvermere_script::mlua::{IntoLuaMulti, Value};
use silvermere_script::{IdLock, Tier};
use silvermere_types::enums::{
    ArmourType, ItemType, MessageLevel, ShopType, WeaponClass, WeaponType, WornLocation,
};
use silvermere_types::ids::{ClassNo, ItemNo, ShopNo};
use silvermere_types::records::{Shop, ShopSlot};
use silvermere_types::sizes::NSHOPITEMS;

const ROOM: u32 = 1;
const SHIELD: i32 = 10;
const CLOAK: i32 = 11;
const DAGGER: i32 = 12;

fn world() -> World {
    install_text();
    let mut s = tiny_snapshot();
    let mut shield = blank::clear_item(ItemNo(SHIELD));
    shield.name = "shield".into();
    shield.item_type = ItemType::Armour;
    shield.armtype = ArmourType::Robes;
    shield.worn = WornLocation::OffHand;
    shield.ac = 6;
    shield.dr = 1;
    let mut cloak = blank::clear_item(ItemNo(CLOAK));
    cloak.name = "cloak".into();
    cloak.item_type = ItemType::Armour;
    cloak.armtype = ArmourType::Robes;
    cloak.worn = WornLocation::Back;
    let mut dagger = blank::clear_item(ItemNo(DAGGER));
    dagger.name = "dagger".into();
    dagger.item_type = ItemType::Weapon;
    dagger.wpntype = WeaponType::ALL[0];
    dagger.mindmg = 1;
    dagger.maxdmg = 5;
    dagger.speed = 900;
    s.items.extend([shield, cloak, dagger]);
    for c in s.classes.iter_mut() {
        c.weapon = WeaponClass::All;
        c.armour = ArmourType::Platemail;
    }
    World::load(test_config(), 8, s, 0).expect("world loads")
}

fn scripted(world: &mut World, source: &str) {
    world.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![("items.lua".into(), source.into())],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::default(),
    }));
    lua::start(world).expect("scripts start");
}

fn carrying(world: &mut World, name: &str) -> SessionId {
    let id = enter(world, name, ROOM, MessageLevel::High);
    let c = world.session_mut(id).unwrap().character.as_mut().unwrap();
    c.class = ClassNo(1);
    // nothing readied: the fixture character's 0 would mark inventory slot 0 as in use
    c.readied = -1;
    for n in [SHIELD, CLOAK, DAGGER] {
        assert!(
            add_item_to_inventory(world, id, ItemNo(n), -2),
            "item {n} fits"
        );
    }
    text_of(world, id);
    id
}

fn text_of(world: &mut World, id: SessionId) -> String {
    let palette = palette_of(world, id);
    let s = world.session_mut(id).unwrap();
    let out = s.output.render(palette, b"");
    s.output.clear();
    String::from_utf8_lossy(&silvermere_text::strip_ansi(&out)).into_owned()
}

fn wearing(world: &World, id: SessionId, n: i32) -> bool {
    world
        .session(id)
        .and_then(|s| s.player())
        .is_some_and(|p| p.worn.contains(&ItemNo(n)))
}

const NO_SHIELD: &str = r#"
sm.on('can_use', function(p, item, how)
  if p.name == 'Wilf' and sm.item(item).worn == 'OffHand' then
    return 'A War Mage needs that hand free.'
  end
  if p.name == 'Mute' and how == 'wield' then return false end
end)
changes = 0
sm.on('equip_changed', function(p) changes = changes + 1 end)
"#;

#[test]
fn a_script_refuses_a_shield_with_its_own_line() {
    let mut w = world();
    scripted(&mut w, NO_SHIELD);
    let wilf = carrying(&mut w, "Wilf");
    text_of(&mut w, wilf);
    assert!(!wear_armour(&mut w, wilf, "shield", None));
    assert!(!wearing(&w, wilf, SHIELD));
    assert!(text_of(&mut w, wilf).contains("A War Mage needs that hand free."));
    // other things are fine, and other players may wear the shield
    assert!(wear_armour(&mut w, wilf, "cloak", None));
    let ann = carrying(&mut w, "Ann");
    assert!(wear_armour(&mut w, ann, "shield", None));
    assert!(wearing(&w, ann, SHIELD));
    lua::stop();
}

#[test]
fn false_refuses_with_the_stock_line() {
    let mut w = world();
    scripted(&mut w, NO_SHIELD);
    let mute = carrying(&mut w, "Mute");
    text_of(&mut w, mute);
    assert!(!ready_weapon(&mut w, mute, Some(("dagger", None))));
    let refused = text_of(&mut w, mute);
    assert!(
        w.session(mute).and_then(|s| s.player()).unwrap().weapon == ItemNo(0),
        "not wielded"
    );
    lua::stop();
    // the stock refusal's own line: a class that may wield nothing
    let mut w2 = world();
    for c in w2.classes.values_mut() {
        c.weapon = WeaponClass::ALL[0];
    }
    let other = carrying(&mut w2, "Mute");
    w2.items.get_mut(&ItemNo(DAGGER)).unwrap().wpntype = WeaponType::ALL[3];
    text_of(&mut w2, other);
    if !ready_weapon(&mut w2, other, Some(("dagger", None))) {
        assert_eq!(refused, text_of(&mut w2, other));
    }
}

#[test]
fn equipping_fires_equip_changed() {
    let mut w = world();
    scripted(&mut w, NO_SHIELD);
    let ann = carrying(&mut w, "Ann");
    assert!(wear_armour(&mut w, ann, "shield", None));
    remove_armour(&mut w, ann, "shield", false);
    assert!(ready_weapon(&mut w, ann, Some(("dagger", None))));
    ready_weapon(&mut w, ann, None);
    let changes: i64 = lua::host().unwrap().global("changes").unwrap();
    assert_eq!(changes, 4);
    lua::stop();
}

#[test]
fn without_scripts_wearing_is_stock() {
    let mut w = world();
    lua::start(&mut w).unwrap();
    let wilf = carrying(&mut w, "Wilf");
    let ok = wear_armour(&mut w, wilf, "shield", None);
    assert!(ok, "{}", text_of(&mut w, wilf));
    assert!(wearing(&w, wilf, SHIELD));
}

#[test]
fn item_handles_and_what_a_player_wears_and_carries() {
    let mut w = world();
    scripted(
        &mut w,
        r#"sm.on('look', function(p)
             local s = sm.item(p:wearing('OffHand'))
             return { s.name, s.ac, s.dr, s.worn, #p:carries(), p:wearing('Back') == nil,
                      sm.item(9999).name == nil }
           end)"#,
    );
    let ann = carrying(&mut w, "Ann");
    assert!(wear_armour(&mut w, ann, "shield", None));
    let out = lua::fire(&mut w, "look", Tier::Event, |h, lua| {
        h.player(ann)?.into_lua_multi(lua)
    });
    let Value::Table(t) = &out[0] else {
        panic!("{out:?}")
    };
    assert_eq!(t.get::<String>(1).unwrap(), "shield");
    assert_eq!((t.get::<i64>(2).unwrap(), t.get::<i64>(3).unwrap()), (6, 1));
    assert_eq!(t.get::<String>(4).unwrap(), "OffHand");
    assert!(t.get::<i64>(5).unwrap() >= 2);
    assert!(t.get::<bool>(6).unwrap());
    assert!(t.get::<bool>(7).unwrap());
    lua::stop();
}

#[test]
fn tags_from_definitions_are_readable_at_run_time() {
    let mut w = world();
    w.script_setup = Some(Arc::new(ScriptSetup {
        sources: vec![(
            "tags.lua".into(),
            r#"
            sm.define.item{ id = "knife", like = 12, tags = { "thrown" } }
            sm.on('tag', function()
              return { sm.item(sm.id.item('knife')):has_tag('thrown'),
                       sm.item(12):has_tag('thrown') }
            end)"#
                .into(),
        )],
        memory: 16 * 1024 * 1024,
        budgets: Default::default(),
        lock: IdLock::parse("item knife = 9000\n").unwrap(),
    }));
    lua::start(&mut w).unwrap();
    let ann = carrying(&mut w, "Ann");
    let out = lua::fire(&mut w, "tag", Tier::Event, |h, lua| {
        h.player(ann)?.into_lua_multi(lua)
    });
    let Value::Table(t) = &out[0] else {
        panic!("{out:?}")
    };
    assert!(t.get::<bool>(1).unwrap());
    assert!(!t.get::<bool>(2).unwrap());
    lua::stop();
}

const REWARDS: &str = r#"
sm.on('coins', function(p, t) return p:give(t) end)
sm.on('bad_coins', function(p) return pcall(p.give, p, { gems = 1 }) end)
sm.on('exp', function(p, n) return p:add_exp(n) end)
sm.on('bad_exp', function(p) return pcall(p.add_exp, p, -1) end)
"#;

fn fire_with(w: &mut World, id: SessionId, event: &str, tier: Tier, arg: &str) -> Value {
    let arg = arg.to_owned();
    lua::fire(w, event, tier, move |h, lua| {
        let v: Value = lua.load(arg.as_str()).eval()?;
        (h.player(id)?, v).into_lua_multi(lua)
    })
    .into_iter()
    .next()
    .unwrap_or(Value::Nil)
}

fn word(v: &Value) -> String {
    match v {
        Value::String(s) => s.to_str().unwrap().to_owned(),
        other => panic!("{other:?}"),
    }
}

/// `p:give{ gold = 5 }` puts coins in the purse at the action tier; what the player can't
/// carry, the dearest coins kept first, is left on their room's floor.
#[test]
fn give_coins_fills_the_purse_and_leaves_the_rest_on_the_floor() {
    let mut w = world();
    scripted(&mut w, REWARDS);
    let id = carrying(&mut w, "Ann");
    // a room that is there, for the floor
    let here = *w.room_state.keys().min().unwrap();
    w.session_mut(id).unwrap().character.as_mut().unwrap().room = here.room;
    let before = w.session(id).unwrap().player().unwrap().coins;
    assert_eq!(
        fire_with(&mut w, id, "coins", Tier::Blow, "{ gold = 5 }"),
        Value::Nil
    );
    let got = fire_with(
        &mut w,
        id,
        "coins",
        Tier::Action,
        "{ gold = 5, silver = 2 }",
    );
    assert_eq!(word(&got), "pack");
    let p = w.session(id).unwrap().player().unwrap();
    assert_eq!(p.coins.gold, before.gold + 5);
    assert_eq!(p.coins.silver, before.silver + 2);
    let (map, room) = (p.map, p.room);
    // room for 2 units more: 8 gold (two weigh nothing), then the 2 silver that weigh nothing
    let c = w.session_mut(id).unwrap().character.as_mut().unwrap();
    c.coins = Default::default();
    c.maxwgt = c.wgt as i16 + 2;
    let got = fire_with(
        &mut w,
        id,
        "coins",
        Tier::Action,
        "{ gold = 10, silver = 4 }",
    );
    assert_eq!(word(&got), "floor");
    let p = w.session(id).unwrap().player().unwrap();
    assert_eq!((p.coins.gold, p.coins.silver), (8, 2));
    let rs = &w.room_state[&silvermere_types::ids::RoomKey { map, room }];
    assert_eq!((rs.coins.gold, rs.coins.silver), (2, 2));
    assert_eq!(
        fire_with(&mut w, id, "bad_coins", Tier::Action, "nil"),
        Value::Boolean(false)
    );
    lua::stop();
}

/// `p:take{ gold = 5 }` charges a price as a shop does: by value, making change, all of it or
/// nothing, at the action tier.
#[test]
fn take_coins_charges_a_price_and_makes_change() {
    use silvermere_types::records::Coins;
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('take', function(p, t) return { p:take(t) } end)
         sm.on('ok', function(p, t)
           local ok, why = pcall(p.take, p, t)
           return { ok, tostring(why) }
         end)",
    );
    let id = carrying(&mut w, "Ann");
    let full = Coins {
        gold: 12,
        copper: 3,
        ..Default::default()
    };
    let purse = |w: &mut World| w.session(id).unwrap().player().unwrap().coins;
    let fill = |w: &mut World| {
        w.session_mut(id).unwrap().character.as_mut().unwrap().coins = full;
    };
    let taken = |v: Value| match v {
        Value::Table(t) => (
            t.get::<bool>(1).unwrap(),
            t.get::<Option<String>>(2).unwrap(),
        ),
        other => panic!("{other:?}"),
    };
    let take = |w: &mut World, price: &str| {
        fill(w);
        let got = taken(fire_with(w, id, "take", Tier::Action, price));
        (got, purse(w))
    };
    let left = |gold, silver, copper| Coins {
        gold,
        silver,
        copper,
        ..Default::default()
    };
    assert_eq!(
        take(&mut w, "{ gold = 5 }"),
        ((true, Some("5 gold crowns".into())), left(7, 0, 3))
    );
    // no silver: a gold crown is broken for it, and then a noble, as a shop does it
    assert_eq!(
        take(&mut w, "{ gold = 1, silver = 2 }"),
        (
            (
                true,
                Some("1 gold crown, 1 silver noble, 10 copper farthings".into())
            ),
            left(10, 8, 3)
        )
    );
    // a price in one coin is paid in others
    assert_eq!(
        take(&mut w, "{ copper = 1203 }"),
        (
            (true, Some("12 gold crowns, 3 copper farthings".into())),
            left(0, 0, 0)
        )
    );
    assert_eq!(
        take(&mut w, "{}"),
        ((true, Some("nothing".into())), full),
        "nothing to pay is paid"
    );
    // a copper short, and a price far past any purse
    assert_eq!(take(&mut w, "{ copper = 1204 }"), ((false, None), full));
    assert_eq!(take(&mut w, "{ platinum = 100 }"), ((false, None), full));

    fill(&mut w);
    assert_eq!(
        fire_with(&mut w, id, "take", Tier::Blow, "{ gold = 5 }"),
        Value::Nil
    );
    // 5000 runic is 5 thousand million copper, which 32 bits would make a small price of
    for (bad, says) in [
        ("{ gems = 1 }", "whole number, 0 or more"),
        ("{ gold = -1 }", "whole number, 0 or more"),
        ("{ gold = 1.5 }", "whole number, 0 or more"),
        ("{ 5 }", "whole number, 0 or more"),
        ("{ runic = 5000 }", "at most 4294967295 copper"),
        (
            "{ copper = math.maxinteger, gold = 1 }",
            "at most 4294967295",
        ),
    ] {
        let (ok, why) = taken(fire_with(&mut w, id, "ok", Tier::Action, bad));
        assert!(
            !ok && why.as_ref().unwrap().contains(says),
            "{bad}: {why:?}"
        );
    }
    assert_eq!(purse(&mut w), full);

    // the weight goes with the coins
    let c = w.session_mut(id).unwrap().character.as_mut().unwrap();
    c.maxwgt = 4000;
    c.coins.gold = 3000;
    silvermere_engine::items::inventory::update_encumbrance(&mut w, id);
    let before = w.session(id).unwrap().player().unwrap().encumpct;
    fire_with(&mut w, id, "take", Tier::Action, "{ gold = 3000 }");
    assert!(w.session(id).unwrap().player().unwrap().encumpct < before);

    // somebody who isn't there pays nothing
    let gone = SessionId(id.0 + 1);
    assert_eq!(
        taken(fire_with(
            &mut w,
            gone,
            "take",
            Tier::Action,
            "{ gold = 1 }"
        )),
        (false, None)
    );
    lua::stop();
}

/// `p:add_exp(n)` gives experience as a kill does, with the gain line, at the action tier.
#[test]
fn add_exp_gives_experience_with_the_gain_line() {
    let mut w = world();
    scripted(&mut w, REWARDS);
    let id = carrying(&mut w, "Ann");
    let before = w.session(id).unwrap().player().unwrap().exp;
    assert_eq!(fire_with(&mut w, id, "exp", Tier::Blow, "250"), Value::Nil);
    assert_eq!(
        fire_with(&mut w, id, "exp", Tier::Action, "250"),
        Value::Boolean(true)
    );
    assert_eq!(w.session(id).unwrap().player().unwrap().exp, before + 250);
    assert!(text_of(&mut w, id).contains("You gain 250 experience"));
    assert_eq!(
        fire_with(&mut w, id, "bad_exp", Tier::Action, "nil"),
        Value::Boolean(false)
    );
    lua::stop();
}

/// `p:can_use(n)` is the stock answer, and `p:look_at(n)` the stock description, for an item
/// that needn't be there.
#[test]
fn can_use_and_look_at_an_item_that_is_not_here() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('can', function(p, n) return p:can_use(n) end)
         sm.on('look', function(p, n) return p:look_at(n) end)",
    );
    let id = carrying(&mut w, "Ann");
    let yes = Value::Boolean(true);
    let no = Value::Boolean(false);
    let dagger = DAGGER.to_string();
    let it = w.items.get_mut(&ItemNo(DAGGER)).unwrap();
    it.desc[0] = "A short blade.".into();
    assert_eq!(fire_with(&mut w, id, "can", Tier::Blow, &dagger), yes);
    text_of(&mut w, id);
    assert_eq!(fire_with(&mut w, id, "look", Tier::Blow, &dagger), yes);
    assert!(text_of(&mut w, id).contains("A short blade."));
    let it = w.items.get_mut(&ItemNo(DAGGER)).unwrap();
    it.abilities[0] = (silvermere_types::enums::Ability::MinLevel, 99);
    assert_eq!(fire_with(&mut w, id, "can", Tier::Blow, &dagger), no);
    // no such item, and nobody there
    for n in ["31999", "-1", "math.maxinteger"] {
        assert_eq!(fire_with(&mut w, id, "can", Tier::Blow, n), no);
        assert_eq!(fire_with(&mut w, id, "look", Tier::Blow, n), no);
    }
    let gone = SessionId(id.0 + 1);
    assert_eq!(fire_with(&mut w, gone, "can", Tier::Blow, &dagger), no);
    assert_eq!(fire_with(&mut w, gone, "look", Tier::Blow, &dagger), no);
    lua::stop();
}

/// `p:add_evil(n)` charges for a deed that's done: warnings don't refuse it, a changed
/// alignment takes off what it forbids, and the stock limits hold.
#[test]
fn add_evil_charges_for_what_is_done() {
    use silvermere_types::flags::PlayerSettings;
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('evil', function(p, n) return p:add_evil(n) end)
         sm.on('bad_evil', function(p, n) return (pcall(p.add_evil, p, n)) end)",
    );
    let id = carrying(&mut w, "Ann");
    let evil = |w: &World| w.session(id).unwrap().player().unwrap().evil;
    let edit = |w: &mut World, f: &dyn Fn(&mut silvermere_types::records::Character)| {
        f(w.session_mut(id).unwrap().character.as_mut().unwrap());
    };
    edit(&mut w, &|c| {
        c.evil = 0;
        c.settings.insert(PlayerSettings::EVILWARN);
    });
    let yes = Value::Boolean(true);
    let no = Value::Boolean(false);
    assert_eq!(fire_with(&mut w, id, "evil", Tier::Blow, "10"), Value::Nil);
    assert_eq!(evil(&w), 0);
    text_of(&mut w, id);
    assert_eq!(fire_with(&mut w, id, "evil", Tier::Action, "10"), yes);
    assert_eq!(evil(&w), 10);
    let c = w.session(id).unwrap().player().unwrap();
    assert!(c.settings.contains(PlayerSettings::EVILADDED));
    assert!(!text_of(&mut w, id).is_empty(), "they are told");
    assert_eq!(fire_with(&mut w, id, "evil", Tier::Action, "0"), no);
    for bad in ["-1", "1.5", "301", "nil"] {
        assert_eq!(
            fire_with(&mut w, id, "bad_evil", Tier::Action, bad),
            no,
            "{bad}"
        );
    }
    // a good dagger comes out of a hand that isn't good any more
    w.items.get_mut(&ItemNo(DAGGER)).unwrap().abilities[0] =
        (silvermere_types::enums::Ability::Good, 0);
    edit(&mut w, &|c| {
        c.evil = -60;
        c.weapon = ItemNo(DAGGER);
    });
    assert_eq!(fire_with(&mut w, id, "evil", Tier::Action, "100"), yes);
    assert_eq!(evil(&w), 40);
    assert_eq!(
        w.session(id).unwrap().player().unwrap().weapon,
        ItemNo::default()
    );
    // the stock limits
    edit(&mut w, &|c| c.evil = 301);
    assert_eq!(fire_with(&mut w, id, "evil", Tier::Action, "10"), no);
    edit(&mut w, &|c| c.evil = 0);
    w.config.tournament_play = true;
    assert_eq!(fire_with(&mut w, id, "evil", Tier::Action, "10"), no);
    assert_eq!(evil(&w), 0);
    lua::stop();
}

/// `p:take(item, n)` takes up to n carried copies, at the action tier, and says how many.
#[test]
fn take_removes_carried_copies_and_counts_them() {
    let mut w = world();
    scripted(
        &mut w,
        "sm.on('take', function(p, t) return p:take(t[1], t[2]) end)
         sm.on('take1', function(p, n) return p:take(n) end)
         sm.on('bad_take', function(p) return pcall(p.take, p, 12, -1) end)",
    );
    let id = carrying(&mut w, "Ann");
    for _ in 0..2 {
        assert!(add_item_to_inventory(&mut w, id, ItemNo(DAGGER), -2));
    }
    let daggers = |w: &World| {
        let p = w.session(id).unwrap().player().unwrap();
        p.items.iter().filter(|n| n.0 == DAGGER).count()
    };
    assert_eq!(daggers(&w), 3);
    let wgt = w.session(id).unwrap().player().unwrap().wgt;
    assert_eq!(
        fire_with(&mut w, id, "take", Tier::Blow, "{ 12, 2 }"),
        Value::Nil
    );
    assert_eq!(
        fire_with(&mut w, id, "take", Tier::Action, "{ 12, 2 }"),
        Value::Integer(2)
    );
    assert_eq!(daggers(&w), 1);
    let dagger_wgt = w.items[&ItemNo(DAGGER)].weight as u16;
    assert_eq!(
        w.session(id).unwrap().player().unwrap().wgt,
        wgt - 2 * dagger_wgt
    );
    // more than are there: what there is
    assert_eq!(
        fire_with(&mut w, id, "take", Tier::Action, "{ 12, 5 }"),
        Value::Integer(1)
    );
    assert_eq!(
        fire_with(&mut w, id, "take1", Tier::Action, "12"),
        Value::Integer(0)
    );
    assert_eq!(
        fire_with(&mut w, id, "take1", Tier::Action, "10"),
        Value::Integer(1)
    );
    assert_eq!(
        fire_with(&mut w, id, "bad_take", Tier::Action, "nil"),
        Value::Boolean(false)
    );
    lua::stop();
}

// What a shop has but won't sell: LIST leaves it out, BUY refuses it, and the shelf keeps it.
#[test]
fn a_script_keeps_goods_back_from_a_shops_buyers() {
    let mut w = world();
    let empty = ShopSlot {
        item: ItemNo(0),
        maxqty: 0,
        qty: 0,
        regentime: 0,
        regennum: 0,
        regenpct: 0,
    };
    let store = Shop {
        number: ShopNo(1),
        name: "Store".into(),
        desc: Default::default(),
        shop_type: ShopType::General,
        minlevel: 0,
        maxlevel: 0,
        markup: 0,
        ownable: 0,
        expandable: 0,
        trainclass: ClassNo(0),
        stock: [empty; NSHOPITEMS],
    };
    w.shops.insert(ShopNo(1), store);
    scripted(
        &mut w,
        r#"
        SHOP = sm.define.shop{ id = 'tent', name = 'Tent', like = 1,
          items = { { item = 10, stock = 5 }, { item = 11, stock = 5 }, { item = 12, stock = 5 } } }
        sm.on('can_buy', function(p, item, shop)
          if shop ~= sm.id.shop('tent') or p.name ~= 'Wilf' then return end
          if item == 10 then return 'The smith shakes his head.' end
          if item == 12 then return false end
        end)
        "#,
    );
    lua::define_into_world(&mut w).expect("the shop is defined");
    let shop = w.shops.values().find(|s| s.name == "Tent").unwrap().number;
    for s in w.shops.get_mut(&shop).unwrap().stock.iter_mut() {
        s.qty = s.maxqty as _;
    }
    let ids = [
        enter(&mut w, "Wilf", ROOM, MessageLevel::High),
        enter(&mut w, "Ann", ROOM, MessageLevel::High),
    ];
    let seen = |w: &mut World, id, name: Option<&str>| {
        w.session_mut(id).unwrap().character.as_mut().unwrap().class = ClassNo(1);
        text_of(w, id);
        match name {
            None => silvermere_engine::display::shop::display_shop_items(w, id, shop),
            Some(n) => silvermere_engine::commands::shop::buy_item(w, id, shop, n),
        }
        text_of(w, id)
    };
    let list = seen(&mut w, ids[0], None);
    assert!(list.contains("cloak"), "{list}");
    assert!(
        !list.contains("shield") && !list.contains("dagger"),
        "{list}"
    );
    let list = seen(&mut w, ids[1], None);
    assert!(list.contains("shield") && list.contains("dagger"), "{list}");

    let line = seen(&mut w, ids[0], Some("shield"));
    assert!(line.contains("The smith shakes his head."), "{line}");
    let line = seen(&mut w, ids[0], Some("dagger"));
    assert!(line.contains("dagger"), "the stock refusal: {line}");
    let line = seen(&mut w, ids[1], Some("dagger"));
    let left: Vec<_> = w.shops[&shop].stock.iter().take(3).map(|s| s.qty).collect();
    assert_eq!(left, [5, 5, 4], "only what was sold is gone: {line}");
    lua::stop();
}

#[test]
fn a_monster_kind_is_read_with_nothing_alive() {
    use silvermere_types::enums::{
        Ability, Element, Magery, MonsterAttackType, MonsterType, ResistMode, ResistStat,
        SpellTarget, SpellType,
    };
    use silvermere_types::flags::SpellFlags;
    use silvermere_types::ids::{MessageNo, MonsterNo, SpellNo};
    use silvermere_types::records::Spell;
    let mut w = world();
    let mut abilities = [(Ability::None, 0); 10];
    abilities[0] = (Ability::DamageArmour, 0);
    let spell = Spell {
        number: SpellNo(7),
        name: "bolt".into(),
        descs: [String::new(), String::new()],
        resist: 0,
        levelcap: 0,
        flags: SpellFlags::empty(),
        abilities,
        energy: 0,
        level: 0,
        minval: 4,
        maxval: 10,
        spell_type: SpellType::Autocombat,
        resmode: ResistMode::from_code(0),
        diff: 0,
        durlvl: 0,
        target: SpellTarget::MonsterOrSingle,
        duration: 0,
        element: Element::from_code(4),
        resstat: ResistStat::from_code(0),
        magery: Magery::None,
        msgnum: MessageNo(0),
        mana: 0,
        maxinc: 2,
        maxlvls: 1,
        magelvl: 0,
        mininc: 0,
        minlvls: 0,
        durinc: 0,
        durlvls: 0,
        shortnm: "bolt".into(),
    };
    w.spells.insert(SpellNo(7), spell);
    for (n, genindex) in [(900, 30), (901, 31), (902, 32)] {
        let mut k = blank::clear_known_monster(MonsterNo(n));
        k.name = format!("troll {n}");
        k.montype = MonsterType::Group13;
        k.genindex = genindex;
        (k.maxhp, k.ac, k.dr, k.energy) = (80, 30, 2, 1000);
        k.attacks[0].kind = MonsterAttackType::Normal;
        (k.attacks[0].pct, k.attacks[0].min, k.attacks[0].max) = (70, 3, 9);
        (k.attacks[0].accuracy, k.attacks[0].energy) = (50, 400);
        k.attacks[1].kind = MonsterAttackType::Spell;
        // spell 7, half the time, at level 5
        (k.attacks[1].pct, k.attacks[1].min, k.attacks[1].max) = (100, 50, 5);
        (k.attacks[1].accuracy, k.attacks[1].energy) = (7, 1000);
        (k.spells[0].spell, k.spells[0].pct, k.spells[0].level) = (SpellNo(7), 20, 1);
        w.monsters.insert(MonsterNo(n), k);
    }
    silvermere_engine::monsters::quickref::rebuild(&mut w);
    scripted(
        &mut w,
        r#"sm.on('look', function()
             local k = sm.monster_kind(900)
             local a, b, s = k.attacks[1], k.attacks[2], k.spells[1]
             local group = 13 + 5
             return table.concat({ k.name, k.maxhp, k.ac, k.dr, k.energy, k.montype, k.alive,
               #k.attacks, a.type, a.pct, a.accuracy, a.min, a.max, a.energy,
               b.type, b.pct, b.spell, b.chance, b.level, b.min, b.max,
               s.pct, s.spell, s.min, s.max,
               tostring(sm.monster_kind(999)), tostring(pcall(function() return k.hitpoints end)),
               table.concat(sm.monster_pool(group, 30, 31), '+'),
               #sm.monster_pool(group, 0, 0) }, ' ')
           end)"#,
    );
    let out = lua::fire(&mut w, "look", Tier::Blow, |_, lua| ().into_lua_multi(lua));
    assert_eq!(
        out[0].to_string().unwrap(),
        "troll 900 80 30 2 1000 Group13 0 2 normal 70 50 3 9 400 spell 30 7 50 5 4 20 \
         20 7 4 12 nil false 900+901 3"
    );
    lua::stop();
}
