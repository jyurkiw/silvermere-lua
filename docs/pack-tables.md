# Pack tables

A database space of its own for each script pack that asks for one: a PostgreSQL schema,
or (later) a SQLite file. Packs keep data there that's bigger or more structured than
`sm.saved` holds. "Pack tables" is the name throughout; they're not the original game's
mods.

> **Status:** being built. What's here so far: the settings and what a pack's `pack.toml`
> asks for, read and checked at start and at install; spaces made on PostgreSQL; and the
> packs' migrations and echo tables. No stores yet; SQLite comes later. The design is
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
routes = { key = ["from_room", "to_room"] }     # a key of more than one column
journals = { key = "entry", load = "character", character = "character_id" }

[db]
echo = ["rooms", "room_exits"]  # copies of silvermere's content tables; or "all"
```

- **`db_support = true`** is the request. Without it the rest of `[data]` and `[db]` is
  ignored.
- **`username` and `schema_name`** are PostgreSQL names: lower-case letters, digits and `_`,
  starting with a letter, at most 63, not starting `pg_`. A `-` in the pack's name becomes
  `_` in the defaults. Two packs can't have the same of either.
- **`database = "postgres"`** stops the start on a SQLite server.
- **`[data.stores]`**: the pack's stores, each keyed by one column or a list of them, with
  its load level; see [Stores](#stores).
- **`[db] echo`**: silvermere's content tables to copy, columns only. Accounts, characters
  and live state can't be copied.

## Using another pack's tables

```toml
depends = [{ name = "caravans", tables = "read" }]   # or "write"
```

The pack depended on must have pack tables, and `scripts.tables.between_packs` must allow
the access asked for.

## Making a space

On PostgreSQL a pack's space is a **schema owned by the pack's role**, which has a
[login of its own](#the-packs-login). Silvermere's database user is made a member of that
role, so it (and the tools) read and write the pack's tables directly. The role may read
silvermere's tables, never write them, and can't reach other packs' schemas.

Making roles and schemas takes rights silvermere's own user shouldn't have, so
`scripts install` and `scripts update` take one of:

- **`--admin-url URL`**: a connection allowed to create roles and schemas, used for this
  run only and never stored. It's a PostgreSQL address, not the admin API's:

  ```sh
  silvermere scripts install jyurkiw/silvermere-modules:caravans \
    --admin-url postgres://postgres:secret@localhost/silvermere
  ```

- **`--print-sql`**: prints the SQL and stops, changing nothing. Run it as an admin
  (`psql -f`), then run the install again; it finds the space ready.

With neither, an install of a pack that needs a space stops and says so. A space that's
already made is left as it is.

The SQL for a pack `caravans`, with silvermere's tables in `public`:

```sql
CREATE ROLE "caravans_db_user" LOGIN PASSWORD 'SCRAM-SHA-256$4096:...';
CREATE SCHEMA "caravans" AUTHORIZATION "caravans_db_user";
GRANT "caravans_db_user" TO "silvermere";
GRANT USAGE ON SCHEMA "public" TO "caravans_db_user";
GRANT SELECT, REFERENCES ON ALL TABLES IN SCHEMA "public" TO "caravans_db_user";
ALTER DEFAULT PRIVILEGES FOR ROLE "silvermere" IN SCHEMA "public"
  GRANT SELECT, REFERENCES ON TABLES TO "caravans_db_user";
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
```

## When something is in the way

If the role or the schema a pack asks for already exists and isn't that pack's finished
space (another pack's, or something else on the server), the install **keeps the pack but
makes no space**, names what's in the way and exits 1. The server won't start until the
pack has its space.

Set `username` / `schema_name` in `scripts/packs/<pack>/pack.toml` to free names, or remove
what's in the way, then make the space on its own:

```sh
silvermere scripts db init <pack> --admin-url postgres://postgres:secret@localhost/silvermere
silvermere scripts db init <pack> --print-sql      # or print the SQL to run yourself
```

It does what the install would have: makes the space and runs the pack's migrations. A space that's already ready is left as it is, and only migrations not applied yet run.

> Editing `pack.toml` marks the pack edited since install, and `scripts update` warns before
> replacing it: set the names again after an update, or the start will find no space under
> the pack's default names.

At start, on PostgreSQL with `scripts.tables.enabled`, each installed pack's space is
checked; one that's missing or in the way stops the start, naming the pack and the
command to run.

**A pack's tables belong to its role.** Its [migrations](#migrations) run as the role, so
what they make is the pack's; silvermere's user reaches it through the membership.

## The pack's login

A pack's SQL (its [migrations](#migrations)) runs on a connection that **logs in as the
pack's role**. Running it as silvermere's user under `SET ROLE` wouldn't hold: the SQL
could say `RESET ROLE` and carry on as silvermere's user. Logged in as the pack, `RESET ROLE`
lands on the pack, and `SET ROLE` to anyone else is refused.

- **The password** is made by silvermere when the space is made, 32 random bytes, and kept
  in `data/pack-tables/<role>.secret` (readable only by silvermere's user on Linux). The
  database is given only its SCRAM-SHA-256 hash, so the password isn't in the SQL, a server
  log or `--print-sql`'s output.
- **The database must let the role connect** the way it lets silvermere's user: same host,
  same database. With a `pg_hba.conf` that names users, add the pack's role (or a group) with
  `scram-sha-256`. When the login fails, the install, update and start say so.
- **A lost password** (the data directory moved without `data/pack-tables/`, or a restore
  onto a new server): the start says the role can't log in. `scripts db init <pack>` with
  `--admin-url` or `--print-sql` gives the role a new password and keeps it.

## Migrations

A pack defines its tables in SQL, one file per change, numbered, in a folder for each
database:

```
packs/caravans/
  pack.toml
  caravans.lua
  migrations/
    postgres/0001_routes.sql
    postgres/0002_cargo.sql
