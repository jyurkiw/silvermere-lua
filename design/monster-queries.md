# Finding monsters, and reading a kind's record

Status: **proposed** (2026-12-25), for [issue #164](https://github.com/jyurkiw/silvermere-lua/issues/164). `sm.monster_kind` is built (2026-12-28), with `attacks` and `spells`, which lairs with a budget needed, and `sm.monster_pool`. The rest isn't.

- [Summary](#summary)
- [What's there today](#whats-there-today)
- [A kind's record](#a-kinds-record)
- [A live monster's own fields](#a-live-monsters-own-fields)
- [Finding live monsters](#finding-live-monsters)
- [What it costs](#what-it-costs)
- [Leaders and followers](#leaders-and-followers)
- [Why not mod queries](#why-not-mod-queries)
- [Order of work](#order-of-work)
- [Questions](#questions)

## Summary

- **`sm.monster_kind(n)`** reads a kind's record, whether or not one is alive.
- **`m.alignment`, `m.followpct`, `m.grouprole`, `m.group`, `m.maxfollow` and `m.awake`** join the fields of a live monster.
- **`sm.monsters{ ... }`** finds live monsters by kind, name, map, room and owner, anywhere in the world. Every live monster can be found, not only those in the active-monster cache.
- All three only read. The stock game is unchanged.

## What's there today

| Call | What it finds |
|---|---|
| `sm.monster(id)` | one live monster, by its active number |
| `sm.room.monsters(map, room)` | the wild ones in a room |
| `p:monsters_here()` | the ones in the player's room |
| `p:pets()` | what a player owns |
| `sm.monster_list()` | how full the cache is: numbers, no monsters |

None finds a monster by kind or name, and none reads a kind with nothing alive. The Harrier
pack ships a list of 155 kind numbers for that reason, to know which monsters are good. It
misses a good monster another pack defines.

## A kind's record

`sm.monster_kind(n)` answers a read-only handle, or nil when the world has no such kind. `n`
is a number, so `sm.id.monster('...')` works. A field is spelled as `sm.define.monster` takes
it, with the same words for its values:

| Field | |
|---|---|
| `number`, `name`, `level`, `exp`, `maxhp`, `hpregen`, `energy` | |
| `ac`, `dr`, `magicres`, `bsdefense` | |
| `alignment` | `'Good'`, `'Chaotic Evil'`, ... |
| `montype` | `'Lair'`, `'Wanderer'`, ... |
| `group`, `grouprole`, `maxfollow` | `grouprole` is `'Solo'`, `'Leader'`, `'Follower'` or `'Stationary'` |
| `followpct`, `charmlvl`, `charmres` | |
| `undead` | `true` or `false` |
| `maxalive`, `regenhrs`, `genindex` | |
| `alive` | how many of it count toward `maxalive` now. Pets don't |

- **A pack's kind reads the same as a stock one**, since both are in the same table.
- **Attacks, spells, items and messages are left out** until a pack needs them. They're lists,
  and a shape once shipped has to stay.
- **An unknown field is an error**, not nil, so a typing mistake shows.
- A handle keeps only the number and reads when asked, so a content reload shows at once.
- **Lowest tier: Blow.** It's one lookup.

## A live monster's own fields

A spawn copies some of its kind's values, and the copy is what the game then uses. So a live
monster is asked about itself, and its kind only for what it has no copy of:

| Field | Read from |
|---|---|
| `m.alignment`, `m.followpct`, `m.grouprole` | the monster |
| `m.group`, `m.maxfollow` | its kind |
| `m.awake` | the active-monster cache: whether it's in it now, so whether it moves and heals |

`m:kind()` is short for `sm.monster_kind(m.number)`. The older `m.regenhrs`, `m.charm_level`,
`m.undead` and `m:level_value()` stay as they are.

## Finding live monsters

`sm.monsters{ ... }` returns a list of handles that match everything given, and whether there
were more:

| Field | Matches |
|---|---|
| `number` | its kind, or a list of kinds |
| `name` | the start of its name or of a word in it, any case, as ATTACK matches |
| `map`, `room` | where it is. `room` needs `map` |
| `owned` | `true` for pets only, `false` for wild only. Left out, both |
| `limit` | the most to return: 50 when left out, at most 500 |

```lua
local boss = sm.monsters{ number = sm.id.monster('orc_war_shaman') }[1]
local orcs, more = sm.monsters{ name = 'orc', map = 18, owned = false }
```

- **At least one of `number`, `name` or `map` is required.** An empty search is an error, and
  so are an unknown field, an empty `name` and a `limit` out of range.
- **No `id` field**, unlike the sketch in the issue: `sm.monster(id)` does that already.
- **`name` is the name it's shown by**, as players see it and as ATTACK matches, so a pet with
  a name of its own is found by that one. `number` finds a kind whatever its monsters are
  called.
- **The whole world may be searched by name.** The cost allows it (below), and a sysop's
  command to find a monster needs it.
- **The order is by active number**, lowest first, so the same world gives the same list. In a
  search with `room` it's the room's own order, as `sm.room.monsters` has it.
- **A dead or despawned monster isn't found.** Its record is gone.

**What's searchable.** Every live monster. The engine keeps all their records in memory from
start-up. The cache decides only which of them act, so a monster outside it stands still, but
its place and hit points are known. A search **looks without touching the cache**: finding a
monster doesn't wake it, and can't push another out.

Two things a script should know, for the docs:

- **A monster nobody has met may not exist yet.** A lair fills as a player walks in, or at the
  regular fill. "No boss found" can mean dead, or not spawned yet. `sm.monster_kind(n)` has
  `maxalive` and `alive` but doesn't tell the two apart.
- **One outside the cache isn't healing.** `m.awake` says so.

## What it costs

A search with `room` reads that room's own list. Any other is a scan of every live monster. The
scan was timed in a release build, on a desktop PC that was busy with other work, as the best of
200 runs. It doesn't include making the Lua handles:

| Live monsters | By kind | By name | By map, then name |
|---|---|---|---|
| 300 | 0.3 µs | 4.5 µs | 0.5 µs |
| 2,000 | 2.4 µs | 29 µs | 3.4 µs |
| 10,000 | 14 µs | 77 µs | 18 µs |
| 30,000 | 46 µs | 220 µs | 40 µs |

- **No index is needed.** Even a world of 30,000 live monsters is searched by name in under a
  quarter of a millisecond. An index by kind or map would have to be kept right at every spawn,
  move and death, to save microseconds.
- **The scan checks the cheap fields first:** kind, map and owner, then the name.
- **Tiers:** a search with `room` is Blow, like `sm.room.monsters`. Any other is **Action**, so
  no pack scans the world on every blow of a fight.
- **The time inside a call isn't in a script's instruction budget**, which counts only Lua. So
  each scan also charges the budget one instruction for every 10 monsters it looked at. A script
  that searches the world in a loop is then stopped like any other that runs too long.
- **`limit`** bounds the handles made, and `more` says when it cut the list.

## Leaders and followers

The game keeps no record of who leads whom. A follower walks after a leader only when all of
this holds:

- both are in the same room;
- both kinds have the same `group`;
- the one leading has the role `Leader`, and a leader follows only a leader of higher level;
- the leader's `maxfollow` isn't used up.

With the fields above a pack can work this out, so the engine gets no `m:leader()`. The rule
goes in the commons pack, as `commons.group.leader(m)` and `commons.group.followers(m)`, over
`sm.room.monsters`. That follows [script-library.md](script-library.md): the engine keeps the
primitives.

## Why not mod queries

[mod-queries.md](mod-queries.md) is about a pack asking questions of **its own** data, with
joins, over 100,000 rows, in a database of its own. It's shelved because of what that needs:
size limits, checks that a query has an index, a second SQLite library. This is one fixed
question about records the engine already has in memory, with no SQL and nothing stored. It
neither needs mod queries nor stands in their way.

## Order of work

1. **`sm.monster_kind`, `m:kind()` and the new fields.** Useful alone, and the smaller piece. Tests:
   a stock kind and a pack's kind, every field spelled as `sm.define.monster` takes it, an
   unknown kind, an unknown field, a live monster whose alignment differs from its kind's.
2. **`sm.monsters`.** Tests: each field alone and together, no match, `limit` and `more`, each
   error, pets left out by `owned = false`, a dead and a despawned monster, a monster outside the
   cache found and still outside it afterwards, the tiers and the budget.
3. **In silvermere-modules:** `commons.group`, then the Harrier reads `m.alignment` in place of
   its list, and its shot at a follower can bring the leader.

1 and 2 are one pull request each here, with their entries in `docs/scripting.md`.

## Questions

1. **Is searching the whole world by name all right?** The design says yes, from the Action
   tier up.
2. **Should a sysop's find command be stock?** The design says no: it's a few lines in a pack
   (`#find orc`).
3. **Is 50 a good default for `limit`?** Enough for "is the boss alive" and for a map's guards.
   Counting a common kind needs a higher one, or `sm.monster_kind(n).alive`.
