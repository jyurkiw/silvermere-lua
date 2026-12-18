//! The packs' stores at start (docs/pack-tables.md#stores): each `[data.stores]` entry's
//! table read from the pack's schema, its columns checked, and a memory-level store's rows
//! loaded, for the engine to hold.

use silvermere_db::Db;
use silvermere_engine::pack_store::{
    Cell, ColType, Column, PackStores, Store, StoreDef, default_of_postgres,
};
use silvermere_script::pack::{LoadLevel, Manifest, StoreSpec, Tables};
use sqlx::Row as _;

use crate::config::TablesCfg;

/// Every installed pack's stores, memory-level ones with their rows. An error names the pack,
/// the store and what's wrong.
pub async fn load(db: &Db, packs: &[Manifest], cfg: &TablesCfg) -> anyhow::Result<PackStores> {
    let mut stores = PackStores::default();
    for m in packs {
        let Some(t) = &m.tables else { continue };
        for (name, spec) in &t.stores {
            let at = format!("pack `{}`: store `{name}`", m.name);
            let def = definition(db, &m.name, t, name, spec, cfg)
                .await
                .map_err(|e| anyhow::anyhow!("{at}: {e}. See docs/pack-tables.md#stores"))?;
            let mut store = Store::new(def);
            match spec.load {
                LoadLevel::Memory => {
                    for row in rows(db, &store.def)
                        .await
                        .map_err(|e| anyhow::anyhow!("{at}: reading its rows: {e}"))?
                    {
                        store.load(None, row);
                    }
                    if store.bytes(None) > store.def.store_max {
                        anyhow::bail!(
                            "{at}: its rows take about {} bytes, more than scripts.tables.store_mb allows ({} MiB)",
                            store.bytes(None),
                            cfg.store_mb
                        );
                    }
                }
                // a character's rows load at its login (`character_rows`)
                LoadLevel::Character => {}
            }
            stores.insert(store);
        }
    }
    Ok(stores)
}

/// The store's definition from its table's columns.
async fn definition(
    db: &Db,
    pack: &str,
    t: &Tables,
    name: &str,
    spec: &StoreSpec,
    cfg: &TablesCfg,
) -> anyhow::Result<StoreDef> {
    let rows = sqlx::query(
        "SELECT a.attname::text AS name, format_type(a.atttypid, a.atttypmod)::text AS sql_type, \
                ty.typname::text AS typname, a.atttypmod::int8 AS typmod, a.attnotnull AS not_null, \
                pg_get_expr(d.adbin, d.adrelid)::text AS def \
         FROM pg_attribute a \
         JOIN pg_class c ON c.oid = a.attrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_type ty ON ty.oid = a.atttypid \
         LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p') \
           AND a.attnum > 0 AND NOT a.attisdropped \
         ORDER BY a.attnum",
    )
    .bind(&t.schema_name)
    .bind(name)
    .fetch_all(&db.pool())
    .await?;
    if rows.is_empty() {
        anyhow::bail!(
            "there's no table `{}.{name}`: a store is the table of its name in the pack's schema, made by a migration",
            t.schema_name
        );
    }
    let mut columns = Vec::new();
    for r in &rows {
        let col: String = r.try_get("name")?;
        let sql_type: String = r.try_get("sql_type")?;
        let typname: String = r.try_get("typname")?;
        let typmod: i64 = r.try_get("typmod")?;
        let ty = ColType::of_postgres(&typname, typmod).ok_or_else(|| {
            anyhow::anyhow!(
                "column `{col}` is {sql_type}, which a store can't hold (integers, real, double precision, text, varchar, boolean, json and jsonb can)"
            )
        })?;
        let expr: Option<String> = r.try_get("def")?;
        let default = expr.as_deref().and_then(|e| default_of_postgres(e, ty));
        columns.push(Column {
            name: col,
            ty,
            sql_type,
            not_null: r.try_get("not_null")?,
            default_unusable: expr.is_some() && default.is_none(),
            default,
        });
    }
    let index_of = |c: &str| columns.iter().position(|x| x.name == c);
    let mut key = Vec::new();
    for k in &spec.key {
        let i = index_of(k)
            .ok_or_else(|| anyhow::anyhow!("its key column `{k}` isn't in the table"))?;
        if !columns[i].ty.keyable() {
            anyhow::bail!(
                "its key column `{k}` is {}: a key is integers, text or booleans",
                columns[i].sql_type
            );
        }
        key.push(i);
    }
    let character = match &spec.character {
        None => None,
        Some(c) => {
            let i = index_of(c)
                .ok_or_else(|| anyhow::anyhow!("its character column `{c}` isn't in the table"))?;
            if !matches!(columns[i].ty, ColType::Int { min, .. } if min == i64::MIN) {
                anyhow::bail!(
                    "its character column `{c}` is {}: it holds characters.id, a bigint",
                    columns[i].sql_type
                );
            }
            Some(i)
        }
    };
    let def = StoreDef {
        pack: pack.to_string(),
        name: name.to_string(),
        schema: t.schema_name.clone(),
        columns,
        key,
        character,
        row_max: (cfg.row_kb as usize).saturating_mul(1024),
        store_max: (cfg.store_mb as usize).saturating_mul(1024 * 1024),
    };
    // the write behind upserts on the key: the table must have it as a unique key
    let want: Vec<String> = {
        let mut v: Vec<String> = def
            .conflict()
            .iter()
            .map(|&i| def.columns[i].name.clone())
            .collect();
        v.sort();
        v
    };
    let uniques: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT (SELECT string_agg(a.attname::text, ',' ORDER BY a.attname::text) \
                 FROM unnest(i.indkey) k JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k) \
         FROM pg_index i JOIN pg_class c ON c.oid = i.indrelid \
         JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2 AND i.indisunique AND i.indpred IS NULL",
    )
    .bind(&t.schema_name)
    .bind(name)
    .fetch_all(&db.pool())
    .await?;
    if !uniques.iter().flatten().any(|u| *u == want.join(",")) {
        anyhow::bail!(
            "the table has no primary key or unique constraint on exactly ({}), which rows are kept by",
            want.join(", ")
        );
    }
    Ok(def)
}

