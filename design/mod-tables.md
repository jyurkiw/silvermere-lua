# Mod tables: a database space of its own for each pack

Status: **ready for review** (2026-12-02), every question answered. Gives each script pack (mod) its own tables, beside
silvermere's, which it reads but never writes. Builds on
[the script data store](script-store.md), which keeps small values in silvermere's own
tables; this adds real tables for mods that need them.

- [Summary](#summary)
- [Why](#why)
- [The rules](#the-rules)
- [Where a mod's tables live](#where-a-mods-tables-live)
- [Defining tables](#defining-tables)
- [Checks and failures](#checks-and-failures)
- [Errors that point at the docs](#errors-that-point-at-the-docs)
- [Keeping data in memory](#keeping-data-in-memory)
- [Load levels](#load-levels)
- [Other mods' tables](#other-mods-tables)
- [Silvermere's tables that get rewritten](#silvermeres-tables-that-get-rewritten)
- [Hooks instead of writes](#hooks-instead-of-writes)
- [Monsters with nobody around](#monsters-with-nobody-around)
- [Content that changes only with the mod](#content-that-changes-only-with-the-mod)
- [Installing, removing and backups](#installing-removing-and-backups)
- [Order of work](#order-of-work)
- [Decisions](#decisions)

## Summary

- Each pack that asks for tables gets a space of its own: a **PostgreSQL schema and role**
  (`mod_armsman`), or a **SQLite file** (`mods/armsman.db`). It can do anything it likes
  there.
- **Silvermere's tables are read-only to every mod.** The database enforces it on
  PostgreSQL (grants), and silvermere's code on SQLite (the main file is attached
  read-only). A mod changes the game through `sm.*` calls and hooks, never by writing to
  silvermere's tables.
- **Mods can't clobber each other.** One mod's space is closed to the others. That's the
  point of the whole design: many mods installed side by side, not one or two.
- **Tables are defined in SQL**, shipped in the pack as migrations.
- **Data lives in memory**, in stores, and is written back in batches by the same
  background writer that saves characters, so scripts never wait on the database.
- **No database calls from scripts.** A mod works only with the data in its stores. Queries
  from scripts are designed, and shelved, in [mod-queries.md](mod-queries.md).
- **Rope, not guardrails.** Beyond the read-only rule and anything that would break
  silvermere itself, nothing is forbidden. The docs say what's risky, why, and what you're
  getting into.
- **The sysop opts in.** Mod tables are off until `[scripts.tables]` turns them on.

## Why

The data store gives every pack a key-value store per character and for the world. That
covers a pet or a quest, but not data with its own shape: a caravan's route and cargo, an
auction house's lots, a guild's members and ranks. A mod that needs those wants tables,
indexes and joins.

Putting them in silvermere's schema would let one mod's migration break another's, or
silvermere's upgrades. Each mod gets its own space instead, and reads silvermere's
tables from there.

## The rules

1. **Read silvermere, write your own space.** A mod may read every silvermere table, and
   may create, change and drop anything in its own space. It may not write to
   silvermere's tables. To change the game, it calls `sm.*` or answers a hook.
2. **Your space is yours unless you share it.** Another mod reaches it only by
   declaring it as a dependency, with the access it needs, and the install grants exactly
   that ([Other mods' tables](#other-mods-tables)).
3. **Copying is encouraged.** A mod that wants silvermere data in a shape of its own
   copies it into its own tables.
4. **Every lookup is keyed by a silvermere ID**: an account, character, room, item or
   monster number. The mod's rows hang off those IDs.
5. **Don't break silvermere.** Anything a mod does that would make silvermere's own
   saves fail stops the install (see [Checks and failures](#checks-and-failures)).
   Everything else that's merely risky gets a warning and a docs section.

## Where a mod's tables live

### PostgreSQL

Today every silvermere table is in one schema: whatever the connection's `search_path`
names, normally `public`. No SQL names a schema. The one-server lock is keyed on
`current_schema()`, and one role owns everything and runs the migrations.

Each mod gets:

- **A schema**, `mod_<pack>` (`mod_armsman`), owned by the mod's role.
- **A role**, `silvermere_mod_<pack>`, with no login. It has:
  - `USAGE` on silvermere's schema and `SELECT` on its tables;
  - `REFERENCES` on the tables a mod may point at (see [Checks and failures](#checks-and-failures));
  - everything on its own schema.
- **No password.** The mod's role is granted to silvermere's role. The background writer
  runs each mod's writes in a transaction that starts with `SET LOCAL ROLE
  silvermere_mod_<pack>`, so the database itself refuses a write to silvermere's tables
  or to another mod's schema, even if silvermere's own code has a bug.
- **A `search_path` of `mod_<pack>, <silvermere's schema>`** for the mod's migrations and
  reads. The mod's SQL names its own tables and silvermere's without a schema: its own
  are found first.

Setup also runs `REVOKE CREATE ON SCHEMA public FROM PUBLIC` when silvermere's schema is
`public`. PostgreSQL 15 and later already do that by default; older versions let any role
create tables in `public`.

**Who creates them:** the install, on a privileged connection the sysop gives once.
Creating schemas and roles needs more rights than the game should run with, so the
game's own role never gets them:

```sh
silvermere scripts install jyurkiw/silvermere-modules:caravans --admin-url postgres://admin@db/silvermere
silvermere scripts install jyurkiw/silvermere-modules:caravans --print-sql   # the SQL, to run yourself
```

The admin URL is used for that install only and never stored. `--print-sql` prints what
it would run (the schema, the role, the grants and the migrations) for a sysop who'd
rather run it by hand, then `scripts install` again finds it done. `scripts update`
needs the admin URL only when a new migration or a new dependency needs a new grant.

### SQLite

SQLite has no users, so the line is held by how silvermere opens the files:

- **Each mod has a file**, `mods/<pack>.db` in a folder beside silvermere's database,
  opened for writing.
- **Silvermere's database is attached read-only** to that connection
  (`file:silvermere.db?mode=ro`). A write to it fails.
- **Unqualified names work as on PostgreSQL.** SQLite looks a table up in the mod's file
  first, then in the attached ones, so the same SQL runs on both.
- **Only silvermere's code holds the line.** Scripts have no file access, so a mod can't
  open the file another way. That's acceptable for SQLite, the small-server option.
- **Foreign keys can't cross files** in SQLite. A mod's columns that point at silvermere
  rows are plain numbers there. See [Dead IDs](#dead-ids-on-sqlite).

### A mod that needs PostgreSQL

A mod may say it needs PostgreSQL in `pack.toml`:

```toml
[tables]
database = "postgres"   # or "any" (the default) when it ships both dialects
```

Installing it on SQLite fails at once, saying so.

## Defining tables

**In SQL**, as migrations in the pack, one folder per dialect, numbered like silvermere's:

```
packs/caravans/
  pack.toml
  caravans.lua
  migrations/
    postgres/0001_routes.sql
    sqlite/0001_routes.sql
```

- A pack with only `migrations/postgres/` needs PostgreSQL, whatever `database` says.
- Silvermere keeps each mod's applied migrations in a table in the mod's own space, with a
  checksum of each file. `scripts update` runs the new ones. A changed migration that was
  already applied stops the update, as silvermere's own migrations do.
- Each mod's migrations run in one transaction on PostgreSQL. A failure rolls back
  everything, and the install changes nothing.
- A declarative format (tables described in TOML and turned into each dialect) would save
  authors writing two dialects. We'd add one only if a good one turns up that's easy to
  support.

## Checks and failures

The install runs these after the mod's migrations, still inside the transaction on
PostgreSQL.

| Check | When | On failure |
|---|---|---|
| The pack needs PostgreSQL and the database is SQLite | install, before anything runs | the install stops and says why |
| Mod tables are off (`[scripts.tables] enabled = false`) and the pack has migrations | install | the install stops and names the setting |
| A foreign key into a silvermere table blocks deletes (`NO ACTION` or `RESTRICT`) | install (PostgreSQL, from `pg_constraint`) | **the install stops.** The error names the mod, table, column and silvermere table, and points at the docs section on the fix |
| A foreign key points at a silvermere table that's rewritten on every save, or whose numbers are reused (see [the list](#silvermeres-tables-that-get-rewritten)) | install (PostgreSQL) | **a warning**, naming the table and how often it's rewritten, with the docs section. The install goes on |
| A mod table has the same name as a silvermere table | install | a warning: the mod's table hides silvermere's in the mod's own SQL |
| A migration writes to silvermere's tables | install | fails on its own: the database refuses it (PostgreSQL) or the file is read-only (SQLite) |
| An applied migration's file changed | `scripts update` | the update stops and names the file |

**Why a blocking foreign key stops the install:** a foreign key with the default delete
rule stops silvermere deleting the row it points at, so silvermere's own save fails. That
breaks the game for everyone, not just the mod. References into silvermere must be
`ON DELETE CASCADE` or `ON DELETE SET NULL`.

**Why a reference to a rewritten table is only a warning:** it hurts only the mod that
made it. Its rows vanish whenever silvermere rewrites the table it points at. Someone may
have a reason, so it's their rope.

### Dead IDs on SQLite

With no foreign keys across files, a mod's row can outlive the silvermere row it's keyed
by: a deleted character, a removed room. The docs name this risk and set the pattern for
SQLite mods:

- Check that an ID still exists in silvermere's tables before using a row keyed by it.
- Clean up in the hooks for destructive acts, such as `character_deleted`
  ([Hooks instead of writes](#hooks-instead-of-writes)).

## Errors that point at the docs

Every install failure or warning ends with the docs section to read, for example:

```
pack `caravans`: table `cargo`, column `owner` references `characters` without
ON DELETE CASCADE or SET NULL, so silvermere could never delete a character it points
at. See docs/mods.md#references-into-silvermere
```

The fix may not fit in the message, but where to look always does.

**A docs test keeps those links alive.** It scans the source for every
`docs/<file>.md#<anchor>` and fails unless that file has a heading that makes exactly
that anchor. An old error that points at a renamed section breaks the build, not a mod
author's evening. The test covers every such link, including the one there is today
(`docs/admin-api.md#reserved-routes`), and runs beside the existing `docs_in_sync` checks.

## Keeping data in memory

Scripts run inside the game loop and can't wait on the database, so a mod's data works
the way silvermere's does: read into memory at start, changed there, and written back
behind.

**A registered store.** A mod declares each table it keeps in memory in `pack.toml` ([Load levels](#load-levels)). Silvermere loads
it at start, tracks which rows change, and hands the changes to the background writer,
which writes them in batches on the mod's role. A sketch:

```lua
local cargo = sm.store('cargo')                    -- declared in pack.toml; loaded at start
local row = cargo:get(17)                         -- a copy, as sm.saved gives
row.qty = row.qty - 1
cargo:put(row)                                    -- marked changed; written behind
cargo:delete(17)
for id, row in cargo:rows() do ... end
```

- Rows are copies, as with `sm.saved`, so a save is always explicit.
- The writer is silvermere's existing write-behind, already used for characters and
  `sm.saved`. A crash loses the same few seconds of writes it would lose of a character.
- When a store's rows are loaded is its load level ([below](#load-levels)).
- **Scripts make no database calls.** A mod works only with the data in its stores. Script
  queries, with an in-memory SQLite per mod and queries checked at install, are designed
  in [mod-queries.md](mod-queries.md) and shelved for now.

**Reading silvermere's data:** at run time, ask the engine (`sm.*`). It's the truth. A
read from silvermere's tables can be a save cycle (up to 60 seconds) behind: fine for
loading at start, wrong for "how much gold does this player have now".

## Load levels

Mods differ hugely in what they need. A new class like the War Mage keeps a few values
per character. A war between Silvermere and Rhudaur, with roving groups of
level-appropriate soldiers patrolling the Dragonteeth Hills and the Darkwood, keeps a lot
of state, much of it for places no player is standing. So each store declares its **load
level** in `pack.toml`:

```toml
[tables.stores]
cargo = { key = "id" }                                # "memory", the default
journals = { key = "id", load = "character" }         # keyed by account
```

| Level | When rows are in memory | For |
|---|---|---|
| `memory` | all of them, loaded at start | data the mod needs at any moment: a class's settings, a quest line, a war's patrols |
| `character` | a character's rows, loaded when they enter the game, written back and dropped when they leave, as characters are | per-character data too big to hold for everyone at once |

- **The level is per store**, so one pack can keep its settings whole and its journals per
  character. The pack's level is the highest of its stores.
- **The sysop sees each pack's level and the stores** at install, and can cap the level:

  ```toml
  [scripts.tables]
  enabled = true
  max_load = "memory"   # refuse packs with character-level stores
  ```

- **A `memory` store counts against a size limit**, like `sm.saved`'s, set in
  `[scripts.tables]` with a per-store cap. A write past it fails and changes nothing.
- **A level that loads rows on demand** would need the waiting that scripts can't do. It's
  part of the shelved [mod-queries.md](mod-queries.md).

## Other mods' tables

A pack may use another pack's tables by declaring it as a dependency, with the access it
needs:

```toml
depends = [
  { name = "stdlib" },                               # scripts only, no tables
  { name = "caravans", tables = "read" },            # read its stores
  { name = "war-core", tables = "write" },           # read and change its stores
]
```

- **Stores are where the access applies.** `read` lets the pack get rows from the other
  pack's stores; `write` lets it put and delete them too.
- **The database grants follow.** A dependency's tables are readable by this pack's role,
  so its migrations can point foreign keys at them or build views over them. The install
  makes those grants on the admin connection (on SQLite, the other pack's file is attached
  read-only to the migrations), with default privileges, so tables the other pack adds
  later are covered.
- **The sysop sees every grant** the install is about to make, and can limit what packs may
  ask for:

  ```toml
  [scripts.tables]
  between_packs = "declared"   # "declared" (the default), "read" (no write access) or "none"
  ```

- **Stores are shared, not copied.** Every script runs in the same engine, so
  `sm.store('caravans.cargo')` from a pack that may write to `caravans` gets the owner's
  own store, the same rows in memory. Two copies of one table, each written back on its
  own, would clobber each other.
- **On SQLite**, a connection can attach only about ten files, so a pack whose migrations
  need many dependencies' tables needs PostgreSQL.
- Granting write access is the dependent pack's author asking and the sysop agreeing. It
  doesn't change the rule that silvermere's own tables are read-only.

## Silvermere's tables that get rewritten

Some silvermere tables are written by deleting a parent's rows and inserting them again.
A mod row keyed by one of those rows is lost each time. The parent rows themselves
(accounts, characters, rooms, items, monster types) are updated in place, so references
to them are safe; they go only on a real delete.

The docs carry this list, with when, why and roughly how often:

| Tables | Rewritten when | How often |
|---|---|---|
| `character_inventory`, `character_keys`, `character_spellbook`, `character_worn`, `character_trail`, `character_abilities` | each save of the character | **every 60 s** for every player in the game, plus about 30 other moments: logoff, hang-up, entering the realm, giving coins or items, bank deposits and withdrawals, training, gang join and leave, group shares, death |
| `room_floor_items`, `room_monsters` | the room's contents change: an item dropped or taken, a monster arriving or leaving | constantly in busy rooms; writes for one room are merged before they reach the database |
| `active_monster_trail`, `active_monster_hunters`, `active_monster_items`, `active_monster_spells` | the monster changed | every 60 s for each changed monster, and when it leaves the cache. **The monster's own row is deleted when it dies, and its number is reused**, so `active_monsters` itself isn't safe to point at |
| `shop_stock` | a sale or purchase | every trade |
| `shop_items` | a gang shop's STOCK, UNSTOCK or MARKUP, or an import | rare |
| `account_roles` | a role granted or revoked | rare |
| `room_exits`, `room_placed_items`, `item_abilities`, `item_classes`, `item_races`, `item_negates`, `monster_abilities`, `monster_attacks`, `monster_items`, `monster_spells`, `class_abilities`, `race_abilities`, `spell_abilities`, `action_texts` | the content is imported or rewritten | never during play |

**The right tool for each:**

- **Characters and rooms:** use the hooks below rather than the tables.
- **Active monsters:** key by the monster type (`monsters`), or track your own monsters in
  your own tables.
- **Shops:** at your own risk.
- **Accounts:** don't.
- **Game content:** an overlay ([below](#content-that-changes-only-with-the-mod)).

## Hooks instead of writes

The rule: **every action gets hooks**, and every in-game destructive act especially, so
a mod reacts to the game instead of writing to its tables. The first ones this design
needs:

| Hook | When | Gets |
|---|---|---|
| `character_saving` | before a character is saved | the record being written, which the hook may change, and the save point (`sweep`, `logoff`, `give_item`...) |
| `character_saved` | after the save is queued | the same, read-only |
| `character_deleted` | a character is deleted | the account and character IDs: the moment to clean up the mod's own tables |
| pre- and post-hooks on room events | an item dropped or taken, a monster entering or leaving | the room, the item or monster, who did it |

**A pre-hook that fails or goes over its budget** changes nothing: the record is saved
as it was, without the mod's changes, and the error is logged with the pack's name. Mods
know the budgets; going over one is the mod's problem, never the player's.

The names follow the existing hooks (`login`, `equip_changed`, `monster_loot`) and are
settled when each is built.

## Monsters with nobody around

Every active monster stays in memory. The active-monster cache only decides which ones
act (move, regenerate, follow). It has `game.buffers.monsbuf + 1` slots, 301 by default
and up to 32768. That setting is already in silvermere.toml, from upstream, so a sysop
with the machine for it can raise it. A bigger cache means more monsters acting with no
players near, which changes how the world plays as well as the work each pass does.

A mod with a monster that must keep acting, such as a trade caravan, needs more than a
big cache: a way to **pin** a monster so it never leaves the cache, or to drive it from a
script's own tick. This belongs with the pets work, whose rule is already that the
script decides whether monsters act with no players around.

There's no separate kind of monster for NPCs. A shopkeeper is an ordinary active monster
that its room names as its specific monster; when the room is visited and it isn't alive,
it's made again.

## Content that changes only with the mod

Data that a mod changes only when the mod itself is updated (new classes, items, rooms,
help text) belongs in an **overlay**: files in the pack that silvermere installs at start,
not tables a script writes. The old Rust fork built one for the War Mage
(`content/*.toml` and `design/content-overlay.md` there). That fork is leaving GitHub, but
a local copy is kept until all five classes are rebuilt as mods, and its overlay design
comes over with the port. Its checks would come
along: a change must name a record that exists, a new record's number can't belong to
someone else, and a failure stops the start, naming the record.

Porting it is a design and a set of PRs of its own. The War Mage and the Armsman would
move their fixed parts into overlays and keep their behaviour in scripts.

## Installing, removing and backups

- **Installing is what's supported.** The install runs the migrations and the checks,
  and nothing changes if any of them fails.
- **There's no real uninstall.** As with most moddable games, taking a mod out of a live
  world can leave the rest in an unknown state. `scripts remove` takes away the pack's
  scripts and leaves its space and data where they are, as it already leaves `sm.saved`
  values. Undoing a mod means restoring a backup.
- **Back up first.** Installing a pack with tables to a world that has players reminds
  the sysop to run `silvermere backup` first, in case the mod isn't what they want.
- **Backups must include the mods' spaces.** A restore that brings back silvermere's
  tables without the mods' would leave the two out of step. `silvermere backup` and
  `restore` need to cover the mod schemas (PostgreSQL) and the `mods/` files (SQLite).

## Order of work

Each step is a small PR with its own tests.

1. **The docs-anchor test**, for the link there is today. Independent of everything else.
2. **`[scripts.tables]` and the spaces:** the setting, creating a mod's schema and role or
   file, running its migrations, the migrations table, and backups that include them.
3. **The install checks** and their docs sections, with the error format above.
4. **`sm.store`:** stores at the `memory` level, written behind on the mod's role, with
   their size limits.
5. **The `character` load level**, and access to other packs' stores and tables.
6. **Hooks:** `character_deleted`, then `character_saving` and `character_saved`, then
   room events.
7. **The docs** for mod authors: the rules, the list of rewritten tables, dead IDs on
   SQLite, and the SQL patterns.

Pinning monsters goes with the pets work, and overlays get a design of their own.

## Decisions

Made in discussion (2026-12-02):

1. **Mods get their own space**, a schema or a file. This reverses keeping all script
   data in silvermere's tables. `sm.saved` stays as the simple option.
2. **Silvermere's tables are read-only to all mods.** There's no "trusted mod" with write
   access.
3. **Tables are defined in SQL**, unless an easy declarative tool turns up.
4. **Rope, not guardrails:** only what breaks silvermere stops an install. Risky
   choices get a warning and a docs section.
5. **Every install error points at a docs section**, and a test checks that the section
   exists.
6. **A mod may require PostgreSQL.**
7. **Dead IDs on SQLite are a documented limitation.** Checking that an ID still exists
   is the required pattern.
8. **No uninstall beyond removing scripts.** Restoring a backup undoes a mod.
9. **A pre-hook that fails or goes over budget** leaves the save as it was.
10. **Every action gets hooks**, destructive ones first; `character_deleted` is the
    first.
11. **Overlays come over from the old fork** for content that changes only with the mod.
12. **The install creates schemas and roles** on an admin URL given for that install only,
    never stored, or prints the SQL with `--print-sql`.
13. **No database calls from scripts.** Mods use only the data in their stores. Script
    queries are designed and shelved in [mod-queries.md](mod-queries.md).
14. **Load levels per store** (`memory`, `character`) in `pack.toml`; the pack's level is
    its highest, and the sysop can cap it.
15. **Packs may use each other's stores and tables** by declaring the dependency and the
    access it needs (`read` or `write`). The install grants it, and the sysop can limit it.
16. **SQLite mod files live in `mods/`** beside silvermere's database.
