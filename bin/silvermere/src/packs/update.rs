//! `scripts update`: moves installed packs to their newest release, or to a ref given.
//!
//! Each pack is fetched again from the source in `packs.lock`; a local folder with no ref given
//! is read as it is on disk. What would change is shown
//! (the version, the ref and commit, and the files added, changed and removed) and asked
//! about first. Applying runs the start check, and a failed check puts the old folders back.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;

use silvermere_script::StockNames;
use silvermere_script::pack::PACKS_DIR;

use super::archive;
use super::fetch::Fetcher;
use super::install::{Fetched, Getter, add_dependencies, apply, describe};
use super::lock::{Locked, PacksLock};
use super::source::{self, Source};
use crate::config::ScriptsCfg;

/// Which packs to update: one by name, at a ref or its newest release, or every pack in
/// `packs.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    All,
    One {
        name: String,
        git_ref: Option<String>,
    },
}

impl Which {
    /// `armsman`, `armsman@v2.0.0`, or nothing for every pack.
    pub fn parse(text: Option<&str>) -> anyhow::Result<Which> {
        let Some(text) = text else {
            return Ok(Which::All);
        };
        let (name, git_ref) = match text.split_once('@') {
            Some((n, r)) if !r.is_empty() => (n, Some(r.to_string())),
            Some(_) => anyhow::bail!("`{text}`: nothing after the @"),
            None => (text, None),
        };
        if !silvermere_script::pack::valid_pack_name(name) {
            anyhow::bail!("`{name}` isn't a pack name");
        }
        Ok(Which::One {
            name: name.to_string(),
            git_ref,
        })
    }
}

/// Updates the packs `which` names. `confirm` is asked once, after the changes are shown;
/// it returns whether to go ahead. Returns what was updated or newly installed.
pub fn update(
    scripts: &ScriptsCfg,
    which: &Which,
    stock: StockNames,
    fetcher: &Fetcher,
    spaces: &crate::pack_tables::SpaceArgs,
    out: &mut dyn Write,
    confirm: &mut dyn FnMut(&mut dyn Write) -> bool,
) -> anyhow::Result<Vec<Locked>> {
    let dir = &scripts.dir;
    let packs_dir = dir.join(PACKS_DIR);
    let mut lock = PacksLock::read(dir)?;
    let targets: Vec<(Locked, Option<String>)> = match which {
        Which::All => lock.packs.iter().map(|l| (l.clone(), None)).collect(),
        Which::One { name, git_ref } => match lock.get(name) {
            Some(l) => vec![(l.clone(), git_ref.clone())],
            None if packs_dir.join(name).is_dir() => anyhow::bail!(
                "pack `{name}` was copied in by hand, so silvermere doesn't know where it's from; \
                 remove its folder and install it with `scripts install SOURCE`"
            ),
            None => anyhow::bail!("pack `{name}` isn't installed"),
        },
    };
    if targets.is_empty() {
        let _ = writeln!(
            out,
            "no packs in {} to update",
            dir.join(super::lock::FILE).display()
        );
        return Ok(Vec::new());
    }

    let mut getter = Getter {
        fetcher,
        refs: HashMap::new(),
        archives: HashMap::new(),
        out,
    };
    let mut plan: Vec<Fetched> = Vec::new();
    let mut before: BTreeMap<String, Locked> = BTreeMap::new();
    for (locked, git_ref) in targets {
        let mut src = source::parse(&locked.source, &scripts.packs)
            .map_err(|e| anyhow::anyhow!("{}: in packs.lock: {e}", locked.name))?;
        match (&mut src, git_ref) {
            (Source::Repo(r), wanted) => r.git_ref = wanted,
            (Source::Local(l), wanted) => l.git_ref = wanted,
            (Source::Archive { .. }, Some(_)) => anyhow::bail!(
                "{}: came from an archive link, which has no refs",
                locked.name
            ),
            (Source::Archive { .. }, None) => {}
        }
        let f = getter
            .fetch(&src, Some(&locked.name))
            .map_err(|e| anyhow::anyhow!("{}: {e:#}", locked.name))?;
        if f.locked.sha256 == locked.sha256 && f.locked.git_ref == locked.git_ref {
            let _ = writeln!(
                getter.out,
                "{} is up to date ({})",
                locked.name,
                at(&locked)
            );
            continue;
        }
        before.insert(locked.name.clone(), locked);
        plan.push(f);
    }
    if plan.is_empty() {
        return Ok(Vec::new());
    }
    add_dependencies(&mut getter, &mut plan, &packs_dir, &scripts.packs)?;
    let out = getter.out;

    // what would change
    for f in &plan {
        let new = &f.locked;
        match before.get(&new.name) {
            Some(old) => {
                let _ = writeln!(
                    out,
                    "{} {} -> {} ({} -> {})",
                    new.name,
                    old.version,
                    new.version,
                    at(old),
                    at(new)
                );
                let folder = packs_dir.join(&new.name);
                let now = archive::read_folder(&folder).unwrap_or_default();
                if archive::checksum(&now) != old.sha256 {
                    let _ = writeln!(
                        out,
                        "  edited since it was installed: those edits will be lost"
                    );
                }
                for line in file_changes(&now, &f.files) {
                    let _ = writeln!(out, "  {line}");
                }
            }
            None => {
                let _ = writeln!(out, "new, needed: {}", describe(new));
            }
        }
    }
    if !confirm(out) {
        let _ = writeln!(out, "nothing changed");
        return Ok(Vec::new());
    }
    let mut blocked = Vec::new();
    apply(
        scripts,
        stock,
        &plan,
        "updated",
        &mut |installed, planned| {
            blocked.extend(crate::pack_tables::set_up_spaces(
                installed,
                planned,
                &scripts.tables,
                spaces,
                &mut *out,
            )?);
            Ok(())
        },
    )?;
    let done: Vec<Locked> = plan.into_iter().map(|f| f.locked).collect();
    for l in &done {
        let word = if before.contains_key(&l.name) {
            "updated"
        } else {
            "installed"
        };
        let _ = writeln!(out, "{word} {}", describe(l));
        lock.put(l.clone());
    }
    lock.write(dir)?;
    if !blocked.is_empty() {
        anyhow::bail!("{}", crate::pack_tables::blocked_message(&blocked));
    }
    let _ = writeln!(out, "restart the server to load the new versions");
    Ok(done)
}

