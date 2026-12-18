//! Pack tables: what packs ask for (`[data]`, `[db]`, `tables =` on `depends`) checked
//! against `[scripts.tables]` and the database, at start and at install. Each problem
//! names the pack and the field. See docs/pack-tables.md.

pub mod login;
pub mod migrations;
pub mod postgres;
pub mod stores;

use std::io::Write;
use std::path::PathBuf;

use silvermere_db::{Db, Dialect};
use silvermere_script::pack::{DatabaseNeed, LoadLevel, Manifest, PACKS_DIR, TableAccess};

use crate::config::{BetweenPacks, TablesCfg};

/// How `scripts install` and `scripts update` make the spaces packs ask for: silvermere's
/// database, and the admin connection (`--admin-url`, used for this run only and never
/// stored) or `--print-sql`.
#[derive(Debug, Clone, Default)]
pub struct SpaceArgs {
    /// `database.url`.
    pub database_url: String,
    pub admin_url: Option<String>,
    pub print_sql: bool,
    /// `scripts.dir`, where the packs' migrations are read from.
    pub scripts_dir: PathBuf,
    /// `data_dir`, where the packs' passwords are kept ([`login`]).
    pub data_dir: PathBuf,
}

/// A pack whose space can't be made because a role or schema is in the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub pack: String,
    pub why: String,
}

/// What to tell the sysop about packs left without a space.
pub fn blocked_message(blocked: &[Blocked]) -> String {
    let mut s = String::new();
    for b in blocked {
        s.push_str(&format!(
            "pack `{}` has no database space: {}.\n  Set [data] username / schema_name in scripts/packs/{}/pack.toml to free names, or remove what's in the way, then run `silvermere scripts db init {}`.\n",
            b.pack, b.why, b.pack, b.pack
        ));
    }
    s.push_str("The server won't start until it has one. See docs/pack-tables.md#when-something-is-in-the-way");
    s
}

/// After an install or update has put the packs in place and their scripts passed the check:
/// checks every installed pack against `[scripts.tables]` and the database, then makes each
/// space that `packs` (the ones being installed or updated) ask for and don't have. An error
/// means the install changes nothing; with `--print-sql`, the SQL is written to `out` and the
/// install stops, for the sysop to run it and install again. Packs whose space is blocked
/// by something already on the server are returned: they stay installed without one, for
/// `scripts db init` once it's cleared.
pub fn set_up_spaces(
    installed: &[Manifest],
    packs: &[&Manifest],
    cfg: &TablesCfg,
    args: &SpaceArgs,
    out: &mut dyn Write,
) -> anyhow::Result<Vec<Blocked>> {
    if args.database_url.is_empty() {
        // only tests leave the database out
        if let Some(m) = packs.iter().find(|m| m.tables.is_some()) {
            anyhow::bail!(
                "pack `{}` asks for a database space, and no database was given",
                m.name
            );
        }
        return Ok(Vec::new());
    }
    let dialect = Dialect::from_url(&args.database_url)?;
    let found = problems(installed, cfg, dialect);
    if !found.is_empty() {
        anyhow::bail!("{}", found.join("\n"));
    }
    let wanted: Vec<&Manifest> = packs
        .iter()
        .copied()
        .filter(|m| m.tables.is_some())
        .collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let db = Db::connect(&args.database_url).await?;
        let r = make_missing(&db, &wanted, args, out).await;
        db.close().await;
        r
    })
}

