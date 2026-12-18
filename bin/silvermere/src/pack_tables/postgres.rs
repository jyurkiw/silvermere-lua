//! A pack's space on PostgreSQL: a schema owned by the pack's role, which logs in with a
//! password silvermere keeps (the pack's own SQL runs as it, [`super::login`]), silvermere's
//! user a member of that role (so it reads and writes the space directly), and the role
//! given read access to silvermere's schema. Made on an admin connection given for the
//! install only, or printed for the sysop to run (docs/pack-tables.md#making-a-space).

use silvermere_db::Db;
use silvermere_script::pack::Tables;

/// Who silvermere is on its database: its user and the schema its tables are in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    pub user: String,
    pub schema: String,
}

/// The name of the database `db` is connected to.
pub async fn database(db: &Db) -> anyhow::Result<String> {
    Ok(sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(&db.pool())
        .await?)
}

/// A pack's space, as the database has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Neither the role nor the schema exists.
    Missing,
    /// The schema is owned by the role and silvermere's user can use the role's rights.
    Ready,
    /// The pack's space came back from a backup (`pg_restore --no-owner`): the schema, with
    /// the pack's `pack_migrations` in it, belongs to silvermere's user, and the role may be
    /// gone (roles aren't in a database's dump). [`repair_sql`] gives it back.
    Restored { role_exists: bool },
    /// Something is there that isn't this pack's finished space; why.
    InTheWay(String),
}

/// Something in a pack's schema that has an owner: its kind for `ALTER ... OWNER TO`
/// (`TABLE`, `VIEW`, `MATERIALIZED VIEW`, `SEQUENCE`) and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owned {
    pub kind: &'static str,
    pub name: String,
}

/// `name` as a quoted PostgreSQL identifier.
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `'verifier'`: a SCRAM verifier is base64 and `$:`, nothing to escape, checked anyway.
fn literal(verifier: &str) -> String {
    assert!(
        verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "$:+/=-".contains(c)),
        "not a SCRAM verifier"
    );
    format!("'{verifier}'")
}

/// The statement that gives the existing role of `t` its login, `verifier` from
/// [`super::login::verifier`].
pub fn login_sql(t: &Tables, verifier: &str) -> String {
    format!(
        "ALTER ROLE {} LOGIN PASSWORD {}",
        ident(&t.username),
        literal(verifier)
    )
}

/// The statements that make the space `t` for silvermere as `game`, in order. Run as one
/// transaction by someone allowed to create roles and schemas. `verifier` is the role's
/// password as a SCRAM hash ([`super::login::verifier`]).
pub fn space_sql(t: &Tables, game: &Game, verifier: &str) -> Vec<String> {
    let (role, schema) = (ident(&t.username), ident(&t.schema_name));
    let (user, base) = (ident(&game.user), ident(&game.schema));
    let mut sql = vec![
        // a login of its own: the pack's SQL runs as the pack, which it can't step out of
        format!("CREATE ROLE {role} LOGIN PASSWORD {}", literal(verifier)),
        format!("CREATE SCHEMA {schema} AUTHORIZATION {role}"),
        // silvermere's user gets the role's rights without SET ROLE (members inherit)
        format!("GRANT {role} TO {user}"),
        // the pack reads silvermere's tables, and may point at them, but never writes them
        format!("GRANT USAGE ON SCHEMA {base} TO {role}"),
        format!("GRANT SELECT, REFERENCES ON ALL TABLES IN SCHEMA {base} TO {role}"),
        format!(
            "ALTER DEFAULT PRIVILEGES FOR ROLE {user} IN SCHEMA {base} GRANT SELECT, REFERENCES ON TABLES TO {role}"
        ),
    ];
    if game.schema == "public" {
        // PostgreSQL 15 and later do this already; before that anyone may create in public
        sql.push("REVOKE CREATE ON SCHEMA public FROM PUBLIC".to_owned());
    }
    sql
}

