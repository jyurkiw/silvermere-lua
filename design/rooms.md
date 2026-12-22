# Rooms, zones, room hooks and monsters

Status: **proposed** (2026-12-04). Nothing here is built yet.

- [Summary](#summary)
- [Why](#why)
- [How the arena works today](#how-the-arena-works-today)
- [Part 1: room definitions](#part-1-room-definitions)
- [Part 2: room hooks, room reads, wild spawns and room casts](#part-2-room-hooks-room-reads-wild-spawns-and-room-casts)
- [Part 3: the Newhaven arena from a module](#part-3-the-newhaven-arena-from-a-module)
- [Part 4: monster definitions](#part-4-monster-definitions)
- [Removing a pack](#removing-a-pack)
- [Pets and PvP](#pets-and-pvp)
- [Order of work](#order-of-work)
- [Later](#later)
- [Decisions](#decisions)

## Summary

- **`sm.define.room`** changes a room already in the world, or adds a new one. Like the
  other definitions it's applied at every start onto the records the world was read with,
  never written to the database, so a re-import can't lose it.
- **New zones** are whole new maps a pack claims by name (`sm.id.map`), with named rooms
  inside them, linked to the world by changing a stock room's exit.
- **Room hooks**: Lua functions run before and after anyone or anything enters or leaves a
  room, and on a room tick, set on one room or on a filtered set of rooms (a whole map, say).
  They're the MUD's collision volumes. Lua also gets the players and the wild monsters in a
  room, can spawn a wild monster, and can have a room cast a spell.
- **The Newhaven arena** is rebuilt by a module with those pieces, so pets stop blocking
  its spawns and its rules live in Lua where a module can change them.
- **`sm.define.monster`** adds new monsters, or changes stock ones, the way items are
  defined.

## Why

A Warden alone with its pet in the Newhaven arena gets no monsters. Fixing the spawn
count in the engine was turned down (silvermere-lua#27): rooms should be redefinable from a
module, and new zones need the same machinery anyway. This is the content overlay of the
old fork ([content-overlay.md](https://github.com/jyurkiw/silvermere/blob/main/design/content-overlay.md))
carried on to rooms and monsters, through the Lua definitions silvermere-lua already has.

## How the arena works today

An **Arena** room (room type 2) is a training room. The engine treats it three ways:

1. **Entry cap**: a player above the room's `maxlevel` can't walk in ("too far").
2. **Spawning**: on the 5-second spawn pass it rolls 90% (a Normal room 5%) to spawn
   one monster while the players in it outnumber the monsters in it. The monster comes
   from the room's area type (`mongroup`) and level band (`minlevel`-`maxlevel`, so
   `maxlevel` is both the entry cap and the top of the band), up to `maxmonsters`.
3. **No respawn delay**: it's the only room type that refills straight after a kill.

There are three, all on map 1: rooms 2150 and 2155 (Newhaven, Arena) and 2313 (Arena).
A pet is a monster in the room, so one player with a pet never outnumbers anything.

The Colliseum type (PvP rooms, safe when `arena_safe` is on, 118 rooms) is a different
thing and isn't touched here.

## Part 1: room definitions

### Changing a stock room

```lua
sm.define.room{
  change = { map = 1, room = 2150 },
  room_type = 'Normal',
  minlevel = 0, maxlevel = 0,     -- no stock spawning (see Part 3)
}
```

Only the fields named change. Rooms are changed by number only: room names aren't unique.

### New zones

A pack claims whole maps by name. `sm.id.map(name)` numbers the map in `ids.lock`, as
classes and spells are numbered, starting above the highest stock map (17 today). Rooms in
a new map are named; their numbers are given out per map, in `ids.lock` too, so they stay
the same from one start to the next.

```lua
local CAT = sm.id.map('newhaven-catacombs')

sm.define.room{
  id = 'gate', map = CAT,
  name = 'Catacombs, Gate',
  desc = { 'A rusted gate hangs open on one hinge.', '...' },
  light = -1,
  mongroup = 6, minlevel = 2, maxlevel = 4, maxmonsters = 2,
  exits = {
    north = 'hall',                                  -- a room of this map, by id
    up    = { map = 1, room = 2189 },               -- a room elsewhere
  },
}
```

A pack links its zone to the world by changing a stock room's exit:

```lua
sm.define.room{ change = { map = 1, room = 2189 }, exits = { down = { map = CAT, room = 'gate' } } }
```

`exits` changes only the directions it names; `north = false` removes an exit.

### Fields

Definable, by their record names:

- `name`, `desc` (up to 7 lines), `mapfile`
- `room_type` (by name), `flags` (by name), `light`, `shopnum`, `ganghouse`
- spawning: `mongroup`, `minlevel`, `maxlevel`, `genmonster`, `specmon`, `maxmonsters`,
  `regendelay`, `areamax`, `ctlroom`
- `roomspell`, `picktrap`, `cmdtext`, `protmsg`
- `deathroom`, `huproom`
- `placed` (placed items)
- `exits`
- `on`: the room's own hooks ([Part 2](#part-2-room-hooks-room-reads-wild-spawns-and-room-casts))

Not definable: the live state (monsters, floor items and coins, last kill, hidden slots
found, area count). It's kept apart from the room record already, saved by room key, so a
definition never touches it.

### Exits

Every exit type, all at once: plain exits, doors and locked doors with keys, level and
alignment gates, map changes, timed exits, cast and spell-trap exits, ability gates and
the rest. Each exit type's parameters are named, as `ExitParams` already names them, not
given as raw `par1`-`par4`.

### Checks

At definition time, as the other kinds are checked:

- a `change` names a room that exists; an `id` isn't defined twice;
- every exit leads to a room that exists, stock or defined by any pack loaded;
- names (room type, flags, exit types) are known; values are in range.

A failure stops the scripts loading with the pack and the room named, as other definition
errors do.

## Part 2: room hooks, room reads, wild spawns and room casts

### The hooks

| Hook | When | Can stop it |
|---|---|---|
| `before_enter` | something is about to come into the room | yes |
| `after_enter` | it has come in | no |
| `before_exit` | something is about to walk out | yes |
| `after_exit` | it has left, by any way | no |
| `tick` | each combat round, for each room the hook is on that has something in it | no |

**Everyone and everything** sets them off: players, monsters (pets included), a monster
spawning into the room and one despawning out of it. The hook is told **who or what** (its
id and kind) and the script works out the rest from the id with the `sm` calls it already
has.

```lua
-- ctx for enter and exit hooks
{
  who  = { kind = 'player' | 'monster', id = n },
  room = { map = m, room = r },
  from = { map = m, room = r } | nil,   -- enter: where it came from
  to   = { map = m, room = r } | nil,   -- after_exit: where it went
  how  = 'walk' | 'teleport' | 'mapchange' | 'death' | 'respawn' | 'login' | 'logout'
       | 'spawn' | 'despawn' | 'follow' | 'summon',
  dir  = 'north' | ... | nil,           -- a walk's direction
}
```

- **Enter** runs where every arrival already passes (`set_user_location` for players, the
  monster's move and spawn for monsters), so a teleport, a map change and a respawn are
  all seen, not only walks. The Arena level cap is checked at the same point today.
- **`before_enter` returning false** refuses the arrival, with a line for a player
  (`return false, 'The gate is barred.'`). An arrival that can't be refused (a death's
  respawn, a login into the saved room) still runs `before_enter`, but its answer is
  ignored, and `ctx.forced` is true.
- **`before_exit` can stop a walk out** (the player stays put, with the line given). The
  other ways out can't be stopped; they run `after_exit` only.
- **`tick`** runs on the combat round, whatever the server's `sec_energy` is set to, once
  per room the hook is on that has a player or a monster in it. An empty room isn't
  ticked.
- A hook that moves something sets off that room's hooks in turn; past a depth of 8 the
  move goes ahead without hooks and the server logs it, so two rooms bouncing a player
  between them can't hang it.

### Where hooks are set

**On a room**, in its definition: `sm.define.room{ change = ..., on = { tick = fn, ... } }`.

**On a filtered set of rooms**, with a filter the engine applies before any Lua runs:

```lua
sm.room.on('after_enter', { map = CAT }, function(ctx) ... end)
sm.room.on('tick', { map = 1, rooms = { 2150, 2155 } }, arena_tick)
sm.room.on('before_enter', { map = CAT, room_type = 'Lair', who = 'player' }, fn)
```

- **A filter is required**, and it must name at least a map (`map`, or `maps = { ... }`).
  There's no hook on every room in the world.
- More filters: `rooms` (a list in those maps), `room_type`, `who` (`'player'` or
  `'monster'`).
- At start the filters are turned into a table of room → hooks, so a move costs one
  lookup, and rooms with no hooks pay nothing more.
- Finer choices (only rooms with a tag, only at night, only for one class) are the
  script's own, inside the hook, or done with room definitions and script loops.

### Room reads

- `sm.room.players(map, room)`: the players in a room.
- `sm.room.monsters(map, room)`: the **wild** monsters in a room. Pets are left out.

### Wild spawns

`sm.room.spawn(map, room, { group = 6, minlevel = 1, maxlevel = 3, no_delay = true })`
spawns a wild monster through the same generator the spawn pass uses, so the room's
`maxmonsters`, its controlling room's area cap and each monster's alive limit still apply.
`monster = n` names one monster instead of a group and band. `no_delay` skips the respawn
delay, as an Arena room does; nothing else is skipped. `crowd = true` skips the room's
`maxmonsters`, for a monster that joins a fight in a full room. Today Lua can spawn only owned
monsters (pets). The spawn runs the room's enter hooks with `how = 'spawn'`.

### Room casts

`sm.room.cast(map, room, spell, target)` has the room cast a spell on a player or a monster
(`target = { kind = 'player' | 'monster', id = n }`). It goes through the engine's room
casting path, the one stock room spells, spell traps and trapped locks use, so resistance,
items that negate the spell, the messages and the effects are the same as a stock room
spell's. With hooks this covers what a scripted room spell would: the hook chooses when to
cast and at whom.

## Part 3: the Newhaven arena from a module

A module (in silvermere-modules) redefines rooms 2150 and 2155:

- **room type Normal, `minlevel` and `maxlevel` 0**: the stock spawn passes make nothing
  in a room with no level band and no named monster, so only the script spawns there;
- **the entry cap** is a `before_enter` hook, so it holds for teleports as well as walks;
- **the spawning** is a `tick` hook:

```lua
local CAP = { [2150] = 3, [2155] = 1 }

sm.room.on('before_enter', { map = 1, rooms = { 2150, 2155 }, who = 'player' }, function(ctx)
  local p = sm.player(ctx.who.id)
  if p.level > CAP[ctx.room.room] then return false, 'You are too experienced for the arena.' end
end)

sm.room.on('tick', { map = 1, rooms = { 2150, 2155 } }, function(ctx)
  local m, r = ctx.room.map, ctx.room.room
  for _ in ipairs(sm.room.players(m, r)) do            -- one roll per player, as stock
    if #sm.room.players(m, r) > #sm.room.monsters(m, r) and math.random(1, 100) <= 90 then
      sm.room.spawn(m, r, { group = 6, minlevel = 1, maxlevel = CAP[r], no_delay = true })
    end
  end
end)
```

The rules are then the module's to change: a different chance, a pet counting as half a
player, a custom monster once Part 4 is in.

**Differences from stock**, to check in testing: the tick runs on the combat round, not
the 5-second spawn pass.

Room 2313 stays a stock Arena. It's part of the Silvermere PvP arena, not a training room
like Newhaven's, so the module leaves it alone.

## Part 4: monster definitions

`sm.define.monster` adds a monster (`id`, copied `like` a stock one) or changes one
(`change = n`), naming only the fields it sets:

- name, description (4 lines), type, level, gender, alignment, undead
- `group` (area type) and `genindex` (place in a level band), so rooms can spawn it
- hit points, energy, regeneration, armour class, damage resistance, magic resistance,
  backstab defence
- experience, coins, how many may be alive, the unique's respawn hours
- attacks (kind, accuracy, chance, damage range, energy, hit spell, messages)
- abilities, carried items (with chances), spells (with chances and levels)
- messages and text: arrival, death, talk, random lines (by `sm.id.message` /
  `sm.id.text`, which already exist), death and creation spells

Spells, messages and text a monster uses can come from its own pack or a dependency pack.

The monsters are added to the world's records before the world is built, so the spawn
lookup includes them with no change to it. Their live counts (alive now, killed at) are
saved apart from the record, as stock monsters' are.

### Monster casts

Players' casts already have Lua hooks: `cast` before (change the chance and energy, follow
with a blow, cancel) and `cast_done` after (the outcome, damage, a kill). A player spell
with a Lua effect is a defined spell plus a `cast_done` hook. Monsters' casts have none, so
a defined monster casting a pack's spell wouldn't run its Lua. This part adds
`monster_cast` and `monster_cast_done`, with the caster, the target, the spell and the
outcome, as the player hooks have.

## Removing a pack

Uninstalling a pack that defines rooms or monsters is **at the admin's risk**: the docs
say to start a new server if a pack must really go. What the engine does at the next start:

- a character whose saved room no longer exists is moved to its alignment's respawn room
  (`reinc_room`, or `evil_reinc_room` for an outlaw);
- the floor items and coins of rooms that no longer exist are deleted;
- active monsters in rooms that no longer exist, or of monsters that no longer exist, are
  dropped (rooms: built, `settle_scripted` in `monsters/active.rs`);
- each of these is logged.

## Pets and PvP

A pet can't attack a player today (`set_target` takes only a wild monster for a pet), and a
death in a safe Colliseum costs nothing whoever lands the blow (the check is the room's, in
`check_kill_user`). If pets ever fight players, the attacker's side, the PvP level range and
evil points that today are checked only for a player's own attack, must be applied for the
pet's owner. Noted in [pets.md](pets.md#later) and in the Warden's design.

## Order of work

Small stacked PRs, each tested with mutation checks:

1. Room changes: `sm.define.room{ change = ... }`, the fields, checks, applying them at
   start.
2. Exits: every exit type, with its named parameters.
3. New zones: `sm.id.map`, room ids per map, new rooms getting their live state.
4. Removing a pack: the start-up clean-up above.
5. Room reads, wild spawns and room casts: `sm.room.players` / `.monsters` / `.spawn` /
   `.cast`.
6. Room hooks: enter and exit for players, then for monsters (moves, spawns, despawns),
   then `tick`, then the filtered `sm.room.on`.
7. The Newhaven arena module, in silvermere-modules, with a tutorial page.
8. Monster definitions: the record; then attacks, abilities, items and spells; then the
   monster cast hooks; then the start-up clean-up for monsters.
9. Docs: the mdBook reference pages and tutorials for each piece as it lands.

## Later

- **A spell filter on the cast hooks**: `cast`, `cast_done` and the monster cast hooks
  run every hook on every cast today. Casts are rare next to moves, so that's cheap, but
  a filter by spell (as room hooks filter by map) keeps a pack's hooks to its own spells
  as packs pile up.
- **Item hooks**: an item dropped into or taken from a room.

## Decisions

1. Room and spell definitions in a module, not an engine change (silvermere-lua#27 closed).
2. Removing a pack: characters go to their alignment's respawn room, floor items in removed
   rooms are deleted, uninstall at your own risk.
3. New monsters come after rooms and room hooks; the first zones use stock monsters.
4. Monsters, rooms and spells all go through the same Lua definitions, so a pack's monster
   can use spells from its own pack or a dependency.
5. Room hooks fire for everyone and everything (players, monsters, pets, spawns), and pass
   who or what by id; the script works out the rest.
6. The room tick runs on the combat round, as the server sets it.
7. Hooks on many rooms go through `sm.room.on` with a filter the engine applies, at least a
   map; there's no unfiltered hook on every room.
8. Every exit type is definable from the first exit PR, not added as zones need them.
9. Room 2313 (the Silvermere PvP arena) stays a stock Arena; only the Newhaven arena rooms
   are rebuilt.
