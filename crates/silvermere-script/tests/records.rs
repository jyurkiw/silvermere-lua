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

/// Loads these files with nothing in the stock world but what's made up here.
fn load(files: &[(&str, &str)]) -> Result<silvermere_script::define::Definitions, String> {
    let vm = vm();
    let defs = install(vm.lua(), IdLock::default(), StockNames::default()).unwrap();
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
    assert_eq!(spots[1].letter, "b");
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
