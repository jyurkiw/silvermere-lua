//! Pack tables on a real PostgreSQL (`SILVERMERE_DATABASE_URL`, a user allowed to create
//! roles): spaces made, found ready, printed, refused, and the one-way line held by the
//! database itself. Skipped without a PostgreSQL URL.
//!
//! Roles belong to the whole server, not one database, so the test makes its own with
//! `sm_test_` names unique to the run and drops them at the end, pass or fail. Silvermere's
//! user here is an ordinary role the test makes (a superuser would pass every check).

use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, ensure};
use silvermere::config::TablesCfg;
use silvermere::pack_tables::postgres::{self, Game, State};
use silvermere::pack_tables::{SpaceArgs, check_spaces, init, set_up_spaces};
use silvermere_db::Db;
use silvermere_script::Manifest;
use sqlx::{Connection, Executor};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn base_url() -> Option<String> {
    std::env::var("SILVERMERE_DATABASE_URL")
        .ok()
        .filter(|u| u.starts_with("postgres"))
}

/// The names one run uses.
struct Names {
    game: String,
    base: String,
    roles: Vec<String>,
    schemas: Vec<String>,
    /// The scripts folder the packs' migrations are read from.
    dir: std::path::PathBuf,
}

impl Names {
    fn new() -> Self {
        let tag = format!(
            "{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        Names {
            game: format!("sm_test_game_{tag}"),
            base: format!("sm_test_base_{tag}"),
            roles: (1..=3).map(|i| format!("sm_test_u{i}_{tag}")).collect(),
            schemas: (1..=3).map(|i| format!("sm_test_s{i}_{tag}")).collect(),
            dir: std::env::temp_dir().join(format!("sm-test-tables-{tag}")),
        }
    }

    /// Writes `packs/pack<i>/migrations/postgres/<file>`.
    fn migration(&self, i: usize, file: &str, sql: &str) {
        let d = self.dir.join(format!("packs/pack{i}/migrations/postgres"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(file), sql).unwrap();
    }

    fn unmigration(&self, i: usize, file: &str) {
        let _ = std::fs::remove_file(
            self.dir
                .join(format!("packs/pack{i}/migrations/postgres/{file}")),
        );
    }

    fn manifest(&self, i: usize) -> Manifest {
        // pack0 echoes silvermere's rooms
        self.manifest_echo(i, if i == 0 { "[\"rooms\"]" } else { "[]" })
    }

    fn manifest_echo(&self, i: usize, echo: &str) -> Manifest {
        Manifest::parse(&format!(
            "name = \"pack{i}\"\nversion = \"1\"\nrequires = \">=1\"\n[data]\ndb_support = true\nusername = \"{}\"\nschema_name = \"{}\"\n[db]\necho = {echo}",
            self.roles[i], self.schemas[i]
        ))
        .unwrap()
    }
}

/// `base`'s URL with another user and password, the same database, and `schema` first on
/// the search path.
fn url_as(base: &str, db: &str, user: &str, password: &str, schema: &str) -> String {
    let (scheme, rest) = base.split_once("://").unwrap();
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    let host = rest.split(['/', '?']).next().unwrap();
    format!("{scheme}://{user}:{password}@{host}/{db}?options=-c%20search_path%3D{schema}")
}

async fn admin(base: &str) -> anyhow::Result<sqlx::AnyConnection> {
    sqlx::any::install_default_drivers();
    Ok(sqlx::AnyConnection::connect(base).await?)
}

async fn run(c: &mut sqlx::AnyConnection, sql: &str) -> anyhow::Result<()> {
    c.execute(sqlx::AssertSqlSafe(sql.to_owned()))
        .await
        .with_context(|| sql.to_owned())?;
    Ok(())
}

/// Silvermere's user and schema, with one table of its own.
async fn make_game(base: &str, n: &Names) -> anyhow::Result<String> {
    let mut c = admin(base).await?;
    let db: String = sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(&mut c)
        .await?;
    for sql in [
        format!(
            "CREATE ROLE {} LOGIN PASSWORD 'sm_test' NOSUPERUSER INHERIT",
            n.game
        ),
        format!("CREATE SCHEMA {} AUTHORIZATION {}", n.base, n.game),
        format!(
            "CREATE TABLE {}.rooms (id BIGSERIAL PRIMARY KEY, name TEXT NOT NULL, light INTEGER NOT NULL DEFAULT 0)",
            n.base
        ),
        format!("ALTER TABLE {}.rooms OWNER TO {}", n.base, n.game),
        format!("INSERT INTO {}.rooms VALUES (1, 'Town Square')", n.base),
        format!(
            "CREATE TABLE {}.room_exits (id BIGSERIAL PRIMARY KEY, room_id BIGINT)",
            n.base
        ),
        format!("ALTER TABLE {}.room_exits OWNER TO {}", n.base, n.game),
    ] {
        run(&mut c, &sql).await?;
    }
    c.close().await?;
    Ok(url_as(base, &db, &n.game, "sm_test", &n.base))
}

/// Drops everything the run made; errors ignored, so it always gets through the list.
async fn clean(base: &str, n: &Names) {
    let _ = std::fs::remove_dir_all(&n.dir);
    let Ok(mut c) = admin(base).await else { return };
    for s in n.schemas.iter().chain([&n.base]) {
        let _ = run(&mut c, &format!("DROP SCHEMA IF EXISTS {s} CASCADE")).await;
    }
    for r in n.roles.iter().chain([&n.game]) {
        let _ = run(&mut c, &format!("DROP OWNED BY {r}")).await;
        let _ = run(&mut c, &format!("DROP ROLE IF EXISTS {r}")).await;
    }
    let _ = c.close().await;
}

/// Whether `sql`, run by silvermere's user as `role` (`SET LOCAL ROLE`), succeeds. Rolled
/// back either way.
async fn as_role(db: &Db, role: &str, sql: &str) -> bool {
    let Ok(mut tx) = db.pool().begin().await else {
        return false;
    };
    let ok = tx
        .execute(sqlx::AssertSqlSafe(format!("SET LOCAL ROLE {role}")))
        .await
        .is_ok()
        && tx
            .execute(sqlx::AssertSqlSafe(sql.to_owned()))
            .await
            .is_ok();
    let _ = tx.rollback().await;
    ok
}

fn on() -> TablesCfg {
    TablesCfg {
        enabled: true,
        ..TablesCfg::default()
    }
}

#[test]
fn a_packs_space_is_made_found_and_held_to_the_one_way_line() {
    let Some(base) = base_url() else {
        eprintln!("skipped: SILVERMERE_DATABASE_URL names no PostgreSQL");
        return;
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let n = Names::new();
    let result = body(&rt, &base, &n);
    rt.block_on(clean(&base, &n));
    if let Err(e) = result {
        panic!("{e:#}");
    }
}

fn body(rt: &tokio::runtime::Runtime, base: &str, n: &Names) -> anyhow::Result<()> {
    let game_url = rt.block_on(make_game(base, n))?;
    let packs = [n.manifest(0), n.manifest(1)];
    let planned: Vec<&Manifest> = packs.iter().collect();
    let args = |admin_url: Option<&str>, print_sql: bool| SpaceArgs {
        database_url: game_url.clone(),
        admin_url: admin_url.map(str::to_owned),
        print_sql,
        scripts_dir: n.dir.clone(),
        data_dir: n.dir.join("data"),
    };
    let (s0, s1, u0) = (&n.schemas[0], &n.schemas[1], &n.roles[0]);
    let b = &n.base;
    // pack0 leaves its schema to the search path; pack1 names it, as the docs ask
    n.migration(
        0,
        "0001_cargo.sql",
        "CREATE TABLE cargo (id INTEGER PRIMARY KEY, qty INTEGER);",
    );
    n.migration(1, "0001_routes.sql", &format!("CREATE TABLE {s1}.routes (id INTEGER PRIMARY KEY);\nCREATE INDEX routes_id ON {s1}.routes (id);"));
    let game = rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let g = postgres::game(&db).await;
        db.close().await;
        g
    })?;
    ensure!(
        game == Game {
            user: n.game.clone(),
            schema: n.base.clone()
        },
        "{game:?}"
    );

