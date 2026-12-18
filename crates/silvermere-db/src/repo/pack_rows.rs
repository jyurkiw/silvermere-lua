//! Pack stores' rows (`sm.store`): the write behind of a pack's table, in the pack's schema.
//! The SQL is silvermere's own, built from the table's columns as the database gave them at
//! start; every value is bound, each cast to its column's type, and each column is always
//! bound with the same type, null or not, so a cached statement keeps working
//! (docs/pack-tables.md#stores).

use silvermere_engine::pack_store::{Cell, ColType, RowOp, StoreDef};

use crate::Result;
use crate::repo::Conn;

/// `name` as a quoted identifier.
fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Applies one change to the store's table.
pub(crate) async fn apply(conn: &mut Conn, def: &StoreDef, op: &RowOp) -> Result<()> {
    let table = format!("{}.{}", ident(&def.schema), ident(&def.name));
    let conflict = def.conflict();
    let (sql, cols, cells): (String, Vec<usize>, &[Cell]) = match op {
        RowOp::Upsert(row) => {
            let all: Vec<usize> = (0..def.columns.len()).collect();
            let names: Vec<String> = all.iter().map(|&i| ident(&def.columns[i].name)).collect();
            let values: Vec<String> = all
                .iter()
                .enumerate()
                .map(|(n, &i)| format!("CAST(${} AS {})", n + 1, def.columns[i].sql_type))
                .collect();
            let targets: Vec<String> = conflict
                .iter()
                .map(|&i| ident(&def.columns[i].name))
                .collect();
            let updates: Vec<String> = all
                .iter()
                .filter(|i| !conflict.contains(i))
                .map(|&i| {
                    let c = ident(&def.columns[i].name);
                    format!("{c} = EXCLUDED.{c}")
                })
                .collect();
            let action = if updates.is_empty() {
                "DO NOTHING".to_string()
            } else {
                format!("DO UPDATE SET {}", updates.join(", "))
            };
            (
                format!(
                    "INSERT INTO {table} ({}) VALUES ({}) ON CONFLICT ({}) {action}",
                    names.join(", "),
                    values.join(", "),
                    targets.join(", ")
                ),
                all,
                row.as_slice(),
            )
        }
        RowOp::Delete(keys) => {
            let wheres: Vec<String> = conflict
                .iter()
                .enumerate()
                .map(|(n, &i)| {
                    format!(
                        "{} = CAST(${} AS {})",
                        ident(&def.columns[i].name),
                        n + 1,
                        def.columns[i].sql_type
                    )
                })
                .collect();
            (
                format!("DELETE FROM {table} WHERE {}", wheres.join(" AND ")),
                conflict.clone(),
                keys.as_slice(),
            )
        }
    };
    if cells.len() != cols.len() {
        return Err(crate::DbError::Sqlx(sqlx::Error::Protocol(format!(
            "pack `{}` store `{}`: {} values for {} columns",
            def.pack,
            def.name,
            cells.len(),
            cols.len()
        ))));
    }
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
    for (&i, cell) in cols.iter().zip(cells) {
        q = match (def.columns[i].ty, cell) {
            (ColType::Int { .. }, Cell::Int(n)) => q.bind(Some(*n)),
            (ColType::Int { .. }, _) => q.bind(None::<i64>),
            (ColType::Float, Cell::Float(f)) => q.bind(Some(*f)),
            (ColType::Float, Cell::Int(n)) => q.bind(Some(*n as f64)),
            (ColType::Float, _) => q.bind(None::<f64>),
            (ColType::Bool, Cell::Bool(b)) => q.bind(Some(*b)),
            (ColType::Bool, _) => q.bind(None::<bool>),
            (ColType::Text { .. }, Cell::Text(s)) => q.bind(Some(s.clone())),
            (ColType::Text { .. }, _) => q.bind(None::<String>),
            (ColType::Json, Cell::Json(j)) => q.bind(Some(j.to_string())),
            (ColType::Json, _) => q.bind(None::<String>),
        };
    }
    q.execute(&mut *conn).await?;
    Ok(())
}
