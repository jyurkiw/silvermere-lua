# Mod queries: an in-memory SQLite per mod, with declared, checked queries

Status: **shelved** (2026-12-02). Possible, and worth keeping, but too much scope for now.
For now mods have no database calls in their scripts: they use only the data they keep in
their stores ([pack tables](https://github.com/jyurkiw/silvermere-modules/blob/main/systems/pack_tables/design/pack_tables.md#keeping-data-in-memory), in silvermere-modules). This records how
script queries could work if a mod ever needs more, and what was found when it was
looked at.

- [The idea](#the-idea)
- [What it costs](#what-it-costs)
- [Sandboxing and size limits](#sandboxing-and-size-limits)
- [Requiring indexes](#requiring-indexes)
- [Declared queries, checked at install](#declared-queries-checked-at-install)
- [PostgreSQL](#postgresql)
- [Catches](#catches)
- [Why it's shelved](#why-its-shelved)

## The idea

Scripts can't wait on a database: they run in the game loop, and the game has one thread.
A query against a real database would have to hand its rows back to a callback a moment
later, by which time the world has moved on.

An **in-memory SQLite database per mod** avoids the wait. It holds a copy of the mod's
tables, loaded at start. Scripts query it directly and get their rows at once, with no
callbacks. Changes still go to the mod's real tables, in its schema or file, through the
background writer. SQLite's session extension records exactly which rows a connection
changed, so the writer knows what to save.

It would suit big world simulations, such as a war between Silvermere and Rhudaur with
roving patrols, which need joins and lookups over a lot of state.

## What it costs

Measured from Python on an in-memory database of 100,000 rows. Rust calling SQLite
directly would be somewhat faster.

| Query | Time |
|---|---|
| Find one row by its key | 1.8 µs |
| Update one row | 1.1 µs |
| Insert one row | 1.0 µs |
| A join finding the soldiers in one room, with an index | 20 µs |
| The same join without the index | 1,060 µs |
| A count per region: a full scan of 100k rows | 2,400 µs |
| For comparison, a plain in-memory dictionary lookup | 0.2 µs |

- **Indexed queries are cheap:** about ten times a Lua table lookup, still around a
  microsecond. A script could make thousands each combat round.
- **Unindexed queries are the danger.** A full scan costs milliseconds, and since the game
  has one thread, a slow query stalls every player, not just the mod. The real risk is a
  careless query, not SQLite.
- **Each row handed back to Lua adds a little**, since it becomes a Lua table. Queries that
  return a few rows are fine; dumping thousands into Lua isn't.

## Sandboxing and size limits

Each mod gets its own connection, and SQLite has a control for each risk:

| Risk | Control |
|---|---|
| Growing without limit | `PRAGMA max_page_count` caps the database's size. A write past it fails with "database full" and changes nothing |
| A query running too long | a progress handler runs every N steps of SQLite's work and can stop the query, which maps onto the instruction budgets. Without it, time inside SQLite isn't counted at all: the budgets count only Lua's own work |
| Touching files | `:memory:` never touches disk, and the limit on attached databases set to 0 forbids `ATTACH` |
| Loading code | extension loading stays off, and the "defensive" setting blocks changes to the database's own structure |
| Dangerous commands | an authorizer callback approves or refuses each operation as a query is prepared, so PRAGMAs can be allow-listed |
| Huge values or queries | per-connection limits on string length, SQL length, columns and expression depth |
| Other mods | one connection per mod: a mod sees another's data only if shared on purpose |

sqlx, which silvermere uses, doesn't expose most of these. rusqlite does, but it must be a
release built on the same SQLite crate as sqlx (`libsqlite3-sys` 0.37 in the lockfile).
Which release that is hasn't been checked.

## Requiring indexes

SQLite has no setting that requires indexes, but it reports how it plans to run each
query (`EXPLAIN QUERY PLAN`), so we can refuse plans that read a whole table. Plans from a
test database:

| Query | Plan | Verdict |
|---|---|---|
| `WHERE id = 1` | `SEARCH soldiers USING INTEGER PRIMARY KEY` | allowed |
| `WHERE region = ?`, indexed | `SEARCH soldiers USING INDEX s_region` | allowed |
| `WHERE hp < 10`, not indexed | `SCAN soldiers` | refused |
| a join on `patrols.room`, not indexed | `SCAN p`, then `SEARCH s` | refused, naming `patrols` |
| `GROUP BY region` | `SCAN soldiers USING COVERING INDEX` | refused: it still reads every row, through the index |
| `ORDER BY hp` | `SCAN soldiers`, `USE TEMP B-TREE FOR ORDER BY` | refused: a scan and a sort |

- **Automatic indexes are turned off** (`PRAGMA automatic_index = OFF`). Otherwise SQLite
  quietly builds a throwaway index on each run of a query that lacks one, which costs as
  much as a scan. With them off, the plan shows the plain scan, and the check sees it.
- **Statistics aren't collected** (`ANALYZE` is never run), so SQLite plans a query the same
  way every time, whatever the data has grown to.
- **Two more layers at run time**, as a backstop. SQLite counts the rows each query steps
  through in full scans, and a cap on that count catches anything that slips past. The
  time budget (the progress handler) stops a query that's indexed but still huge, like a
  join that fans out to a million rows.

## Declared queries, checked at install

The goal: an installed mod is trusted by the time players hit it. So the index check runs
at install, not when a player triggers a query. That needs every query known in advance,
so **queries are declared in the pack**, never built in scripts:

```
packs/war/
  queries/
    soldiers_in_room.sql    -- SELECT ... FROM patrols p JOIN soldiers s ... WHERE p.room = :room
    casualties_tally.sql    -- scan: allowed (the nightly tally)
```

```lua
local rows = sm.query('soldiers_in_room', { room = r })   -- by name, values only
```

- **Every query a player can trigger is known at install.** Install runs the mod's
  migrations on a scratch in-memory copy, prepares every declared query, and checks each
  plan. A full scan, a temporary sort or an automatic index fails the install. The error
  names the query file, the table and the column, and points at a docs section on indexes,
  as the other install checks do.
- **Deliberate scans are declared, not hidden.** A query marked `scan: allowed` passes,
  under the run-time caps, and the install lists those to the sysop with the grants.
- **Plans can't change behind your back.** The SQL text is fixed, values are bound as
  parameters, and no statistics are collected. Only a migration can change a plan, and
  `scripts update` checks again.
- **No SQL injection**: scripts pass values, never text that becomes SQL.

**Where the check runs:**

- `scripts check --pack <folder>`: for authors before publishing, and in their CI.
- `scripts install` and `scripts update`: mandatory. A failing pack isn't installed.
- **Server start:** a cheap check again, in case a silvermere upgrade brought a SQLite that
  plans differently. A failure stops the start, naming the pack, as the pack checks
  already do.

The plan's text isn't a promise: SQLite says its format may change between versions. Ours
is pinned (built into the crate), and a test running the cases above would catch a change
when we upgrade.

## PostgreSQL

The plan check suits the in-memory copies, not real PostgreSQL tables. PostgreSQL's planner
legitimately chooses full scans on small tables and changes plans as data grows, so a
check at install, against an empty schema, would refuse good queries and pass ones that
turn slow later.

For any query against a real PostgreSQL table, the guard is a time limit on the mod's
role: `ALTER ROLE silvermere_mod_war SET statement_timeout = '200ms'`. PostgreSQL cancels a
slow query on its own.

## Catches

- **The queries are SQLite's dialect**, even on a PostgreSQL server, and the in-memory copy
  needs SQLite versions of the mod's migrations.
- **Memory:** the copy costs RAM beside the stores, with its own cap.
- **Loading at start** takes longer for big tables.
- **Silvermere's own data isn't in the copy.** It could be offered later as SQLite virtual
  tables backed by the engine's in-memory world, which would also be fresher than
  silvermere's database.

## Why it's shelved

It's a large piece of work: a second SQLite crate, the sandbox, the change tracking, the
declared queries and their checks, and a dialect for authors to learn. Stores cover what
mods need now. If a real mod outgrows them, this is where to start.
