//! A pack's migrations: `migrations/postgres/NNNN_name.sql` in the pack, run in order as the
//! pack's role, each recorded with its checksum in `<schema>.pack_migrations` so a changed
//! file is caught (docs/pack-tables.md#migrations).

use std::path::Path;

use sha2::{Digest, Sha256};
use silvermere_db::Db;
use silvermere_script::pack::Tables;
use sqlx::{Executor, Row};

use super::postgres::{Game, ident};

/// The table in each pack's schema that records its applied migrations.
pub const APPLIED: &str = "pack_migrations";

/// The folder of a dialect's migrations, under the pack's `migrations/`.
pub const POSTGRES: &str = "postgres";

/// One migration file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migration {
    pub version: i64,
    /// The file's name, `0001_routes.sql`.
    pub file: String,
    pub sql: String,
    /// SHA-256 of the file, hex.
    pub checksum: String,
}

/// The migrations in `pack_dir/migrations/<dialect>/`, in order. None when the pack has no
/// `migrations/` folder; an error when it has one with no folder for `dialect`, or a file
/// that isn't `NNNN_name.sql`, or two files with one number.
pub fn read(pack_dir: &Path, dialect: &str) -> Result<Vec<Migration>, String> {
    let root = pack_dir.join("migrations");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let dir = root.join(dialect);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Err(format!(
            "it has migrations/, and no migrations/{dialect}/ for this database"
        ));
    };
    let mut out: Vec<Migration> = Vec::new();
    for e in entries.flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        if file.starts_with('.') {
            continue;
        }
        let version = file
            .strip_suffix(".sql")
            .and_then(|stem| stem.split_once('_'))
            .filter(|(n, name)| {
                !n.is_empty()
                    && n.chars().all(|c| c.is_ascii_digit())
                    && !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            })
            .and_then(|(n, _)| n.parse::<i64>().ok())
            .ok_or_else(|| {
                format!(
                    "migrations/{dialect}/{file}: a migration is NNNN_name.sql (digits, then lower-case letters, digits and _)"
                )
            })?;
        let bytes =
            std::fs::read(e.path()).map_err(|err| format!("migrations/{dialect}/{file}: {err}"))?;
        let sql = String::from_utf8(bytes.clone())
            .map_err(|_| format!("migrations/{dialect}/{file}: not UTF-8 text"))?;
        if let Some(other) = out.iter().find(|m| m.version == version) {
            return Err(format!(
                "migrations/{dialect}/{file} and {} have the same number",
                other.file
            ));
        }
        out.push(Migration {
            version,
            file,
            sql,
            checksum: Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        });
    }
    out.sort_by_key(|m| m.version);
    Ok(out)
}

/// One applied migration, as `pack_migrations` records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub version: i64,
    pub file: String,
    pub checksum: String,
}

/// The files of `files` not yet applied, in order; or why the two don't match: an applied
/// file changed or gone.
pub fn pending<'a>(
    files: &'a [Migration],
    applied: &[Applied],
) -> Result<Vec<&'a Migration>, String> {
    for a in applied {
        match files.iter().find(|m| m.version == a.version) {
            None => {
                return Err(format!(
                    "migration {} was applied, and its file is gone",
                    a.file
                ));
            }
            Some(m) if m.checksum != a.checksum => {
                return Err(format!(
                    "migration {} changed after it was applied; put it back, and make the change a new migration",
                    m.file
                ));
            }
            Some(_) => {}
        }
    }
    Ok(files
        .iter()
        .filter(|m| !applied.iter().any(|a| a.version == m.version))
        .collect())
}

/// What `pack_migrations` in `schema` records, read by silvermere's user; none when the
/// table isn't there yet.
pub async fn applied(db: &Db, schema: &str) -> anyhow::Result<Vec<Applied>> {
    let table = format!("{}.{}", ident(schema), ident(APPLIED));
    let exists: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
        .bind(&table)
        .fetch_one(&db.pool())
        .await?;
    if exists.is_none() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT version, file, checksum FROM {table} ORDER BY version"
    )))
    .fetch_all(&db.pool())
    .await?;
    rows.iter()
        .map(|r| {
            Ok(Applied {
                version: r.try_get("version")?,
                file: r.try_get("file")?,
                checksum: r.try_get("checksum")?,
            })
        })
        .collect()
}

/// One pack's share of a run: its space, its files, and the URL that logs in as its role
/// ([`super::login::url`]).
pub struct PackRun<'a> {
    pub pack: &'a str,
    pub tables: &'a Tables,
    pub files: &'a [Migration],
    pub url: String,
}