```

- **Names:** `NNNN_name.sql`: digits, `_`, then lower-case letters, digits and `_`. They run
  in number order; two files can't share a number.
- **They run as the pack's role**, with its schema first on the search path, so what they
  make belongs to the pack and silvermere's tables can only be read. Name the schema anyway
  (`CREATE TABLE caravans.routes ...`).
- **When:** at `scripts install` and `scripts update`, after the scripts pass their check,
  and at `scripts db init`. Only files not applied yet run.
- **All or nothing, per pack:** each pack's pending migrations run in one transaction on
  its own login. If one fails (a syntax error, or a write to silvermere's tables, which the
  database refuses), none of that pack's is kept, the run stops, and the install or update
  is undone. Packs that ran before it keep theirs: they're recorded as applied, so the next
  install or `scripts db init` carries on from there.
- **Recorded** in `<schema>.pack_migrations`, with each file's checksum. **Never edit a file
  that's been applied:** an update with a changed or missing applied file stops, naming it.
  Make the change a new migration.
- **At start**, a pack whose migrations don't match what's applied (one not applied yet, or
  an applied file changed) stops the start, naming the pack; `scripts db init <pack>` applies
  what's pending.
- A pack with a `migrations/` folder needs a folder for the server's database
  (`migrations/postgres/`); a pack with none has no migrations.

## Stores

A store is one of the pack's tables, held in memory so a script reads it without waiting
for the database. Each `[data.stores]` entry names a table the pack's migrations make, in
the pack's schema, and the columns its rows are kept by:

```lua
local cargo = sm.store('cargo')
local crate = cargo:get(17)              -- a copy of the row, or nil
crate.qty = crate.qty - 1
cargo:put(crate)                          -- saves it
cargo:delete(17)                          -- true if there was a row
for id, row in cargo:rows() do ... end    -- every row, in key order

local routes = sm.store('routes')
routes:get(1001, 1002)                    -- one value per key column, in the key's order
for key, row in routes:rows() do          -- key is { from_room, to_room } here
  print(key[1], key[2], row.toll)