/// `v1.2.0, 5acae41`, or the ref alone.
fn at(l: &Locked) -> String {
    let mut parts = Vec::new();
    if !l.git_ref.is_empty() {
        parts.push(l.git_ref.clone());
    }
    if let Some(c) = &l.commit {
        parts.push(c.chars().take(7).collect());
    }
    if parts.is_empty() && l.kind == "local" {
        "the files on disk".into()
    } else if parts.is_empty() {
        "no ref".into()
    } else {
        parts.join(", ")
    }
}

/// `+ added.lua`, `~ changed.lua`, `- removed.lua`, in path order, counting only the files
/// a pack keeps.
fn file_changes(now: &[(String, Vec<u8>)], new: &[(String, Vec<u8>)]) -> Vec<String> {
    let kept = |files: &[(String, Vec<u8>)]| -> BTreeMap<String, Vec<u8>> {
        files
            .iter()
            .filter(|(p, _)| archive::kept(p))
            .cloned()
            .collect()
    };
    let (now, new) = (kept(now), kept(new));
    let mut lines = Vec::new();
    let paths: std::collections::BTreeSet<&String> = now.keys().chain(new.keys()).collect();
    for p in paths {
        match (now.get(p), new.get(p)) {
            (None, Some(_)) => lines.push(format!("+ {p}")),
            (Some(_), None) => lines.push(format!("- {p}")),
            (Some(a), Some(b)) if a != b => lines.push(format!("~ {p}")),
            _ => {}
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packs::archive::tests::tar_gz;
    use crate::packs::install::install;
    use crate::packs::install::tests::{Host, SHA, Scripts, checkout, host};

    const SHA2: &str = "fedcba9876543210fedcba9876543210fedcba98";

    fn manifest(name: &str, version: &str, depends: &str) -> Vec<u8> {
        format!(
            "name = \"{name}\"\nversion = \"{version}\"\nrequires = \">=1\"\ndepends = [{depends}]\n"
        )
        .into_bytes()
    }

    /// `jeff/classes` with v1.0.0 (armsman alone) and v2.0.0 (armsman changed, a file
    /// dropped and one added, and needing a new `weapons` pack). `v2_lua` is armsman's
    /// script at v2.0.0.
    fn two_versions(v2_lua: &str) -> Host {
        let v1 = tar_gz(
            "classes",
            Some(SHA),
            &[
                ("armsman/pack.toml", &manifest("armsman", "1.0.0", "")),
                (
                    "armsman/armsman.lua",
                    b"sm.define.text{ id = 'tactics', text = 'v1' }",
                ),
                ("armsman/old.lua", b"x = 1"),
            ],
        );
        let v2 = tar_gz(
            "classes",
            Some(SHA2),
            &[
                (
                    "armsman/pack.toml",
                    &manifest("armsman", "2.0.0", "\"weapons\""),
                ),
                ("armsman/armsman.lua", v2_lua.as_bytes()),
                ("armsman/new.lua", b"y = 2"),
                ("weapons/pack.toml", &manifest("weapons", "2.0.0", "")),
                ("weapons/w.lua", b"z = 3"),
            ],
        );
        host(vec![
            ("/api/v1/version".into(), b"{}".to_vec()),
            (
                "/api/v1/repos/jeff/classes/tags".into(),
                b"[{\"name\":\"v2.0.0\"},{\"name\":\"v1.0.0\"}]".to_vec(),
            ),
            ("/jeff/classes/archive/v1.0.0.tar.gz".into(), v1),
            ("/jeff/classes/archive/v2.0.0.tar.gz".into(), v2),
        ])
    }

    /// Installs armsman at v1.0.0 from `h`.
    fn installed_v1(h: &Host, s: &Scripts) {
        let mut out = Vec::new();
        install(
            &s.cfg(),
            &format!("{}/jeff/classes:armsman@v1.0.0", h.base),
            StockNames::default(),
            &Fetcher::default(),
            &crate::pack_tables::SpaceArgs::default(),
            &mut out,
        )
        .unwrap_or_else(|e| panic!("{e:#}\n{}", String::from_utf8_lossy(&out)));
    }

    fn run(s: &Scripts, which: &str, yes: bool) -> (anyhow::Result<Vec<Locked>>, String) {
        let mut out = Vec::new();
        let which = Which::parse((!which.is_empty()).then_some(which)).unwrap();
        let mut asked = false;
        let r = update(
            &s.cfg(),
            &which,
            StockNames::default(),
            &Fetcher::default(),
            &crate::pack_tables::SpaceArgs::default(),
            &mut out,
            &mut |_| {
                asked = true;
                yes
            },
        );
        let mut text = String::from_utf8(out).unwrap();
        if asked {
            text.push_str("[asked]\n");
        }
        (r, text)
    }

    #[test]
    fn an_update_shows_the_changes_then_moves_to_the_newest_release() {
        let h = two_versions("sm.define.text{ id = 'tactics', text = 'v2' }");
        let s = Scripts::new("update-good");
        installed_v1(&h, &s);
        let (r, out) = run(&s, "armsman", true);
        let done = r.unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        assert!(
            out.contains(&format!(
                "armsman 1.0.0 -> 2.0.0 (v1.0.0, {} -> v2.0.0, {})",
                &SHA[..7],
                &SHA2[..7]
            )),
            "{out}"
        );
        assert!(out.contains("  ~ armsman.lua\n"), "{out}");
        assert!(
            out.contains("  + new.lua\n") && out.contains("  - old.lua\n"),
            "{out}"
        );
        assert!(out.contains("  ~ pack.toml\n"), "{out}");
        assert!(out.contains("new, needed: weapons 2.0.0"), "{out}");
        assert!(out.contains("[asked]"), "{out}");
        let names: Vec<&str> = done.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["armsman", "weapons"]);

        let p = s.0.join("packs");
        assert!(p.join("armsman/new.lua").is_file() && !p.join("armsman/old.lua").exists());
        assert!(p.join("weapons/w.lua").is_file());
        assert!(!p.join(".old-armsman").exists());
        let lock = PacksLock::read(&s.0).unwrap();
        let a = lock.get("armsman").unwrap();
        assert_eq!(
            (a.version.as_str(), a.git_ref.as_str()),
            ("2.0.0", "v2.0.0")
        );
        assert_eq!(a.commit.as_deref(), Some(SHA2));
        assert!(lock.get("weapons").is_some());

        // a second update finds nothing to do, and doesn't ask
        let (r, out) = run(&s, "", true);
        assert!(r.unwrap().is_empty());
        assert!(
            out.contains("armsman is up to date (v2.0.0") && !out.contains("[asked]"),
            "{out}"
        );
    }

    #[test]
    fn a_local_pack_is_updated_from_the_files_on_disk() {
        let c = checkout("update-local-src");
        let s = Scripts::new("update-local");
        install(
            &s.cfg(),
            &format!("{}:classes/armsman", c.0.display()),
            StockNames::default(),
            &Fetcher::default(),
            &crate::pack_tables::SpaceArgs::default(),
            &mut Vec::new(),
        )
        .unwrap();
        let (r, out) = run(&s, "", true);
        assert!(r.unwrap().is_empty(), "{out}");
        assert!(
            out.contains("armsman is up to date (the files on disk)"),
            "{out}"
        );
        std::fs::write(c.0.join("classes/armsman/a.lua"), "x = 'edited'").unwrap();
        let (r, out) = run(&s, "", true);
        assert_eq!(r.unwrap().len(), 1, "{out}");
        assert!(out.contains("  ~ a.lua\n"), "{out}");
        assert_eq!(
            std::fs::read_to_string(s.0.join("packs/armsman/a.lua")).unwrap(),
            "x = 'edited'"
        );
    }

    #[test]
    fn a_failed_check_puts_the_old_version_back() {
        let h = two_versions("error('v2 is broken')");
        let s = Scripts::new("update-bad");
        installed_v1(&h, &s);
        let lock_before = std::fs::read_to_string(s.0.join("packs.lock")).unwrap();
        let ids_before = std::fs::read_to_string(s.0.join("ids.lock")).unwrap();
        let (r, out) = run(&s, "armsman", true);
        let e = format!("{:#}", r.unwrap_err());
        assert!(
            e.contains("nothing was updated") && e.contains("v2 is broken"),
            "{e}\n{out}"
        );
        let p = s.0.join("packs");
        assert!(p.join("armsman/old.lua").is_file() && !p.join("armsman/new.lua").exists());
        assert!(!p.join("weapons").exists() && !p.join(".old-armsman").exists());
        assert_eq!(
            std::fs::read_to_string(s.0.join("packs.lock")).unwrap(),
            lock_before
        );
        assert_eq!(
            std::fs::read_to_string(s.0.join("ids.lock")).unwrap(),
            ids_before
        );
    }

    #[test]
    fn saying_no_changes_nothing_and_edits_are_warned_about() {
        let h = two_versions("x = 2");
        let s = Scripts::new("update-no");
        installed_v1(&h, &s);
        std::fs::write(s.0.join("packs/armsman/old.lua"), "x = 'mine'").unwrap();
        let (r, out) = run(&s, "armsman", false);
        assert!(r.unwrap().is_empty());
        assert!(
            out.contains("those edits will be lost") && out.contains("nothing changed"),
            "{out}"
        );
        assert_eq!(
            std::fs::read_to_string(s.0.join("packs/armsman/old.lua")).unwrap(),
            "x = 'mine'"
        );
        assert_eq!(
            PacksLock::read(&s.0)
                .unwrap()
                .get("armsman")
                .unwrap()
                .version,
            "1.0.0"
        );
    }

    #[test]
    fn a_ref_given_is_the_one_installed() {
        let h = two_versions("x = 2");
        let s = Scripts::new("update-ref");
        installed_v1(&h, &s);
        // already at v1.0.0
        let (r, out) = run(&s, "armsman@v1.0.0", true);
        assert!(r.unwrap().is_empty(), "{out}");
        assert!(out.contains("armsman is up to date"), "{out}");
        assert!(!h.asked.lock().unwrap().iter().any(|p| p.ends_with("/tags")));
    }

    #[test]
    fn only_packs_from_packs_lock_can_be_updated() {
        let s = Scripts::new("update-unknown");
        let (r, _) = run(&s, "ghost", true);
        assert!(r.unwrap_err().to_string().contains("isn't installed"));
        std::fs::create_dir_all(s.0.join("packs/copied")).unwrap();
        let (r, _) = run(&s, "copied", true);
        assert!(r.unwrap_err().to_string().contains("copied in by hand"));
        let (r, out) = run(&s, "", true);
        assert!(r.unwrap().is_empty());
        assert!(out.starts_with("no packs in"), "{out}");
        assert!(Which::parse(Some("armsman@")).is_err());
        assert!(Which::parse(Some("../x")).is_err());
    }
}
