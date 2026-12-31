# Demo packs: records as JSON

Eight small packs, one or more for every kind of thing a pack can make. What's data is in JSON
files the server reads directly, and what isn't stays in Lua. They fit together: a hollow oak
under the Town Gates, with bees in it.

| Pack | Shows | JSON | Lua |
|---|---|---|---|
| `demo_monster` | items, monsters, a talking NPC | `items/`, `monsters/` | the NPC's buying of a honeycomb |
| `demo_spell` | a spell with an effect of its own | `spells/` | what it does as it's cast and as a blow lands |
| `demo_people` | a race, a class, help, a trainer | `races/`, `classes/`, `help/`, `trainers/` | whom the trainer turns away |
| `demo_zone` | a zone drawn as text, and a shop | `areas/`, `shops/` | the room that won't let honeycomb in |
| `demo_event` | an event in stages | `events/` | what happens in each stage |
| `demo_quest` | a quest and who gives it | `quests/`, `monsters/`, `areas/` | giving it and paying for it |
| `demo_lua` | records written in Lua | `monsters/`, `scripts/` (stubs) | all of it |

`demo_event` needs the packs `events` and `debugger`, and `demo_quest` needs `quest_tracker`
(with PostgreSQL), all from jyurkiw/silvermere-modules. To try the packs, copy those you want
into the `packs` folder of your scripts folder and run `silvermere scripts check`. The game
reads scripts as it starts, so restart it after a change.

## The rules

- **One record, one file.** `monsters/hive_guard.json` has `"id": "hive_guard"`.
- **Another record** is its number for one of the game's own (`68`), its name for one of the
  pack's (`"honeycomb"`), and `"demo_monster:honeycomb"` for another pack's.