async fn make_missing(
    db: &Db,
    packs: &[&Manifest],
    args: &SpaceArgs,
    out: &mut dyn Write,
) -> anyhow::Result<Vec<Blocked>> {
    let game = postgres::game(db).await?;
    let database = postgres::database(db).await?;
    let mut missing = Vec::new();
    let mut blocked = Vec::new();
    for m in packs {
        let Some(t) = &m.tables else { continue };
        match postgres::state(db, t).await? {
            postgres::State::Ready => match logs_in(db, &args.data_dir, t).await {
                Ok(()) => {
                    let _ = writeln!(
                        out,
                        "pack `{}`: its space `{}` is ready",
                        m.name, t.schema_name
                    );
                }
                Err(why) => missing.push(Work {
                    pack: m.name.as_str(),
                    sql: vec![postgres::login_sql(
                        t,
                        &login::verifier(&login::password(&args.data_dir, &t.username)?),
                    )],
                    what: "the login",
                    done: format!(
                        "pack `{}`: its role `{}` logs in again ({why})",
                        m.name, t.username
                    ),
                }),
            },
            postgres::State::Missing => missing.push(Work {
                pack: m.name.as_str(),
                sql: postgres::space_sql(
                    t,
                    &game,
                    &login::verifier(&login::password(&args.data_dir, &t.username)?),
                ),
                what: "the space",
                done: format!(
                    "pack `{}`: made its space, schema `{}` owned by role `{}`",
                    m.name, t.schema_name, t.username
                ),
            }),
            postgres::State::Restored { role_exists } => missing.push(Work {
                pack: m.name.as_str(),
                sql: postgres::repair_sql(
                    t,
                    &game,
                    role_exists,
                    &postgres::owned(db, &t.schema_name).await?,
                    &login::verifier(&login::password(&args.data_dir, &t.username)?),
                ),
                what: "the repair of the restored space",
                done: format!(
                    "pack `{}`: its restored space `{}` is owned by role `{}` again",
                    m.name, t.schema_name, t.username
                ),
            }),
            postgres::State::InTheWay(why) => blocked.push(Blocked {
                pack: m.name.clone(),
                why,
            }),
        }
    }
    if missing.is_empty() {
        migrate(&game, &database, packs, &blocked, args, out).await?;
        return Ok(blocked);
    }
    if args.print_sql {
        for w in &missing {
            let _ = write!(out, "{}", postgres::script(w.pack, w.what, &w.sql));
        }
        anyhow::bail!(
            "run the SQL above as a database admin, then run this again; nothing was changed"
        );
    }
    let Some(admin) = &args.admin_url else {
        let names: Vec<&str> = missing.iter().map(|w| w.pack).collect();
        anyhow::bail!(
            "{} {} a database space, and making one needs an admin connection: run this again with --admin-url <url> (used for this run only, never stored), or with --print-sql to get the SQL to run yourself. See docs/pack-tables.md#making-a-space",
            names.join(", "),
            if names.len() == 1 { "needs" } else { "need" }
        );
    };
    for w in &missing {
        postgres::make(admin, &w.sql)
            .await
            .map_err(|e| anyhow::anyhow!("pack `{}`: {} failed: {e:#}", w.pack, w.what))?;
        let _ = writeln!(out, "{}", w.done);
    }
    migrate(&game, &database, packs, &blocked, args, out).await?;
    Ok(blocked)
}

/// Whether the role of `t` logs in with the kept password; why not when it doesn't.
async fn logs_in(
    db: &Db,
    data_dir: &std::path::Path,
    t: &silvermere_script::pack::Tables,
) -> Result<(), String> {
    let Some(password) = login::existing(data_dir, &t.username) else {
        return Err(format!(
            "no password kept in {}",
            login::secret_path(data_dir, &t.username).display()
        ));
    };
    let database = postgres::database(db).await.map_err(|e| e.to_string())?;
    login::check(&login::url(db.url(), &database, &t.username, &password)).await
}

/// SQL an admin has to run for one pack: a new space, its login, or a restored one handed
/// back.
struct Work<'a> {
    pack: &'a str,
    sql: Vec<String>,
    /// For the printed script's comment.
    what: &'static str,
    /// What to say once it's run.
    done: String,
}

/// Each pack's migrations, read from its folder; an error names the pack.
fn pack_migrations(
    dir: &std::path::Path,
    pack: &str,
) -> anyhow::Result<Vec<migrations::Migration>> {
    migrations::read(&dir.join(PACKS_DIR).join(pack), migrations::POSTGRES)
        .map_err(|e| anyhow::anyhow!("pack `{pack}`: {e}. See docs/pack-tables.md#migrations"))
}

