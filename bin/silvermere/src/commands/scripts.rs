//! `scripts`: the Lua scripts in `[scripts] dir`.
//!
//! `scripts check` loads every script the way `serve` does, without a database or a
//! server, and lists each file's problem. `serve` runs the same load at start
//! ([`load_for_serve`]) and refuses to start when a script fails.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Subcommand;
use silvermere_rules::rng::SeededRng;
use silvermere_script::{Limits, Loaded, Vm, load_dir};

use crate::config::{Config, ScriptsCfg};

/// `scripts` subcommands.
#[derive(Debug, Subcommand)]
pub enum ScriptsCmd {
    /// Load every script and report problems, without starting the server.
    Check {
        /// The scripts folder (default: scripts.dir).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// Runs a `scripts` subcommand.
pub fn run(cfg: &Config, action: &ScriptsCmd) -> anyhow::Result<ExitCode> {
    match action {
        ScriptsCmd::Check { dir } => {
            let dir = dir.clone().unwrap_or_else(|| cfg.scripts.dir.clone());
            Ok(check(&cfg.scripts, &dir, &mut std::io::stdout()))
        }
    }
}

/// Loads `dir` and writes one line per problem, or a summary; the exit code is 1 when
/// anything failed.
pub fn check(scripts: &ScriptsCfg, dir: &Path, out: &mut impl std::io::Write) -> ExitCode {
    match load(scripts, dir) {
        Ok(loaded) => {
            let _ = writeln!(
                out,
                "{} script{} in {} loaded",
                loaded.files.len(),
                if loaded.files.len() == 1 { "" } else { "s" },
                dir.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(out, "{e:#}");
            ExitCode::from(1)
        }
    }
}

/// The start's load: nothing when scripts are off, else every script or an error naming
/// each file that failed.
pub fn load_for_serve(scripts: &ScriptsCfg) -> anyhow::Result<Option<Loaded>> {
    if !scripts.enabled {
        return Ok(None);
    }
    let loaded = load(scripts, &scripts.dir)?;
    tracing::info!(
        scripts = loaded.files.len(),
        dir = %scripts.dir.display(),
        "scripts loaded"
    );
    Ok(Some(loaded))
}

fn load(scripts: &ScriptsCfg, dir: &Path) -> anyhow::Result<Loaded> {
    let vm = Vm::new(Limits {
        memory: scripts.memory_mb as usize * 1024 * 1024,
    })?;
    // loading draws from a fixed seed so a script's top level runs the same every start
    let mut rng = SeededRng::new(0);
    match load_dir(&vm, dir, &mut rng)? {
        Ok(loaded) => Ok(loaded),
        Err(errors) => Err(anyhow::anyhow!("scripts failed to load:\n{errors}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("silvermere-scripts-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn run_check(dir: &Path) -> (ExitCode, String) {
        let mut out = Vec::new();
        let code = check(&ScriptsCfg::default(), dir, &mut out);
        (code, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_good_folder_reports_how_many_loaded() {
        let d = TempDir::new("good");
        std::fs::write(d.0.join("a.lua"), "x = 1").unwrap();
        std::fs::write(d.0.join("b.lua"), "y = 2").unwrap();
        let (code, out) = run_check(&d.0);
        assert_eq!(code, ExitCode::SUCCESS);
        assert!(out.starts_with("2 scripts in "), "{out}");
    }

    #[test]
    fn a_failing_script_is_named_and_exits_1() {
        let d = TempDir::new("bad");
        std::fs::write(d.0.join("ok.lua"), "x = 1").unwrap();
        std::fs::write(d.0.join("broken.lua"), "error('nope')").unwrap();
        let (code, out) = run_check(&d.0);
        assert_eq!(code, ExitCode::from(1));
        assert!(out.contains("broken.lua") && out.contains("nope"), "{out}");
        assert!(!out.contains("ok.lua:"), "{out}");
    }

    #[test]
    fn a_missing_folder_exits_1() {
        let missing = std::env::temp_dir().join("silvermere-scripts-missing-folder");
        let (code, _) = run_check(&missing);
        assert_eq!(code, ExitCode::from(1));
    }

    #[test]
    fn serve_loads_nothing_when_scripts_are_off() {
        let cfg = ScriptsCfg {
            dir: std::env::temp_dir().join("silvermere-scripts-off-and-missing"),
            ..ScriptsCfg::default()
        };
        assert!(load_for_serve(&cfg).unwrap().is_none());
    }

    #[test]
    fn serve_refuses_a_failing_script() {
        let d = TempDir::new("serve");
        std::fs::write(d.0.join("broken.lua"), "this is not lua").unwrap();
        let cfg = ScriptsCfg {
            enabled: true,
            dir: d.0.clone(),
            ..ScriptsCfg::default()
        };
        let e = load_for_serve(&cfg).unwrap_err().to_string();
        assert!(e.contains("broken.lua"), "{e}");
    }
}
