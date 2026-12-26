//! `scripts remove`: takes an installed pack out of `scripts/packs/`.
//!
//! Its record numbers stay in `ids.lock`, so installing it again gives characters back what
//! they had. Before removing it, silvermere refuses while:
//! - another installed pack depends on it, since the start would then fail;
//! - characters have its classes or carry its items, or bank at its banks (`--force`
//!   removes it anyway, and those numbers then point at nothing);
//! - the scripts left behind fail the start check, for example a loose script that names
//!   one of its records.

use std::io::Write;
use std::path::Path;

use silvermere_db::repo::characters::CharacterRow;
use silvermere_script::pack::PACKS_DIR;
use silvermere_script::{Kind, Manifest, StockNames};
use silvermere_types::records::BankBook;

use super::lock::PacksLock;
use crate::config::ScriptsCfg;
use crate::script_world;

/// What the database holds that could use a pack's numbers.
#[derive(Debug, Default)]
pub struct InUse {
    pub characters: Vec<CharacterRow>,
    /// Each book's owner (`userid`) and bank.
    pub bank_books: Vec<BankBook>,
}

/// One line per character (or bank book) using a number in `numbers`: who, and what.
pub fn users(in_use: &InUse, numbers: &[(Kind, String, i64)]) -> Vec<String> {
    let named = |kind: Kind, n: i64| {
        numbers
            .iter()
            .find(|(k, _, v)| *k == kind && *v == n)
            .map(|(_, name, _)| name.clone())
    };
    let mut lines = Vec::new();
    for row in &in_use.characters {
        let c = &row.character;
        let mut what = Vec::new();
        if let Some(n) = named(Kind::Class, i64::from(c.class.0)) {
            what.push(format!("class {n}"));
        }
        if let Some(n) = named(Kind::Race, i64::from(c.race.0)) {
            what.push(format!("race {n}"));
        }
        let carried = c
            .items
            .iter()
            .chain(&c.keys)
            .chain(std::iter::once(&c.weapon))
            .chain(&c.worn);
        let mut items: Vec<String> = carried
            .filter_map(|i| named(Kind::Item, i64::from(i.0)))
            .collect();
        items.sort();
        items.dedup();
        what.extend(items.into_iter().map(|n| format!("item {n}")));
        if !what.is_empty() {
            let who = format!("{} {}", c.firstname, c.lastname);
            lines.push(format!("{}: {}", who.trim(), what.join(", ")));
        }
    }
    for b in &in_use.bank_books {
        if let Some(n) = named(Kind::Shop, i64::from(b.bank.0)) {
            lines.push(format!("{}: an account at bank {n}", b.userid));
        }
    }
    lines
}

/// The installed packs other than `name` whose `depends` name it.
fn dependents(packs_dir: &Path, name: &str) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(packs_dir) else {
        return found;
    };
    for e in entries.flatten() {
        let folder = e.file_name().to_string_lossy().into_owned();
        if folder == name || folder.starts_with('.') {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(e.path().join("pack.toml")) else {
            continue;
        };
        if let Ok(m) = Manifest::parse(&text)
            && m.depends.iter().any(|d| d.name() == name)
        {
            found.push(m.name);
        }
    }
    found.sort();
    found
}

