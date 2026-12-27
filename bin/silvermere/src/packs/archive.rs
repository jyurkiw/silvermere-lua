//! Unpacking a pack from a repository's `.tar.gz`, safely.
//!
//! Only `.lua` files, `pack.toml`, the pack's migrations (`.sql` files under `migrations/`)
//! and text files (README, LICENSE, `.md`, `.txt`) are kept; anything else in the folder is
//! left out. A path that would climb out of the pack's
//! folder stops the unpacking. The archive's top folder (`repo-v1.2.0/`) is dropped, and
//! with a `:folder` only that folder is kept.
//!
//! Archives made by `git archive` (GitHub, Gitea, GitLab) carry the commit they were made
//! from in a pax global header; [`Unpacked::commit`] is that commit when there is one.

use std::io::Read;
use std::path::{Component, Path};

use sha2::{Digest, Sha256};

/// The most an archive may hold once unpacked, so a hostile one can't fill the disk.
pub const MAX_UNPACKED: u64 = 64 * 1024 * 1024;

/// A pack's files, unpacked into memory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unpacked {
    /// Each file's path in the pack, with `/` separators, and its bytes; sorted by path.
    pub files: Vec<(String, Vec<u8>)>,
    /// The commit the archive was made from, if it says.
    pub commit: Option<String>,
}

/// Why an archive couldn't be unpacked.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("the archive can't be read: {0}")]
    Read(#[from] std::io::Error),
    #[error("the archive has a path that climbs out of the pack: {0}")]
    Unsafe(String),
    #[error("the archive is larger than {} MiB unpacked", MAX_UNPACKED >> 20)]
    TooLarge,
    #[error("the archive has no folder `{0}`")]
    NoFolder(String),
}

/// Whether a file of a pack is kept: scripts, the manifest, migrations and text.
pub fn kept(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let upper = name.to_ascii_uppercase();
    name.ends_with(".lua")
        // records in JSON (items/, monsters/)
        || silvermere_script::content::Kind::inside(path).is_some()
        // the pack's tables (docs/pack-tables.md): migrations/<database>/NNNN_name.sql
        || (path.starts_with("migrations/") && name.ends_with(".sql"))
        || name == "pack.toml"
        || name.ends_with(".md")
        || name.ends_with(".txt")
        || upper.starts_with("README")
        || upper.starts_with("LICENSE")
        || upper.starts_with("COPYING")
}

/// Unpacks `folder` (or the whole repository) from a `.tar.gz`.
pub fn unpack(tar_gz: &[u8], folder: Option<&str>) -> Result<Unpacked, ArchiveError> {
    let gz = flate2::read::GzDecoder::new(tar_gz);
    let mut archive = tar::Archive::new(gz.take(MAX_UNPACKED + 1));
    let mut out = Unpacked::default();
    let mut total: u64 = 0;
    let prefix = folder.map(|f| format!("{}/", f.trim_matches('/')));
    let mut saw_folder = folder.is_none();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind == tar::EntryType::XGlobalHeader {
            if let Some(exts) = entry.pax_extensions()? {
                for ext in exts.flatten() {
                    if ext.key() == Ok("comment")
                        && let Ok(v) = ext.value()
                        && v.len() == 40
                        && v.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        out.commit = Some(v.to_string());
                    }
                }
            }
            continue;
        }
        let raw = entry.path()?.into_owned();
        let parts = safe_parts(&raw)?;
        // drop the archive's top folder
        let Some((_, inner)) = parts.split_first() else {
            continue;
        };
        let inner = inner.join("/");
        let rel = match &prefix {
            Some(p) => match inner.strip_prefix(p.as_str()) {
                Some(r) => {
                    saw_folder = true;
                    r.to_string()
                }
                None => {
                    if format!("{inner}/") == *p {
                        saw_folder = true;
                    }
                    continue;
                }
            },
            None => inner,
        };
        if rel.is_empty() || kind != tar::EntryType::Regular || !kept(&rel) {
            continue;
        }
        total += entry.header().size()?;
        if total > MAX_UNPACKED {
            return Err(ArchiveError::TooLarge);
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        out.files.push((rel, bytes));
    }
    if !saw_folder {
        return Err(ArchiveError::NoFolder(
            folder.unwrap_or_default().to_string(),
        ));
    }
    out.files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// A path's parts, refusing any that climb out (`..`), start at a root or carry a drive.
fn safe_parts(path: &Path) -> Result<Vec<String>, ArchiveError> {
    let mut parts = Vec::new();
    for c in path.components() {
        match c {
            Component::Normal(p) => {
                let p = p.to_string_lossy();
                if p.contains('\\') || p.contains(':') {
                    return Err(ArchiveError::Unsafe(path.display().to_string()));
                }
                parts.push(p.into_owned());
            }
            Component::CurDir => {}
            _ => return Err(ArchiveError::Unsafe(path.display().to_string())),
        }
    }
    Ok(parts)
}

/// The checksum of a pack's files, as `packs.lock` keeps it: over each kept file's path and
/// bytes, in path order.
pub fn checksum(files: &[(String, Vec<u8>)]) -> String {
    let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().filter(|(p, _)| kept(p)).collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut h = Sha256::new();
    for (path, bytes) in sorted {
        h.update(path.as_bytes());
        h.update([0]);
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads a pack folder back the way it was unpacked, for [`checksum`].
pub fn read_folder(dir: &Path) -> std::io::Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            walk(root, &path, out)?;
            continue;
        }
        let rel: Vec<String> = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let rel = rel.join("/");
        if kept(&rel) {
            out.push((rel, std::fs::read(&path)?));
        }
    }
    Ok(())
}