end
```

- **A row** is a table by column name. Copies go both ways: changing a row you got changes
  nothing until you `put` it. `put` adds the row or replaces the one with the same key.
- **The table decides what a row may hold.** At start silvermere reads the table's columns,
  and `put` checks a row against them: the type (integers, `real`, `double precision`,
  `text`, `varchar(n)`, `boolean`, `json`, `jsonb`), `NOT NULL`, a `varchar`'s length and
  an integer column's range. A name that isn't a column is an error, so a misspelling is
  found at once. A column the row leaves out takes its default when that's a plain value
  (`DEFAULT 0`, `DEFAULT 'none'`), or null; a default like `now()` can't be copied, so a row
  must give that column. A refused `put` is an error naming the store and the column, and
  changes nothing.
- **`json` and `jsonb` columns** hold Lua tables, with the rules of `sm.saved` values
  ([scripting.md](scripting.md)): strings, numbers, booleans, lists and string-keyed tables.
- **Written behind.** A `put` or `delete` changes memory at once; the database is written in
  the background by silvermere's persistence worker, an upsert on the key (`INSERT ... ON
  CONFLICT ... DO UPDATE`) or a delete. A write the database refuses (a `CHECK`, a foreign
  key) is logged and skipped; memory keeps the change.
- **Tiers.** `get` and `rows` can be called anywhere; `put` and `delete` are Action-tier, so
  not in hooks that run on every blow.
- **Limits.** `scripts.tables.row_kb` per row and `scripts.tables.store_mb` per store (per
  character in a character-level store), both
  in [config.md](config.md). A `put` past one is an error; a table already bigger than
  `store_mb` stops the start.
- **A store is its own pack's.** `sm.store('cargo')` in pack `caravans` is caravans' `cargo`;
  a script outside a pack has no stores. Keep the table changed only through the store
  while the server is up: a row written another way isn't seen until the next start, and may
  be overwritten.

At start each store is checked, and the server doesn't start if:

- the table isn't in the pack's schema;
- a column has a type a store can't hold;
- a key column isn't in the table, or is a float or JSON;
- the table has no primary key or unique constraint on exactly the key's columns (and the
  character column, for a character-level store), which the upsert needs.

### Rows while the scripts load

`get`, `put`, `delete` and `rows` are for play: while scripts load, they're errors. A pack
that builds its definitions from its table (rooms whose exits are kept there, say) reads the
rows with `at_start`:

```lua
for _, row in ipairs(sm.store('caves'):at_start()) do
  sm.define.room{ id = 'cave_' .. row.id, map = MAP, name = row.name, desc = row.descr }
