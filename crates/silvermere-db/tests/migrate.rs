//! The migrations apply cleanly (and twice) on the configured backend, and `TestDb`
//! hands out isolated databases.

use crate::common;

use silvermere_db::{Db, Dialect, TestDb};

#[tokio::test]
async fn migrations_apply_and_are_idempotent() {
    // migrated by this call, not cloned from the template the other tests copy
    let test = TestDb::from_env_migrating().await.expect("test database");
    // a second run is a no-op
    test.migrate().await.unwrap();
    let dialect = test.dialect();
    assert_eq!(dialect, Dialect::from_url(test.url()).unwrap());
    assert_eq!(test.rooms().all().await.unwrap(), vec![]);
    assert_eq!(test.characters().count().await.unwrap(), 0);
    test.close().await;
}

#[tokio::test]
async fn test_databases_are_isolated() {
    let a = common::db().await;
    let b = common::db().await;
    let mut seq = common::Seq::new(40);
    a.messages()
        .insert(&common::message(&mut seq, 1))
        .await
        .unwrap();
    assert_eq!(a.messages().all().await.unwrap().len(), 1);
    assert_eq!(b.messages().all().await.unwrap().len(), 0);
    a.close().await;
    b.close().await;
}

#[tokio::test]
async fn sqlite_temp_is_always_available() {
    let t = TestDb::sqlite_temp().await.unwrap();
    assert_eq!(t.dialect(), Dialect::Sqlite);
    assert!(t.url().starts_with("sqlite:"));
    assert_eq!(t.events().count().await.unwrap(), 0);
    t.close().await;
}

#[tokio::test]
async fn in_memory_sqlite_works_with_one_connection() {
    let db = Db::connect_and_migrate("sqlite://").await.unwrap();
    assert_eq!(db.characters().count().await.unwrap(), 0);
    db.close().await;
}

#[tokio::test]
async fn unsupported_url_is_refused() {
    assert!(matches!(
        Db::connect("mysql://nope").await,
        Err(silvermere_db::DbError::UnsupportedUrl(_))
    ));
}

/// A database a vanilla silvermere made (its migrations 0001 to 0003, unchanged since
/// v1.0.0) upgrades in place: the next start adds 0004 `script_state` and keeps the data.
#[tokio::test]
async fn a_vanilla_database_upgrades_in_place() {
    let dir = std::env::temp_dir().join(format!("sm-vanilla-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations/sqlite");
    for name in [
        "0001_schema.sql",
        "0002_world_import.sql",
        "0003_moderation.sql",
    ] {
        std::fs::copy(format!("{src}/{name}"), dir.join(name)).unwrap();
    }
    let vanilla = sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap();
    let file = dir.join("silvermere.db");
    let url = format!("sqlite://{}?mode=rwc", file.display());

    let db = Db::connect(&url).await.unwrap();
    vanilla.run(&db.pool()).await.unwrap();
    sqlx::query("INSERT INTO accounts (username, password_hash, created) VALUES ('ann', '', '2026-01-01T00:00:00Z')")
        .execute(&db.pool())
        .await
        .unwrap();
    db.close().await;

    let db = Db::connect_and_migrate(&url).await.unwrap();
    let ann = db
        .accounts()
        .by_username("ann")
        .await
        .unwrap()
        .expect("ann kept");
    db.script_state()
        .put(ann.id, "tactic", "sAegis")
        .await
        .unwrap();
    assert_eq!(db.script_state().all().await.unwrap().len(), 1);
    db.close().await;
    std::fs::remove_dir_all(&dir).ok();
}