/// Writes unpacked files under `dest`, which must not exist yet.
pub fn write_folder(files: &[(String, Vec<u8>)], dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for (rel, bytes) in files {
        let path = dest.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A `.tar.gz` like a git host's: a pax global header with `commit`, then `entries`
    /// (path, bytes) under `top/`.
    pub(crate) fn tar_gz(top: &str, commit: Option<&str>, entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        if let Some(c) = commit {
            let rec = format!("comment={c}\n");
            let line = format!("{} {rec}", rec.len() + 3);
            let mut h = tar::Header::new_ustar();
            h.set_entry_type(tar::EntryType::XGlobalHeader);
            h.set_path("pax_global_header").unwrap();
            h.set_size(line.len() as u64);
            h.set_cksum();
            b.append(&h, line.as_bytes()).unwrap();
        }
        for (path, bytes) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_size(bytes.len() as u64);
            h.set_mode(0o644);
            h.set_entry_type(tar::EntryType::Regular);
            h.set_cksum();
            b.append_data(&mut h, format!("{top}/{path}"), *bytes)
                .unwrap();
        }
        let tar = b.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        gz.finish().unwrap()
    }

    const SHA: &str = "5acae4123456789abcdef0123456789abcdef012";

    #[test]
    fn a_folder_is_unpacked_with_its_commit() {
        let a = tar_gz(
            "modules-v1",
            Some(SHA),
            &[
                ("armsman/pack.toml", b"name = 'armsman'"),
                ("armsman/armsman.lua", b"x = 1"),
                ("armsman/lib/t.lua", b"y = 2"),
                ("armsman/design/Armsman.md", b"# notes"),
                ("armsman/tests/engine.rs", b"fn main() {}"),
                ("armsman/art.png", b"\x89PNG"),
                ("war-mage/war_mage.lua", b"z = 3"),
            ],
        );
        let u = unpack(&a, Some("armsman")).unwrap();
        let names: Vec<&str> = u.files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            names,
            ["armsman.lua", "design/Armsman.md", "lib/t.lua", "pack.toml"]
        );
        assert_eq!(u.commit.as_deref(), Some(SHA));
    }

    #[test]
    fn the_whole_repo_is_the_pack_with_no_folder() {
        let a = tar_gz(
            "c-main",
            None,
            &[("pack.toml", b""), ("a.lua", b""), ("README", b"")],
        );
        let u = unpack(&a, None).unwrap();
        assert_eq!(u.files.len(), 3);
        assert_eq!(u.commit, None);
    }

    #[test]
    fn a_missing_folder_is_named() {
        let a = tar_gz("c-main", None, &[("armsman/a.lua", b"")]);
        assert!(matches!(unpack(&a, Some("nope")), Err(ArchiveError::NoFolder(f)) if f == "nope"));
    }

    #[test]
    fn a_path_that_climbs_out_stops_the_unpacking() {
        // tar::Builder refuses to write `..`, so build the header by hand
        let mut h = tar::Header::new_gnu();
        h.as_gnu_mut().unwrap().name[..17].copy_from_slice(b"top/../../evil.lu");
        h.set_size(1);
        h.set_entry_type(tar::EntryType::Regular);
        h.set_cksum();
        let mut b = tar::Builder::new(Vec::new());
        b.append(&h, &b"x"[..]).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &b.into_inner().unwrap()).unwrap();
        let a = gz.finish().unwrap();
        assert!(matches!(unpack(&a, None), Err(ArchiveError::Unsafe(_))));
    }

    #[test]
    fn the_checksum_covers_paths_and_bytes_and_survives_a_round_trip() {
        let files = vec![
            ("a.lua".to_string(), b"x = 1".to_vec()),
            ("pack.toml".to_string(), b"name = 'p'".to_vec()),
        ];
        let sum = checksum(&files);
        assert_eq!(sum.len(), 64);
        let mut edited = files.clone();
        edited[0].1 = b"x = 2".to_vec();
        assert_ne!(checksum(&edited), sum);
        let mut renamed = files.clone();
        renamed[0].0 = "b.lua".into();
        assert_ne!(checksum(&renamed), sum);

        let dir = std::env::temp_dir().join(format!("sm-pack-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_folder(&files, &dir).unwrap();
        std::fs::write(dir.join("notes.bin"), b"ignored").unwrap();
        assert_eq!(checksum(&read_folder(&dir).unwrap()), sum);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_scripts_the_manifest_and_text_are_kept() {
        for p in [
            "a.lua",
            "x/b.lua",
            "pack.toml",
            "README",
            "readme.md",
            "LICENSE-MIT",
            "notes.txt",
            "migrations/postgres/0001_tables.sql",
            "migrations/sqlite/0001_tables.sql",
        ] {
            assert!(kept(p), "{p}");
        }
        // SQL is kept only as the pack's migrations
        for p in [
            "a.rs",
            "Cargo.toml",
            "art.png",
            "run.sh",
            "a.lua.bak",
            "dump.sql",
            "tests/seed.sql",
            "migrations/postgres/notes.bak",
        ] {
            assert!(!kept(p), "{p}");
        }
    }
}
