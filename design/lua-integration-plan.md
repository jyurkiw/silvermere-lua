# Lua 5.4 integration: implementation plan

Status: **plan, awaiting approval.** Embeds Lua 5.4 in silvermere so classes and their
mechanics can be written as scripts, keeping changes to base silvermere small. This repo
(`jyurkiw/silvermere-lua`) starts from `jnfisher/silvermere` `main` (v1.0.7), so the
work can be offered upstream at jnfisher's option.

**Lua-point-zero** (this plan): Lua hooked in deeply enough to rebuild the **War Mage**
and the **Armsman** as scripts. **Lua-point-one** (later): pets and the Warden.

The two classes' scripts and design notes have since moved to their own repo,
[silvermere-modules](https://github.com/jyurkiw/silvermere-modules). This repo keeps only the engine and the scripting API.

- [Goals and limits](#goals-and-limits)
- [Shape of the change](#shape-of-the-change)
- [What scripts can add](#what-scripts-can-add): classes, spells, items, monsters, chests and loot, quests, events
- [The PRs](#the-prs)
- [Testing](#testing)
- [Working method](#working-method)
- [Risks](#risks)
- [Decisions for you](#decisions-for-you)
- [Lua-point-one: pets](#lua-point-one-pets)
- [Later: script libraries](#later-script-libraries)
- [The script data store](script-store.md): lists and tables in `sm.saved`, per pack, and world-wide values

## Goals and limits

- **Base silvermere stays light.** One new crate, one new engine module, and small hooks
  in existing files. Every hook is a no-op when no script registers for it, so stock
  behaviour, stock tests and the differential harness are unchanged.
- **No content overlay needed.** Upstream has no `silvermere-content`; instead Lua
  scripts *define* classes, items, shops, text and HELP topics at start, applied to the
  world in memory (see [Definitions](#definitions)).
- **Engine-wide rules stay in Rust**; behaviour attached to particular content (a class,
  a weapon) goes in Lua.
- **Deterministic and bounded**: the world's seeded RNG, instruction budgets per hook
  tier, a memory cap, no file/network/OS access.

## Shape of the change

### Crates

```
types <- rules <- script <- text <- engine <- {db, auth, net, api} <- bin
```

- **`silvermere-script`** (new, from `crates/_template/`): wraps `mlua` (`lua54`,
  `vendored`). The VM, the sandbox, budgets, the memory cap, profiling counters, script
  loading, and the **definitions** model (plain `silvermere-types` records). Depends on
  `-types` and `-rules` only, so the engine can use it without breaking the dependency
  rule. `CONTRIBUTING.md`'s diagram gains it.
- **`silvermere-engine/src/script/`** (new module): the runtime bindings over `World`
  (handles, API functions) and the hook calls. Only the engine knows `World`, so the
  bindings live here.
- **`bin/silvermere`**: loads scripts at start, runs the definitions phase, applies them
  to the `WorldSnapshot`, hands the VM to the engine; adds `silvermere scripts check`.

### Definitions

At start, every script's top level runs in a **definitions phase** and may call
`sm.define.*`:

| Call | Makes or changes |
|---|---|
| `sm.define.class{...}` | a class record (new, or a change to a stock one), its titles text block |
| `sm.define.help{...}` | a HELP topic (new or replacing a stock one) |
| `sm.define.item{like=..., ...}` | an item copied from a stock one with overrides, or a change to a stock item |
| `sm.define.shop{...}` | a new shop, or items added to a stock shop |
| `sm.define.text{...}` | a new text block, or a stock one replaced (chest loot tables) |
| `sm.define.message{...}` | a message |

The results are applied to the `WorldSnapshot` in memory between the database read and
`World::load`: nothing is written to the database, no migrations, and a re-import can
never lose them because they're re-applied at every start. Numbers for new records sit
in fork ranges (items, monsters, rooms 9000+; text blocks and messages 20000+; shops
900+), checked at load.

Characters store class and item numbers, which stay valid across restarts because the
definitions are re-applied before anyone logs in.

### Living with numbers

The world is a database of numbered records that point at each other by number, and
that stays. What point-zero changes is that **scripts don't have to handle the numbers**:

- **Names for new records.** A definition gives a name, `sm.define.item{id =
  "incineration_gavel", ...}`, and scripts refer to it by that name
  (`sm.id.item"incineration_gavel"`). The number is allocated from the fork range the
  first time and written to `scripts/ids.lock`, committed with the scripts, so it never
  changes. A removed definition leaves its number reserved in the lock, so an old
  character's item can never turn into a different new item. Two scripts claiming one
  name, or a lock entry pointing at a stock number, fail `scripts check`.
- **Stock records by name, looked up at start.** `sm.stock.item"cruel bone greatsword"`
  finds the stock number in the imported world; an ambiguous or missing name is an error
  at load, not a silent wrong number. Nothing from the stock data is copied into the
  repo.
- **Tags instead of ability codes.** Behaviour flags that only scripts read (thrown,
  ranged, class-only items) are Lua tags on a record (`tags = { "thrown" }`), not fork
  ability codes. They cost none of a record's ten ability slots and need no reserved
  codes. Abilities stay for what the stock engine itself reads.
- **References by name everywhere in definitions**: a shop's stock, a loot table's
  entries, a class's titles block, a script line's item, all take names and are turned
  into numbers at load.

These go into PR 3 (definitions), since every later PR uses them.

### Areas with the same limits

Where else the numbered, fixed-slot design gets in the way, and what point-zero does
about it:

| Area | The limit | Point-zero | Later |
|---|---|---|---|
| Loot | `random` percentage tables in text blocks | Lua loot tables, `monster_loot` hook (PR 11) | converter for all stock tables |
| Items | fixed fields, 10 ability slots, 10 class slots | `sm.define.item` with names and tags; behaviour in hooks | - |
| Classes | stock classes fixed; titles in a text block | `sm.define.class` new and changed, titles by list | hiding a stock class at creation |
| Text and messages | numbered blocks; 2000-byte parts | names, `sm.define.text` new or replaced | - |
| HELP | a static catalogue | `sm.define.help` | - |
| Shops | fixed stock lists, room-bound | names, added stock | temporary shops (the caravan) |
| Quest state | only character abilities and flags | saved per-character state (PR 6) | per-world state |
| Monsters | 5 attacks, 5 spells, 10 items, numbered groups | drops via `monster_loot`; special attacks via `blow` hooks | `sm.define.monster`, sides, combat away from players |
| Spells | 10 ability slots, numbered magery levels, scrolls | casting hooks for class mechanics | `sm.define.spell` |
| Spawning | room groups by code, room monster slots, lair settings | - | spawn hooks and Lua spawn tables |
| Rooms and exits | map/room numbers, 10 fixed directions, exit types with 4 numbers | - | `sm.define.room`, scripted exits |
| Timed events | only the engine's own cycles | `round_tick` | `sm.every` timers (the caravan) |
| Socials | fixed actions table | - | `sm.define.action` |

The "Later" column is Lua-point-one and after, each a small step on the same pattern
(definitions with names, plus a hook where the engine decides something).

### Hooks and tiers

The hook sets the tier, the tier sets the instruction budget and which API calls are
allowed. Budgets count VM instructions (`set_hook` every N instructions), so a script is
cut off at the same point on every machine.

| Tier | Budget | Hooks | May call |
|---|---|---|---|
| **blow** | 10,000 | `fighter`, `blow`, `monster_choice` | read state, change the blow or fighter, `tell`, `knock_down`, `stun`, `counter` |
| **action** | 100,000 | commands, `can_use`, `counter`, `cast`, `swing` | the above, plus `give`, `drop`, `damage`, `extra_blow`, `set_mod`, writing `sm.saved` |
| **event** | 1,000,000 | `round_tick`, `login`, `logout`, `equip_changed`, `monster_loot`, `lua` clauses | everything |
| **load** | 10,000,000 | loading a file | definitions |

Per-script counters (calls, instructions, worst call, budget hits), a circuit breaker
that switches a script off after repeated budget hits, and a sysop command
(`/scripts`) to list them and switch scripts back on.

## What scripts can add

Point-zero was built to rebuild two classes, but nothing in it is about those two: every
change is a general way in for a kind of content. This section goes through each kind
(classes, spells, items, monsters, chests and loot, quests, events). For each, it lists
the engine changes that support it, gives an example script, and says what isn't
supported yet. The War Mage and the Armsman, at the end of [Classes](#classes), show the
pieces used together.

The API itself is documented in [docs/scripting.md](../docs/scripting.md). The examples
here use stock record numbers where a real pack would look them up with `sm.stock`.

### Classes

A new class is a class record plus the rules that make it play differently. Its record
comes from a definition. Its rules come from hooks that let a script change the numbers
the engine already works with: blows, casts, rounds and equipment.

| Change | Where | What it gives a class |
|---|---|---|
| `sm.define.class`: a new class record, or changes to a stock one (name, HP range, exp, magic, fighting, weapons, armour, abilities) | `silvermere-script/src/define.rs`, applied to the `WorldSnapshot` before `World::load` | the class at character creation; nothing written to the database |
| Class numbers from 16, kept in `scripts/ids.lock` (`sm.id.class`) | `silvermere-script/src/ids.rs` | characters keep their class across restarts and pack updates |
| `titles = { { from = 1, title = ... } }` written as the class's titles text block | `define.rs` (`titles_text`) | titles without hand-writing a text block |
| `sm.define.help`: new HELP topics, or replacements for stock ones | `define.rs`, the help catalogue | `HELP <class>` |
| `sm.command{ word, min, allow, run }`: commands tried before the stock ones, with `allow` deciding who gets them | `engine/src/commands/input.rs` (`try_command`), `lua/commands.rs` | class verbs, including taking over a stock word (`KICK`) for one class only |
| `can_use` hook on wear and wield, and the `equip_changed` event | `engine/src/items/equip.rs` | equipment rules (no shield, one-handed only) and reacting to gear changes |
| `fighter` hook: the numbers a blow is rolled from (`av`, `dv`, `dr`, `energy`, damage range, `dodge`, `crit`, `hit_pct`, `fast_bonus`) | `engine/src/combat/attack.rs` (`lua::combat::shape`) | to-hit, crit, damage and defence rules, on the class's own blows and on blows against it |
| `Fighter.hit_pct`: a flat change to the hit chance, which stays within 10–99 | `silvermere-rules/src/combat/fighter.rs`, `combat/attack.rs` | accuracy changes that the stock numbers can't express; the one change in `-rules` |
| `blow` hook: a blow's outcome and damage, after the roll | `attack.rs` (`after_blow`) | damage bonuses, procs, reacting to hits and misses |
| `monster_choice` hook: a number added to a monster's odds of attacking a player | `engine/src/monsters/combat_ai.rs` | taunts, threat, stealth |
| `p:extra_blow{}`, `p:counter{}` and the `counter` event | `lua/combat.rs`, `World::script_counters` | maneuvers, area attacks, counter-attacks |
| `m:knock_down(n)`, `m:stun(n)`, `m:damage{ amount, element, by }` | `lua/api.rs`, `attack.rs` (`take_stun`) | stuns, knock-downs, damage over time |
| `cast` hook: a cast's chance, its energy price, cancelling it, and blows after it (`then_melee`) | `engine/src/spells/cast.rs` (`hooked_cast`, `melee_after_cast`); `CastResult` gains `then_melee` and `cancelled` | casting classes with their own rules (Spellstrike) |
| `swing` hook: ending an auto-combat round before a blow | `attack.rs`, the blow loop | rounds a script makes itself (Sweep) |
| `sm.saved(p)` (kept with the character) and `sm.session(p)` (this login) | migration `1000_script_state`, `db/src/repo/script_state.rs`, the persist worker | chosen stances and unlocks; cooldowns and charges |
| `round_tick`, `login`, `logout` | `combat/autocombat.rs`, `state/login/enter.rs`, `session/hangup.rs` | cooldowns, buffs that wear off, restoring state at login |
| `p:set_mod('resist', n)` | `spells/cast.rs` (`user_element_resist`) | standing resistance to spell damage |
| Player fields `class`, `class_name`, `level`, the six stats, `weapon`, `spellcast`, `his`, `target` | `lua/api.rs` | the facts class rules test |

A small class, the Duelist: one-handed weapons, nothing in the off hand, sharper blows,
and a `RIPOSTE` that answers the next miss with a free blow:

```lua
sm.define.class{ id = 'duelist', name = 'Duelist', hp = '6-10', exp = 160,
  magic = 'None', fighting = 4, weapons = 'AnyOneHand', armour = 'RigidLeather',
  titles = { { from = 1, title = 'Fencer' }, { from = 10, title = 'Duelist' },
             { from = 20, title = 'Blademaster' } } }
sm.define.help{ words = 'Duelists',
  text = 'Duelists fight with one blade and keep the other hand free. RIPOSTE readies a counter.' }

local DUELIST = sm.id.class('duelist')
local function duelist(h) return h.class == DUELIST end

-- nothing in the off hand
sm.on('can_use', function(p, item, how)
  if how == 'wear' and duelist(p) and sm.item(item).worn == 'OffHand' then
    return 'A duelist keeps the off hand free.'
  end
end)

-- a free hand makes for sharper blows
sm.on('fighter', function(att, def, a, d, move)
  if duelist(att) then
    a.crit = a.crit + 5
    a.hit_pct = a.hit_pct + att.level // 5
  end
end)

-- RIPOSTE: the next monster blow that misses is answered, once every 5 rounds
sm.command{ word = 'riposte', min = 3, allow = duelist, run = function(p)
  local s = sm.session(p)
  if (s.cooldown or 0) > 0 then p:tell('You are not ready to riposte.') return end
  s.riposte, s.cooldown = true, 5
  p:tell('You set yourself to riposte.')
end }

sm.on('blow', function(att, def, b, move)
  if att.class == nil and duelist(def) and b.outcome ~= 'hit' and sm.session(def).riposte then
    sm.session(def).riposte = nil
    def:counter{ target = att, crit_add = 10 }
  end
end)

sm.on('round_tick', function()
  for _, p in ipairs(sm.players()) do
    local s = sm.session(p)
    if duelist(p) and (s.cooldown or 0) > 0 then s.cooldown = s.cooldown - 1 end
  end
end)
```

**Not yet:**
- Hiding or retiring a stock class at character creation.
- Race definitions (`sm.define.race`).
- Blows between players don't run `fighter` and `blow`, so class rules don't apply in PvP.
- A class can't grant spells of its own: spells come from the stock spell records and magery levels (see [Spells](#spells)).
- Player HP, mana and stats can be read but not changed (no heal, drain or buff call).

#### Worked examples: the War Mage and the Armsman

The War Mage ([war-mage.md](https://github.com/jyurkiw/silvermere-modules/blob/main/war-mage/design/war-mage.md)):

| Mechanic | Lua via |
|---|---|
| Class 16: HP, fighting, magic, titles, HELP | `sm.define.class`, `sm.define.help` |
| No shield | `can_use` hook refusing off-hand armour, with the stock refusal line |
| Spellstrike: a single-target attack spell cast with a weapon replaces the first blow, at a discounted blow cost, with the speed bonus moved to the cast chance (capped at 98) and no after-cast extra | `cast` hook (`chance_add`, `energy`, `energy_if_failed`, `then_melee`); `fighter` hook for the round's crit |
| The lead-in lines | `p:tell`, `p:say_room` |

The Armsman ([Armsman.md](https://github.com/jyurkiw/silvermere-modules/blob/main/armsman/design/Armsman.md), [armsman-plan.md](https://github.com/jyurkiw/silvermere-modules/blob/main/armsman/design/armsman-plan.md)):

| Mechanic | Lua via |
|---|---|
| Class 21, titles, HELP | definitions |
| `TACTIC`, unlock levels, change cooldown, shield rules, kept across logout | `sm.command`; `equip_changed` to drop to Balanced; `sm.saved` |
| Tactic effects: speed, crit, no-crit, hit chance, damage range, shield doubled or ignored, AC/DR | `fighter` hook (`hit_pct`) |
| Threatening, Stomp | `monster_choice` |
| Aegis, Kick: enemy accuracy | `fighter` hook on monster blows |
| Duck and Cover | `p:set_mod('resist', n)` |
| Aggressive knock-down | `blow` hook and `m:knock_down` |
| Counter Attack | `blow` hook on monster blows and `p:counter{}` |
| Maneuvers and cooldowns (STRIKE, KICK, STOMP, THROW, SWEEP) | `sm.command`, `sm.session`, `round_tick`; `KICK` only for an Armsman without the stock Kick ability (`allow`) |
| Throw, Sweep | `p:extra_blow{}`, `p:monsters_here()`, the `swing` hook |
| Mjolnir, the Gavel | `extra_blow`, `knock_down`, `m:damage{}` from a `round_tick` burn |

### Spells

There are no scripted spell records yet. What scripts can do is change how stock spells
are cast, and give a spell's effect a Lua part through its text block.

| Change | Where | What it gives |
|---|---|---|
| `cast` hook before every player cast, by hand or in auto-combat (item and chained casts excluded) | `spells/cast.rs` (`hooked_cast`) | per-class, per-spell or per-room cast rules |
| `c.chance_add`, `c.energy`, `c.energy_if_failed` | `hooked_cast` | easier or harder casts, cheaper or dearer ones, a failed cast that costs less |
| `return false` cancels the cast with nothing spent; in auto-combat at a monster the round becomes melee | `CastResult.cancelled`, `autocombat_cast` | forbidden spells, out-of-mana fallbacks |
| `c.then_melee`: weapon blows on the energy left after the cast | `CastResult.then_melee`, `melee_after_cast` (with `World::script_round`, `keep_one_queued`, `restore_entry`) | spell-and-sword rounds |
| Read-only `c.auto`, `c.at`, `c.blow_energy`, `c.fast_bonus` | `lua::combat::blow_numbers` (`player_fighter_side` works out a blow without drawing from the RNG) | pricing a cast against a weapon blow |
| `sm.spell(n)`: `name`, `short`, `energy`, `mana`, `diff`, `level`, `type`, `target`, `element`, `damages` | `lua/api.rs` | testing what a spell is |
| `p:set_mod('resist', n)`, added to the element resistance | `spells/cast.rs` (`user_element_resist`) | wards against spell damage |
| The `lua` clause in a spell's text block | `scripts/actions.rs` (`Keyword::Lua`), run by `spells/cast.rs` and `monsters/cast.rs` | a spell whose effect runs Lua |

Druids cast cold spells more easily, and no damage spell works in the temple:

```lua
local TEMPLE = { map = 13, room = 1 }   -- the stock Temple Entrance

sm.on('cast', function(p, target, spell, c)
  local s = sm.spell(spell)
  if p.class_name == 'Druid' and s.element == 'Cold' then
    c.chance_add = c.chance_add + 10
  end
  if s.damages and p.map == TEMPLE.map and p.room == TEMPLE.room then
    p:tell('The temple stills your hands.')
    return false
  end
end)
```

**Not yet:**
- `sm.define.spell`: new spell records, with names in `ids.lock` like items.
- Granting a spell to a class or a character from Lua (the stock `learnspell` text clause can).
- A hook on a spell's effect when it lands (damage dealt, the target's resistance roll).
- Monster casts and item casts don't fire `cast`.

### Items

Items have the fullest support: definitions for the record, tags for script-only
behaviour, and hooks for what an item does when it's worn or swung.

| Change | Where | What it gives |
|---|---|---|
| `sm.define.item`: `id` for a new item, `like = n` to copy one, `change = n` to change a stock one | `define.rs` (`ItemDef`), applied to the snapshot | new weapons and armour, rebalanced stock items |
| Fields: `name`, `desc` (up to 6 lines), `cost`, `weapon_type`, `mindmg`, `maxdmg`, `speed`, `accuracy`, `strreq`, `weight`, `limit`, `ac`, `dr`, `classes`, `abilities` | `define.rs` | everything the stock item record holds that a pack is likely to set |
| Item numbers from 9000, kept in `ids.lock` (`sm.id.item`) | `ids.rs` | characters keep their items across restarts and pack updates; a removed item's number is never reused |
| `sm.stock.item('long sword')`: stock records by name, ambiguous names an error | `define.rs` (`StockNames`) | packs that don't hard-code stock numbers |
| `tags = { 'thrown' }` and `sm.item(n):has_tag(tag)` | `define.rs` (`tags_of`), `lua/api.rs` | script-only behaviour flags that use none of the 10 ability slots |
| `sm.item(n)`: `name`, `type`, `worn`, `weapon_type`, `armour_type`, damage, `speed`, `accuracy`, `ac`, `dr`, `strreq`, `weight`, `limit`, `cost` | `lua/api.rs` | testing what an item is |
| `can_use` (wear, wield) and `equip_changed` | `items/equip.rs` | class-only items, items that need a quest, set bonuses |
| `p:wearing(location)`, `p:carries()`, `p:give(item)` | `lua/api.rs` | checking and handing out items |
| Limited items: `p:give` and `sm.loot` honour the stock copy count | `lua/api.rs` (`item_available`) | unique items that stay unique |
| `sm.define.shop`: new shops, or items added to a stock shop's free slots | `define.rs` (`ShopDef`) | selling the new items |

A weapon that bites harder on bigger prey, sold in a stock shop:

```lua
sm.define.item{ id = 'giantsbane', like = sm.stock.item('bastard sword'), name = 'giantsbane',
  mindmg = 4, maxdmg = 14, limit = 3, tags = { 'giantsbane' },
  desc = { 'A long, plain blade with a notch for every giant it has felled.' } }
sm.define.shop{ change = 10, items = { sm.id.item('giantsbane') } }

-- half again the damage on a monster above the wielder's level
sm.on('blow', function(att, def, b, move)
  if att.class ~= nil and b.outcome == 'hit' and def.class == nil
      and sm.item(att.weapon):has_tag('giantsbane') and def.level > att.level then
    b.damage = b.damage * 3 // 2
  end
end)
```

**Not yet:**
- An item's own use: a hook for `USE`, `READ` or a scripted spell when an item is used (the stock item spell and its text block, with a `lua` clause, are the way in today).
- Taking an item from a player in Lua (the stock `takeitem` clause can, on the same text line).
- Room items and hidden items placed by scripts.
- Temporary shops (the caravan).

### Monsters

Scripts can't define monsters yet. They can change how stock monsters fight, choose
targets and die.

| Change | Where | What it gives |
|---|---|---|
| `fighter` and `blow` run on monster blows as well as player ones; a monster handle has no `class` | `combat/attack.rs` (`Side`) | monster-specific armour, weaknesses and special hits |
| `monster_choice`: a number added to a monster's odds of attacking a player | `monsters/combat_ai.rs` (`monster_draw`) | targeting rules |
| `sm.monster(id)` and `p:monsters_here()`: `name`, `number`, `level`, `hp`, `maxhp`, `map`, `room`, `down` | `lua/api.rs` | testing which monster this is and its state |
| `m:stun(n)`: the monster loses its next rounds | `attack.rs` (`take_stun`) | stuns |
| `m:knock_down(n)` | `lua/api.rs` | knock-downs others can test with `m.down` |
| `m:damage{ amount, element, by }`, cut by the monster's resistance | `lua/api.rs` | damage from outside a blow: burns, traps, auras |
| `m:drop(item)` and the `monster_loot` hook at death | `combat/kill_monster.rs` (`on_monster_loot`) | drops (see [Chests and loot tables](#chests-and-loot-tables)) |
| `p:counter{}` and the `counter` event | `attack.rs` (`run_counters`) | answering a monster's blow |

A stone golem that blunt weapons hurt and blades barely scratch, and monsters that go
for the wounded:

```lua
local STONE_GOLEM = 110   -- the stock stone golem

sm.on('blow', function(att, def, b, move)
  if att.class ~= nil and def.number == STONE_GOLEM and b.outcome == 'hit' then
    local wt = sm.item(att.weapon).weapon_type
    if wt == 'OneHandBlunt' or wt == 'TwoHandBlunt' then
      b.damage = b.damage * 3 // 2
    else
      b.damage = b.damage // 2
    end
  end
end)

sm.on('monster_choice', function(m, p)
  if p.hp * 4 < p.maxhp then return 15 end
  return 0
end)
```

**Not yet:**
- `sm.define.monster`: new monsters, or changes to stock ones, with names in `ids.lock`.
- Scripted monster attacks and spells (the record's 5 attacks and 5 spells are all there is).
- Spawning: spawn hooks and Lua spawn tables in place of room groups and lair settings.
- Blows between monsters, and sides (monsters fighting for a player or each other). These and `sm.define.monster` are [lua-point-one](#lua-point-one-pets).
- Taking away a monster's stock drops in `monster_loot`.

### Chests and loot tables

Stock loot runs through three things:
- **a monster's carried items:** rolled when it's generated and left in the room when it dies;
- **chests:** an item's spell runs a text block whose `random` lines roll percentage tables;
- **room and talk scripts.**

Lua has a way into each:

| Change | Where | What it gives |
|---|---|---|
| `monster_loot` hook at a monster's death, with the killer | `combat/kill_monster.rs` | extra drops for any monster, conditional on the killer |
| A `lua <function>` clause in any text block (`sm.clause`); a clause that returns `false` stops the line | `scripts/mod.rs` (`Keyword::Lua`), `scripts/actions.rs` | chests, room scripts and talk scripts that run Lua |
| `sm.define.text{ replace = n }`: replace a stock block, such as a chest's table, with a line that calls Lua | `define.rs` (`TextDef`) | moving a stock table to Lua without touching the database |
| `sm.loot.table`, `sm.loot.roll`, `sm.loot.give`, `sm.loot.drop`: weighted tables, `limited = true` with an `otherwise` fallback | `lua/api.rs` (prelude), `item_available` | loot tables that read like lists and keep unique items unique |

A chest table moved to Lua, with a new item added at the stock odds:

```lua
sm.loot.table('high_weapons', {
  { 10, item = 1436 },                       -- cruel bone greatsword
  {  5, item = 1448 },
  {  3, item = 1475, limited = true, otherwise = 1448 },
  {  1, item = sm.id.item('incineration_gavel'), limited = true, otherwise = 1658 },
  { 81, nothing = true },
})
-- a chest block is a `random` table: 100 means the line always runs
sm.define.text{ replace = 9467, text = '100:lua high_weapons_chest' }
sm.clause('high_weapons_chest', function(p) sm.loot.give(p, 'high_weapons') end)

-- and a monster that sometimes carries something from it
sm.on('monster_loot', function(m, killer)
  if m.number == 110 and math.random(1, 100) <= 5 then sm.loot.drop(m, 'high_weapons') end
end)
```

Moving the **whole** stock loot system to Lua is then content work, not engine work. A
one-off converter reads the stock `random` tables and writes them as Lua tables, after
which every chest points at Lua. That converter is a follow-up; point-zero proves the
path with the two high-level chest tables (9467 and 9468), where the Gavel comes from a `lua` clause.

**Not yet:**
- The converter for the stock tables.
- `monster_loot` at generation (what a monster carries while alive), and removing stock drops.
- Coins from Lua (the stock `givecoins` clause can).

### Quests

A quest is a sequence of steps a character moves through, remembered between logins,
with checks and rewards along the way. Stock MajorMUD quests are text-block scripts with
character abilities and flags as their memory. Point-zero gives them Lua for the logic
and a real place to keep state.

| Change | Where | What it gives |
|---|---|---|
| The `lua` clause in any text block, reached from room commands and exits, `ASK`/`GREET` answers, spell and item text blocks, and death texts | `scripts/actions.rs`, run by `movement/move_user.rs`, `commands/ask_greet.rs`, `spells/cast.rs`, `combat/kill_user.rs` | quest steps at the places and people the stock quests use |
| Lua and stock clauses on one line: `checkitem 1234:takeitem 1234:lua reward`; a failed check or a `false` stops the line | `scripts/actions.rs` | stock item checks and removal, Lua logic |
| `sm.saved(p)`: strings, numbers, booleans and tables of them kept with the character, and `sm.saved_world()` for the whole world, written by the persist worker | migrations `1000_script_state` and `1001_script_world_state`, `db/src/repo/script_state.rs`, `db/src/repo/script_world_state.rs`, `db/src/persist.rs` | quest progress that survives logoff and restarts, without ability slots or flags; state shared by everyone |
| `monster_loot` with the killer | `combat/kill_monster.rs` | kill counts |
| `sm.command`, with `p.map` and `p.room` | `commands/input.rs` | new quest verbs, in a place or anywhere (`QUESTS` to list progress) |
| `p:give(item)`, `p:carries()`, `p:tell`, `p:say_room` | `lua/api.rs` | rewards, checks, dialogue |
| `login` | `state/login/enter.rs` | reminders at login |

Ten kobolds for the guard captain. The captain's `GREET` text block holds one line,
`lua captain`:

```lua
local KOBOLD = 7
sm.define.item{ id = 'captains_ring', like = sm.stock.item('silver ring'),
  name = "captain's ring" }

sm.clause('captain', function(p)
  local q = sm.saved(p)
  if q.kobolds_done then
    p:tell('The captain nods. "The sewers are quiet, thanks to you."')
  elseif (q.kobolds or 0) >= 10 then
    q.kobolds_done = true
    p:give(sm.id.item('captains_ring'))
    p:tell('"Ten. Good work." The captain hands you a ring.')
  elseif q.kobolds then
    p:tell('"' .. (10 - q.kobolds) .. ' more, then come back."')
  else
    q.kobolds = 0
    p:tell('"Kobolds in the sewers. Kill ten and I\'ll make it worth your while."')
  end
end)

sm.on('monster_loot', function(m, killer)
  if not killer or m.number ~= KOBOLD then return end
  local q = sm.saved(killer)
  if q.kobolds and not q.kobolds_done and q.kobolds < 10 then
    q.kobolds = q.kobolds + 1
    if q.kobolds == 10 then killer:tell('That makes ten. Back to the captain.') end
  end
end)
```

**Not yet:**
- Per-world state (a quest one character finishes for everyone, a door that stays open).
- A hook for entering or leaving a room, or for talking (today a quest step needs a text block line to run from).
- Moving a player, or opening exits, from Lua (the stock `teleport` clause can).
- Taking items, or adding experience, from Lua (the stock `takeitem` and `addexp` clauses can, on the same line).
- A shared quest-log format, so `QUESTS` can list every pack's quests.

### Events

Events are things that happen on their own: on a timer, when someone logs in, or across
the whole world. Point-zero has the engine's own moments as hooks, and the round as a
clock.

| Change | Where | What it gives |
|---|---|---|
| `round_tick`: once per combat round, for every script | `combat/autocombat.rs` (`lua::on_round`) | timers, cooldowns, effects that wear off, world events |
| `login`, and `logout` (the player is still in the game) | `state/login/enter.rs`, `session/hangup.rs` | greetings, restoring and saving state |
| `equip_changed` | `items/equip.rs` | reacting to gear |
| `monster_loot` (a monster died) and `counter` (a counter-attack was made) | `combat/kill_monster.rs`, `combat/attack.rs` | death and combat events |
| `sm.players()` | `lua/api.rs` | announcements to everyone, effects on everyone in the game |
| `sm.session(p)` and Lua locals | `lua/api.rs` | event state for the running server |

A blood moon every 500 rounds: everyone is told, and for the next 50 rounds every
monster may drop something from a special table:

```lua
local tick, moon_left = 0, 0

sm.define.item{ id = 'moonstone', like = sm.stock.item('agate stone'), name = 'moonstone' }
sm.loot.table('blood_moon', {
  { 2, item = sm.id.item('moonstone') },
  { 98, nothing = true },
})

local function everyone(text)
  for _, p in ipairs(sm.players()) do p:tell(text) end
end

sm.on('round_tick', function()
  tick = tick + 1
  if moon_left > 0 then
    moon_left = moon_left - 1
    if moon_left == 0 then everyone('The red light fades from the sky.') end
  elseif tick % 500 == 0 then
    moon_left = 50
    everyone('The moon rises, red as blood.')
  end
end)

sm.on('monster_loot', function(m, killer)
  if moon_left > 0 then sm.loot.drop(m, 'blood_moon') end
end)
```

The counters are Lua locals, so a restart resets them; per-world state would keep them.

**Not yet:**
- `sm.every(seconds, fn)`: timers by the clock, not the round (the caravan).
- Per-world state that survives a restart.
- Hooks for a player's death, a level gained, entering a room, and the day/night cycle.
- A broadcast call that uses the stock gossip or system-message channels.

## The PRs

Each PR is one branch, stacked on the one before (its PR's base is the previous branch,
so each diff shows only its own change). Each leaves the server working and passes every
check.

| # | Branch | What | Size |
|---|---|---|---|
| 0 | `lua/00-plan` | this plan | doc |
| 1 | `lua/01-script-crate` | `silvermere-script`: `mlua` (lua54, vendored), VM with sandbox (no `os`/`io`/`debug`/`require`/`load` of source; `math.random` from an injected RNG), instruction budgets, memory cap, error type; `cargo deny` and the Docker musl build verified | small-medium |
| 2 | `lua/02-loading` | `[scripts]` config (`dir`, on/off), loading `*.lua` in order, `sm.require` within the dir, `silvermere scripts check`; docs (`config.md`, `cli.md`) | small |
| 3 | `lua/03-definitions` | `sm.define.*` with names, `scripts/ids.lock`, `sm.stock` lookups, tags, checks, applied to the `WorldSnapshot` in `bin`; HELP lookup consults defined topics | medium |
| 4 | `lua/04-engine-host` | engine module: VM on the engine thread, scoped `&mut World` borrow, player/monster/room/item handles, `tell`/`say`, session state, tiers enforced, profiling, circuit breaker, `/scripts` | medium |
| 5 | `lua/05-commands-ticks` | `command` hook (with `allow`, before the unknown-command reply), `round_tick`, `login`/`logout` | small |
| 6 | `lua/06-saved-state` | per-character saved key-value state: migration (SQLite + PostgreSQL), repository, persistence requests, `docs/schema.md` regenerated | small-medium |
| 7 | `lua/07-items` | `can_use` hook (wear/wield/equip), an equip-changed event | small |
| 8 | `lua/08-fighter-blow` | `fighter` and `blow` hooks for player and monster blows; `Fighter.hit_pct` in `silvermere-rules` (default 0); `monster_choice`; `resist` | medium |
| 9 | `lua/09-combat-api` | `knock_down`, `extra_blow` (Throw), area blows (Sweep, Mjolnir), `counter`, `damage` with element | medium |
| 10 | `lua/10-casting` | `round_start` (cast-now at a given energy, round adjustments) and `cast` (chance, energy) | medium |
| 11 | `lua/11-loot` | Lua loot: a `lua <function>` clause for stock-style text scripts (so a chest, a room or a talk block can hand off to Lua), a `monster_loot` hook at generation and at death (add to, change or replace a monster's drops), and a loot API (`sm.loot.roll` over weighted tables with the world's RNG, limited-copy checks, give to player or leave in the room, coins) | medium |
| 12 | `lua/12-war-mage` | `scripts/classes/war_mage.lua` + tests reproducing the design's worked example | small-medium |
| 13 | `lua/13-armsman` | `scripts/classes/armsman.lua`: class, tactics, maneuvers + tests | medium |
| 14 | `lua/14-armsman-weapons` | throwing weapons, stock thrown items, chakram, Mjolnir, the Gavel (in Lua loot tables for the high-level chests) + tests | small-medium |
| 15 | `lua/15-docs` | `docs/scripting.md`: the API, hooks, tiers, definitions, loot | doc |

Scripts for the two classes live in `scripts/` in this repo. With `[scripts]` off (the
default for a stock config) nothing loads and silvermere behaves exactly as upstream.

## Testing

- **Every PR** passes `cargo fmt`, `cargo clippy -D warnings`, the workspace tests on
  SQLite, `cargo deny check`, the schema-doc check; PR 1 and any PR touching
  dependencies also runs `docker build -f docker/Dockerfile .`. PostgreSQL runs where
  a local server is available; otherwise CI covers it.
- **The crate (PR 1):** sandbox has no escape (`os`, `io`, `require`, `load` absent);
  an infinite loop stops at the same instruction count every run; the memory cap
  holds; seeded RNG gives the same sequence.
- **No-script equivalence (PRs 4-10):** every hook test includes "with no scripts the
  outcome is identical", and the existing suite stays green, which is the main guard
  that stock is untouched.
- **Each hook:** engine tests with a seeded RNG and a tiny test script, checking the
  hook fires, its changes apply, tier limits refuse higher calls, a budget overrun is
  cut off and counted, and the breaker trips.
- **Loot (PR 11):** a seeded roll over a Lua table gives the expected item; a limited item falls back once its copies exist; a `lua` clause in a text block runs and its failure stops the line like any clause; with no `monster_loot` hook, drops are stock.
- **Classes (PRs 12-14):** engine tests per mechanic (each tactic's numbers, every
  maneuver's cooldown, Spellstrike's energy and cast chance from the design's worked
  example, Mjolnir's area stun, the Gavel's burn) and an `insta` snapshot of a round's
  text for each class.

## Working method

- Branches `lua/NN-name`, each cut from the previous; PRs to `jyurkiw/silvermere-lua`
  with the previous branch as base. When you merge the bottom one, GitHub retargets the
  next to `main`.
- I keep going without waiting for merges; review fixes go on the branch they belong to
  and are carried up the stack.
- Nothing goes to `jnfisher/silvermere`. Commits carry the usual attribution line.
- I'll stop and leave a note rather than guess if a step needs a decision only you can
  make.

## Risks

- **Build targets.** Vendored Lua is C. The musl (zig), macOS and Windows (xwin) builds
  should compile it, but PR 1 proves the Docker musl build before anything builds on
  it.
- **Combat code.** The `fighter`/`blow` hooks sit in the most sensitive code. Keeping
  them no-ops without scripts, adding no RNG calls, and the full suite are the guard.
- **API growth.** Each API call is a promise; it grows only from what the two classes
  need.
- **Scope.** Sixteen PRs is several days of normal work. I'll go in order and report
  where I got to; the order puts the foundation first so whatever lands is usable.
- **Admin views.** Defined records live in memory, so the admin API and web pages that
  read the database won't list them. Fine for point-zero; noted for later.

## Decisions for you

1. **In-memory definitions** (proposed) rather than writing defined records to the
   database. Lighter and re-import-proof; admin views don't see them.
2. **`[scripts]` off by default**, so a stock config behaves exactly as upstream.
3. **Class designs:** the War Mage and Armsman scripts follow the fork's designs as
   settled (war-mage.md, Armsman.md, armsman-plan.md decisions), now in
   silvermere-modules with the scripts.

## Limits in silvermere.toml

Done in Lua 21. The memory limit and the tier budgets are the sysop's to set, so a bigger
machine can use what it has:

- `scripts.memory_mb` has no upper limit: it caps what the scripts may take and sets
  nothing aside. It must be at least 1, and no more than the machine can address.
- The tier budgets are `[scripts.budgets]` (`blow`, `action`, `event`, `load`), each at
  least 100 (the step they are counted in). Left out, they keep the old numbers (10k,
  100k, 1M, 10M). `ScriptsCfg::limits()` builds the VM's `Limits`, and the VM answers
  `Vm::budget(tier)` from them. `Tier::budget()` is now only the default.

The budgets have a table of their own, not flat `scripts.*` keys, so the shape stays open
for how scripts might run later: on a thread of their own, or async, with budgets as time
beside the instruction counts. Neither is planned yet.

## Lua-point-one: pets

Pets are built in Lua from the ground up. The stock charm spells stay as they are and
keep working as they always have. Scripted pets don't use their state, so the two can't
get in each other's way. The engine adds general pieces with no pet rules in them; the
pet itself (taming, commands, loyalty, upkeep) is a script, shipped as a pack.

**The engine pieces**, each usable on its own:

| Piece | What it gives |
|---|---|
| `sm.define.monster` | New monsters, or changes to stock ones, named in `ids.lock` like classes and items |
| Sides | A monster can be on a player's side, or on a side of its own. Monsters on different sides can attack each other |
| Blows between monsters | A monster's attack can land on another monster, through the same `fighter` and `blow` hooks, with a monster handle on both ends |
| Following | A monster follows a player or another monster from room to room |
| Spawning a monster in Lua | `sm.spawn(number, room)`, for a summoned or bought pet |
| Monster commands | A script can make a monster attack a target, stop, follow or stay |

**When monsters fight** is the script's choice, not the engine's. The engine runs a fight
between monsters whenever a script starts one, whether or not players are in the room or
logged on. A pack decides whether its monsters fight only with players around, all the
time, or never on their own.

**Not decided yet:** how a pet is kept across logoffs, and what a pet's death costs.
[The script data store](script-store.md) is designed so a pack can keep a pet's details
(a table) with its owner, and world-wide state beside it. These are
choices for the pets pack, but the engine may need to offer a way to store and respawn a
monster for a character.

The Warden, the other part of lua-point-one, is a class script on top of these pieces.

## Later: script libraries

Shared libraries of "best practice" patterns that scripts call or build on, so a pack
doesn't start from nothing: a base monster to extend, pet behaviour, common checks.

- **They'd be packs.** A library is a pack that others list in `depends`, so it installs
  and updates like any other. A script loads it with `sm.require`, which already exists
  and works across packs: `sm.require('packs.stdlib.ai')` runs
  `scripts/packs/stdlib/ai.lua` once and returns what it returned, as Lua's `require` does.
- **Building on a library** uses Lua's metatables: a table whose `__index` is the base
  falls back to the base's functions, the usual way to write a base monster that each
  monster extends.
- **To decide before writing one:** a record name is scoped to the pack whose file makes
  the call. A library function that calls `sm.define` or `sm.id` for its caller would name
  the record under the library's pack, not the caller's. A library needs a way to name
  records for the pack that called it, for example passing the caller's pack in, or
  scoping by the outermost pack file on the stack rather than the innermost.