    // --print-sql prints and changes nothing; no admin connection says what to pass
    let mut out = Vec::new();
    let e = set_up_spaces(&packs, &planned, &on(), &args(None, true), &mut out).unwrap_err();
    let printed = String::from_utf8_lossy(&out).into_owned();
    ensure!(format!("{e}").contains("run the SQL above"), "{e}");
    ensure!(
        printed.contains(&format!(
            "CREATE ROLE \"{}\" LOGIN PASSWORD 'SCRAM-SHA-256$4096:",
            n.roles[0]
        )) && printed.contains(&format!("GRANT \"{}\" TO \"{}\"", n.roles[1], n.game)),
        "{printed}"
    );
    let e =
        set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut Vec::new()).unwrap_err();
    ensure!(format!("{e}").contains("--admin-url"), "{e}");
    let t0 = packs[0].tables.clone().unwrap();
    let state = rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let s = postgres::state(&db, &t0).await;
        db.close().await;
        s
    })?;
    ensure!(state == State::Missing, "{state:?}");

    // made on the admin connection, then found ready
    let mut out = Vec::new();
    set_up_spaces(&packs, &planned, &on(), &args(Some(base), false), &mut out)?;
    let said = String::from_utf8_lossy(&out).into_owned();
    ensure!(said.contains("pack `pack0`: made its space"), "{said}");
    ensure!(
        said.contains("applied pack0: 0001_cargo.sql")
            && said.contains("applied pack1: 0001_routes.sql"),
        "{said}"
    );
    ensure!(said.contains("made pack0: echo of rooms"), "{said}");
    ensure!(!said.contains("pack1: echo"), "{said}");
    let mut out = Vec::new();
    set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut out)?;
    let said = String::from_utf8_lossy(&out).into_owned();
    ensure!(said.contains("pack `pack1`: its space"), "{said}");
    ensure!(said.contains("is ready"), "{said}");
    ensure!(!said.contains("applied"), "applied twice: {said}");

    rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        // what a migration makes belongs to the pack
        let owner: String = sqlx::query_scalar(
            "SELECT tableowner::text FROM pg_tables WHERE schemaname = $1 AND tablename = 'cargo'",
        )
        .bind(s0)
        .fetch_one(&db.pool())
        .await?;
        ensure!(&owner == u0, "cargo is owned by {owner}");
        // the echo: silvermere's columns, the pack's table, no sequence and no key on id
        let owner: String = sqlx::query_scalar(
            "SELECT tableowner::text FROM pg_tables WHERE schemaname = $1 AND tablename = 'rooms'",
        )
        .bind(s0)
        .fetch_one(&db.pool())
        .await?;
        ensure!(&owner == u0, "the echo of rooms is owned by {owner}");
        let id_default: Option<String> = sqlx::query_scalar(
            "SELECT column_default::text FROM information_schema.columns WHERE table_schema = $1 AND table_name = 'rooms' AND column_name = 'id'",
        )
        .bind(s0)
        .fetch_one(&db.pool())
        .await?;
        ensure!(id_default.is_none(), "the echo's id kept a default: {id_default:?}");
        ensure!(
            as_role(&db, u0, &format!("INSERT INTO {s0}.rooms (id, name) VALUES (1, 'Tried')")).await,
            "the pack writes its echo"
        );
        for sql in [
            format!("INSERT INTO {s0}.rooms (id, name) VALUES (1, 'Pack Room')"),
            format!("INSERT INTO {s0}.rooms (id, name) VALUES (1, 'Twin')"),
        ] {
            db.pool()
                .execute(sqlx::AssertSqlSafe(sql.clone()))
                .await
                .with_context(|| sql.clone())?;
        }
        let light: i32 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT light FROM {s0}.rooms WHERE name = 'Pack Room'"
        )))
        .fetch_one(&db.pool())
        .await?;
        ensure!(light == 0, "the echo lost light's default");
        let both: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM (SELECT id, name FROM {b}.rooms UNION ALL SELECT id, name FROM {s0}.rooms) u"
        )))
        .fetch_one(&db.pool())
        .await?;
        ensure!(both == 3, "union of rooms gave {both}");
        // silvermere's own user reads and writes a pack's tables directly, no SET ROLE
        for sql in [
            format!("INSERT INTO {s0}.cargo VALUES (17, 3)"),
            format!("UPDATE {s0}.cargo SET qty = 3 WHERE id = 17"),
            format!("INSERT INTO {s1}.routes VALUES (5)"),
        ] {
            db.pool()
                .execute(sqlx::AssertSqlSafe(sql.clone()))
                .await
                .with_context(|| sql.clone())?;
        }
        let qty: i32 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT qty FROM {s0}.cargo WHERE id = 17"
        )))
        .fetch_one(&db.pool())
        .await?;
        ensure!(qty == 3);
        // as the pack: its own space and reading silvermere's tables, yes
        ensure!(as_role(&db, u0, &format!("INSERT INTO {s0}.cargo VALUES (18, 1)")).await);
        ensure!(as_role(&db, u0, &format!("SELECT count(*) FROM {b}.rooms")).await);
        ensure!(
            as_role(&db, u0, &format!("CREATE TABLE {s0}.journal (id INTEGER)")).await,
            "the pack creates tables in its own schema"
        );
        // writing silvermere's tables or another pack's space, never
        ensure!(
            !as_role(&db, u0, &format!("INSERT INTO {b}.rooms VALUES (2, 'x')")).await,
            "a pack wrote to silvermere's table"
        );
        ensure!(
            !as_role(&db, u0, &format!("DELETE FROM {b}.rooms")).await,
            "a pack deleted from silvermere's table"
        );
        ensure!(
            !as_role(&db, u0, &format!("CREATE TABLE {b}.mine (id INTEGER)")).await,
            "a pack created a table in silvermere's schema"
        );
        ensure!(
            !as_role(&db, u0, &format!("INSERT INTO {s1}.routes VALUES (1)")).await,
            "a pack wrote to another pack's space"
        );
        ensure!(
            !as_role(&db, u0, &format!("SELECT * FROM {s1}.routes")).await,
            "a pack read another pack's space without asking"
        );
        db.close().await;
        anyhow::Ok(())
    })?;

    let start = |packs: &[Manifest]| {
        rt.block_on(async {
            let db = Db::connect(&game_url).await?;
            let r = check_spaces(&db, packs, &n.dir, &n.dir.join("data")).await;
            db.close().await;
            r
        })
    };
    start(&packs)?;

    // a migration that writes silvermere's table fails, and takes the whole run with it
    n.migration(0, "0002_journal.sql", "CREATE TABLE journal2 (id INTEGER);");
    n.migration(
        1,
        "0002_fine.sql",
        &format!("CREATE TABLE {s1}.fine (id INTEGER);"),
    );
    // the pack's SQL runs logged in as the pack: RESET ROLE lands on the pack, not on
    // silvermere's user, so the write is still refused
    n.migration(
        1,
        "0003_bad.sql",
        &format!("RESET ROLE;\nINSERT INTO {b}.rooms VALUES (9, 'no');"),
    );
    let e =
        set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut Vec::new()).unwrap_err();
    let e = format!("{e}");
    ensure!(
        e.contains("pack `pack1`: migrations/postgres/0003_bad.sql failed, so none of its migrations were applied")
            && e.contains("permission denied"),
        "{e}"
    );
    // and it can't take silvermere's user either
    n.migration(
        1,
        "0003_bad.sql",
        &format!(
            "SET ROLE {};\nINSERT INTO {b}.rooms VALUES (9, 'no');",
            n.game
        ),
    );
    let e =
        set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut Vec::new()).unwrap_err();
    ensure!(
        format!("{e}").contains("permission denied to set role"),
        "{e}"
    );
    let (journal, fine, rooms): (Option<String>, Option<String>, i64) = rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let mut found = Vec::new();
        for t in [format!("{s0}.journal2"), format!("{s1}.fine")] {
            let r: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
                .bind(t)
                .fetch_one(&db.pool())
                .await?;
            found.push(r);
        }
        let rooms: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {b}.rooms WHERE id = 9"
        )))
        .fetch_one(&db.pool())
        .await?;
        db.close().await;
        anyhow::Ok((found[0].clone(), found[1].clone(), rooms))
    })?;
    // each pack is its own transaction: pack0 (run first) kept its migration, pack1 none
    ensure!(
        journal.is_some(),
        "pack0's migration was rolled back with pack1's"
    );
    ensure!(fine.is_none(), "pack1's 0002 stayed after its 0003 failed");
    ensure!(rooms == 0, "a pack wrote silvermere's table");
    let e = start(&packs).unwrap_err();
    ensure!(
        format!("{e}")
            .contains("pack `pack1` has migrations not applied yet (0002_fine.sql, 0003_bad.sql)")
            && !format!("{e}").contains("pack `pack0` has migrations"),
        "{e}"
    );
    n.unmigration(1, "0003_bad.sql");
    let mut out = Vec::new();
    set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut out)?;
    let said = String::from_utf8_lossy(&out).into_owned();
    ensure!(said.contains("applied pack1: 0002_fine.sql"), "{said}");
    ensure!(!said.contains("applied pack0"), "{said}");
    start(&packs)?;

    // a lost password: the start says so, and db init gives the role a new one
    std::fs::remove_file(
        n.dir
            .join("data")
            .join("pack-tables")
            .join(format!("{}.secret", n.roles[1])),
    )?;
    let e = start(&packs).unwrap_err();
    ensure!(
        format!("{e}").contains("pack `pack1`: its role")
            && format!("{e}").contains("can't log in (no password kept")
            && format!("{e}").contains("docs/pack-tables.md#the-packs-login"),
        "{e}"
    );
    let mut out = Vec::new();
    let e = init(&packs, "pack1", &on(), &args(None, true), &mut out).unwrap_err();
    let printed = String::from_utf8_lossy(&out).into_owned();
    ensure!(format!("{e}").contains("run the SQL above"), "{e}");
    let kept = std::fs::read_to_string(
        n.dir
            .join("data")
            .join("pack-tables")
            .join(format!("{}.secret", n.roles[1])),
    )?;
    ensure!(
        printed.contains(&format!(
            "ALTER ROLE \"{}\" LOGIN PASSWORD 'SCRAM-SHA-256$",
            n.roles[1]
        )) && !printed.contains(kept.trim()),
        "the printed SQL holds the password, or no login: {printed}"
    );
    let mut out = Vec::new();
    init(&packs, "pack1", &on(), &args(Some(base), false), &mut out)?;
    ensure!(String::from_utf8_lossy(&out).contains("logs in again"));
    start(&packs)?;
    // an applied file that changed stops the update and the start
    n.migration(
        0,
        "0001_cargo.sql",
        "CREATE TABLE cargo (id INTEGER PRIMARY KEY, qty BIGINT);",
    );
    let e =
        set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut Vec::new()).unwrap_err();
    ensure!(
        format!("{e}").contains("0001_cargo.sql changed after it was applied"),
        "{e}"
    );
    ensure!(format!("{}", start(&packs).unwrap_err()).contains("0001_cargo.sql changed"));
    n.migration(
        0,
        "0001_cargo.sql",
        "CREATE TABLE cargo (id INTEGER PRIMARY KEY, qty INTEGER);",
    );
    start(&packs)?;

    // a reference that would block silvermere's deletes stops it all; an allowed one into a
    // table silvermere rewrites is only a warning
    n.migration(
        1,
        "0003_visits.sql",
        &format!("CREATE TABLE {s1}.visits (room BIGINT REFERENCES {b}.rooms (id));"),
    );
    let e =
        set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut Vec::new()).unwrap_err();
    let e = format!("{e}");
    ensure!(
        e.contains(
            "table `visits`, column `room` references `rooms` without ON DELETE CASCADE or SET NULL"
        ) && e.contains("docs/pack-tables.md#references-into-silvermere")
            && e.contains("none of its migrations were applied"),
        "{e}"
    );
    ensure!(format!("{}", start(&packs).unwrap_err()).contains("0003_visits.sql"));
    n.migration(
        1,
        "0003_visits.sql",
        &format!(
            "CREATE TABLE {s1}.visits (room BIGINT REFERENCES {b}.rooms (id) ON DELETE CASCADE, \
             exit BIGINT REFERENCES {b}.room_exits (id) ON DELETE SET NULL);"
        ),
    );
    let mut out = Vec::new();
    set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut out)?;
    let said = String::from_utf8_lossy(&out).into_owned();
    ensure!(said.contains("applied pack1: 0003_visits.sql"), "{said}");
    ensure!(
        said.contains("warning: pack `pack1`: table `visits`, column `exit` references `room_exits`, which silvermere rewrites when content is imported or rewritten"),
        "{said}"
    );
    ensure!(!said.contains("column `room` references"), "{said}");
    start(&packs)?;

    // an echo of a table silvermere doesn't have is refused
    let odd = n.manifest_echo(1, "[\"items\"]");
    let e = set_up_spaces(
        &[packs[0].clone(), odd.clone()],
        &[&odd],
        &on(),
        &args(None, false),
        &mut Vec::new(),
    )
    .unwrap_err();
    ensure!(
        format!("{e}").contains("echo names `items`, and silvermere's database has no such table"),
        "{e}"
    );

    // a restore on a fresh server: pg_restore --no-owner gives pack0's schema and tables to
    // silvermere's user, and the role (not in a database's dump) is gone
    rt.block_on(async {
        let mut c = admin(base).await?;
        let tables: Vec<String> =
            sqlx::query_scalar("SELECT tablename::text FROM pg_tables WHERE schemaname = $1")
                .bind(s0)
                .fetch_all(&mut c)
                .await?;
        run(&mut c, &format!("ALTER SCHEMA {s0} OWNER TO {}", n.game)).await?;
        for t in tables {
            run(&mut c, &format!("ALTER TABLE {s0}.{t} OWNER TO {}", n.game)).await?;
        }
        run(&mut c, &format!("DROP OWNED BY {u0}")).await?;
        run(&mut c, &format!("DROP ROLE {u0}")).await?;
        c.close().await?;
        anyhow::Ok(())
    })?;
    let state = rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let s = postgres::state(&db, &t0).await;
        db.close().await;
        s
    })?;
    ensure!(state == State::Restored { role_exists: false }, "{state:?}");
    let e = start(&packs).unwrap_err();
    ensure!(
        format!("{e}").contains("came back from a backup")
            && format!("{e}").contains("docs/pack-tables.md#backups-and-restore"),
        "{e}"
    );
    let mut out = Vec::new();
    let e = init(&packs, "pack0", &on(), &args(None, true), &mut out).unwrap_err();
    let printed = String::from_utf8_lossy(&out).into_owned();
    ensure!(format!("{e}").contains("run the SQL above"), "{e}");
    ensure!(
        printed.contains("the repair of the restored space of pack `pack0`")
            && printed.contains(&format!(
                "CREATE ROLE \"{u0}\" LOGIN PASSWORD 'SCRAM-SHA-256$"
            ))
            && printed.contains(&format!("ALTER TABLE \"{s0}\".\"cargo\" OWNER TO \"{u0}\"")),
        "{printed}"
    );
    let mut out = Vec::new();
    init(&packs, "pack0", &on(), &args(Some(base), false), &mut out)?;
    let said = String::from_utf8_lossy(&out).into_owned();
    ensure!(
        said.contains("its restored space") && said.contains("again"),
        "{said}"
    );
    ensure!(
        !said.contains("applied"),
        "migrations ran again after a restore: {said}"
    );
    rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let owners: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT tableowner::text FROM pg_tables WHERE schemaname = $1",
        )
        .bind(s0)
        .fetch_all(&db.pool())
        .await?;
        ensure!(
            owners == [u0.clone()],
            "after the repair, owners {owners:?}"
        );
        ensure!(as_role(&db, u0, &format!("INSERT INTO {s0}.cargo VALUES (99, 1)")).await);
        ensure!(!as_role(&db, u0, &format!("DELETE FROM {b}.rooms")).await);
        db.close().await;
        anyhow::Ok(())
    })?;
    start(&packs)?;

    // a role that's already there is in the way: the pack is reported blocked, nothing made
    rt.block_on(async {
        let mut c = admin(base).await?;
        run(&mut c, &format!("CREATE ROLE {} NOLOGIN", n.roles[2])).await?;
        c.close().await?;
        anyhow::Ok(())
    })?;
    let third = n.manifest(2);
    let all = [packs[0].clone(), packs[1].clone(), third.clone()];
    let blocked = set_up_spaces(
        &all,
        &[&third],
        &on(),
        &args(Some(base), false),
        &mut Vec::new(),
    )?;
    ensure!(
        blocked.len() == 1 && blocked[0].pack == "pack2",
        "{blocked:?}"
    );
    ensure!(
        blocked[0]
            .why
            .contains(&format!("the role `{}` already exists", n.roles[2])),
        "{blocked:?}"
    );
    let message = silvermere::pack_tables::blocked_message(&blocked);
    ensure!(
        message.contains("silvermere scripts db init pack2")
            && message.contains("docs/pack-tables.md#when-something-is-in-the-way"),
        "{message}"
    );
    // the start refuses while a pack has no space
    let e = rt
        .block_on(async {
            let db = Db::connect(&game_url).await?;
            let r = check_spaces(&db, &all, &n.dir, &n.dir.join("data")).await;
            db.close().await;
            r
        })
        .unwrap_err();
    ensure!(
        format!("{e}").contains("pack `pack2` has no database space"),
        "{e}"
    );
    // db init says the same while it's in the way
    let e = init(
        &all,
        "pack2",
        &on(),
        &args(Some(base), false),
        &mut Vec::new(),
    )
    .unwrap_err();
    ensure!(format!("{e}").contains("already exists"), "{e}");
    ensure!(
        format!(
            "{}",
            init(&all, "nope", &on(), &args(None, false), &mut Vec::new()).unwrap_err()
        )
        .contains("isn't installed")
    );
    // cleared, db init makes it, and the start goes ahead
    rt.block_on(async {
        let mut c = admin(base).await?;
        run(&mut c, &format!("DROP ROLE {}", n.roles[2])).await?;
        c.close().await?;
        anyhow::Ok(())
    })?;
    let mut out = Vec::new();
    init(&all, "pack2", &on(), &args(Some(base), false), &mut out)?;
    let said = String::from_utf8_lossy(&out).into_owned();
    ensure!(said.contains("pack `pack2`: made its space"), "{said}");
    rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let r = check_spaces(&db, &all, &n.dir, &n.dir.join("data")).await;
        db.close().await;
        r
    })?;
    Ok(())
}

