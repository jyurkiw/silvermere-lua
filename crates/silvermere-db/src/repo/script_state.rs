//! Script state: `script_state`, the values Lua scripts keep for a character (`sm.saved`):
//! read whole at start, written one value at a time as scripts change them.

use silvermere_types::ids::AccountId;

use crate::Result;
use crate::pool::Db;
use crate::repo::{Args, Conn, Get, upsert_sql};

const COLS: &[&str] = &["account_id", "key", "value"];

/// Upserts one value.
pub(crate) async fn put(conn: &mut Conn, account: AccountId, key: &str, value: &str) -> Result<()> {
    let mut a = Args::new();
    a.add(account.0).add(key).add(value);
    a.query(upsert_sql("script_state", COLS, &["account_id", "key"]))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Deletes one value.
pub(crate) async fn delete(conn: &mut Conn, account: AccountId, key: &str) -> Result<()> {
    let mut a = Args::new();
    a.add(account.0).add(key);
    a.query("DELETE FROM script_state WHERE account_id = $1 AND key = $2".to_string())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The scripts' saved values.
#[derive(Debug, Clone, Copy)]
pub struct ScriptState<'a> {
    db: &'a Db,
}

impl<'a> ScriptState<'a> {
    pub(crate) fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Every saved value: (account, key, value), by account then key.
    pub async fn all(&self) -> Result<Vec<(AccountId, String, String)>> {
        let rows = Args::new()
            .query(
                "SELECT account_id, key, value FROM script_state ORDER BY account_id, key"
                    .to_string(),
            )
            .fetch_all(&self.db.pool())
            .await?;
        rows.iter()
            .map(|r| {
                let g = Get::new(r, "script_state");
                Ok((
                    AccountId(g.i64("account_id")?),
                    g.text("key")?,
                    g.text("value")?,
                ))
            })
            .collect()
    }

    /// Saves one value (outside the persistence worker: tests, tools).
    pub async fn put(&self, account: AccountId, key: &str, value: &str) -> Result<()> {
        let mut conn = self.db.pool().acquire().await?;
        put(&mut conn, account, key, value).await
    }

    /// Deletes one value (outside the persistence worker: tests, tools).
    pub async fn delete(&self, account: AccountId, key: &str) -> Result<()> {
        let mut conn = self.db.pool().acquire().await?;
        delete(&mut conn, account, key).await
    }
}
