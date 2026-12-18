# Pack tables

A database space of its own for each script pack that asks for one: a PostgreSQL schema,
or (later) a SQLite file. Packs keep data there that's bigger or more structured than
`sm.saved` holds. "Pack tables" is the name throughout; they're not the original game's
mods.

> **Status:** being built. What's here so far: the settings and what a pack's `pack.toml`
> asks for, read and checked at start. Nothing makes a space yet. The design is
> silvermere-modules' `systems/pack_tables/design/pack_tables.md`; the steps are phase 9 of
> [design/debug-plan.md](../design/debug-plan.md).

## Turning them on

```toml
[scripts.tables]
enabled = true
max_load = "character"     # or "memory": refuse packs with character-level stores
between_packs = "declared" # or "read", or "none"
row_kb = 64
store_mb = 64
```

Each key is in [config.md](config.md). Off (the default), a pack that asks for a space stops
the start, naming the setting.

## What a pack asks for

```toml
[data]
db_support = true
username = "caravans_db_user"   # PostgreSQL role; default {pack}_db_user
schema_name = "caravans"        # PostgreSQL schema; default {pack}
database = "any"                # or "postgres": the pack's SQL is PostgreSQL only

[data.stores]
cargo = { key = "id" }                          # load = "memory", the default
journals = { key = "id", load = "character" }

[db]
echo = ["rooms", "room_exits"]  # copies of silvermere's content tables; or "all"
```

- **`db_support = true`** is the request. Without it the rest of `[data]` and `[db]` is
  ignored.
- **`username` and `schema_name`** are PostgreSQL names: lower-case letters, digits and `_`,
  starting with a letter, at most 63, not starting `pg_`. A `-` in the pack's name becomes
  `_` in the defaults. Two packs can't have the same of either.
- **`database = "postgres"`** stops the start on a SQLite server.
- **`[data.stores]`**: the pack's stores, each keyed by a column, with its load level.
- **`[db] echo`**: silvermere's content tables to copy, columns only. Accounts, characters
  and live state can't be copied.

## Using another pack's tables

```toml
depends = [{ name = "caravans", tables = "read" }]   # or "write"
```

The pack depended on must have pack tables, and `scripts.tables.between_packs` must allow
the access asked for.
