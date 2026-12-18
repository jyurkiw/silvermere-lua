//! Pack tables: what packs ask for (`[data]`, `[db]`, `tables =` on `depends`) checked
//! against `[scripts.tables]` and the database, at start and at install. Each problem
//! names the pack and the field. See docs/pack-tables.md.

use silvermere_db::Dialect;
use silvermere_script::pack::{DatabaseNeed, LoadLevel, Manifest, PACKS_DIR, TableAccess};

use crate::config::{BetweenPacks, TablesCfg};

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
        journals = { key = "id", load = "character" }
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