end
```

- It's a list of every row by column name, in key order. A column that is null is left out.
- **The rows are as they were when the server started.** The scripts load more than once in a
  run, and each load, and any later call in play, gets the same list, so the definitions
  don't change under a running world. What the pack `put`s in the meantime shows in `rows` at
  once, and in `at_start` after the next start.
- **The list may be empty:** on a pack's first start, and in `silvermere scripts check` and
  `scripts install`, which run without the pack's tables. The scripts must load without it.
- Only for a memory-level store. A character-level store's list is always empty.

### Rows kept by character

A `load = "character"` store keeps each character's rows apart, and loads them when the
character logs in. `character` names the column holding the character's `characters.id`;
silvermere fills it in, so scripts never see or set it, and it isn't part of `key`:

```toml
[data.stores]
journals = { key = "entry", load = "character", character = "character_id" }
```

```sql
CREATE TABLE journals (
  entry        INTEGER NOT NULL,
  character_id BIGINT NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
  note         TEXT NOT NULL,
  PRIMARY KEY (entry, character_id)
);
```

Every call takes the player first: `get(p, ...)`, `put(p, row)`, `delete(p, ...)` and
`rows(p)`. One character never sees another's rows.

- **Loaded at the first login** in a run, and kept after the character leaves, so memory has
  every change even while one is still being written. A later login in the same run doesn't
  read the rows again.
- **A deleted character's rows** leave memory when it's deleted or rerolled, and its account
  starts again with none. Give the character column `REFERENCES characters(id) ON DELETE
  CASCADE` so the database drops them too (see [References into
  silvermere](#references-into-silvermere)); without it they stay in the table, belonging
  to no one.
- **The key is the character's own:** the table's unique key is the key's columns plus the
  character column, and start checks it is.
- **`store_mb` is per character** for these stores.
- A character not yet saved has no `characters.id`; a new character is saved when it's made,
  before scripts see it in the game, so in practice this doesn't come up. If it did, the
  write would be logged and skipped.

## The echo

`[db] echo` gives a pack **copies of silvermere's content tables** in its own schema, so it
can keep rows shaped like silvermere's (its own rooms, its exits) and combine the two:

```sql
SELECT map, room, name FROM public.rooms      -- silvermere's
UNION ALL
SELECT map, room, name FROM caravans.rooms    -- the pack's, same columns
```

- **Which:** the tables listed, or `"all"`: `rooms`, `room_exits`, `room_placed_items`,
  `items`, `item_abilities`, `item_classes`, `item_races`, `item_negates`, `monsters`,
  `monster_abilities`, `monster_attacks`, `monster_items`, `monster_spells`, `spells`,
  `spell_abilities`, `classes`, `class_abilities`, `races`, `race_abilities`, `shops`,
  `shop_items`, `actions`, `action_texts`, `messages`, `text_blocks`, `help_topics`.
  Accounts, characters and live state can't be copied.
- **The columns, not the rules:** silvermere's columns, types, `NOT NULL` and defaults, with
  **no keys, foreign keys or indexes**, and **no sequence on `id`**: both sides can have
  `id = 1`. Join on the game's numbers (`map`, `room`, `number`). Add the indexes you want in
  a migration.
- **Made** at install, update and `scripts db init`, before the pack's migrations (so they
  can index the copies), owned by the pack. A copy that's already there is left alone; one
  the pack stops naming is kept, since its rows are the pack's.
- **They start empty, and the pack fills them.** The engine never writes a pack's records
  into them: rebuild them at each start, or keep rows between starts.
- **When silvermere's schema changes**, nothing updates the copies.

## References into silvermere

A pack's tables may point at silvermere's rows with foreign keys (its role has
`REFERENCES`), but only with **`ON DELETE CASCADE`** or **`ON DELETE SET NULL`**:

```sql
CREATE TABLE caravans.cargo (
  id     BIGINT PRIMARY KEY,
  owner  BIGINT REFERENCES public.characters (id) ON DELETE CASCADE
);
```

With the default (`NO ACTION`) or `RESTRICT`, silvermere could never delete the row it
points at, so silvermere's own saves would fail, for everyone. The install checks every
foreign key from the pack's schema into silvermere's after its migrations; one that would
block a delete **stops the install**, names the table, column and silvermere table, and none
of the migrations is kept.

## Tables that get rewritten

Some of silvermere's tables are written by deleting a parent's rows and inserting them
again, so a pack row keyed by one of their rows is lost each time. A foreign key into one of
them is allowed, with a **warning** at install naming the table and how often:

- `character_inventory`, `character_keys`, `character_spellbook`, `character_worn`,
  `character_trail`, `character_abilities`: every save of the character (every 60 s in play).
- `room_floor_items`, `room_monsters`: whenever the room's contents change.
- `active_monsters` (deleted on death, numbers reused), `active_monster_trail`,
  `active_monster_hunters`, `active_monster_items`, `active_monster_spells`.
- `shop_stock` (every trade), `shop_items` (gang shops, imports), `account_roles`.
- `room_exits`, `room_placed_items`, `item_*`, `monster_*` (not `monsters`),
  `class_abilities`, `race_abilities`, `spell_abilities`, `action_texts`: when content is
  imported or rewritten.

Parents (`accounts`, `characters`, `rooms`, `items`, `monsters`, `classes`, ...) are updated
in place, not rewritten, but their rows can still be **deleted**, and your rows go with them
(`CASCADE`) or lose the reference (`SET NULL`):

- an account or character when it's deleted, and a character when it's rerolled;
- a room, item, monster, spell, class, race or shop when the mod pack that added it is
  undone;
- a gang when it's disbanded.

For the rewritten tables, key by the game's own numbers instead, or keep your own copy.

## Backups and restore

**`silvermere backup`** copies the packs' schemas with the rest of the database: `pg_dump`
dumps every schema in it.

**`silvermere restore`** brings them back, with three things to put right afterwards: the
restore (`pg_restore --no-owner --no-privileges`) gives every restored table to silvermere's
database user instead of the pack's role, leaves out the packs' grants on silvermere's
tables, and roles belong to the server rather than the database, so on a new server the
packs' roles don't exist. The restore names each pack to fix, and the server won't start
until it's done:

```sh
silvermere scripts db init caravans --admin-url postgres://postgres:secret@localhost/silvermere
```

It makes the role again if it's gone, gives it its login (the kept password, or a new
one), hands the schema and everything in it back to the role, and puts back its read
grants on silvermere's schema. The pack's data and its applied
migrations are kept as restored; nothing runs again. `--print-sql` prints that SQL instead.