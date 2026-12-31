//! Records in JSON files: what a mistake in one is told as, what a [`Logic`] block and a stub
//! may point at, and that the demo packs are laid out as the editor would write them.
//!
//! [`Logic`]: silvermere_script::content::Logic

use std::path::{Path, PathBuf};

use silvermere_script::content::{Direction, File, Kind, schema};
use silvermere_script::define::{StockNames, install};
use silvermere_script::{IdLock, load_sources};

use crate::support::{rng, vm};

const PANTHER: &str = r#"{ "id": "panther", "name": "panther", "desc": "A cat.", "level": 1, "maxhp": 9, "attacks": [] }"#;

/// Loads these files with nothing in the stock world but the room 1/47.
fn load(files: &[(&str, &str)]) -> Result<silvermere_script::define::Definitions, String> {
    let vm = vm();
    let mut stock = StockNames::default();
    stock.add_room(1, 47);
    let defs = install(vm.lua(), IdLock::default(), stock).unwrap();
    let files: Vec<(String, String)> = files
        .iter()
        .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
        .collect();
    load_sources(&vm, &files, &mut rng()).map_err(|e| e.to_string())?;
    defs.finish().map(|(d, _)| d).map_err(|e| e.join("; "))
}

fn fails(files: &[(&str, &str)], with: &str) {
    match load(files) {
        Ok(_) => panic!("loaded; wanted {with:?}"),
        Err(e) => {
            assert!(e.contains(with), "{e:?} doesn't say {with:?}");
            assert!(e.contains(files[0].0), "{e:?} doesn't name {}", files[0].0);
        }
    }
}

const TRAINER: &str = r#"{ "id": "dojo", "name": "Dojo", "minlevel": 1, "maxlevel": 9, "refuse": { "lua": "dojo.REFUSE" } }"#;

#[test]
fn a_record_loads_from_json_alone() {
    let d = load(&[("packs/zoo/monsters/panther.json", PANTHER)]).unwrap();
    assert_eq!(d.monsters.len(), 1);
}

#[test]
fn a_mistake_says_where_it_is() {
    let at = "packs/zoo/monsters/panther.json";
    fails(
        &[(at, &PANTHER.replace("level", "levle"))],
        "did you mean `level`?",
    );
    fails(&[(at, &PANTHER.replace("\"A cat.\"", "null"))], "desc");
    fails(
        &[(
            at,
            &PANTHER.replace("\"id\": \"panther\"", "\"id\": \"cat\""),
        )],
        "cat.json",
    );
    fails(
        &[(at, &PANTHER.replace(", \"attacks\": []", ","))],
        "line 1",
    );
}

#[test]
fn lua_a_file_points_at_has_to_be_there() {
    let at = "packs/zoo/trainers/dojo.json";
    fails(&[(at, TRAINER)], "has no dojo.lua");
    fails(
        &[(at, TRAINER), ("packs/zoo/dojo.lua", "return {}")],
        "returns nothing by that name",
    );
    fails(
        &[
            (at, TRAINER),
            ("packs/zoo/dojo.lua", "return { REFUSE = 5 }"),
        ],
        "not a function",
    );
}