/// Every row of a memory-level store's table.
/// A character's rows in every character-level store in `defs`, for its login.
pub async fn character_rows(
    db: &Db,
    defs: &[std::sync::Arc<StoreDef>],
    character: i64,
) -> anyhow::Result<Vec<silvermere_engine::pack_store::CharacterRows>> {
    let mut out = Vec::with_capacity(defs.len());
    for def in defs {
        let rows = rows_where(db, def, Some(character)).await.map_err(|e| {
            anyhow::anyhow!(
                "pack `{}`: store `{}`: reading a character's rows: {e}",
                def.pack,
                def.name
            )
        })?;
        out.push(silvermere_engine::pack_store::CharacterRows {
            pack: def.pack.clone(),
            store: def.name.clone(),
            rows,
        });
    }
    Ok(out)
}

/// Every row of a memory-level store's table.
async fn rows(db: &Db, def: &StoreDef) -> anyhow::Result<Vec<Vec<Cell>>> {
    rows_where(db, def, None).await
}

/// The table's rows: every one, or `character`'s in a character-level store.
async fn rows_where(
    db: &Db,
    def: &StoreDef,
    character: Option<i64>,
) -> anyhow::Result<Vec<Vec<Cell>>> {
    let ident = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let cols: Vec<String> = def
        .columns
        .iter()
        .map(|c| {
            let cast = match c.ty {
                ColType::Int { .. } => "bigint",
                ColType::Float => "double precision",
                ColType::Bool => "boolean",
                ColType::Text { .. } | ColType::Json => "text",
            };
            format!("CAST({} AS {cast})", ident(&c.name))
        })
        .collect();
    let filter = match (character, def.character) {
        (Some(_), Some(c)) => format!(" WHERE {} = $1", ident(&def.columns[c].name)),
        _ => String::new(),
    };
    let sql = format!(
        "SELECT {} FROM {}.{}{filter}",
        cols.join(", "),
        ident(&def.schema),
        ident(&def.name)
    );
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
    if let (Some(id), Some(_)) = (character, def.character) {
        q = q.bind(id);
    }
    let found = q.fetch_all(&db.pool()).await?;
    let mut out = Vec::with_capacity(found.len());
    for r in found {
        let mut row = Vec::with_capacity(def.columns.len());
        for (i, c) in def.columns.iter().enumerate() {
            row.push(match c.ty {
                ColType::Int { .. } => r
                    .try_get::<Option<i64>, _>(i)?
                    .map_or(Cell::Null, Cell::Int),
                ColType::Float => r
                    .try_get::<Option<f64>, _>(i)?
                    .map_or(Cell::Null, Cell::Float),
                ColType::Bool => r
                    .try_get::<Option<bool>, _>(i)?
                    .map_or(Cell::Null, Cell::Bool),
                ColType::Text { .. } => r
                    .try_get::<Option<String>, _>(i)?
                    .map_or(Cell::Null, Cell::Text),
                ColType::Json => match r.try_get::<Option<String>, _>(i)? {
                    None => Cell::Null,
                    Some(s) => Cell::Json(serde_json::from_str(&s)?),
                },
            });
        }
        out.push(row);
    }
    Ok(out)
}