- **What's left out** is the usual value, or the copied record's where there's a `like`.
- **`notes`** is for you. JSON has no comments, and the game doesn't read it.
- **Every line a player sees** can be given: see [Lines](#lines).
- **Long texts** may be a list of lines.

## Lua, where it isn't just data

A field that decides or does something says where its Lua is:

```json
"on": { "struck": { "lua": "honey.stuck", "notes": "One blow in four brings a bee.",
                    "texts": { "stung": "A bee arrives for the honey and stings %s for %d!" } } }
```

- **`lua`** is a file and a name in what it returns: `stuck` of `honey.lua`. For a folder,
  `fights.queen.enter` is `enter` of `fights/queen.lua`.
- **`notes`** says what it's for, so the JSON can be read without opening the Lua. It's the same
  `notes` a record has: for people, and never read by the game.
- **`texts`** are the lines it says, by names of your own, so they're edited here and not in the
  Lua. The function gets them first, then what it's always called with:
  `function M.stuck(texts, p, m)`, and `texts.stung:format(name, damage)`. A list of lines comes
  as a list. Without `texts` nothing is added.

The server won't start if the file or the name isn't there. These are the blocks so far:

| In | Blocks |
|---|---|
| a spell's `on` | `cast_done`, `struck`: called for this spell only |
| a room's `on`, in an area's `legend`, `kinds` or `rooms` | `before_enter`, `after_enter`, `before_exit`, `after_exit`, `tick`, `before_spawn` |
| a way out's `on`, in an area's `rooms` | `before_search`, `found`, `before_pass`, `after_pass` |
| an area's den, a lair with a budget | `when`: whether anybody's in it now |
| an event's stage | `enter`, `tick`, `leave` |
| an event | `finish`, `resume` |
| a trainer | `refuse` |
| a monster's answer to ASK | `run`: after its text |

Any field that takes another record may be a `lua` too, for one that's worked out
(`hitspell` in `old_keeper.json`).

**A whole record in Lua** has a file that only says so. A command or a system, which isn't a
record at all, has one in `scripts/`:

```json
{ "id": "queen_bee", "name": "the queen bee", "lua": "fights.queen", "notes": "She's a fight, not a list of numbers." }
```

The server checks that the Lua does define the record.

## Lines

`hive_sergeant.json` uses nearly every field a monster has, `hive_guard.json` has an attack
written out in full beside a short one, and `bee_stinger.json` is a weapon with its own words.

A `%s` or `%d` is filled in by the game with the next thing it has, always in the same order. A
line may stop early, but it can't skip one or change the order. A line that asks for more than
there is stops the server from starting, with what there is.

| Line | In order |
|---|---|
| attack `hit` | you: monster, damage. room: monster, player, damage |
| attack `armour` | you: monster, swing. room: monster, swing, player, his/her |
| attack `dodge` | you: monster, swing, weapon. room: monster, swing, player, weapon, he/she |
| attack `miss` | you: monster, swing, weapon. room: monster, swing, player, weapon |
| monster `arrive` | with `names`: monster, where from. Without: where from, monster |
| spell `cast` | you: spell, target, amount. target: caster, spell, amount. room: caster, spell, target, amount |
| spell `look` | He, She or It |
| item `used_up` | you: item. room: player, item |
| link `leaves`, `arrives` | player |

- **`swing`** is the miss words of the weapon the monster holds (`jabs at`), and nothing when it
  holds none. That's why the room lines of a monster with no weapon have `%s%s`: the first is
  always empty, the second is the player.
- **`verb`** and `miss_verb` write an attack's lines for you, where `texts` leaves them out:
  `stings` gives `%s stings you for %d damage!`. A monster with a `weapon` needs all but `hit`
  written out.
- **A weapon's words** may be several with `|` between them, and one is picked at random.

What LOOK shows is `desc` for a monster, an item, a spell and a room. An item may have `more`
after it, laid out as written, and a spell's `look` is shown on somebody it's on.

## Areas

```text
R-S
|
c-c-c
|X  |
c-c T
  |
  Q
```

Rooms are at every other letter of every other row. Between them, `-`, `|`, `/`, `\` and `X`
are the ways, both ways. The legend says what each letter is. A letter with an `id` is one room;
one without is as many as you draw. `join` ties the area to a room of the game's own.

```json
"legend": {
  "c": {
    "name": "The Comb",
    "texts": ["Wax, floor to roof.", "Every cell here is full.", "Something has been scraping."],
    "details": ["It hums.", "Your boots stick."],
    "spawn": { "group": "Living", "levels": [2, 4], "most": 2 }
  },
  "s": { "like": "c", "tags": ["sticky"], "lair": "bees" },
  "T": { "id": "throne", "like": "c", "name": "The Throne", "desc": "She's bigger than you'd been told." }
},
"ways": { "#": { "door": { "lock": "locked", "key": "wax_key" } }, "h": { "hidden": true } },
"links": [
  { "from": "throne", "dir": "down", "to": "larder" },
  { "from": "throne", "dir": "up", "to": "other_pack:attic" }
]
```

- **`texts`** are shared out among a letter's rooms. No two rooms next to each other have the same one while there's
  another, and all are used before one is used twice. **`details`** are sentences to go after them: two rooms in three get
  one, or `detail_pct` in 100. Three texts and three details are nine rooms that read differently. A detail that would make
  a description too long for the game is left out.
- **`like`** starts from another letter: what this one doesn't say, that one does. Only its `id` isn't passed on.
- **`tags`** are words of your own. The game doesn't read them. Lua finds the rooms by them with `sm.area_rooms()`.
- **`peaceful`** is a room nobody may fight in: `true`, or the line for somebody who tries.
- **`ways`** gives a letter to a way that isn't plain, to draw where `-` or `|` would be. A `door` is one from both sides.
  A `hidden` way is hidden from the north or the west of it, and plain on the way back.
- **`links`** are ways that can't be drawn, like up and down. One may be a `door`, `hidden`, or taken by `words`, and may
  have `texts` of its own. The way back is made with it. A link to a room that isn't in this drawing (another area's,
  another pack's as `pack:room`, or the game's own as `1/47`) goes there only, and the other area links back.

**Where it is in the world** is for maps, like the studio's. The game doesn't read it. `x` goes
up to the east, `y` to the north and `z` upwards, and the Town Gates (1/1) are at 0, 0, 0.

```json
"at": [0, 0, -1],
"places": { "school": [1, 0, -2] }
```

- **`at`** is where the drawing's top left corner is. The drawing places every room from there, so
  most areas need nothing else.
- **`places`** is for rooms that are somewhere else, by their names: up a ladder, or down a slide.
  A room without an `id` has its area's name and its place in the drawing, `hollow_oak_1_2`.
- Two rooms may be in one place.

### A list of rooms

A road, or anything too big or too crooked to draw, is a list instead. An area may have both.

```json
"kinds": {
  "lane": {
    "name": "The Goat Lane",
    "desc": "Goats have been here, and mean to come back.",
    "ways": { "text": "The lane %s to the %s.", "verbs": ["runs", "goes on"] },
    "den": "goats"
  }
},
"dens": {
  "goats": { "monsters": [{ "monster": "goat", "weight": 3 }, { "monster": "billy_goat" }], "count": { "1": 2, "2": 1 }, "delay": 5 }
},
"rooms": [
  { "id": "town_gates", "stock": "1/1", "exits": { "north": "lane_1" } },
  { "id": "lane_1", "at": [0, 1, 0], "kind": "lane", "exits": { "south": "1/1", "north": "lane_2" } },
  { "id": "lane_2", "at": [0, 2, 0], "kind": "lane", "exits": { "south": "lane_1" }, "detail": "One of them has left a boot." }
]
```

- **`at`** is each room's own place in the world.
- **`exits`** are the ways out: a room of the pack's by name, or one of the game's by map and number, `"1/47"`. A way
  goes one way only, so the other room has the way back. A way may be more than a name: `to`, with `hidden`, or
  `words` that take you there (GO HOLE), with lines and Lua of its own.
- **`kind`** is a look many rooms share, from `kinds`. What a room says itself is used in place of its kind's.
- **`ways`** ends the description with the room's ways out, in the order of its `exits`. Hidden ways and those with
  words aren't in it.
- **`stock`** is one of the game's own rooms, changed: only what's given is different.
- **Who's there** is one of four. `lair` is one monster that comes back, or, with `monsters`, a lair that grows with the
  characters who walk in (below). `spawn` is whoever the game picks by level.
  `den` is a mixed company from the area's `dens`, and `arena` is a crowd that grows with the players in it.
- **`commands`** are words that work in that room only, like READ MAP or JUMP EAST.

`den`, `arena` and `commands` need the pack `commons`, 0.9.0 or later.

### A lair with a budget

```json
"lair": {
  "monsters": ["goat", { "monster": "billy_goat", "weight": 2, "most": 1 }],
  "budget": 120,
  "min": 1,
  "most": 2,
  "cooldown": 5,
  "window": 9,
  "auto": 35
}
```

The first character who walks in finds one or two of them, and those who follow bring more. Each takes its cost from the
budget, worked out from its hit points, armour and attacks, or given as `cost`. Nine seconds after the first, what's left of
the budget is gone. Five minutes after the first, it all starts again, and 35 times in 100 it fills around anybody still
there. Only `monsters` is needed: a budget that's left out is worked out from them.

- Rooms that share one name it: `"lair": "goats"`, from the area's `lairs`. Each has a budget of its own.
- `band` in place of `monsters` is a type and two `genindex`: `{ "group": "Group13", "levels": [2000, 2002] }`.
- It needs `commons` 0.10.0 or later, whose README has every field.

## Help pages

A topic says what it's about, and has a `text` of its own or a `page`:

```json
{
  "id": "armsman",
  "words": "Armsmen Armsman",
  "about": { "class": "armsman" },
  "page": {
    "title": "Armsmen",
    "text": ["Armsmen are the front-line fighters of any party.", "A second paragraph."],
    "stats": [{ "label": "Weapons", "value": "Anything heavy" }],
    "abilities": "Tactics, Maneuvers. (HELP TACTICS, HELP MANEUVERS)"
  }
}
```

- **`about`** is the race or the class it belongs with. A topic with a `text` may have one too, so the pack editor shows
  it beside the record.
- **`page`** is the box the game's own races and classes have. Its numbers come from the record itself, so they're never
  written twice. `title` is the record's name when it's left out, `stats` has words of your own in place of the worked
  out ones, and `abilities` what to say of them. Only `text` is needed.
- **It needs `help_format`** 0.2.0 or later in the pack's `depends`: that pack's Lua lays the page out. The race or class has to be a
  JSON record, of this pack or one it depends on.

## Editing by hand

Open this folder in VS Code: `.vscode/settings.json` gives each kind its schema, so it completes
field names, shows what each means and underlines mistakes. The server says where a mistake is
too:

```text
packs/demo_monster/items/x.json: line 1, column 19: unknown field `nmae`: did you mean `name`?
```

`cargo run -p silvermere-content --example records -- fmt <pack>` lays a pack's files out the way
an editor would write them, so git shows only what changed.
