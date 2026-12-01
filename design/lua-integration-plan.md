# Lua 5.4 integration: implementation plan

Status: **plan, awaiting approval.** Embeds Lua 5.4 in silvermere so classes and their
mechanics can be written as scripts, keeping changes to base silvermere small. This repo
(`jyurkiw/silvermere-lua`) starts from `jnfisher/silvermere` `main` (v1.0.7), so the
work can be offered upstream at jnfisher's option.

**Lua-point-zero** (this plan): Lua hooked in deeply enough to rebuild the **War Mage**
and the **Armsman** as scripts. **Lua-point-one** (later): pets and the Warden.

- [Goals and limits](#goals-and-limits)
- [Shape of the change](#shape-of-the-change)
- [What the two classes need](#what-the-two-classes-need)
- [The PRs](#the-prs)
- [Testing](#testing)
- [Working method](#working-method)
- [Risks](#risks)
- [Decisions for you](#decisions-for-you)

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

### Hooks and tiers

The hook sets the tier, the tier sets the instruction budget and which API calls are
allowed. Budgets count VM instructions (`set_hook` every N instructions), so a script is
cut off at the same point on every machine.

| Tier | Budget (start) | Hooks | May call |
|---|---|---|---|
| **blow** | 10,000 | `fighter`, `blow`, `monster_choice`, `resist` | read state, change the blow/fighter, short effects, combat lines |
| **action** | 100,000 | `command`, `round_start`, `cast`, `can_use` | the above, plus cast-now, extra blows, area blows, knock-downs, damage |
| **event** | 1,000,000 | `round_tick`, `login`, `logout` | everything, including persisted state |

Per-script counters (calls, instructions, worst call, budget hits), a circuit breaker
that switches a script off after repeated budget hits, and a sysop command
(`/scripts`) to list them and switch scripts back on.

## What the two classes need

### War Mage ([war-mage.md](war-mage.md) on the old fork)

| Mechanic | Lua via |
|---|---|
| Class 16: HP, fighting, magic, titles, HELP | `sm.define.class`, `sm.define.help` |
| No shield | `can_use` hook refusing off-hand armour, with the stock refusal line |
| Spellstrike: a single-target attack spell with a weapon replaces the first blow, at a discounted blow cost, cast chance plus the speed bonus (capped 98), the remainder as crit for the round's blows, no after-cast extra | `round_start` hook: `player:cast_now{spell, target, energy}` and round adjustments (`crit_add`, `no_cast_extra`); `cast` hook: cast chance and energy; `fighter` hook: the crit for the round |
| The lead-in lines | `player:tell`, `room:say` |

### Armsman ([Armsman.md](Armsman.md), [armsman-plan.md](armsman-plan.md))

| Mechanic | Lua via |
|---|---|
| Class 21, titles, HELP | definitions |
| `TACTIC`, unlock levels, change cooldown, shield rules, kept across logout | `command` hook; `can_use`/equip events to drop to Balanced; persisted per-character state |
| Tactic effects: speed, crit, no-crit, hit-chance %, damage range, shield doubled/ignored, AC/DR | `fighter` hook (needs one new `Fighter` field: `hit_pct`, default 0) |
| Threatening / Stomp draw | `monster_choice` hook (adds to the roll's threshold, no extra rolls) |
| Aegis / Kick enemy accuracy | `fighter` hook on monster blows |
| Duck and Cover | `resist` hook |
| Aggressive knock-down | `blow` hook + `monster:knock_down(rounds)` |
| Counter Attack | `blow` hook on monster blows + `player:counter{target, mods}` (queued, run after the monster's blow) |
| Maneuvers and cooldowns (STRIKE, KICK, STOMP, THROW, SWEEP), Destroyer/Aegis second charges | `command` hook, session state, `round_tick` |
| Throw and Sweep | `player:extra_blow{target, weapon, mods}`, `room:hostiles()` |
| Throwing weapons, stock items marked thrown, the Black Steel Chakram | `sm.define.item` |
| Mjolnir (area lightning, stun), the Gavel (fire, burn) | `extra_blow` with element, `knock_down`, `monster:damage{amount, element}` from a `round_tick` burn |
| The Gavel in chest tables 9467/9468 | the two stock blocks replaced (`sm.define.text`) by `lua loot.high_weapons` / `lua loot.mid_weapons`, Lua tables that keep the stock odds and add the Gavel with its limit |

### Loot in Lua

Stock loot runs through three things: a monster's carried items (rolled when it's
generated, left in the room when it dies), chests (an item's spell runs a text block
whose `random` lines roll percentage tables), and room and talk scripts. PR 11 gives
Lua a way into each:

| Stock path | Lua way in |
|---|---|
| a monster's drops | `monster_loot` hook: at generation and at death, add to, change or replace what it carries |
| chests and other scripted loot | a `lua <function>` clause in any text block; replace a stock table's block with one line that calls Lua |
| limited items | `sm.loot` honours the stock limited-copy count and falls back to another entry, as the rod of might's table does by hand |

Tables are plain Lua:

```lua
sm.loot.table("high_weapons", {
  { 10, item = 1436 },                       -- cruel bone greatsword
  {  5, item = 1448 },
  {  3, item = 1475, limited = true, otherwise = 1448 },
  {  1, item = INCINERATION_GAVEL, limited = true, otherwise = 1658 },
  ...
})
```

Moving the **whole** stock loot system to Lua is then content work, not engine work:
a one-off converter that reads the stock `random` tables and writes them as Lua tables,
after which every chest points at Lua. That converter is a follow-up after point-zero;
point-zero proves the path with the two high-level chest tables.

`KICK` shares the stock word: a script command only takes a word for a character whose
`allow` function says so (an Armsman without the stock Kick ability); otherwise the stock
command runs.

## The PRs

Each PR is one branch, stacked on the one before (its PR's base is the previous branch,
so each diff shows only its own change). Each leaves the server working and passes every
check.

| # | Branch | What | Size |
|---|---|---|---|
| 0 | `lua/00-plan` | this plan | doc |
| 1 | `lua/01-script-crate` | `silvermere-script`: `mlua` (lua54, vendored), VM with sandbox (no `os`/`io`/`debug`/`require`/`load` of source; `math.random` from an injected RNG), instruction budgets, memory cap, error type; `cargo deny` and the Docker musl build verified | small-medium |
| 2 | `lua/02-loading` | `[scripts]` config (`dir`, on/off), loading `*.lua` in order, `sm.require` within the dir, `silvermere scripts check`; docs (`config.md`, `cli.md`) | small |
| 3 | `lua/03-definitions` | `sm.define.*`, checks, applied to the `WorldSnapshot` in `bin`; HELP lookup consults defined topics | medium |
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
   settled (war-mage.md, Armsman.md, armsman-plan.md decisions), copied into
   `design/` in their PRs.