/// Applies each pack's pending migrations, a transaction per pack, on a connection logged in
/// as the pack's role with its schema first on the search path: what it makes is the pack's,
/// silvermere's tables are read-only to it, and there's no other role for its SQL to step
/// into (`RESET ROLE` lands on the pack). A failure rolls back that pack's run and stops;
/// packs before it keep theirs, recorded as applied. Returns a line for each echo table
/// made and each migration applied.
pub async fn run(game: &Game, packs: &[PackRun<'_>]) -> anyhow::Result<Vec<String>> {
    let mut done = Vec::new();
    for p in packs {
        sqlx::any::install_default_drivers();
        let mut conn = <sqlx::AnyConnection as sqlx::Connection>::connect(&p.url)
            .await
            .map_err(|e| {
                anyhow::anyhow!(
                    "pack `{}`: logging in as its role `{}` failed: {e}. The database's pg_hba.conf must let it connect as silvermere's user does; see docs/pack-tables.md#the-packs-login",
                    p.pack,
                    p.tables.username
                )
            })?;
        let r = run_pack(&mut conn, game, p, &mut done).await;
        let _ = sqlx::Connection::close(conn).await;
        r?;
    }
    Ok(done)
}

async fn run_pack(
    conn: &mut sqlx::AnyConnection,
    game: &Game,
    p: &PackRun<'_>,
    done: &mut Vec<String>,
) -> anyhow::Result<()> {
    let mut tx = sqlx::Connection::begin(conn).await?;
    {
        let schema = ident(&p.tables.schema_name);
        let table = format!("{schema}.{}", ident(APPLIED));
        for sql in [
            format!("SET LOCAL search_path = {schema}, {}", ident(&game.schema)),
            format!(
                "CREATE TABLE IF NOT EXISTS {table} (version BIGINT PRIMARY KEY, file TEXT NOT NULL, checksum TEXT NOT NULL, applied_at TIMESTAMPTZ NOT NULL DEFAULT now())"
            ),
            // two installs at once wait for each other here
            format!("LOCK TABLE {table} IN EXCLUSIVE MODE"),
        ] {
            tx.execute(sqlx::AssertSqlSafe(sql.clone()))
                .await
                .map_err(|e| anyhow::anyhow!("pack `{}`: {sql}: {e}", p.pack))?;
        }
        // the echo first, so migrations can index the copies
        for t in p.tables.echo.tables() {
            if echo_table(&mut tx, p, game, t).await? {
                done.push(format!("made {}: echo of {t}", p.pack));
            }
        }
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT version, file, checksum FROM {table} ORDER BY version"
        )))
        .fetch_all(&mut *tx)
        .await?;
        let applied: Vec<Applied> = rows
            .iter()
            .map(|r| {
                Ok(Applied {
                    version: r.try_get("version")?,
                    file: r.try_get("file")?,
                    checksum: r.try_get("checksum")?,
                })
            })
            .collect::<Result<_, sqlx::Error>>()?;
        let todo =
            pending(p.files, &applied).map_err(|e| anyhow::anyhow!("pack `{}`: {e}", p.pack))?;
        for m in todo {
            sqlx::raw_sql(sqlx::AssertSqlSafe(m.sql.clone()))
                .execute(&mut *tx)
                .await
                .map_err(|e| {
                    anyhow::anyhow!(
                        "pack `{}`: migrations/{POSTGRES}/{} failed, so none of its migrations were applied: {e}",
                        p.pack,
                        m.file
                    )
                })?;
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO {table} (version, file, checksum) VALUES ($1, $2, $3)"
            )))
            .bind(m.version)
            .bind(&m.file)
            .bind(&m.checksum)
            .execute(&mut *tx)
            .await?;
            done.push(format!("applied {}: {}", p.pack, m.file));
        }
        done.extend(check_references(&mut tx, p, game).await?);
    }
    tx.commit().await?;
    Ok(())
}

