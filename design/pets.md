# Pets: the engine pieces

Status: **proposed** (2026-12-02). The general pieces a pack needs to turn a live monster
into a pet: a real monster with an owner, its own hit points, and simple loyal behaviour.
No pet rules live here. Taming, names, messages and which monsters may become pets belong
to the packs (silvermere-modules: `pets` and `warden`). This replaces the outline in
[lua-integration-plan.md](lua-integration-plan.md#lua-point-one-pets).

- [Summary](#summary)
- [What a pet is to the engine](#what-a-pet-is-to-the-engine)
- [Going where the owner goes](#going-where-the-owner-goes)
- [Fighting](#fighting)
- [Players and pets](#players-and-pets)
- [Stat bonuses](#stat-bonuses)
- [Staying active](#staying-active)
- [Saving and coming back](#saving-and-coming-back)
- [What scripts get](#what-scripts-get)
- [Order of work](#order-of-work)
- [Later](#later)
- [Decisions](#decisions)

## Summary

- **A pet is an ordinary active monster with an owner.** It keeps its stock record (hit
  points, attacks, armour) and can be killed like any monster. The stock charm spells are
  untouched; scripted pets don't use their state.
- **It goes where its owner goes**, through any exit, teleport or map change, ignoring the
  rules that keep wild monsters in place.
- **It fights on its owner's side**: it attacks what the pack tells it to, and a monster it
  attacks fights back at it.
- **Players can't attack pets.** Not yet: it raises too many questions for now.
- **A kill by a pet counts as its owner's kill**, experience included.
- **It never drops out of the active set**, so it keeps acting with nobody else around.
- **It leaves with its owner** at logoff and comes back at login. The pack saves what it
  needs in a store.

## What a pet is to the engine

An active monster gets an **owner**: a character, or none for a wild monster. Owned
monsters are on their owner's side ([Fighting](#fighting)).

What an owned monster does differently:

| Rule | Wild monster | Owned monster |
|---|---|---|
| Moves | wanders, hunts, follows a group leader | only with its owner |
| Exits it can take | not item, toll, hidden, spell, map-change or remote exits; keeps to its room group | whichever its owner just took |
| Who it attacks | players, by the stock choice | only what a script tells it to |
| Spawn counts | counts toward its kind's `maxalive` and the room's `maxmonsters` | counts toward neither, so the room spawns another wild one |
| Loot and experience when killed | stock drops, experience to the killer | nothing: no drops, no experience |
| Items | stock monsters carry and drop items | none: it can't be given anything or have anything taken |
| Active-monster cache | comes and goes | pinned ([Staying active](#staying-active)) |
| Room spells | never cast on monsters, in stock | the same: pets aren't hurt by room spells |

**The display name** can be set by a script: "Fang" in the room line, in arrivals and
departures, and in its combat lines, with its kind where it reads well ("Fang, the giant
rat"). The stock record's name is unchanged.

## Going where the owner goes

When the owner leaves a room, the pet follows through the same exit, straight after the
owner's own arrival line. It ignores the gates a wild monster has:

- **exits that need an item**, such as the pits in the Black House that need a rope and
  grapple, and toll, hidden, spell, map-change and remote exits;
- **the room-group rule** that keeps monsters to their own rooms;
- **holds and slows on movement**: a pet that can't keep up would be left behind.

When the owner is moved by anything else (a teleport, a room spell, a map change, a
summons), the pet arrives in the same room just after them.

A pet never moves on its own. If it can't follow for a reason the engine can't avoid
(its owner left the game abruptly, say), the pack hears about it and decides; the
default is that the pet leaves the world.

## Fighting

- **Sides.** A pet is on its owner's side. A monster on one side may attack a monster on
  another, through the same blow resolution and the same `fighter` and `blow` hooks, with a
  monster handle on both ends.
- **Targets come from the pack.** The engine never chooses a pet's target. A script sets
  it (`m:attack(target)`), clears it (`m:stop()`), or leaves it alone. Hooks tell the pack
  what's happening ([What scripts get](#what-scripts-get)).
- **Fighting back.** A wild monster a pet attacks may fight back at the pet, chosen by the
  stock attack choice among the players and pets attacking it. This is how pets get hurt.
- **Kill credit.** A monster killed by a pet counts as killed by its owner: the owner gets
  the experience, the loot falls as for the owner's kill, and quests and hooks see the
  owner as the killer. The `monster_loot` hook gets the owner, and the pet as a second
  argument.
- **A pet that dies** is removed: no corpse, no drops, no experience for anyone. The pack
  hears it and decides what it means.
- **The pet's own blows** come from its stock attacks and energy, with its
  [stat bonuses](#stat-bonuses) applied.

## Players and pets

For now, **players can't attack pets.** `attack`, harmful spells and other targeting
commands pass over a pet, as if it weren't a target. Helpful spells (a heal, a blessing)
may be cast on a pet, even a Single heal that in stock may not be cast on a monster. "Fang is Devin's pet." explains the refusal
when a player names one. Area attacks don't hit pets.

Pets also refuse what doesn't fit a pet: `give` to a pet, and stealing or taking from one,
fail with a line the pack can set.

## Stat bonuses

A script can give one active monster a bonus to its stats, without changing its kind's
record: hit points (the maximum and the current, kept in proportion), damage, accuracy and
armour, as percentages or flat amounts.

```lua
m:set_bonus{ hp_pct = 20, damage_pct = 20, accuracy = 4, ac = 2 }
```

Setting it again replaces the last bonus. The engine applies it in the blow resolution and
to the hit points; it's saved with the pet by the pack, not by the engine.

## Staying active

The active-monster cache (`game.buffers.monsbuf`) decides which monsters act. A pet is
**pinned**: it's always in the cache while its owner is in the game, and never pushed out.
A script can pin and unpin any monster (`m:pin()`, `m:unpin()`), for a caravan that must
keep moving with nobody near. Pinned monsters take cache slots like any other, so a sysop
with many pets in the game may want a bigger `monsbuf`.

## Saving and coming back

The engine doesn't keep pets across logoffs. The pack does, in a store
([pack tables](https://github.com/jyurkiw/silvermere-modules/blob/main/systems/pack_tables/design/pack_tables.md#load-levels), in silvermere-modules), at the `character` level: rows load when the
character enters and are saved when they leave. What the engine adds:

- **Despawn with a reason** (`m:despawn('logout')`): the pet leaves the world, with no
  death and no drops.
- **Spawn an owned monster** (`sm.spawn{ monster = 1, room = r, owner = p, hp = 14 }`): a
  monster of that kind, in that room, already owned, with that many hit points.

A pet is never in the world without its owner, so it can't be killed while its owner is
offline.

## What scripts get

New calls on a monster handle:

| Call | Does |
|---|---|
| `m:owner()` / `m:set_owner(p)` | the owner, or `nil`; `set_owner(nil)` makes it wild again |
| `m:attack(target)`, `m:stop()` | sets or clears its target, a monster. Two wild monsters only with `{ wild = true }` |
| `m:set_display_name(name)` | the name shown for it |
| `m:set_bonus{...}`, `m:bonus()` | its [stat bonuses](#stat-bonuses) |
| `m:pin()`, `m:unpin()` | keeps it active ([Staying active](#staying-active)) |
| `m:despawn(reason)` | takes it out of the world, no death, no drops |
| `m:level_value()` | its stock experience value, for packs that rank monsters |

`sm.spawn{...}` creates a monster ([Saving and coming back](#saving-and-coming-back)), and
`p:pets()` lists the monsters a player owns.

New hooks:

| Hook | When | Gets |
|---|---|---|
| `owner_attacks` | an owner starts attacking, or attacks a new target | owner, target |
| `owner_attacked` | a monster attacks an owner | owner, attacker |
| `pet_attacked` | a monster attacks a pet | pet, attacker |
| `pet_died` | a pet is killed | pet, killer |
| `pet_left_behind` | a pet couldn't follow its owner | pet, owner |
| `owner_died` | an owner dies | owner, their pets |
| `level_changed` | a player's level changes | player, old level, new level |

Existing hooks carry on: `login` and `logout` are where a pack brings pets back and sends
them away.

## Order of work

Each step is a small PR with its own tests.

1. **Owners and despawning**: `set_owner`, `owner`, `despawn`, the spawn-count and loot
   rules for owned monsters, and `sm.spawn` with an owner.
2. **Following**: the owner's exits, teleports and map changes, and `pet_left_behind`.
3. **Pinning** in the active-monster cache.
4. **Sides and blows between monsters**: `attack` and `stop`, fighting back, kill credit,
   `pet_died`, and the attack hooks.
5. **Players and pets**: the targeting refusals, and give and take.
6. **Display names and stat bonuses**, and `level_changed`.

## Later

- **Players attacking pets**, and pets attacking players.
  When pets can kill players, the attacker's side of PvP (the level range and evil points,
  today checked only for a player's own attack) must be applied for the pet's owner. A death
  in a safe Colliseum already costs nothing whoever lands the blow. See
  [rooms.md](rooms.md#pets-and-pvp).
- **Water creatures**: a pet that keeps to water rooms, and a limited item that lets it
  "swim through the air". For now fish follow their owners anywhere.
- **Pets with gear or an inventory.**
- **Summoned pets and leashes** need nothing more from the engine: they're the same owned
  monsters, made by an item or a spell instead of taming.

## Decisions

1. **Pets are real monsters**, with their stock stats and their own hit points, and can
   die. There's no resurrection.
2. **The engine has no pet rules.** It offers owned monsters; the packs decide what a pet
   is.
3. **Players can't attack pets** for now.
4. **A pet's kill is its owner's kill**, experience included.
5. **Room spells don't hit pets**, as they don't hit any monster in stock.
6. **Pets follow through every exit** their owner can take, and arrive wherever their owner
   is moved.