/// Removes pack `name`. `in_use` is what the database holds, or `None` when it couldn't be
/// read. `force` removes it even while characters use it.
pub fn remove(
    scripts: &ScriptsCfg,
    name: &str,
    force: bool,
    in_use: Option<&InUse>,
    stock: StockNames,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let dir = &scripts.dir;
    let packs_dir = dir.join(PACKS_DIR);
    let folder = packs_dir.join(name);
    let mut lock = PacksLock::read(dir)?;
    if !folder.is_dir() && lock.get(name).is_none() {
        anyhow::bail!("pack `{name}` isn't installed");
    }
    let needed_by = dependents(&packs_dir, name);
    if !needed_by.is_empty() {
        anyhow::bail!(
            "pack `{name}` is needed by {}; remove {} first",
            needed_by.join(", "),
            if needed_by.len() == 1 { "it" } else { "them" }
        );
    }

    let prefix = format!("{name}:");
    let ids = script_world::read_lock(dir)?;
    let numbers: Vec<(Kind, String, i64)> = ids
        .entries()
        .filter(|(_, n, _)| n.starts_with(&prefix))
        .map(|(k, n, v)| (k, n.to_string(), v))
        .collect();
    match in_use {
        Some(db) => {
            let users = users(db, &numbers);
            if !users.is_empty() {
                let _ = writeln!(out, "pack `{name}` is in use:");
                for u in users.iter().take(20) {
                    let _ = writeln!(out, "  {u}");
                }
                if users.len() > 20 {
                    let _ = writeln!(out, "  ... and {} more", users.len() - 20);
                }
                if !force {
                    anyhow::bail!(
                        "pack `{name}` is in use, so it wasn't removed; --force removes it anyway, \
                         and those characters keep numbers that point at nothing"
                    );
                }
                let _ = writeln!(out, "removing it anyway (--force)");
            }
        }
        None if !numbers.is_empty() && !force => anyhow::bail!(
            "the database couldn't be read, so silvermere can't tell whether characters use \
             pack `{name}`; --force removes it without checking"
        ),
        None => {}
    }

    // set it aside, and check what's left the way the start would
    let aside = packs_dir.join(format!(".removing-{name}"));
    if folder.is_dir() {
        let _ = std::fs::remove_dir_all(&aside);
        std::fs::rename(&folder, &aside)?;
    }
    if let Err(e) = script_world::define(scripts, dir, stock) {
        if aside.is_dir() {
            std::fs::rename(&aside, &folder)?;
        }
        anyhow::bail!("without pack `{name}`, the check fails, so it wasn't removed:\n{e:#}");
    }
    let _ = std::fs::remove_dir_all(&aside);
    let removed = lock.remove(name);
    lock.write(dir)?;
    let version = removed
        .map(|l| format!(" {}", l.version))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "removed {name}{version}; its numbers stay in ids.lock, so installing it again gets the same ones"
    );
    let _ = writeln!(out, "restart the server to unload it");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packs::install::tests::Scripts;
    use crate::packs::lock::Locked;
    use silvermere_types::ids::{AccountId, CharacterId, ClassNo, ItemNo, RaceNo, ShopNo};

    fn character(first: &str, class: u16, items: &[i32], weapon: i32) -> CharacterRow {
        let mut c = silvermere_engine::player_session::clear_player();
        c.firstname = first.into();
        c.lastname = "Test".into();
        c.class = ClassNo(class);
        c.weapon = ItemNo(weapon);
        c.items = items.iter().map(|&i| ItemNo(i)).collect();
        CharacterRow {
            id: CharacterId(1),
            account: AccountId(1),
            character: c,
        }
    }

    fn write_pack(s: &Scripts, name: &str, depends: &str, lua: &str) {
        let d = s.0.join("packs").join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("pack.toml"),
            format!("name = \"{name}\"\nversion = \"1.2.0\"\nrequires = \">=1\"\ndepends = [{depends}]\n"),
        )
        .unwrap();
        std::fs::write(d.join("main.lua"), lua).unwrap();
    }

    fn lock_it(s: &Scripts, name: &str) {
        let mut lock = PacksLock::read(&s.0).unwrap();
        lock.put(Locked {
            name: name.into(),
            version: "1.2.0".into(),
            source: format!("https://github.com/j/c:{name}"),
            git_ref: "v1.2.0".into(),
            commit: None,
            kind: "github".into(),
            sha256: String::new(),
        });
        lock.write(&s.0).unwrap();
    }

    /// `armsman` installed: class armsman:armsman = 21, item armsman:axe = 9000.
    fn armsman(s: &Scripts) {
        write_pack(s, "armsman", "", "x = 1");
        lock_it(s, "armsman");
        std::fs::write(
            s.0.join("ids.lock"),
            "class armsman:armsman = 21\nitem armsman:axe = 9000\nitem other = 9001\n",
        )
        .unwrap();
    }

    fn run(
        s: &Scripts,
        name: &str,
        force: bool,
        db: Option<&InUse>,
    ) -> (anyhow::Result<()>, String) {
        let mut out = Vec::new();
        let r = remove(&s.cfg(), name, force, db, StockNames::default(), &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn users_are_named_with_what_they_have() {
        let numbers = vec![
            (Kind::Class, "armsman:armsman".to_string(), 21),
            (Kind::Race, "armsman:gnome".to_string(), 14),
            (Kind::Item, "armsman:axe".to_string(), 9000),
            (Kind::Shop, "armsman:vault".to_string(), 900),
        ];
        let mut gnome = character("Nim", 3, &[], 0);
        gnome.character.race = RaceNo(14);
        let db = InUse {
            characters: vec![
                character("Gorin", 21, &[], 0),
                character("Bob", 3, &[9000, 9000, 5], 0),
                gnome,
                character("Kai", 3, &[], 9000),
                character("Ann", 3, &[9001], 0),
            ],
            bank_books: vec![BankBook {
                userid: "bob".into(),
                bank: ShopNo(900),
                balance: 10,
                loan: 0,
            }],
        };
        assert_eq!(
            users(&db, &numbers),
            [
                "Gorin Test: class armsman:armsman",
                "Bob Test: item armsman:axe",
                "Nim Test: race armsman:gnome",
                "Kai Test: item armsman:axe",
                "bob: an account at bank armsman:vault",
            ]
        );
    }

    #[test]
    fn a_pack_no_one_uses_is_removed_and_its_numbers_kept() {
        let s = Scripts::new("remove-free");
        armsman(&s);
        let db = InUse {
            characters: vec![character("Ann", 3, &[9001], 0)],
            ..InUse::default()
        };
        let (r, out) = run(&s, "armsman", false, Some(&db));
        r.unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        assert!(out.contains("removed armsman 1.2.0"), "{out}");
        assert!(!s.0.join("packs/armsman").exists());
        assert!(!s.0.join("packs/.removing-armsman").exists());
        assert!(PacksLock::read(&s.0).unwrap().get("armsman").is_none());
        let ids = std::fs::read_to_string(s.0.join("ids.lock")).unwrap();
        assert!(ids.contains("class armsman:armsman = 21"), "{ids}");
    }

    #[test]
    fn a_pack_in_use_stays_unless_forced() {
        let s = Scripts::new("remove-used");
        armsman(&s);
        let db = InUse {
            characters: vec![character("Gorin", 21, &[], 0)],
            ..InUse::default()
        };
        let (r, out) = run(&s, "armsman", false, Some(&db));
        assert!(r.unwrap_err().to_string().contains("--force"));
        assert!(out.contains("Gorin Test: class armsman:armsman"), "{out}");
        assert!(s.0.join("packs/armsman/main.lua").is_file());
        assert!(PacksLock::read(&s.0).unwrap().get("armsman").is_some());

        let (r, out) = run(&s, "armsman", true, Some(&db));
        r.unwrap();
        assert!(
            out.contains("removing it anyway") && out.contains("removed armsman"),
            "{out}"
        );
        assert!(!s.0.join("packs/armsman").exists());
    }

    #[test]
    fn without_the_database_only_force_removes_a_pack_with_numbers() {
        let s = Scripts::new("remove-nodb");
        armsman(&s);
        let (r, _) = run(&s, "armsman", false, None);
        assert!(r.unwrap_err().to_string().contains("couldn't be read"));
        assert!(s.0.join("packs/armsman").exists());
        run(&s, "armsman", true, None).0.unwrap();
        assert!(!s.0.join("packs/armsman").exists());
    }

    #[test]
    fn a_pack_another_needs_stays() {
        let s = Scripts::new("remove-needed");
        write_pack(&s, "weapons", "", "x = 1");
        write_pack(&s, "armsman", "\"weapons\"", "y = 1");
        let (r, _) = run(&s, "weapons", true, Some(&InUse::default()));
        let e = r.unwrap_err().to_string();
        assert!(e.contains("needed by armsman; remove it first"), "{e}");
        assert!(s.0.join("packs/weapons").exists());
    }

    #[test]
    fn a_pack_a_loose_script_names_stays() {
        let s = Scripts::new("remove-named");
        write_pack(
            &s,
            "weapons",
            "",
            "sm.define.text{ id = 'lore', text = 'x' }",
        );
        lock_it(&s, "weapons");
        std::fs::write(s.0.join("loose.lua"), "x = sm.id.text('weapons:lore')").unwrap();
        let (r, _) = run(&s, "weapons", false, Some(&InUse::default()));
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains("the check fails, so it wasn't removed"), "{e}");
        assert!(s.0.join("packs/weapons/main.lua").is_file());
        assert!(!s.0.join("packs/.removing-weapons").exists());
        assert!(PacksLock::read(&s.0).unwrap().get("weapons").is_some());
    }

    #[test]
    fn a_hand_copied_pack_can_be_removed_and_a_missing_one_is_named() {
        let s = Scripts::new("remove-copied");
        write_pack(&s, "copied", "", "x = 1");
        run(&s, "copied", false, Some(&InUse::default())).0.unwrap();
        assert!(!s.0.join("packs/copied").exists());
        let (r, _) = run(&s, "ghost", false, None);
        assert!(r.unwrap_err().to_string().contains("isn't installed"));
    }
}
