//! Loading a directory of scripts.

use std::path::PathBuf;

use silvermere_script::{ScriptError, load_dir, load_sources, script_files};

use crate::support::{rng, vm};

fn src(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
        .collect()
}

/// A fresh directory under the system temp dir, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("silvermere-script-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn files_run_in_path_order() {
    let vm = vm();
    let loaded = load_sources(
        &vm,
        &src(&[
            ("a.lua", "order = (order or '') .. 'a'"),
            ("b/c.lua", "order = order .. 'c'"),
        ]),
        &mut rng(),
    )
    .unwrap();
    assert_eq!(loaded.files, vec!["a.lua", "b/c.lua"]);
    let order: String = vm.lua().globals().get("order").unwrap();
    assert_eq!(order, "ac");
}

#[test]
fn require_runs_a_file_once_and_returns_its_value() {
    let vm = vm();
    load_sources(
        &vm,
        &src(&[
            ("a.lua", "local c = sm.require('lib.common') a_saw = c.n"),
            ("lib/common.lua", "runs = (runs or 0) + 1 return { n = 42 }"),
            ("z.lua", "local c = sm.require('lib.common') z_saw = c.n"),
        ]),
        &mut rng(),
    )
    .unwrap();
    let g = vm.lua().globals();
    assert_eq!(g.get::<i64>("runs").unwrap(), 1);
    assert_eq!(g.get::<i64>("a_saw").unwrap(), 42);
    assert_eq!(g.get::<i64>("z_saw").unwrap(), 42);
}

#[test]
fn every_failure_is_reported_and_the_rest_still_run() {
    let vm = vm();
    let errs = load_sources(
        &vm,
        &src(&[
            ("a.lua", "error('first')"),
            ("b.lua", "fine = true"),
            ("c.lua", "this is not lua"),
        ]),
        &mut rng(),
    )
    .unwrap_err();
    let files: Vec<&str> = errs.0.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(files, vec!["a.lua", "c.lua"]);
    assert!(vm.lua().globals().get::<bool>("fine").unwrap());
    let text = errs.to_string();
    assert!(text.contains("a.lua") && text.contains("first"), "{text}");
}

#[test]
fn a_missing_or_circular_require_is_an_error() {
    let vm = vm();
    let errs = load_sources(
        &vm,
        &src(&[
            ("a.lua", "sm.require('nope')"),
            ("b.lua", "sm.require('c')"),
            ("c.lua", "sm.require('b')"),
        ]),
        &mut rng(),
    )
    .unwrap_err();
    let text = errs.to_string();
    assert!(text.contains("no script nope.lua"), "{text}");
    assert!(text.contains("require each other"), "{text}");
}

#[test]
fn a_file_that_failed_is_not_run_again_and_its_first_error_is_repeated() {
    let vm = vm();
    let errs = load_sources(
        &vm,
        &src(&[
            // the bulls file fails part way; run again, it would trip over its own first
            // half ("defined twice") and hide the real error
            (
                "bulls.lua",
                "runs = (runs or 0) + 1 error('young_bull is wrong')",
            ),
            ("farm.lua", "sm.require('bulls')"),
        ]),
        &mut rng(),
    )
    .unwrap_err();
    assert_eq!(vm.lua().globals().get::<i64>("runs").unwrap(), 1);
    let farm = &errs.0.iter().find(|(f, _)| f == "farm.lua").unwrap().1;
    let text = farm.to_string();
    assert!(
        text.contains("bulls.lua failed to load") && text.contains("young_bull is wrong"),
        "{text}"
    );
}

#[test]
fn require_refuses_paths() {
    let vm = vm();
    let errs = load_sources(
        &vm,
        &src(&[("a.lua", "sm.require('../etc/passwd')")]),
        &mut rng(),
    )
    .unwrap_err();
    assert!(errs.to_string().contains("sm.require takes a name"));
}

#[test]
fn an_endless_top_level_is_stopped() {
    let vm = vm();
    let errs =
        load_sources(&vm, &src(&[("spin.lua", "while true do end")]), &mut rng()).unwrap_err();
    assert!(matches!(errs.0[0].1, ScriptError::Budget { .. }));
}

#[test]
fn a_directory_loads_its_lua_files_and_skips_the_rest() {
    let dir = TempDir::new("dir");
    dir.write("init.lua", "seen = { 'init' }");
    dir.write(
        "classes/war_mage.lua",
        "sm.require('init') table.insert(seen, 'war_mage')",
    );
    dir.write("notes.txt", "not a script");
    dir.write(".hidden/x.lua", "error('hidden files are skipped')");
    assert_eq!(
        script_files(&dir.0).unwrap(),
        vec!["classes/war_mage.lua", "init.lua"]
    );
    let vm = vm();
    let loaded = load_dir(&vm, &dir.0, &mut rng()).unwrap().unwrap();
    assert_eq!(loaded.files.len(), 2);
}

#[test]
fn a_packs_files_run_after_the_packs_it_depends_on() {
    let dir = TempDir::new("pack-order");
    let manifest = |name: &str, depends: &str| {
        format!(
            "name = \"{name}\"\nversion = \"0.1.0\"\nrequires = \">=1\"\ndepends = [{depends}]\n"
        )
    };
    dir.write(
        "packs/old_forde/pack.toml",
        &manifest("old_forde", "\"warlock\""),
    );
    dir.write("packs/old_forde/a.lua", "table.insert(seen, 'old_forde/a')");
    dir.write("packs/old_forde/b.lua", "table.insert(seen, 'old_forde/b')");
    dir.write("packs/warlock/pack.toml", &manifest("warlock", ""));
    dir.write(
        "packs/warlock/shop.lua",
        "table.insert(seen, 'warlock/shop')",
    );
    // loose scripts keep their places around the packs
    dir.write("init.lua", "seen = { 'init' }");
    dir.write("zz.lua", "table.insert(seen, 'zz')");
    assert_eq!(
        script_files(&dir.0).unwrap(),
        vec![
            "init.lua",
            "packs/warlock/shop.lua",
            "packs/old_forde/a.lua",
            "packs/old_forde/b.lua",
            "zz.lua"
        ]
    );
    let vm = vm();
    load_dir(&vm, &dir.0, &mut rng()).unwrap().unwrap();
    let seen: Vec<String> = vm.lua().globals().get("seen").unwrap();
    assert_eq!(
        seen,
        ["init", "warlock/shop", "old_forde/a", "old_forde/b", "zz"]
    );
}

#[test]
fn a_missing_directory_is_an_error() {
    let vm = vm();
    let missing = std::env::temp_dir().join("silvermere-script-no-such-dir");
    assert!(load_dir(&vm, &missing, &mut rng()).is_err());
}
