# Rooms, zones, scripted spells and monsters

Status: **proposed** (2026-12-04). Nothing here is built yet.

- [Summary](#summary)
- [Why](#why)
- [How the arena works today](#how-the-arena-works-today)
- [Part 1: room definitions](#part-1-room-definitions)
- [Part 2: scripted spells, room reads and wild spawns](#part-2-scripted-spells-room-reads-and-wild-spawns)
- [Part 3: the Newhaven arena from a module](#part-3-the-newhaven-arena-from-a-module)
- [Part 4: monster definitions](#part-4-monster-definitions)
- [Removing a pack](#removing-a-pack)
- [Pets and PvP](#pets-and-pvp)
- [Order of work](#order-of-work)
- [Open questions](#open-questions)
- [Decisions](#decisions)

## Summary

- **`sm.define.room`** changes a room already in the world, or adds a new one. Like the
  other definitions it's applied at every start onto the records the world was read with,
  never written to the database, so a re-import can't lose it.
- **New zones** are whole new maps a pack claims by name (`sm.id.map`), with named rooms
  inside them, linked to the world by changing a stock room's exit.
- **Scripted spells**: `sm.define.spell` takes a Lua function that runs when the spell is
  cast. Lua gets the players and the wild monsters in a room, and can spawn a wild monster.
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
  roomspell = sm.id.spell('newhaven-arena'),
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

Not definable: the live state (monsters, floor items and coins, last kill, hidden slots
found, area count). It's kept apart from the room record already, saved by room key, so a
definition never touches it.

### Exits

There are about 30 exit types. The first version takes:

- plain exits;
- doors and locked doors, with keys;
- level gates (`Level`: a minimum and maximum player level);
- map changes.

The others come as zones need them. Each exit type's parameters are named, as
`ExitParams` already names them, not given as raw `par1`-`par4`.

### Checks

At definition time, as the other kinds are checked:

- a `change` names a room that exists; an `id` isn't defined twice;
- every exit leads to a room that exists, stock or defined by any pack loaded;
- names (room type, flags, exit types) are known; values are in range.

A failure stops the scripts loading with the pack and the room named, as other definition
errors do.

## Part 2: scripted spells, room reads and wild spawns

### Scripted spells

`sm.define.spell` takes `cast`, a Lua function run when the spell is cast:

```lua
sm.define.spell{
  id = 'newhaven-arena', like = 1,
  name = 'Arena Bell',
  cast = function(ctx)   -- ctx.room = { map, room }; ctx.target = the player
    ...
  end,
}
```

The first version calls `cast` only when a **room** casts the spell: on the medium pass,
every 6 seconds, once for each player in the room (the spawn pass also rolls once per
player). A room spell with no `cast` works as it does today.

### Room reads

- `sm.room.players(map, room)`: the players in a room.
- `sm.room.monsters(map, room)`: the **wild** monsters in a room. Pets are left out.

### Wild spawns

`sm.room.spawn(map, room, { group = 6, minlevel = 1, maxlevel = 3, no_delay = true })`
spawns a wild monster through the same generator the spawn pass uses, so the room's
`maxmonsters`, its controlling room's area cap and each monster's alive limit still apply.
`monster = n` names one monster instead of a group and band. `no_delay` skips the respawn
delay, as an Arena room does; nothing else is skipped. Today Lua can spawn only owned
monsters (pets).

## Part 3: the Newhaven arena from a module

A module (in silvermere-modules) redefines rooms 2150 and 2155:

- **room type Normal, `minlevel` and `maxlevel` 0**: the stock spawn passes make nothing
  in a room with no level band and no named monster, so only the script spawns there;
- **the entry cap moves to the way in**: the entrance exits become Level exits with the
  old caps (3 and 1);
- **`roomspell`** is the arena spell:

```lua
cast = function(ctx)
  local m, r = ctx.room.map, ctx.room.room
  if #sm.room.players(m, r) > #sm.room.monsters(m, r) and math.random(1, 100) <= 90 then
    sm.room.spawn(m, r, { group = 6, minlevel = 1, maxlevel = 3, no_delay = true })
  end
end
```

The rules are then the module's to change: a different chance, a pet counting as half a
player, a custom monster once Part 4 is in.

**Differences from stock**, to check in testing: the spell runs every 6 seconds, not 5,
and a Level exit stops a walk in but not a teleport (the Arena cap checked every way in).
Room 2313 stays a stock Arena unless the module redefines it too.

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

## Removing a pack

Uninstalling a pack that defines rooms or monsters is **at the admin's risk**: the docs
say to start a new server if a pack must really go. What the engine does at the next start:

- a character whose saved room no longer exists is moved to its alignment's respawn room
  (`reinc_room`, or `evil_reinc_room` for an outlaw);
- the floor items and coins of rooms that no longer exist are deleted;
- active monsters in rooms that no longer exist, or of monsters that no longer exist, are
  dropped;
- each of these is logged.

## Pets and PvP

A pet can't attack a player today (`set_target` takes only a wild monster for a pet), and a
death in a safe Colliseum costs nothing whoever lands the blow (the check is the room's, in
`check_kill_user`). If pets ever fight players, the attacker's side, the PvP level range and
evil points that today are checked only for a player's own attack, must be applied for the
pet's owner. Noted in [pets.md](pets.md#later) and in the Warden's design.

## Order of work

Small stacked PRs, each tested with mutation checks:

1. Room changes: `sm.define.room{ change = ... }`, the fields, `exits` (plain, doors, keys,
   Level, map change), checks, applying them at start.
2. New zones: `sm.id.map`, room ids per map, new rooms getting their live state.
3. Removing a pack: the start-up clean-up above.
4. Scripted spells (room casts) and `sm.room.players` / `.monsters` / `.spawn`.
5. The Newhaven arena module, in silvermere-modules, with a tutorial page.
6. Monster definitions: the record; then attacks, abilities, items and spells; then the
   start-up clean-up for monsters.
7. Docs: the mdBook reference pages and tutorials for each piece as it lands.

## Open questions

1. **Scripted spells cast by players and monsters.** The first version runs `cast` only for
   room casts. Should a player or monster casting a scripted spell run it too (later), or
   should such spells be room-only?
2. **The rest of the exit types**: added as zones need them, or all at once?
3. **Room 2313**: rebuild it with the Newhaven rooms, or leave it a stock Arena?

## Decisions

1. Room and spell definitions in a module, not an engine change (silvermere-lua#27 closed).
2. Removing a pack: characters go to their alignment's respawn room, floor items in removed
   rooms are deleted, uninstall at your own risk.
3. New monsters come after rooms and scripted spells; the first zones use stock monsters.
4. Monsters, rooms and spells all go through the same Lua definitions, so a pack's monster
   can use spells from its own pack or a dependency.