/// A Lua error's line would be one of the loader's own.
#[test]
fn the_games_refusal_has_no_line_of_the_loaders() {
    let at = "packs/zoo/items/claw.json";
    let e = load(&[(at, r#"{ "id": "claw", "like": 1, "name": "claw" }"#)])
        .err()
        .unwrap();
    assert!(e.contains("like = 1: no such item"), "{e}");
    assert!(
        !e.contains("records.lua") && !e.contains("stack traceback"),
        "{e}"
    );
}

/// The game drops a lasting spell that has no ability, and its blocks would never run.
#[test]
fn a_spell_that_would_not_last_is_refused() {
    let spell =
        r#"{ "id": "edge", "like": 1, "abilities": [], "on": { "struck": { "lua": "edge.X" } } }"#;
    fails(
        &[("packs/zoo/spells/edge.json", spell)],
        "without an ability",
    );
}

fn panther(attack: &str, more: &str) -> String {
    PANTHER.replace(
        "[] }",
        &format!("[ {{ \"name\": \"bite\", \"pct\": 100, \"energy\": 500, {attack} }} ]{more} }}"),
    )
}

/// Each line goes in the slot the game reads it from.
#[test]
fn an_attacks_lines_go_where_the_game_reads_them() {
    let texts = r#""texts": {
        "hit": { "you": "hit you", "room": "hit room" },
        "armour": { "you": "armour you", "room": "armour room" },
        "dodge": { "you": "dodge you", "room": "dodge room" },
        "miss": { "you": "miss you", "room": "miss room" } }"#;
    let d = load(&[("packs/zoo/monsters/panther.json", &panther(texts, ""))]).unwrap();
    let a = &d.monsters[0].attacks[0];
    let texts = |n: i32| {
        let m = d
            .messages
            .iter()
            .find(|m| m.target.number() == i64::from(n));
        m.unwrap().texts.clone()
    };
    assert_eq!(texts(a.hitmsg), ["hit you", "hit room", ""]);
    assert_eq!(texts(a.defmsg), ["armour you", "armour room", "dodge you"]);
    assert_eq!(texts(a.missmsg), ["dodge room", "miss you", "miss room"]);
}

#[test]
fn a_line_that_asks_for_too_much_says_what_there_is() {
    let at = "packs/zoo/monsters/panther.json";
    let texts =
        r#""verb": "bites", "texts": { "hit": { "you": "%s bites %s for %d!", "room": "" } }"#;
    fails(
        &[(at, &panther(texts, ""))],
        "texts.hit.you asks for 3 things (%s or %d), and the game has 2: the monster, the damage",
    );
    let none = panther(r#""texts": {}"#, "");
    fails(&[(at, &none)], "there's no `verb` to make it from");
    let armed = panther(r#""verb": "bites""#, r#", "weapon": 1"#);
    fails(&[(at, &armed)], "for a monster with a `weapon`");
}

/// The block is called with its lines first.
#[test]
fn a_blocks_lines_come_before_what_the_game_gives_it() {
    let trainer = TRAINER.replace(
        r#""dojo.REFUSE""#,
        r#""dojo.REFUSE", "notes": "No.", "texts": { "no": "Not you.", "all": ["a", "b"] }"#,
    );
    let vm = vm();
    install(vm.lua(), IdLock::default(), StockNames::default()).unwrap();
    // the trainer's function is the engine's to call: here, whatever takes the definition
    let files = [
        (
            "a.lua",
            "sm.define.trainer = function(t) said = t.refuse('p') end",
        ),
        ("packs/zoo/trainers/dojo.json", trainer.as_str()),
        (
            "packs/zoo/dojo.lua",
            "return { REFUSE = function(texts, p) return texts.no .. #texts.all .. p end }",
        ),
    ]
    .map(|(p, t)| (p.to_owned(), t.to_owned()));
    load_sources(&vm, &files, &mut rng()).unwrap();
    let said: String = vm.lua().globals().get("said").unwrap();
    assert_eq!(said, "Not you.2p");
}

#[test]
fn a_stub_is_held_to_its_word() {
    let stub = r#"{ "id": "queen", "lua": "queen", "notes": "A fight." }"#;
    let at = "packs/zoo/monsters/queen.json";
    let lua = "sm.define.monster{ id = 'queen', name = 'q', desc = 'Q.', level = 1, maxhp = 9 }";
    let d = load(&[(at, stub), ("packs/zoo/queen.lua", lua)]).unwrap();
    assert_eq!(d.monsters.len(), 1);
    let e = load(&[(at, stub), ("packs/zoo/queen.lua", "")])
        .err()
        .unwrap();
    assert!(e.contains("queen"), "{e}");
}

#[test]
fn an_event_without_its_library_says_what_to_add() {
    let ev = r#"{ "id": "rain", "name": "Rain", "limit": 4, "first": "wet", "stages": [ { "id": "wet" } ] }"#;
    fails(&[("packs/zoo/events/rain.json", ev)], "add it to `depends`");
}

#[test]
fn a_drawing_says_what_is_wrong_with_it() {
    let area = |rows: &str| {
        format!(
            r#"{{ "id": "den", "rows": [{rows}], "legend": {{ "a": {{ "name": "A", "desc": "A." }} }} }}"#
        )
    };
    let at = "packs/zoo/areas/den.json";
    for (rows, wanted) in [
        (r#""a-b""#, "row 1, column 3: the legend has no `b`"),
        (r#""a-""#, "row 1, column 2: `-` leads nowhere"),
        (
            r#""a|a""#,
            "row 1, column 2: `|` isn't a way that fits there",
        ),
    ] {
        fails(&[(at, &area(rows))], wanted);
    }
    let d = load(&[(at, &area(r#""a-a", "|\\ ", "a a""#))]).unwrap();
    assert_eq!(d.rooms.len(), 4);
}

#[test]
fn a_drawing_places_its_rooms_in_the_world() {
    let area = |more: &str| {
        let text = format!(
            r#"{{ "id": "den", {more} "rows": ["a-b", "|", "a"],
                 "legend": {{ "a": {{ "name": "A", "desc": "A." }},
                              "b": {{ "id": "end", "name": "B", "desc": "B." }} }},
                 "links": [{{ "from": "end", "dir": "up", "to": "den_0_1" }}] }}"#
        );
        match File::read(Kind::Area, &text).unwrap() {
            File::Area(a) => a,
            _ => unreachable!(),
        }
    };
    let places = |more: &str| -> Vec<(String, [i64; 3], bool)> {
        let spots = area(more).spots().unwrap();
        spots.into_iter().map(|s| (s.id, s.at, s.placed)).collect()
    };
    let is = |id: &str, at: [i64; 3], placed: bool| (id.to_string(), at, placed);
    // south is down the page, and down in y
    let wanted = [
        is("den_0_0", [10, 20, -3], false),
        is("end", [11, 20, -3], false),
        is("den_0_1", [10, 19, -3], false),
    ];
    assert_eq!(places(r#""at": [10, 20, -3],"#), wanted);
    let moved = places(r#""at": [10, 20, -3], "places": { "end": [11, 20, 4] },"#);
    assert_eq!(moved[1], is("end", [11, 20, 4], true));
    assert_eq!(places("")[2], is("den_0_1", [0, -1, 0], false));

    let spots = area("").spots().unwrap();
    use Direction::{East, South, Up, West};
    assert_eq!(
        spots[0].exits,
        [(East, "end".to_string()), (South, "den_0_1".to_string())]
    );
    assert_eq!(
        spots[1].exits,
        [(West, "den_0_0".to_string()), (Up, "den_0_1".to_string())]
    );
    assert_eq!(spots[1].place.name, "B");
}

#[test]
fn a_place_for_a_room_that_isnt_there_is_refused() {
    let area = r#"{ "id": "den", "rows": ["a"], "places": { "attic": [0, 0, 1] },
                    "legend": { "a": { "name": "A", "desc": "A." } } }"#;
    fails(
        &[("packs/zoo/areas/den.json", area)],
        "`places` has `attic`",
    );
}

/// A drawing of six rooms, with a door, a hidden way, texts to share out and letters like others.
const MILL: &str = r##"{ "id": "mill", "map": "zoo", "at": [5, 5, 0],
  "rows": ["f#f-f",
           "|   h",
           "f-W c"],
  "legend": {
    "f": { "name": "A Floor", "texts": ["Flour.", "Sacks.", "Dust."], "details": ["A mouse."], "detail_pct": 100,
           "tags": ["dry"], "peaceful": "Not in here.", "spawn": { "group": "Lair", "levels": [0, 0] } },
    "W": { "id": "wheel", "like": "f", "name": "The Wheel", "desc": "It turns.", "tags": ["wet"] },
    "c": { "id": "cellar", "like": "W", "desc": "It's under the wheel." }
  },
  "ways": { "#": { "door": { "lock": "locked", "bonus": -20 } }, "h": { "hidden": true, "search_bonus": 30 } },
  "links": [
    { "from": "wheel", "dir": "down", "to": "cellar", "words": ["go wheel"],
      "texts": { "you": "You go.", "leaves": "%s goes.", "arrives": "%s comes." } },
    { "from": "cellar", "dir": "south", "to": "loft" },
    { "from": "mill_0_0", "dir": "north", "to": "1/47" }
  ] }"##;

const LOFT: &str = r#"{ "id": "attic", "map": "zoo", "rows": ["l"],
  "legend": { "l": { "id": "loft", "name": "The Loft", "desc": "Up here." } },
  "links": [{ "from": "loft", "dir": "north", "to": "cellar" }] }"#;

const MILL_AT: &str = "packs/zoo/areas/mill.json";
const LOFT_AT: &str = "packs/zoo/areas/attic.json";

/// The text of a room, by its place among those defined.
fn rooms(files: &[(&str, &str)]) -> Vec<String> {
    let d = load(files).unwrap();
    d.rooms.iter().map(|r| format!("{r:?}")).collect()
}

#[test]
fn a_drawing_shares_out_its_texts_and_a_letter_may_be_like_another() {
    let r = rooms(&[(MILL_AT, MILL), (LOFT_AT, LOFT)]);
    let floor = |r: &str| {
        let said = ["Flour.", "Sacks.", "Dust."].map(|t| r.contains(t));
        assert_eq!(said.iter().filter(|s| **s).count(), 1, "{r}");
        assert!(r.contains("A mouse."), "{r}");
        said.iter().position(|s| *s)
    };
    // the floors are 0, 1, 2 and 3: neighbours never say the same, and each text is used before one is used twice
    let said: Vec<_> = r[..4].iter().map(|r| floor(r)).collect();
    for (a, b) in [(0, 1), (1, 2), (0, 3), (1, 3)] {
        assert_ne!(said[a], said[b], "{said:?}");
    }
    let (wheel, cellar) = (&r[4], &r[5]);
    assert!(
        wheel.contains("It turns.") && !wheel.contains("mouse"),
        "{wheel}"
    );
    assert!(
        cellar.contains("The Wheel") && cellar.contains("under the wheel"),
        "{cellar}"
    );
    for r in &r[..6] {
        assert!(
            r.contains("PROTECTED") && r.contains("protmsg: Some("),
            "{r}"
        );
    }
}

#[test]
fn a_drawn_way_or_a_link_may_be_a_door_hidden_or_a_word() {
    let File::Area(mill) = File::read(Kind::Area, MILL).unwrap() else {
        unreachable!()
    };
    let made: std::collections::HashMap<String, _> = File::Area(mill)
        .defines()
        .unwrap()
        .into_iter()
        .filter_map(|d| {
            Some((
                d.fields["id"].as_str()?.to_string(),
                d.fields["exits"].clone(),
            ))
        })
        .collect();
    let to = |room: &str, dir: &str| made[room][dir].clone();
    let leads = |room: &str, dir: &str| {
        let way = to(room, dir);
        way.get("to").cloned().unwrap_or(way)
    };
    // a door is one from both sides
    assert!(to("mill_0_0", "east").to_string().contains("locked"));
    assert!(to("mill_1_0", "west").to_string().contains("locked"));
    // what's hidden is hidden from the north of it
    assert!(to("mill_2_0", "south").to_string().contains("search"));
    assert_eq!(leads("cellar", "north"), "mill_2_0");
    // a word goes one way, and the way back is plain
    assert!(to("wheel", "down").to_string().contains("wheel_down_words"));
    assert_eq!(leads("cellar", "up"), "wheel");
    // and a link to a room that isn't in the drawing goes there only
    assert_eq!(leads("cellar", "south"), "loft");
    assert_eq!(leads("mill_0_0", "north")["room"], 47);
}

#[test]
fn lua_is_given_the_rooms_of_the_areas() {
    let lua = "local out = {}
        for _, r in ipairs(sm.area_rooms()) do
          out[#out + 1] = r.id .. '=' .. r.area .. ',' .. r.map .. ',' .. table.concat(r.tags, '+')
            .. ',' .. (r.at and table.concat(r.at, '/') or 'nowhere')
        end
        assert(#sm.area_rooms('nobody') == 0 and #sm.area_rooms('zoo') == #out)
        sm.define.text { id = 'rooms', text = table.concat(out, ' ') }";
    let d = load(&[(LOFT_AT, LOFT), (MILL_AT, MILL), ("packs/zoo/zoo.lua", lua)]).unwrap();
    let said = format!("{:?}", d.texts);
    for has in [
        "loft=attic,zoo,,nowhere",
        "mill_0_0=mill,zoo,dry,5/5/0",
        "wheel=mill,zoo,wet,6/4/0",
        "cellar=mill,zoo,wet,7/4/0",
    ] {
        assert!(said.contains(has), "{said} hasn't {has}");
    }
}

#[test]
fn a_drawing_of_many_sorts_says_what_is_wrong_with_it() {
    for (from, to, wanted) in [
        ("\"like\": \"W\"", "\"like\": \"Z\"", "`Z`"),
        (
            "\"like\": \"f\", \"name\": \"The Wheel\", ",
            "",
            "has no `name`",
        ),
        (
            "\"desc\": \"It turns.\", ",
            "\"texts\": [], \"like\": \"c\", ",
            "`like`",
        ),
        ("\"#\": {", "\"-\": {", "is a plain way already"),
        (
            "\"from\": \"cellar\"",
            "\"from\": \"celar\"",
            "there's no room `celar`",
        ),
        (
            "\"words\": [\"go wheel\"],\n      \"texts\"",
            "\"words\": [\"go wheel\"],\n      \"back\"",
            "needs `texts`",
        ),
    ] {
        let bad = MILL.replacen(from, to, 1);
        assert_ne!(bad, MILL, "{from}");
        fails(&[(MILL_AT, &bad), (LOFT_AT, LOFT)], wanted);
    }
}

#[test]
fn a_drawings_rows_are_written_under_each_other() {
    let text = File::read(Kind::Area, MILL).unwrap().write();
    assert!(
        text.contains("\"rows\": [\n    \"f#f-f\",\n    \"|   h\",\n"),
        "{text}"
    );
}

/// An area with these rooms: `road` is a kind with a sentence for its ways.
fn listed(rooms: &str) -> String {
    format!(
        r#"{{ "id": "road", "map": "west",
             "dens": {{ "dogs": {{ "monsters": [{{ "monster": 50, "weight": 2 }}, {{ "monster": 12 }}],
                                   "count": {{ "2": 1, "3": 2 }}, "delay": 5 }} }},
             "kinds": {{ "road": {{ "name": "The Road", "desc": "It's a road.",
                                    "ways": {{ "text": "The road %s to the %s.", "verbs": ["runs", "spreads"] }},
                                    "spawn": {{ "group": "Wanderer", "levels": [1, 4], "most": 2 }} }} }},
             "rooms": [{rooms}] }}"#
    )
}

const ROAD: &str = "packs/zoo/areas/road.json";

#[test]
fn listed_rooms_are_their_kind_with_their_own_in_place() {
    let text = listed(
        r#"{ "id": "first", "at": [0, 0, 0], "kind": "road", "detail": "It's muddy.",
             "exits": { "west": "last", "east": "last", "north": "1/47",
                        "south": { "to": "last", "words": ["go hole"],
                                   "texts": { "you": "You go.", "leaves": "%s goes.", "arrives": "%s comes." } },
                        "up": { "to": "last", "hidden": true, "search_bonus": 5 } } },
           { "id": "last", "at": [-1, 0, 0], "kind": "road", "desc": "It ends.",
             "lair": { "monster": "panther", "most": 3, "delay": 2 }, "exits": { "east": "first" } }"#,
    );
    let cat = ("packs/zoo/monsters/panther.json", PANTHER);
    let d = load(&[(ROAD, &text), cat]).unwrap();
    let room = |n: usize| format!("{:?}", d.rooms[n]);
    let (first, last) = (room(0), room(1));
    for has in [
        // in the file's order, and neither the hidden way nor the one with words
        "It's a road. It's muddy. The road spreads to the west, the east, and",
        "\"the north.\"",
        "mongroup: Some(1), minlevel: Some(1), maxlevel: Some(4)",
        "Room { map: 1, room: 47 }",
        "search_bonus: 5",
    ] {
        assert!(first.contains(has), "{first} hasn't {has}");
    }
    for has in [
        "[\"It ends.\"]",
        "minlevel: None",
        "genmonster: Some(",
        "regendelay: Some(2)",
        "name: Some(\"The Road\")",
    ] {
        assert!(last.contains(has), "{last} hasn't {has}");
    }

    let File::Area(a) = File::read(Kind::Area, &text).unwrap() else {
        unreachable!()
    };
    let spots = a.spots().unwrap();
    assert_eq!((spots[1].at, spots[1].placed), ([-1, 0, 0], true));
    assert_eq!(spots[0].exits[2], (Direction::North, "1/47".to_string()));
}

#[test]
fn a_room_of_the_games_own_is_changed_not_made() {
    let text = listed(
        r#"{ "id": "gate", "stock": "1/47", "desc": "A gate.", "exits": { "west": "gate2" } },
                         { "id": "gate2", "at": [0, 0, 0], "kind": "road", "exits": { "east": "1/47" } }"#,
    );
    let File::Area(a) = File::read(Kind::Area, &text).unwrap() else {
        unreachable!()
    };
    assert_eq!(a.ways_in(), [(1, 47, Direction::West, "gate2")]);
    assert_eq!(a.spots().unwrap().len(), 1);
    let defines = File::Area(a).defines().unwrap();
    assert_eq!(defines[0].fields["change"]["room"], 47);
    assert!(defines[0].fields.get("name").is_none());
}

#[test]
fn what_lives_in_a_room_is_told_to_the_library() {
    let commons = "return { den = function(d) sm.define.text { id = 'den', text = d.count[2][1] .. ' ' .. d.monsters[1].weight } end }";
    let room = r#"{ "id": "lair", "at": [0, 0, 0], "kind": "road", "den": "dogs" }"#;
    let text = listed(room);
    fails(&[(ROAD, &text)], "needs the pack `commons`");
    let files = [
        (
            "packs/commons/pack.toml",
            "name = \"commons\"\nversion = \"1.0.0\"\nrequires = \">=1\"\n",
        ),
        ("packs/commons/areas.lua", commons),
        (ROAD, &text),
    ];
    let d = load(&files).unwrap();
    assert!(format!("{:?}", d.texts).contains("3 2"), "{:?}", d.texts);
    // the den's in place of the kind's spawning
    assert!(format!("{:?}", d.rooms[0]).contains("maxlevel: Some(0)"));
}

#[test]
fn a_lair_with_a_budget_is_the_librarys() {
    let commons = "return { lair = function(d) sm.define.text { id = 'lair', text = table.concat({
        #d.monsters, d.monsters[1].monster, d.monsters[2].weight, d.monsters[2].cost, d.budget,
        tostring(d.window), d.formula.damage, d.min or 'none', d.always[1], d.shares[2], tostring(d.miss), d.spend }, ' ') } end }";
    let old = "return { den = function() end }";
    let lair = r#"{ "monsters": [50, { "monster": 12, "weight": 3, "cost": 7 }], "always": [9],
                    "budget": 90, "window": false, "shares": [30, 60], "spend": 45, "formula": { "damage": 12.5 } }"#;
    let room = |lair: &str| {
        listed(&format!(
            r#"{{ "id": "a", "at": [0, 0, 0], "kind": "road", "lair": {lair} }}"#
        ))
    };
    let try_with = |commons: &str, text: &str| {
        load(&[
            (
                "packs/commons/pack.toml",
                "name = \"commons\"\nversion = \"1.0.0\"\nrequires = \">=1\"\n",
            ),
            ("packs/commons/areas.lua", commons),
            (ROAD, text),
        ])
    };
    let named = room("\"dogs\"").replacen(
        "\"dens\"",
        &format!("\"lairs\": {{ \"dogs\": {lair} }}, \"dens\""),
        1,
    );
    for text in [room(lair), named] {
        let d = try_with(commons, &text).unwrap();
        let said = format!("{:?}", d.texts);
        assert!(said.contains("2 50 3 7 90 false 12.5 none 9"), "{said}");
        // the game makes nothing there itself, and it's in place of the kind's spawning
        let made = format!("{:?}", d.rooms[0]);
        assert!(made.contains("maxlevel: Some(0)"), "{made}");
        assert!(made.contains("maxmonsters: Some(15)"), "{made}");
        // and it's written as it was read
        let file = File::read(Kind::Area, &text).unwrap();
        assert_eq!(File::read(Kind::Area, &file.write()).unwrap(), file);
    }
    fails(&[(ROAD, &room(lair))], "needs the pack `commons`");
    fails(&[(ROAD, &room("\"cats\""))], "`lairs` have no `cats`");
    // its budget is the library's to work out when it's left out
    try_with(
        "return { lair = function(d) assert(d.budget == nil and d.shares == nil) end }",
        &room(r#"{ "monsters": [50] }"#),
    )
    .unwrap();
    fails(
        &[(ROAD, &room(r#"{ "budget": 5, "coldown": 5 }"#))],
        "unknown field `coldown`",
    );
    let e = try_with(old, &room(lair)).unwrap_err();
    assert!(e.to_string().contains("too old for `lair`"), "{e}");
}

#[test]
fn a_listed_room_says_what_is_wrong_with_it() {
    for (room, wanted) in [
        (r#"{ "id": "a" }"#, "the room `a`: it has no `name`"),
        (r#"{ "id": "a", "kind": "path" }"#, "`kinds` have no `path`"),
        (r#"{ "id": "a", "kind": "road" }"#, "it needs `at`"),
        (
            r#"{ "id": "a", "at": [0, 0, 0], "kind": "road", "den": "cats" }"#,
            "`dens` have no `cats`",
        ),
        (
            r#"{ "id": "a", "at": [0, 0, 0], "name": "A" }"#,
            "it has no `desc`",
        ),
        (
            r#"{ "id": "a", "at": [0, 0, 0], "kind": "road", "exits": { "up": { "to": "a", "words": ["go up"] } } }"#,
            "the way up from `a`: one with `words` needs `texts`",
        ),
        (
            r#"{ "id": "a", "exits": { "up": "b", "up": "c" } }"#,
            "two ways up",
        ),
        (r#"{ "id": "a", "exits": { "up": 5 } }"#, "a way out: "),
        (
            r#"{ "id": "a", "at": [0, 0, 0], "kind": "road" }, { "id": "a", "at": [0, 0, 0], "kind": "road" }"#,
            "it's here twice",
        ),
    ] {
        fails(&[(ROAD, &listed(room))], wanted);
    }
}

const HIVEBORN: &str = r#"{ "id": "hiveborn", "name": "Hiveborn", "exp": 20, "strength": "30-90",
    "agility": "50-120", "health": "30-90", "intellect": "40-100", "willpower": "50-110",
    "charm": "30-90", "abilities": [{ "name": "Dodge", "value": 5 }] }"#;
/// Shows what the library is given.
const LAYOUT: (&str, &str) = (
    "packs/help_format/help_format.lua",
    "return { page = function(p)
       local r = p.record
       return table.concat({ p.kind, r.name, r.exp, r.agility, r.abilities[1].name, p.title or '-',
         p.text[2], (p.abilities or {})[1] or '-' }, ' ')
     end }",
);

fn topic(rest: &str) -> String {
    format!(r#"{{ "id": "bees", "words": "Hiveborn", {rest} }}"#)
}

/// A page's numbers are its race's, whose file is the only place they're written.
#[test]
fn a_help_page_shows_its_record() {
    let race = "packs/zoo/races/hiveborn.json";
    let at = "packs/zoo/help/bees.json";
    let page = topic(
        r#""about": { "race": "hiveborn" }, "page": { "text": ["One.", "Two."], "abilities": "Buzzes" }"#,
    );
    let d = load(&[LAYOUT, (race, HIVEBORN), (at, &page)]).unwrap();
    assert_eq!(d.help[0].words, "Hiveborn");
    assert_eq!(
        d.help[0].text,
        "race Hiveborn 20 50-120 Dodge - Two. Buzzes"
    );
    // another pack's race
    let theirs = page.replace("\"hiveborn\"", "\"zoo:hiveborn\"");
    let d = load(&[
        LAYOUT,
        (race, HIVEBORN),
        ("packs/pond/help/bees.json", &theirs),
    ])
    .unwrap();
    assert!(d.help[0].text.starts_with("race Hiveborn"));

    fails(&[(at, &page), LAYOUT], "no such JSON record");
    fails(&[(at, &page), (race, HIVEBORN)], "no such JSON record");
    let old = (LAYOUT.0, "return {}");
    let e = load(&[old, (race, HIVEBORN), (at, &page)]).unwrap_err();
    assert!(e.contains("too old"), "{e}");
    let e = load(&[(race, HIVEBORN), (at, &page)]).unwrap_err();
    assert!(e.contains("needs the pack `help_format`"), "{e}");
}

#[test]
fn a_help_topic_is_a_text_or_a_page() {
    let at = "packs/zoo/help/bees.json";
    let race = r#""about": { "race": "hiveborn" }"#;
    // a text may say whom it's about, and needs no library
    let d = load(&[(
        at,
        &topic(&format!(r#"{race}, "text": ["Bees.", "More."]"#)),
    )])
    .unwrap();
    assert_eq!(d.help[0].text, "Bees.\nMore.");
    let page = r#""page": { "text": ["One."] }"#;
    for (rest, why) in [
        (race.to_string(), "it needs a `text`, or a `page`"),
        (page.to_string(), "a `page` needs its `about`"),
        (format!(r#"{race}, "text": "x", {page}"#), "not both"),
        (
            format!(r#""about": {{ "race": 2 }}, {page}"#),
            "a race that's a JSON record",
        ),
        (
            r#""about": {}, "text": "x""#.into(),
            "one race or one class",
        ),
        (
            r#""about": { "race": "a", "class": "b" }, "text": "x""#.into(),
            "one race or one class",
        ),
    ] {
        fails(&[(at, &topic(&rest))], why);
    }
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            json_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

/// Git shows only what somebody changed when the editor writes a file as it was.
#[test]
fn the_demo_packs_are_written_back_as_they_are() {
    let root = examples();
    let mut files = Vec::new();
    json_files(&root.join("packs"), &mut files);
    let mut kinds = std::collections::BTreeSet::new();
    for f in &files {
        let inside = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let kind = Kind::of(&inside).unwrap_or_else(|| panic!("{inside} isn't a record's"));
        let text = std::fs::read_to_string(f).unwrap().replace("\r\n", "\n");
        assert_eq!(File::read(kind, &text).unwrap().write(), text, "{inside}");
        kinds.insert(kind);
    }
    assert_eq!(
        kinds.len(),
        Kind::ALL.len(),
        "a demo of every kind: {kinds:?}"
    );
}

#[test]
fn the_schemas_are_up_to_date() {
    for &kind in Kind::ALL {
        let p = examples().join(format!("schemas/{}.schema.json", kind.folder()));
        let text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
        assert!(
            text == schema(kind),
            "{} is old: cargo run -p silvermere-content --example records -- schema examples/schemas",
            p.display()
        );
    }
}