/// The statements that give a restored space back to its pack: the role made again if it's
/// gone, silvermere's user its member, the schema and everything in it owned by the role,
/// and the role's read grants on silvermere's schema.
pub fn repair_sql(
    t: &Tables,
    game: &Game,
    role_exists: bool,
    objects: &[Owned],
    verifier: &str,
) -> Vec<String> {
    let (role, schema) = (ident(&t.username), ident(&t.schema_name));
    let (user, base) = (ident(&game.user), ident(&game.schema));
    let mut sql = Vec::new();
    if role_exists {
        sql.push(login_sql(t, verifier));
    } else {
        sql.push(format!(
            "CREATE ROLE {role} LOGIN PASSWORD {}",
            literal(verifier)
        ));
    }
    sql.push(format!("GRANT {role} TO {user}"));
    sql.push(format!("ALTER SCHEMA {schema} OWNER TO {role}"));
    for o in objects {
        sql.push(format!(
            "ALTER {} {schema}.{} OWNER TO {role}",
            o.kind,
            ident(&o.name)
        ));
    }
    sql.push(format!("GRANT USAGE ON SCHEMA {base} TO {role}"));
    sql.push(format!(
        "GRANT SELECT, REFERENCES ON ALL TABLES IN SCHEMA {base} TO {role}"
    ));
    sql.push(format!(
        "ALTER DEFAULT PRIVILEGES FOR ROLE {user} IN SCHEMA {base} GRANT SELECT, REFERENCES ON TABLES TO {role}"
    ));
    sql
}

/// What in `schema` has an owner to hand back: tables, views, materialized views, and
/// sequences not owned by a table's column (those follow their table).
pub async fn owned(db: &Db, schema: &str) -> anyhow::Result<Vec<Owned>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT c.relkind::text, c.relname::text FROM pg_class c \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'S') \
         AND NOT (c.relkind = 'S' AND EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = c.oid AND d.deptype IN ('a', 'i'))) \
         ORDER BY c.relname",
    )
    .bind(schema)
    .fetch_all(&db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(kind, name)| Owned {
            kind: match kind.as_str() {
                "v" => "VIEW",
                "m" => "MATERIALIZED VIEW",
                "S" => "SEQUENCE",
                _ => "TABLE",
            },
            name,
        })
        .collect())
}

/// `sql` as a script to print: a comment naming the pack and what it does, then each
/// statement, in a transaction.
pub fn script(pack: &str, what: &str, sql: &[String]) -> String {
    let mut s = format!("-- pack tables: {what} of pack `{pack}`\nBEGIN;\n");
    for line in sql {
        s.push_str(line);
        s.push_str(";\n");
    }
    s.push_str("COMMIT;\n");
    s
}

/// Silvermere's user and schema on `db`.
pub async fn game(db: &Db) -> anyhow::Result<Game> {
    let (user, schema): (String, Option<String>) =
        sqlx::query_as("SELECT current_user::text, current_schema()::text")
            .fetch_one(&db.pool())
            .await?;
    let schema = schema.ok_or_else(|| {
        anyhow::anyhow!("silvermere's database user has no current schema (check its search_path)")
    })?;
    Ok(Game { user, schema })
}

/// The state of the space `t` on `db`, silvermere's own connection.
pub async fn state(db: &Db, t: &Tables) -> anyhow::Result<State> {
    let pool = db.pool();
    let role: Option<i64> = sqlx::query_scalar("SELECT 1::int8 FROM pg_roles WHERE rolname = $1")
        .bind(&t.username)
        .fetch_optional(&pool)
        .await?;
    let owner: Option<String> = sqlx::query_scalar(
        "SELECT r.rolname::text FROM pg_namespace n JOIN pg_roles r ON r.oid = n.nspowner \
         WHERE n.nspname = $1",
    )
    .bind(&t.schema_name)
    .fetch_optional(&pool)
    .await?;
    if let Some(o) = &owner
        && o != &t.username
    {
        let me: String = sqlx::query_scalar("SELECT current_user::text")
            .fetch_one(&pool)
            .await?;
        let marker: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
            .bind(format!(
                "{}.{}",
                ident(&t.schema_name),
                ident(super::migrations::APPLIED)
            ))
            .fetch_one(&pool)
            .await?;
        if *o == me && marker.is_some() {
            return Ok(State::Restored {
                role_exists: role.is_some(),
            });
        }
    }
    Ok(match (role.is_some(), owner) {
        (false, None) => State::Missing,
        (true, None) => State::InTheWay(format!(
            "the role `{}` already exists, and the schema `{}` doesn't",
            t.username, t.schema_name
        )),
        (false, Some(o)) => State::InTheWay(format!(
            "the schema `{}` already exists, owned by `{o}`",
            t.schema_name
        )),
        (true, Some(o)) if o != t.username => State::InTheWay(format!(
            "the role `{}` and the schema `{}` both exist, and the schema is owned by `{o}`",
            t.username, t.schema_name
        )),
        (true, Some(_)) => {
            let member: Option<bool> =
                sqlx::query_scalar("SELECT pg_has_role(current_user, $1, 'USAGE')")
                    .bind(&t.username)
                    .fetch_one(&pool)
                    .await?;
            if member == Some(true) {
                State::Ready
            } else {
                State::InTheWay(format!(
                    "the schema `{}` is owned by `{}`, and silvermere's database user can't use that role's rights (GRANT {} TO <silvermere's user>)",
                    t.schema_name, t.username, t.username
                ))
            }
        }
    })
}