/// `echo = "all"` over silvermere's real, migrated schema: every content table copies, with
/// its real defaults, and none keeps a sequence.
#[test]
fn every_content_table_echoes_from_the_real_schema() {
    let Some(base) = base_url() else {
        eprintln!("skipped: SILVERMERE_DATABASE_URL names no PostgreSQL");
        return;
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let n = Names::new();
    let test_db = rt
        .block_on(silvermere_db::TestDb::postgres_schema(&base))
        .unwrap();
    let result = (|| -> anyhow::Result<()> {
        let game_url = test_db.db().url().to_owned();
        let all = Manifest::parse(&format!(
            "name = \"pack0\"\nversion = \"1\"\nrequires = \">=1\"\n[data]\ndb_support = true\nusername = \"{}\"\nschema_name = \"{}\"\n[db]\necho = \"all\"",
            n.roles[0], n.schemas[0]
        )).map_err(anyhow::Error::msg)?;
        let args = SpaceArgs {
            database_url: game_url.clone(),
            admin_url: Some(base.clone()),
            print_sql: false,
            scripts_dir: n.dir.clone(),
            data_dir: n.dir.join("data"),
        };
        let mut out = Vec::new();
        set_up_spaces(std::slice::from_ref(&all), &[&all], &on(), &args, &mut out)?;
        let said = String::from_utf8_lossy(&out).into_owned();
        let made = said.lines().filter(|l| l.contains(": echo of ")).count();
        ensure!(
            made == silvermere_script::pack::ECHO_TABLES.len(),
            "{made} echo tables made:\n{said}"
        );
        let s0 = &n.schemas[0];
        rt.block_on(async {
            let db = Db::connect(&game_url).await?;
            let sequences: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM information_schema.columns WHERE table_schema = $1 AND column_default LIKE 'nextval(%'",
            )
            .bind(s0)
            .fetch_one(&db.pool())
            .await?;
            ensure!(sequences == 0, "{sequences} echo columns kept a sequence");
            let keys: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM information_schema.table_constraints WHERE table_schema = $1 AND constraint_type IN ('PRIMARY KEY', 'FOREIGN KEY', 'UNIQUE') AND table_name <> 'pack_migrations'",
            )
            .bind(s0)
            .fetch_one(&db.pool())
            .await?;
            ensure!(keys == 0, "{keys} keys copied into the echo");
            db.close().await;
            anyhow::Ok(())
        })
    })();
    rt.block_on(async {
        clean(&base, &n).await;
        test_db.close().await;
    });
    if let Err(e) = result {
        panic!("{e:#}");
    }
}

