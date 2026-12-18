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
        }
    }

    fn manifest(&self, i: usize) -> Manifest {
        Manifest::parse(&format!(
            "name = \"pack{i}\"\nversion = \"1\"\nrequires = \">=1\"\n[data]\ndb_support = true\nusername = \"{}\"\nschema_name = \"{}\"",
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
            "CREATE TABLE {}.rooms (id INTEGER PRIMARY KEY, name TEXT)",
            n.base
        ),
        format!("ALTER TABLE {}.rooms OWNER TO {}", n.base, n.game),
        format!("INSERT INTO {}.rooms VALUES (1, 'Town Square')", n.base),
    ] {
        run(&mut c, &sql).await?;
    }
    c.close().await?;
    Ok(url_as(base, &db, &n.game, "sm_test", &n.base))
}

/// Drops everything the run made; errors ignored, so it always gets through the list.
async fn clean(base: &str, n: &Names) {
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

/// Runs `sql` as `role` and keeps it, the way a pack's migrations will run: what it makes
/// belongs to the pack.
async fn as_role_kept(db: &Db, role: &str, sql: &str) -> anyhow::Result<()> {
    let mut tx = db.pool().begin().await?;
    tx.execute(sqlx::AssertSqlSafe(format!("SET LOCAL ROLE {role}")))
        .await?;
    tx.execute(sqlx::AssertSqlSafe(sql.to_owned()))
        .await
        .with_context(|| sql.to_owned())?;
    tx.commit().await?;
    Ok(())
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
    };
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
        printed.contains(&format!("CREATE ROLE \"{}\" NOLOGIN", n.roles[0]))
            && printed.contains(&format!("GRANT \"{}\" TO \"{}\"", n.roles[1], n.game)),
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
    let mut out = Vec::new();
    set_up_spaces(&packs, &planned, &on(), &args(None, false), &mut out)?;
    let said = String::from_utf8_lossy(&out).into_owned();
    ensure!(said.contains("pack `pack1`: its space"), "{said}");
    ensure!(said.contains("is ready"), "{said}");

    let (s0, s1, u0, u1) = (&n.schemas[0], &n.schemas[1], &n.roles[0], &n.roles[1]);
    let b = &n.base;
    rt.block_on(async {
        let db = Db::connect(&game_url).await?;
        // the packs make their tables, as their migrations will
        as_role_kept(
            &db,
            u0,
            &format!("CREATE TABLE {s0}.cargo (id INTEGER PRIMARY KEY, qty INTEGER)"),
        )
        .await?;
        as_role_kept(
            &db,
            u1,
            &format!("CREATE TABLE {s1}.routes (id INTEGER PRIMARY KEY)"),
        )
        .await?;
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
            let r = check_spaces(&db, &all).await;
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
        let r = check_spaces(&db, &all).await;
        db.close().await;
        r
    })?;
    Ok(())
}