/// Runs `sql` on the admin connection `admin_url` as one transaction: all of it or none.
pub async fn make(admin_url: &str, sql: &[String]) -> anyhow::Result<()> {
    let admin = Db::connect(admin_url).await?;
    let result = async {
        let mut tx = admin.pool().begin().await?;
        for s in sql {
            sqlx::query(sqlx::AssertSqlSafe(s.clone()))
                .execute(&mut *tx)
                .await
                .map_err(|e| anyhow::anyhow!("{s}: {e}"))?;
        }
        tx.commit().await?;
        anyhow::Ok(())
    }
    .await;
    admin.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use silvermere_script::pack::Manifest;

    fn tables(text: &str) -> Tables {
        Manifest::parse(text).unwrap().tables.unwrap()
    }

    #[test]
    fn the_space_is_a_role_a_schema_a_membership_and_read_grants() {
        let t = tables(
            "name = \"war-core\"\nversion = \"1\"\nrequires = \">=1\"\n[data]\ndb_support = true",
        );
        let game = Game {
            user: "silvermere".into(),
            schema: "public".into(),
        };
        let v = "SCRAM-SHA-256$4096:c2FsdA==$c3RvcmVk:c2VydmVy";
        assert_eq!(
            space_sql(&t, &game, v),
            [
                "CREATE ROLE \"war_core_db_user\" LOGIN PASSWORD 'SCRAM-SHA-256$4096:c2FsdA==$c3RvcmVk:c2VydmVy'",
                "CREATE SCHEMA \"war_core\" AUTHORIZATION \"war_core_db_user\"",
                "GRANT \"war_core_db_user\" TO \"silvermere\"",
                "GRANT USAGE ON SCHEMA \"public\" TO \"war_core_db_user\"",
                "GRANT SELECT, REFERENCES ON ALL TABLES IN SCHEMA \"public\" TO \"war_core_db_user\"",
                "ALTER DEFAULT PRIVILEGES FOR ROLE \"silvermere\" IN SCHEMA \"public\" GRANT SELECT, REFERENCES ON TABLES TO \"war_core_db_user\"",
                "REVOKE CREATE ON SCHEMA public FROM PUBLIC",
            ]
        );
        // another schema for silvermere: public is left alone
        let other = Game {
            user: "Game\"User".into(),
            schema: "mud".into(),
        };
        let sql = space_sql(&t, &other, v);
        assert_eq!(sql.len(), 6);
        assert_eq!(sql[2], "GRANT \"war_core_db_user\" TO \"Game\"\"User\"");
        let script = script("war-core", "the space", &space_sql(&t, &other, v));
        assert!(
            script.starts_with("-- pack tables: the space of pack `war-core`\nBEGIN;\n"),
            "{script}"
        );
        assert!(script.ends_with(";\nCOMMIT;\n"), "{script}");
        assert_eq!(
            login_sql(&t, v),
            "ALTER ROLE \"war_core_db_user\" LOGIN PASSWORD 'SCRAM-SHA-256$4096:c2FsdA==$c3RvcmVk:c2VydmVy'"
        );
    }

    #[test]
    #[should_panic(expected = "not a SCRAM verifier")]
    fn a_verifier_with_a_quote_is_refused() {
        let _ = literal("x'; DROP ROLE y; --");
    }
}