/// Silvermere's tables whose rows are deleted and written again, and when: a pack row keyed
/// by one is lost each time (docs/pack-tables.md#tables-that-get-rewritten).
pub const REWRITTEN: &[(&str, &str)] = &[
    (
        "character_inventory",
        "at every save of the character, every 60 s in play",
    ),
    (
        "character_keys",
        "at every save of the character, every 60 s in play",
    ),
    (
        "character_spellbook",
        "at every save of the character, every 60 s in play",
    ),
    (
        "character_worn",
        "at every save of the character, every 60 s in play",
    ),
    (
        "character_trail",
        "at every save of the character, every 60 s in play",
    ),
    (
        "character_abilities",
        "at every save of the character, every 60 s in play",
    ),
    ("room_floor_items", "whenever the room's contents change"),
    ("room_monsters", "whenever the room's contents change"),
    (
        "active_monsters",
        "when the monster dies, and its numbers are reused",
    ),
    (
        "active_monster_trail",
        "every 60 s for each changed monster",
    ),
    (
        "active_monster_hunters",
        "every 60 s for each changed monster",
    ),
    (
        "active_monster_items",
        "every 60 s for each changed monster",
    ),
    (
        "active_monster_spells",
        "every 60 s for each changed monster",
    ),
    ("shop_stock", "at every sale or purchase"),
    (
        "shop_items",
        "when a gang shop's stock changes, or at an import",
    ),
    ("account_roles", "when a role is granted or revoked"),
    ("room_exits", "when content is imported or rewritten"),
    ("room_placed_items", "when content is imported or rewritten"),
    ("item_abilities", "when content is imported or rewritten"),
    ("item_classes", "when content is imported or rewritten"),
    ("item_races", "when content is imported or rewritten"),
    ("item_negates", "when content is imported or rewritten"),
    ("monster_abilities", "when content is imported or rewritten"),
    ("monster_attacks", "when content is imported or rewritten"),
    ("monster_items", "when content is imported or rewritten"),
    ("monster_spells", "when content is imported or rewritten"),
    ("class_abilities", "when content is imported or rewritten"),
    ("race_abilities", "when content is imported or rewritten"),
    ("spell_abilities", "when content is imported or rewritten"),
    ("action_texts", "when content is imported or rewritten"),
];

/// The pack's foreign keys into silvermere's schema: one that would block silvermere's
/// deletes (`NO ACTION` or `RESTRICT`) is an error, since silvermere's own saves would then
/// fail; one into a table silvermere rewrites is a warning, returned as a line, since it
/// hurts only the pack.
async fn check_references(
    tx: &mut sqlx::AnyConnection,
    p: &PackRun<'_>,
    game: &Game,
) -> anyhow::Result<Vec<String>> {
    let rows = sqlx::query(
        "SELECT cl.relname::text AS tbl, a.attname::text AS col, fcl.relname::text AS target, \
                c.confdeltype::text AS on_delete \
         FROM pg_constraint c \
         JOIN pg_class cl ON cl.oid = c.conrelid \
         JOIN pg_namespace n ON n.oid = cl.relnamespace \
         JOIN pg_class fcl ON fcl.oid = c.confrelid \
         JOIN pg_namespace fns ON fns.oid = fcl.relnamespace \
         JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = c.conkey[1] \
         WHERE c.contype = 'f' AND n.nspname = $1 AND fns.nspname = $2 \
         ORDER BY cl.relname, a.attname",
    )
    .bind(&p.tables.schema_name)
    .bind(&game.schema)
    .fetch_all(&mut *tx)
    .await?;
    let mut blocking = Vec::new();
    let mut warnings = Vec::new();
    for r in rows {
        let (tbl, col, target, on_delete): (String, String, String, String) = (
            r.try_get("tbl")?,
            r.try_get("col")?,
            r.try_get("target")?,
            r.try_get("on_delete")?,
        );
        // a: NO ACTION, r: RESTRICT; c: CASCADE, n: SET NULL, d: SET DEFAULT
        if matches!(on_delete.as_str(), "a" | "r") {
            blocking.push(format!(
                "pack `{}`: table `{tbl}`, column `{col}` references `{target}` without ON DELETE CASCADE or SET NULL, so silvermere could never delete a `{target}` row it points at. See docs/pack-tables.md#references-into-silvermere",
                p.pack
            ));
        }
        if let Some((_, when)) = REWRITTEN.iter().find(|(t, _)| *t == target) {
            warnings.push(format!(
                "warning: pack `{}`: table `{tbl}`, column `{col}` references `{target}`, which silvermere rewrites {when}; the rows pointing at it go each time. See docs/pack-tables.md#tables-that-get-rewritten",
                p.pack
            ));
        }
    }
    if !blocking.is_empty() {
        anyhow::bail!(
            "{}\nnone of its migrations were applied",
            blocking.join("\n")
        );
    }
    Ok(warnings)
}