/// `base` with database `db` instead, the same user.
fn with_db(base: &str, db: &str) -> String {
    let (scheme, rest) = base.split_once("://").unwrap();
    let (auth, rest) = rest.rsplit_once('@').map_or(("", rest), |(a, r)| (a, r));
    let host = rest.split(['/', '?']).next().unwrap();
    let at = if auth.is_empty() { "" } else { "@" };
    format!("{scheme}://{auth}{at}{host}/{db}")
}

/// A real `silvermere backup` and `silvermere restore` (pg_dump and pg_restore on PATH)
/// onto a new server: a database of its own, made empty again, and the pack's role gone.
/// Skipped without pg_dump.
#[test]
fn a_backup_restored_onto_a_new_server_is_handed_back_to_the_pack() {
    let Some(base) = base_url() else {
        eprintln!("skipped: SILVERMERE_DATABASE_URL names no PostgreSQL");
        return;
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let n = Names::new();
    let db = n.base.replace("sm_test_base_", "sm_test_rt_");
    let result = round_trip(&rt, &base, &n, &db);
    rt.block_on(async {
        if let Ok(mut c) = admin(&base).await {
            let _ = run(
                &mut c,
                &format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)"),
            )
            .await;
            let _ = c.close().await;
        }
        clean(&base, &n).await;
    });
    if let Err(e) = result {
        panic!("{e:#}");
    }
}

