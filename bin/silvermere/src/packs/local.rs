//! Packs from a folder on this machine: a checkout of a pack repository, so a pack can be
//! installed without publishing it first.
//!
//! With no ref the files are taken as they are on disk, uncommitted changes included. With
//! one they come from `git archive`, which needs `git` on the PATH.

use std::path::Path;
use std::process::Command;

use super::archive::{self, ArchiveError, Unpacked};
use super::source::Local;

/// The pack's files as they are on disk. Line ends are made `\n`, as git keeps them, so a
/// Windows checkout gives the same checksum as the repository's archive.
pub fn read(src: &Local) -> anyhow::Result<Unpacked> {
    let root = Path::new(&src.root);
    if !root.is_dir() {
        anyhow::bail!("{}: no such folder", src.root);
    }
    let dir = match &src.folder {
        Some(f) => root.join(f),
        None => root.to_path_buf(),
    };
    if !dir.is_dir() {
        return Err(ArchiveError::NoFolder(src.folder.clone().unwrap_or_default()).into());
    }
    // before reading: a whole repository can be large
    if !dir.join("pack.toml").is_file() {
        anyhow::bail!(
            "{}: no pack.toml there; name a pack's folder, like {}:classes/armsman",
            dir.display(),
            src.root
        );
    }
    let mut files = archive::read_folder(&dir)?;
    files.retain(|(p, _)| !p.split('/').any(|part| part.starts_with('.')));
    for (_, bytes) in &mut files {
        *bytes = lf(bytes);
    }
    Ok(Unpacked {
        files,
        commit: None,
    })
}

/// `bytes` with each `\r\n` made `\n`.
fn lf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for (i, b) in bytes.iter().enumerate() {
        if !(*b == b'\r' && bytes.get(i + 1) == Some(&b'\n')) {
            out.push(*b);
        }
    }
    out
}

/// The repository's `.tar.gz` at `git_ref`, laid out like a git host's.
pub fn archive_at(root: &str, git_ref: &str) -> anyhow::Result<Vec<u8>> {
    let made = Command::new("git")
        // the bytes git keeps, whatever line ends this checkout has
        .args(["-c", "core.autocrlf=false", "-C", root])
        .args(["archive", "--format=tar.gz", "--prefix=pack/", git_ref])
        .output()
        .map_err(|e| {
            anyhow::anyhow!(
                "{root}@{git_ref}: a ref in a local folder needs git, which can't be run: {e}"
            )
        })?;
    if !made.status.success() {
        anyhow::bail!(
            "{root}@{git_ref}: git: {}",
            String::from_utf8_lossy(&made.stderr).trim()
        );
    }
    Ok(made.stdout)
}