/// Makes the pack's copy of silvermere's table `t`, as the pack (the role is already set),
/// unless it has one: the columns, their types, NOT NULL and their defaults, without keys,
/// foreign keys, indexes or a sequence default (`nextval`), so both sides can hold
/// `id = 1`. Returns whether it made one. An echo table the pack no longer names is left:
/// its rows are the pack's.
async fn echo_table(
    tx: &mut sqlx::AnyConnection,
    p: &PackRun<'_>,
    game: &Game,
    t: &str,
) -> anyhow::Result<bool> {
    let (schema, base) = (ident(&p.tables.schema_name), ident(&game.schema));
    let copy = format!("{schema}.{}", ident(t));
    let original = format!("{base}.{}", ident(t));
    let theirs: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
        .bind(&original)
        .fetch_one(&mut *tx)
        .await?;
    if theirs.is_none() {
        anyhow::bail!(
            "pack `{}`: [db] echo names `{t}`, and silvermere's database has no such table",
            p.pack
        );
    }
    let ours: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
        .bind(&copy)
        .fetch_one(&mut *tx)
        .await?;
    if ours.is_some() {
        return Ok(false);
    }
    tx.execute(sqlx::AssertSqlSafe(format!(
        "CREATE TABLE {copy} (LIKE {original})"
    )))
    .await
    .map_err(|e| anyhow::anyhow!("pack `{}`: the echo of {t}: {e}", p.pack))?;
    let defaults = sqlx::query(
        "SELECT column_name::text AS name, column_default::text AS def FROM information_schema.columns \
         WHERE table_schema = $1 AND table_name = $2 AND column_default IS NOT NULL \
         AND column_default NOT LIKE 'nextval(%'",
    )
    .bind(&game.schema)
    .bind(t)
    .fetch_all(&mut *tx)
    .await?;
    for r in defaults {
        let (name, def): (String, String) = (r.try_get("name")?, r.try_get("def")?);
        tx.execute(sqlx::AssertSqlSafe(format!(
            "ALTER TABLE {copy} ALTER COLUMN {} SET DEFAULT {def}",
            ident(&name)
        )))
        .await
        .map_err(|e| anyhow::anyhow!("pack `{}`: the echo of {t}: {e}", p.pack))?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn pack(files: &[(&str, &str)]) -> Dir {
        let d = std::env::temp_dir().join(format!(
            "sm-migrations-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        for (path, text) in files {
            let p = d.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    #[test]
    fn files_are_read_in_order_and_bad_names_refused() {
        let d = pack(&[
            (
                "migrations/postgres/0010_more.sql",
                "CREATE TABLE b (id INT);",
            ),
            (
                "migrations/postgres/0002_routes.sql",
                "CREATE TABLE a (id INT);",
            ),
            ("migrations/sqlite/0002_routes.sql", "x"),
        ]);
        let m = read(&d.0, POSTGRES).unwrap();
        let names: Vec<(i64, &str)> = m.iter().map(|m| (m.version, m.file.as_str())).collect();
        assert_eq!(names, [(2, "0002_routes.sql"), (10, "0010_more.sql")]);
        assert_eq!(m[0].checksum.len(), 64);
        // no migrations/ at all is none
        let none = pack(&[("pack.toml", "")]);
        assert!(read(&none.0, POSTGRES).unwrap().is_empty());
        for (files, why) in [
            (
                vec![("migrations/sqlite/0001_a.sql", "x")],
                "no migrations/postgres/",
            ),
            (
                vec![("migrations/postgres/routes.sql", "x")],
                "routes.sql: a migration is NNNN_name.sql",
            ),
            (
                vec![("migrations/postgres/0001_Bad.sql", "x")],
                "0001_Bad.sql",
            ),
            (
                vec![
                    ("migrations/postgres/0001_a.sql", "x"),
                    ("migrations/postgres/1_b.sql", "y"),
                ],
                "the same number",
            ),
        ] {
            let d = pack(&files);
            let e = read(&d.0, POSTGRES).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }

    #[test]
    fn the_rewritten_tables_are_silvermeres() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations/postgres");
        let mut sql = String::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            sql.push_str(&std::fs::read_to_string(e.path()).unwrap());
        }
        for (t, _) in REWRITTEN {
            assert!(
                sql.contains(&format!("CREATE TABLE {t} ("))
                    || sql.contains(&format!("CREATE TABLE IF NOT EXISTS {t} (")),
                "{t} isn't one of silvermere's tables"
            );
        }
    }

    #[test]
    fn pending_is_what_isnt_applied_and_a_changed_file_stops_it() {
        let m = |v: i64, sum: &str| Migration {
            version: v,
            file: format!("000{v}_x.sql"),
            sql: String::new(),
            checksum: sum.into(),
        };
        let a = |v: i64, sum: &str| Applied {
            version: v,
            file: format!("000{v}_x.sql"),
            checksum: sum.into(),
        };
        let files = [m(1, "aa"), m(2, "bb"), m(3, "cc")];
        let todo = pending(&files, &[a(1, "aa")]).unwrap();
        assert_eq!(todo.iter().map(|m| m.version).collect::<Vec<_>>(), [2, 3]);
        assert!(
            pending(&files, &[a(1, "aa"), a(2, "bb"), a(3, "cc")])
                .unwrap()
                .is_empty()
        );
        let e = pending(&files, &[a(2, "zz")]).unwrap_err();
        assert!(e.contains("0002_x.sql changed after it was applied"), "{e}");
        let e = pending(&files, &[a(4, "dd")]).unwrap_err();
        assert!(
            e.contains("0004_x.sql was applied, and its file is gone"),
            "{e}"
        );
    }
}