fn round_trip(rt: &tokio::runtime::Runtime, base: &str, n: &Names, db: &str) -> anyhow::Result<()> {
    let (s0, u0, b) = (&n.schemas[0], &n.roles[0], &n.base);
    let rt_admin = with_db(base, db);
    let new_database = |drop_role: bool| {
        rt.block_on(async {
            let mut c = admin(base).await?;
            run(
                &mut c,
                &format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)"),
            )
            .await?;
            if drop_role {
                run(&mut c, &format!("DROP ROLE {u0}")).await?;
            } else {
                run(
                    &mut c,
                    &format!(
                        "CREATE ROLE {} LOGIN PASSWORD 'sm_test' NOSUPERUSER INHERIT",
                        n.game
                    ),
                )
                .await?;
            }
            run(&mut c, &format!("CREATE DATABASE {db} OWNER {}", n.game)).await?;
            c.close().await?;
            anyhow::Ok(())
        })
    };
    new_database(false)?;
    rt.block_on(async {
        let mut c = admin(&rt_admin).await?;
        for sql in [
            format!("CREATE SCHEMA {b} AUTHORIZATION {}", n.game),
            format!("CREATE TABLE {b}.rooms (id BIGSERIAL PRIMARY KEY, name TEXT NOT NULL, light INTEGER NOT NULL DEFAULT 0)"),
            format!("ALTER TABLE {b}.rooms OWNER TO {}", n.game),
            format!("INSERT INTO {b}.rooms VALUES (1, 'Town Square')"),
        ] {
            run(&mut c, &sql).await?;
        }
        c.close().await?;
        anyhow::Ok(())
    })?;
    let game_url = url_as(base, db, &n.game, "sm_test", b);
    let plain_url = with_db(&url_as(base, db, &n.game, "sm_test", b), db);
    let packs = [n.manifest(0)];
    let args = SpaceArgs {
        database_url: game_url.clone(),
        admin_url: Some(rt_admin.clone()),
        print_sql: false,
        scripts_dir: n.dir.clone(),
        data_dir: n.dir.join("data"),
    };
    n.migration(
        0,
        "0001_cargo.sql",
        &format!("CREATE TABLE cargo (id INTEGER PRIMARY KEY, room BIGINT REFERENCES {b}.rooms (id) ON DELETE CASCADE);"),
    );
    set_up_spaces(&packs, &[&packs[0]], &on(), &args, &mut Vec::new())?;
    rt.block_on(async {
        let mut c = admin(&rt_admin).await?;
        run(&mut c, &format!("INSERT INTO {s0}.cargo VALUES (7, 1)")).await?;
        c.close().await?;
        anyhow::Ok(())
    })?;

    let dump = n.dir.join("backup.dump");
    match silvermere_db::backup::backup_postgres(&plain_url, &dump) {
        Err(silvermere_db::backup::BackupError::ToolNotFound { .. }) => {
            eprintln!("skipped: no pg_dump on PATH");
            return Ok(());
        }
        r => r?,
    }
    new_database(true)?;
    silvermere_db::backup::restore_postgres(&plain_url, &dump)?;

    let t0 = packs[0].tables.clone().unwrap();
    let state = rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let s = postgres::state(&db, &t0).await;
        db.close().await;
        s
    })?;
    ensure!(state == State::Restored { role_exists: false }, "{state:?}");
    let mut out = Vec::new();
    init(&packs, "pack0", &on(), &args, &mut out)?;
    let said = String::from_utf8_lossy(&out).into_owned();
    ensure!(
        !said.contains("applied"),
        "migrations ran again after a restore: {said}"
    );
    rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let owners: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT tableowner::text FROM pg_tables WHERE schemaname = $1",
        )
        .bind(s0)
        .fetch_all(&db.pool())
        .await?;
        ensure!(
            owners == [u0.clone()],
            "after the repair, owners {owners:?}"
        );
        let rows: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {s0}.cargo"
        )))
        .fetch_one(&db.pool())
        .await?;
        ensure!(rows == 1, "{rows} cargo rows after the restore");
        ensure!(as_role(&db, u0, &format!("INSERT INTO {s0}.cargo VALUES (8, 1)")).await);
        ensure!(as_role(&db, u0, &format!("SELECT * FROM {b}.rooms")).await);
        ensure!(!as_role(&db, u0, &format!("DELETE FROM {b}.rooms")).await);
        check_spaces(&db, &packs, &n.dir, &n.dir.join("data")).await?;
        db.close().await;
        anyhow::Ok(())
    })
}