/// Runs the pending migrations of `packs` that have a space (not `blocked`), each logged in
/// as its pack.
async fn migrate(
    game: &postgres::Game,
    database: &str,
    packs: &[&Manifest],
    blocked: &[Blocked],
    args: &SpaceArgs,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let mut files = Vec::new();
    for m in packs {
        let Some(t) = &m.tables else { continue };
        if blocked.iter().any(|b| b.pack == m.name) {
            continue;
        }
        files.push((
            m.name.as_str(),
            t,
            pack_migrations(&args.scripts_dir, &m.name)?,
        ));
    }
    let mut runs = Vec::new();
    for (pack, tables, files) in &files {
        let password = login::existing(&args.data_dir, &tables.username).ok_or_else(|| {
            anyhow::anyhow!(
                "pack `{pack}`: no password kept for its role in {}: run `silvermere scripts db init {pack}` with --admin-url or --print-sql",
                login::secret_path(&args.data_dir, &tables.username).display()
            )
        })?;
        runs.push(migrations::PackRun {
            pack,
            tables,
            files,
            url: login::url(&args.database_url, database, &tables.username, &password),
        });
    }
    for done in migrations::run(game, &runs).await? {
        let _ = writeln!(out, "{done}");
    }
    Ok(())
}

/// At start, on PostgreSQL: every installed pack with pack tables has its space ready, or
/// the start stops, saying why and what to run.
pub async fn check_spaces(
    db: &Db,
    packs: &[Manifest],
    scripts_dir: &std::path::Path,
    data_dir: &std::path::Path,
) -> anyhow::Result<()> {
    let mut problems = Vec::new();
    for m in packs {
        let Some(t) = &m.tables else { continue };
        match postgres::state(db, t).await? {
            postgres::State::Ready => {
                if let Err(why) = logs_in(db, data_dir, t).await {
                    problems.push(format!(
                        "pack `{}`: its role `{}` can't log in ({why}): run `silvermere scripts db init {}` with --admin-url or --print-sql. See docs/pack-tables.md#the-packs-login",
                        m.name, t.username, m.name
                    ));
                    continue;
                }
                let files = match migrations::read(
                    &scripts_dir.join(PACKS_DIR).join(&m.name),
                    migrations::POSTGRES,
                ) {
                    Ok(f) => f,
                    Err(e) => {
                        problems.push(format!("pack `{}`: {e}", m.name));
                        continue;
                    }
                };
                let applied = migrations::applied(db, &t.schema_name).await?;
                match migrations::pending(&files, &applied) {
                    Ok(todo) if todo.is_empty() => {}
                    Ok(todo) => problems.push(format!(
                        "pack `{}` has migrations not applied yet ({}): run `silvermere scripts db init {}`",
                        m.name,
                        todo.iter().map(|m| m.file.as_str()).collect::<Vec<_>>().join(", "),
                        m.name
                    )),
                    Err(e) => problems.push(format!(
                        "pack `{}`: {e} (docs/pack-tables.md#migrations)",
                        m.name
                    )),
                }
            }
            postgres::State::Missing => problems.push(format!(
                "pack `{}` has no database space (schema `{}`): run `silvermere scripts db init {}`",
                m.name, t.schema_name, m.name
            )),
            postgres::State::Restored { .. } => problems.push(format!(
                "pack `{}`'s space `{}` came back from a backup owned by silvermere's user: run `silvermere scripts db init {}` (with --admin-url or --print-sql) to give it back to its role. See docs/pack-tables.md#backups-and-restore",
                m.name, t.schema_name, m.name
            )),
            postgres::State::InTheWay(why) => problems.push(format!(
                "pack `{}` has no database space: {why}; fix [data] username / schema_name in its pack.toml, then run `silvermere scripts db init {}`",
                m.name, m.name
            )),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        anyhow::bail!(
            "{}\nSee docs/pack-tables.md#when-something-is-in-the-way",
            problems.join("\n")
        )
    }
}

/// `scripts db init PACK`: makes the space of an installed pack, as its install would have.
/// Already ready is fine; blocked is an error naming what's in the way.
pub fn init(
    installed: &[Manifest],
    pack: &str,
    cfg: &TablesCfg,
    args: &SpaceArgs,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let m = installed
        .iter()
        .find(|m| m.name == pack)
        .ok_or_else(|| anyhow::anyhow!("pack `{pack}` isn't installed"))?;
    if m.tables.is_none() {
        anyhow::bail!("pack `{pack}` doesn't ask for pack tables ([data] db_support = true)");
    }
    if Dialect::from_url(&args.database_url)? != Dialect::Postgres {
        anyhow::bail!("pack tables are only built for PostgreSQL so far");
    }
    let blocked = set_up_spaces(installed, &[m], cfg, args, out)?;
    if blocked.is_empty() {
        Ok(())
    } else {
        anyhow::bail!("{}", blocked_message(&blocked))
    }
}

/// Every reason `packs` can't run with these settings on this database; empty when they can.
pub fn problems(packs: &[Manifest], cfg: &TablesCfg, dialect: Dialect) -> Vec<String> {
    let mut out = Vec::new();
    for m in packs {
        let at = format!("{PACKS_DIR}/{}", m.name);
        if let Some(t) = &m.tables {
            if !cfg.enabled {
                out.push(format!(
                    "{at}: asks for pack tables ([data] db_support = true), and scripts.tables.enabled is off"
                ));
            }
            if t.database == DatabaseNeed::Postgres && dialect == Dialect::Sqlite {
                out.push(format!(
                    "{at}: [data] database = \"postgres\": it needs PostgreSQL, and this server runs SQLite"
                ));
            } else if dialect == Dialect::Sqlite {
                out.push(format!(
                    "{at}: asks for pack tables, and they're only built for PostgreSQL so far; SQLite comes later"
                ));
            }
            if t.load() > cfg.max_load {
                let names: Vec<&str> = t
                    .stores
                    .iter()
                    .filter(|(_, s)| s.load > cfg.max_load)
                    .map(|(n, _)| n.as_str())
                    .collect();
                out.push(format!(
                    "{at}: [data.stores] {} load at the {} level, and scripts.tables.max_load = \"{}\"",
                    names.join(", "),
                    level(t.load()),
                    level(cfg.max_load)
                ));
            }
        }
        for d in &m.depends {
            let Some(access) = d.tables() else {
                continue;
            };
            let allowed = match cfg.between_packs {
                BetweenPacks::Declared => true,
                BetweenPacks::Read => access == TableAccess::Read,
                BetweenPacks::None => false,
            };
            let asked = match access {
                TableAccess::Read => "read",
                TableAccess::Write => "write",
            };
            if !allowed {
                let setting = match cfg.between_packs {
                    BetweenPacks::Read => "read",
                    _ => "none",
                };
                out.push(format!(
                    "{at}: depends on `{}` with tables = \"{asked}\", and scripts.tables.between_packs = \"{setting}\"",
                    d.name()
                ));
            }
            if let Some(dep) = packs.iter().find(|p| p.name == d.name())
                && dep.tables.is_none()
            {
                out.push(format!(
                    "{at}: depends on `{}` with tables = \"{asked}\", and `{}` has no pack tables",
                    d.name(),
                    d.name()
                ));
            }
        }
    }
    // two packs can't share a PostgreSQL role or schema
    let spaces: Vec<(&str, &silvermere_script::pack::Tables)> = packs
        .iter()
        .filter_map(|m| m.tables.as_ref().map(|t| (m.name.as_str(), t)))
        .collect();
    for (i, (a, ta)) in spaces.iter().enumerate() {
        for (b, tb) in &spaces[i + 1..] {
            for (key, x, y) in [
                ("username", &ta.username, &tb.username),
                ("schema_name", &ta.schema_name, &tb.schema_name),
            ] {
                if x == y {
                    out.push(format!(
                        "{PACKS_DIR}/{a} and {PACKS_DIR}/{b}: both have [data] {key} = \"{x}\"; set one of them to a free name"
                    ));
                }
            }
        }
    }
    out
}

fn level(l: LoadLevel) -> &'static str {
    match l {
        LoadLevel::Memory => "memory",
        LoadLevel::Character => "character",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(text: &str) -> Manifest {
        Manifest::parse(text).unwrap()
    }

    fn on() -> TablesCfg {
        TablesCfg {
            enabled: true,
            ..TablesCfg::default()
        }
    }

    const CARAVANS: &str = r#"
        name = "caravans"
        version = "1"
        requires = ">=1"
        [data]
        db_support = true
        database = "postgres"
        [data.stores]
        cargo = { key = "id" }
        journals = { key = "id", load = "character", character = "character_id" }
    "#;

    const WAR: &str = r#"
        name = "war"
        version = "1"
        requires = ">=1"
        depends = [{ name = "caravans", tables = "write" }, { name = "plain", tables = "read" }]
        [data]
        db_support = true
    "#;

    const PLAIN: &str = "name = \"plain\"\nversion = \"1\"\nrequires = \">=1\"";

    #[test]
    fn packs_that_fit_the_settings_pass() {
        let packs = [pack(CARAVANS), pack(PLAIN)];
        assert!(problems(&packs, &on(), Dialect::Postgres).is_empty());
        // a pack without tables never needs them on
        assert!(problems(&[pack(PLAIN)], &TablesCfg::default(), Dialect::Sqlite).is_empty());
    }

    #[test]
    fn each_mismatch_names_the_pack_and_the_setting() {
        let packs = [pack(CARAVANS), pack(WAR), pack(PLAIN)];
        let all = problems(&packs, &TablesCfg::default(), Dialect::Sqlite).join("\n");
        for want in [
            "packs/caravans: asks for pack tables ([data] db_support = true), and scripts.tables.enabled is off",
            "packs/caravans: [data] database = \"postgres\": it needs PostgreSQL, and this server runs SQLite",
            "packs/war: depends on `plain` with tables = \"read\", and `plain` has no pack tables",
        ] {
            assert!(all.contains(want), "{want}\n--\n{all}");
        }
        let capped = TablesCfg {
            max_load: LoadLevel::Memory,
            between_packs: BetweenPacks::Read,
            ..on()
        };
        let all = problems(&packs, &capped, Dialect::Postgres).join("\n");
        for want in [
            "packs/caravans: [data.stores] journals load at the character level, and scripts.tables.max_load = \"memory\"",
            "packs/war: depends on `caravans` with tables = \"write\", and scripts.tables.between_packs = \"read\"",
        ] {
            assert!(all.contains(want), "{want}\n--\n{all}");
        }
        assert!(
            !all.contains("`plain` with tables = \"read\", and scripts"),
            "{all}"
        );
        let none = TablesCfg {
            between_packs: BetweenPacks::None,
            ..on()
        };
        let all = problems(&packs, &none, Dialect::Postgres).join("\n");
        assert!(
            all.contains("depends on `plain` with tables = \"read\", and scripts.tables.between_packs = \"none\""),
            "{all}"
        );
    }

    #[test]
    fn two_packs_cant_share_a_role_or_schema() {
        let other = CARAVANS
            .replace("name = \"caravans\"", "name = \"caravans2\"")
            .replace(
                "db_support = true",
                "db_support = true\nschema_name = \"caravans\"",
            );
        let all = problems(&[pack(CARAVANS), pack(&other)], &on(), Dialect::Postgres).join("\n");
        assert!(
            all.contains(
                "packs/caravans and packs/caravans2: both have [data] schema_name = \"caravans\""
            ),
            "{all}"
        );
        assert!(!all.contains("username"), "{all}");
    }
}
