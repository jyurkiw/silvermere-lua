//! World script state: `script_world_state`, the values Lua scripts keep for the whole
//! world (`sm.saved_world`): read whole at start, written one value at a time as scripts
//! change them.

use crate::Result;
use crate::pool::Db;
use crate::repo::{Args, Conn, Get, upsert_sql};

const COLS: &[&str] = &["key", "value"];

/// Upserts one value.
pub(crate) async fn put(conn: &mut Conn, key: &str, value: &str) -> Result<()> {
    let mut a = Args::new();
    a.add(key).add(value);
    a.query(upsert_sql("script_world_state", COLS, &["key"]))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Deletes one value.
pub(crate) async fn delete(conn: &mut Conn, key: &str) -> Result<()> {
    let mut a = Args::new();
    a.add(key);
    a.query("DELETE FROM script_world_state WHERE key = $1".to_string())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The scripts' world-wide saved values.
#[derive(Debug, Clone, Copy)]
pub struct ScriptWorldState<'a> {
    db: &'a Db,
}

impl<'a> ScriptWorldState<'a> {
    pub(crate) fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Every saved value: (key, value), by key.
    pub async fn all(&self) -> Result<Vec<(String, String)>> {
        let rows = Args::new()
            .query("SELECT key, value FROM script_world_state ORDER BY key".to_string())
            .fetch_all(&self.db.pool())
            .await?;
        rows.iter()
            .map(|r| {
                let g = Get::new(r, "script_world_state");
                Ok((g.text("key")?, g.text("value")?))
            })
            .collect()
    }

    /// Saves one value (outside the persistence worker: tests, tools).
    pub async fn put(&self, key: &str, value: &str) -> Result<()> {
        let mut conn = self.db.pool().acquire().await?;
        put(&mut conn, key, value).await
    }

    /// Deletes one value (outside the persistence worker: tests, tools).
    pub async fn delete(&self, key: &str) -> Result<()> {
        let mut conn = self.db.pool().acquire().await?;
        delete(&mut conn, key).await
    }
}