/// `sm.store` against a real table: its columns read from the catalog, its rows loaded, and
/// rows put and deleted through the persistence worker with the SQL silvermere builds.
#[test]
fn a_store_is_read_from_its_table_and_written_behind() {
    let Some(base) = base_url() else {
        eprintln!("skipped: SILVERMERE_DATABASE_URL names no PostgreSQL");
        return;
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let n = Names::new();
    let result = stores_body(&rt, &base, &n);
    rt.block_on(clean(&base, &n));
    if let Err(e) = result {
        panic!("{e:#}");
    }
}

fn stores_body(rt: &tokio::runtime::Runtime, base: &str, n: &Names) -> anyhow::Result<()> {
    use silvermere::pack_tables::stores;
    use silvermere_db::{Persist, PersistConfig, Write};
    use silvermere_engine::pack_store::{Cell, ColType, RowOp};

    let game_url = rt.block_on(make_game(base, n))?;
    let manifest = |i: usize, stores: &str| {
        Manifest::parse(&format!(
            "name = \"pack{i}\"\nversion = \"1\"\nrequires = \">=1\"\n[data]\ndb_support = true\nusername = \"{}\"\nschema_name = \"{}\"\n[data.stores]\n{stores}",
            n.roles[i], n.schemas[i]
        ))
        .unwrap()
    };
    let s0 = &n.schemas[0];
    n.migration(
        0,
        "0001_quests.sql",
        "CREATE TABLE quests (
           pack_id INTEGER NOT NULL,
           quest_key VARCHAR(8) NOT NULL,
           quest_name TEXT NOT NULL,
           retired BOOLEAN NOT NULL DEFAULT false,
           step SMALLINT DEFAULT 1,
           weight DOUBLE PRECISION,
           general JSONB,
           PRIMARY KEY (pack_id, quest_key));
         INSERT INTO quests (pack_id, quest_key, quest_name, general)
           VALUES (1, 'orchole1', 'The orc hole', '{\"kills\": 10}');
         CREATE TABLE stamped (id INTEGER PRIMARY KEY, at TIMESTAMPTZ);
         CREATE TABLE loose (id INTEGER);
         CREATE TABLE journal (entry INTEGER, character_id BIGINT, note TEXT,
           PRIMARY KEY (entry, character_id));
         INSERT INTO journal VALUES (1, 42, 'mine'), (2, 42, 'also mine'), (1, 43, 'theirs');",
    );
    let packs = [manifest(
        0,
        "quests = { key = [\"pack_id\", \"quest_key\"] }",
    )];
    let planned: Vec<&Manifest> = packs.iter().collect();
    let args = SpaceArgs {
        database_url: game_url.clone(),
        admin_url: Some(base.to_owned()),
        print_sql: false,
        scripts_dir: n.dir.clone(),
        data_dir: n.dir.join("data"),
    };
    set_up_spaces(&packs, &planned, &on(), &args, &mut Vec::new())?;

    rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        let mut all = stores::load(&db, &packs, &on()).await?;
        let store = all.get("pack0", "quests").context("the store")?;
        let def = store.def.clone();
        let names: Vec<&str> = def.columns.iter().map(|c| c.name.as_str()).collect();
        ensure!(
            names == ["pack_id", "quest_key", "quest_name", "retired", "step", "weight", "general"],
            "{names:?}"
        );
        ensure!(def.key == [0, 1], "{:?}", def.key);
        ensure!(def.columns[1].ty == ColType::Text { max_chars: Some(8) });
        ensure!(def.columns[1].sql_type == "character varying(8)", "{}", def.columns[1].sql_type);
        ensure!(def.columns[3].default == Some(Cell::Bool(false)), "{:?}", def.columns[3]);
        ensure!(def.columns[4].default == Some(Cell::Int(1)) && !def.columns[4].not_null);
        ensure!(def.columns[6].ty == ColType::Json);
        // the migration's row, loaded
        let key = [
            silvermere_engine::pack_store::KeyCell::Int(1),
            silvermere_engine::pack_store::KeyCell::Text("orchole1".into()),
        ];
        let row = store.get(None, &key).context("the loaded row")?.clone();
        ensure!(row[6] == Cell::Json(serde_json::json!({"kills": 10})), "{row:?}");
        ensure!(row[4] == Cell::Int(1) && row[5] == Cell::Null, "{row:?}");

        // writes, through the worker: a new row, a change to the loaded one, then a delete
        let (persist, task) = Persist::spawn(
            std::sync::Arc::new(Db::connect(&game_url).await?),
            PersistConfig::default(),
        );
        let store = all.get_mut("pack0", "quests").unwrap();
        let fresh = vec![
            Cell::Int(1),
            Cell::Text("it's".into()),
            Cell::Text("Quotes \"and\" 'all'".into()),
            Cell::Bool(true),
            Cell::Null,
            Cell::Float(0.5),
            Cell::Json(serde_json::json!({"steps": ["a", "b"], "n": null})),
        ];
        let mut changed = row.clone();
        changed[2] = Cell::Text("The orc hole, again".into());
        changed[6] = Cell::Null;
        for op in [
            store.put(None, fresh.clone()).map_err(anyhow::Error::msg)?,
            store.put(None, changed).map_err(anyhow::Error::msg)?,
        ] {
            persist.send(Write::PackRow { store: def.clone(), op }).await?;
        }
        persist.flush().await?;
        type QuestRow = (String, String, bool, Option<i64>, Option<f64>, Option<String>);
        let got: Vec<QuestRow> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT quest_key::text, quest_name, retired, step::int8, weight, general::text FROM {s0}.quests ORDER BY quest_key"
            )))
            .fetch_all(&db.pool())
            .await?;
        ensure!(got.len() == 2, "{got:?}");
        ensure!(
            got[0] == ("it's".into(), "Quotes \"and\" 'all'".into(), true, None, Some(0.5), Some("{\"n\": null, \"steps\": [\"a\", \"b\"]}".into())),
            "{:?}",
            got[0]
        );
        ensure!(
            got[1] == ("orchole1".into(), "The orc hole, again".into(), false, Some(1), None, None),
            "{:?}",
            got[1]
        );
        let op = store.delete(None, &key).context("deleted")?;
        ensure!(op == RowOp::Delete(vec![Cell::Int(1), Cell::Text("orchole1".into())]));
        persist.send(Write::PackRow { store: def.clone(), op }).await?;
        persist.flush().await?;
        let left: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {s0}.quests")))
            .fetch_one(&db.pool())
            .await?;
        ensure!(left == 1, "{left} rows left");
        ensure!(persist.dropped() == 0, "the worker dropped a write");
        drop(persist);
        let _ = task.await;

        // a character-level store: nothing loaded at start, a character's rows at its login
        let packs = [manifest(
            0,
            "journal = { key = \"entry\", load = \"character\", character = \"character_id\" }",
        )];
        let mut all = stores::load(&db, &packs, &on()).await?;
        let defs = all.character_defs();
        ensure!(defs.len() == 1 && defs[0].character == Some(1), "{defs:?}");
        let def = defs[0].clone();
        ensure!(
            all.get("pack0", "journal").unwrap().rows(None).count() == 0,
            "a character store loaded rows at start"
        );
        let read = stores::character_rows(&db, &defs, 42).await?;
        let mut notes: Vec<String> = read[0]
            .rows
            .iter()
            .map(|r| match &r[2] {
                Cell::Text(s) => s.clone(),
                other => format!("{other:?}"),
            })
            .collect();
        notes.sort();
        ensure!(notes == ["also mine", "mine"], "{notes:?}");
        let aldric = silvermere_types::ids::AccountId(7);
        all.load_character(aldric, read);
        let store = all.get_mut("pack0", "journal").unwrap();
        ensure!(store.rows(Some(aldric)).count() == 2);
        // a put and a delete, the character column filled in as the store task does
        let RowOp::Upsert(mut row) = store
            .put(
                Some(aldric),
                vec![Cell::Int(1), Cell::Null, Cell::Text("changed".into())],
            )
            .map_err(anyhow::Error::msg)?
        else {
            anyhow::bail!("not an upsert");
        };
        row[1] = Cell::Int(42);
        let Some(RowOp::Delete(mut keys)) = store.delete(
            Some(aldric),
            &[silvermere_engine::pack_store::KeyCell::Int(2)],
        ) else {
            anyhow::bail!("not a delete");
        };
        keys.push(Cell::Int(42));
        let (persist, task) = Persist::spawn(
            std::sync::Arc::new(Db::connect(&game_url).await?),
            PersistConfig::default(),
        );
        persist
            .send(Write::PackRow { store: def.clone(), op: RowOp::Upsert(row) })
            .await?;
        persist
            .send(Write::PackRow { store: def.clone(), op: RowOp::Delete(keys) })
            .await?;
        persist.flush().await?;
        ensure!(persist.dropped() == 0, "the worker dropped a write");
        drop(persist);
        let _ = task.await;
        let left: Vec<(i32, i64, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT entry, character_id, note FROM {s0}.journal ORDER BY character_id, entry"
        )))
        .fetch_all(&db.pool())
        .await?;
        ensure!(
            left == [(1, 42, "changed".into()), (1, 43, "theirs".into())],
            "{left:?}"
        );

        // what start refuses, each named
        for (stores, says) in [
            ("missing = { key = \"id\" }", "there's no table"),
            ("stamped = { key = \"id\" }", "column `at` is timestamp with time zone"),
            ("loose = { key = \"id\" }", "no primary key or unique constraint on exactly (id)"),
            ("quests = { key = \"weight\" }", "a key is integers, text or booleans"),
            ("quests = { key = \"nope\" }", "key column `nope` isn't in the table"),
            (
                "quests = { key = \"quest_key\", load = \"character\", character = \"pack_id\" }",
                "it holds characters.id, a bigint",
            ),

        ] {
            let e = stores::load(&db, &[manifest(0, stores)], &on())
                .await
                .err()
                .with_context(|| format!("{stores} was taken"))?;
            ensure!(format!("{e}").contains(says), "{stores}: {e}");
        }
        db.close().await;
        Ok(())
    })
}
