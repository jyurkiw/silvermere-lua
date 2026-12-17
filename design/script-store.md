# The script data store: saved values with lists and tables, per pack, per character and world-wide

Status: **approved** (2026-12-02), with the proposed answers to every decision below. Extends `sm.saved` so scripts can keep real data
(lists, nested tables) for a character and for the whole world, with each pack's keys
kept apart. Pets, quests, extra equipment slots, world events and currencies all need
it, which is why it comes before them.

- [Why](#why)
- [Today](#today)
- [What scripts get](#what-scripts-get)
- [Values](#values)
- [Packs and their keys](#packs-and-their-keys)
- [Limits](#limits)
- [Storage](#storage)
- [Order of work](#order-of-work)
- [Not in this design](#not-in-this-design)
- [Decisions](#decisions)

## Why

A pet needs its monster number, name, hit points and the commands it knows. A quest
needs the steps done and the items handed in. A world event needs its progress shared by
everyone. Today a script can keep one string, number or boolean per key, for one
character, so all of these would have to be packed into strings by hand.

## Today

`sm.saved(p)` is a table kept with the character across logoffs:

```lua
sm.saved(p).tactic = 'Aggressive'
local t = sm.saved(p).tactic   -- 'Aggressive', even after a restart
```

- **Values:** strings, numbers and booleans, encoded as a type letter and text (`sAggressive`, `i12`, `f1.5`, `b1`), at most 4096 bytes. Keys are 1-64 characters.
- **Where:** the `script_state` table (migration `1000`), one row per account and key. An account has one character, so this is per character. Deleting the account deletes its rows.
- **How:** every row is read into the world at start (`World::script_state`). Reads come from memory. A change is written back one key at a time through the same write-behind the server uses for characters (`Write::ScriptState`). Writing is an Action-tier call, so it isn't allowed in hooks that run on every blow.
- **Keys aren't scoped:** two scripts that both use `tactic` share it. The Armsman uses `sm.saved(p).tactic`.

## What scripts get

```lua
-- a character's values, as today, now holding tables
local s = sm.saved(p)
s.pet = { monster = 'wolf', name = 'Grey', hp = 30, knows = { 'attack', 'stay' } }
print(s.pet.name)                 -- Grey

-- values shared by the whole world
local w = sm.saved_world()
w.harvest = { day = 3, pumpkins = 117, top = { 'Gorin', 'Kai' } }

-- another pack's values, read-only
local stdlib = sm.saved_world('stdlib')
```

- **`sm.saved(p)`** is unchanged for scalars. It now also takes the values below.
- **`sm.saved_world()`** is the same for world-wide values, kept in a new table.
- **Reading gives a copy.** `s.pet.hp = 25` changes the copy only, and nothing is saved. To save it, assign the value back. `s:update(key, fn)` reads, calls `fn` with the copy, and saves what `fn` returns:

  ```lua
  s:update('pet', function(pet) pet.hp = pet.hp - 5; return pet end)
  ```

  Copies keep the store simple and the saves explicit: a script can't half-change a value, and every save is one write. Tables that saved themselves when changed, at any depth, would hide a database write behind every assignment.
- **Iterating:** `s:keys()` lists the pack's keys for that character (or the world), in order.
- **The other `sm.saved(p)` methods** (`update`, `keys`) are reserved names: a key can't be `update` or `keys`.

## Values

Anything that maps onto JSON:

| Lua | Saved as |
|---|---|
| `nil` | removes the key |
| boolean, string | itself |
| integer | a JSON integer; read back as an integer |
| float | a JSON number with a `.` or exponent (`1.0`, `2.5e-3`); read back as a float. NaN and infinities are refused |
| a list (keys `1..n`, no gaps) | a JSON array |
| a table with string keys | a JSON object |
| an empty table | `[]`, read back as an empty table |

Refused, with an error naming the key: functions, userdata, handles (a player or monster
handle: save its id instead), tables with both kinds of key or with gaps, cycles, nesting
deeper than 16, and non-string keys other than a list's.

**Encoding:** the existing type letters stay, and tables get a new one, `j`, followed by
the JSON text (`j{"name":"Grey","hp":30}`). Old rows read exactly as before, so nothing
needs migrating. The encoding and decoding are done in Rust (`serde_json`) rather than in
the Lua prelude, so the limits are checked in one place and can't be worked around.

## Packs and their keys

A pack's keys are its own, like its record names
([script-packs.md](script-packs.md#names-and-numbers)). In the `armsman` pack,
`sm.saved(p).tactic` is stored as `armsman:tactic`. A loose script's keys stay bare.

- **Another pack's values** are readable by name, `sm.saved(p, 'stdlib')` and `sm.saved_world('stdlib')`, but not writable. A pack that wants others to change its values offers functions to do it.
- **Moving into a pack keeps the values.** The first time a pack reads a key it has no value for, and the bare key has one, the pack takes it over, as with record names. So the Armsman's players keep their chosen tactic now that the Armsman is a pack. A bare key that a loose script still uses (writes) in this run stays with it.
- **Which pack is calling** is worked out at each call, from the file on the stack, as `sm.id` does. A library function that saves values for its caller would save them under the library's pack. That's the same question script libraries raise ([lua-integration-plan.md](lua-integration-plan.md#later-script-libraries)), and the answer should be the same for both.
- **`scripts remove`** leaves a pack's values in place, as it leaves its numbers, so a reinstall finds them. A later `--purge` could delete them.

## Limits

Set in `[scripts.store]` in silvermere.toml, like the budgets:

| Key | Default | What it limits |
|---|---|---|
| `value_kb` | 64 | one value, encoded |
| `character_kb` | 256 | all of one pack's values for one character |
| `world_kb` | 4096 | all of one pack's world-wide values |

A write past a limit fails with an error naming the key and the limit, and changes nothing.
Keys stay 1-64 characters, not counting the pack's name.

Everything is held in memory, as `sm.saved` is today. The defaults keep a server with a
few thousand characters and a handful of packs well under 100 MB at worst. The sysop can
raise them.

## Storage

- **Character values** stay in `script_state`, with the `j` letter for tables. No migration.
- **World values** get a new table, in migration `1001_script_world_state` (SQLite and PostgreSQL), numbered clear of upstream like `1000`:

  ```sql
  CREATE TABLE script_world_state (
      key   TEXT PRIMARY KEY,   -- the pack's name and the script's key: 'harvest:day'
      value TEXT NOT NULL       -- the encoded value
  );
  ```

- Both are read whole at start and written back one key at a time through the write-behind (a new `Write::ScriptWorldState` beside `Write::ScriptState`). A crash loses the same few seconds of writes it would lose of a character's.
- The engine runs scripts on its one thread, so there are no races between two scripts writing the same key.
- `docs/schema.md` is regenerated for the new table.

## Order of work

Each step is a small PR with its own tests.

1. **Tables in `sm.saved`:** the `j` encoding, done in Rust, with the value rules and `value_kb`. Copies on read, `update` and `keys`.
2. **Pack keys:** scoping by the calling pack, reading another pack's values, and taking over bare keys. Tests move a loose script's values into a pack.
3. **World values:** migration `1001`, `sm.saved_world()`, `Write::ScriptWorldState`, and `docs/schema.md`.
4. **The size limits** in `[scripts.store]`, with `docs/config.md` and `docs/scripting.md`.

## Not in this design

- **Per-item values.** A stock item is an item number and its uses left; two swords of the same kind can't be told apart, so there's nowhere to keep "this sword has +2 fire". That needs item instances in the engine, a design of its own.
- **Per-room values.** World values keyed by room (`'room:3:1204'`) cover most uses until there's a reason for more.
- **Queries across characters**, such as "every character with a pet". A leaderboard or an index is kept as a world value by the script that needs it, or in a pack's own tables ([pack tables](https://github.com/jyurkiw/silvermere-modules/blob/main/systems/pack_tables/design/pack_tables.md)).
- **Tables of a pack's own**, beside silvermere's: designed in [pack tables](https://github.com/jyurkiw/silvermere-modules/blob/main/systems/pack_tables/design/pack_tables.md), in silvermere-modules.
- **Admin views.** The admin API doesn't show script values yet. A read-only endpoint is a natural later step.

## Decisions

Settled as proposed:

1. **Names:** `sm.saved(p)` and `sm.saved_world()`, keeping today's name.
2. **Copies on read**, with `update` for changes, rather than tables that save themselves when changed.
3. **Other packs' values are read-only.** A pack that wants others to change its values offers functions to do it.
4. **The limits' defaults:** 64 KiB a value, 256 KiB per pack per character, 4 MiB per pack world-wide.
