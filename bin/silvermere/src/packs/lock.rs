//! `scripts/packs.lock`: exactly what's installed, so a second server installing from the
//! same file gets the same bytes, and a pack edited by hand shows.
//!
//! ```toml
//! [[pack]]
//! name = "armsman"
//! version = "1.2.0"
//! source = "https://github.com/jyurkiw/silvermere-modules:armsman"
//! ref = "v1.2.0"
//! commit = "5acae41..."
//! kind = "github"
//! sha256 = "..."
//! ```

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The lock file's name, in the scripts folder.
pub const FILE: &str = "packs.lock";

/// One installed pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locked {
    pub name: String,
    pub version: String,
    /// The full source, host spelled out ([`super::source::Source`]'s `Display`).
    pub source: String,
    /// The tag, branch or commit installed; empty for an archive link.
    #[serde(rename = "ref", default)]
    pub git_ref: String,
    /// The commit, when the archive said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The host's kind (`github`, `gitea`, ...); `archive` for an archive link.
    pub kind: String,
    /// [`super::archive::checksum`] of the pack's files.
    pub sha256: String,
}

/// Every installed pack, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacksLock {
    #[serde(default, rename = "pack")]
    pub packs: Vec<Locked>,
}

impl PacksLock {
    /// Reads `<scripts>/packs.lock`; no file is no packs.
    pub fn read(scripts: &Path) -> anyhow::Result<PacksLock> {
        let path = scripts.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .map_err(|e| anyhow::anyhow!("{}: {}", path.display(), e.message())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(PacksLock::default()),
            Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
        }
    }

    /// Writes `<scripts>/packs.lock`, packs in name order.
    pub fn write(&self, scripts: &Path) -> anyhow::Result<()> {
        let mut sorted = self.clone();
        sorted.packs.sort_by(|a, b| a.name.cmp(&b.name));
        let text = format!(
            "# Packs installed by `silvermere scripts install`. Keep this file with the scripts\n\
             # and ids.lock; `silvermere scripts check` compares each pack with its sha256.\n\n{}",
            toml::to_string(&sorted)?
        );
        let path = scripts.join(FILE);
        std::fs::write(&path, text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
    }

    pub fn get(&self, name: &str) -> Option<&Locked> {
        self.packs.iter().find(|p| p.name == name)
    }

    /// Adds `pack`, or replaces the one with its name.
    pub fn put(&mut self, pack: Locked) {
        self.packs.retain(|p| p.name != pack.name);
        self.packs.push(pack);
    }

    pub fn remove(&mut self, name: &str) -> Option<Locked> {
        let i = self.packs.iter().position(|p| p.name == name)?;
        Some(self.packs.remove(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locked(name: &str) -> Locked {
        Locked {
            name: name.into(),
            version: "1.2.0".into(),
            source: "https://github.com/jyurkiw/silvermere-modules:armsman".into(),
            git_ref: "v1.2.0".into(),
            commit: Some("5acae41".into()),
            kind: "github".into(),
            sha256: "ab".repeat(32),
        }
    }

    #[test]
    fn the_lock_round_trips_in_name_order() {
        let dir = std::env::temp_dir().join(format!("sm-packs-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(PacksLock::read(&dir).unwrap(), PacksLock::default());
        let mut lock = PacksLock::default();
        lock.put(locked("war-mage"));
        lock.put(locked("armsman"));
        lock.put(Locked {
            version: "1.3.0".into(),
            ..locked("armsman")
        });
        lock.write(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(
            text.contains("[[pack]]") && text.contains("ref = \"v1.2.0\""),
            "{text}"
        );
        let back = PacksLock::read(&dir).unwrap();
        let names: Vec<&str> = back.packs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["armsman", "war-mage"]);
        assert_eq!(back.get("armsman").unwrap().version, "1.3.0");
        let mut back = back;
        assert!(back.remove("armsman").is_some() && back.get("armsman").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_lock_names_the_file() {
        let dir = std::env::temp_dir().join(format!("sm-packs-badlock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), "[[pack]]\nname = 3\n").unwrap();
        let e = PacksLock::read(&dir).unwrap_err().to_string();
        assert!(e.contains("packs.lock"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
