//! Every `docs/<file>.md#<anchor>` written anywhere in the repository (code, error messages,
//! READMEs, tools) names a heading that exists: errors that point at the docs keep pointing
//! somewhere. Design documents (`design/`) are left out; they're history.

use std::fs;
use std::path::{Path, PathBuf};

use silvermere_web::site::Site;

/// Folders the scan skips.
const SKIP: &[&str] = &["target", ".git", "design", "node_modules", "captures"];

/// Files the scan reads.
const EXTENSIONS: &[&str] = &["rs", "md", "py", "toml", "lua", "sh", "js", "html"];

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !SKIP.contains(&name.as_str()) {
                files(&path, out);
            }
        } else if path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| EXTENSIONS.contains(&x))
        {
            out.push(path);
        }
    }
}

/// Each `docs/<file>.md#<anchor>` in `text`: the file under `docs/` and the anchor.
fn links(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let path_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/');
    let anchor_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    let mut rest = text;
    while let Some(at) = rest.find("docs/") {
        let after = &rest[at + 5..];
        let path_len = after.find(|c: char| !path_char(c)).unwrap_or(after.len());
        let tail = &after[path_len..];
        if path_len > 0
            && let Some(frag) = tail.strip_prefix(".md#")
        {
            let anchor_len = frag.find(|c: char| !anchor_char(c)).unwrap_or(frag.len());
            if anchor_len > 0 {
                found.push((after[..path_len].to_owned(), frag[..anchor_len].to_owned()));
            }
        }
        rest = after;
    }
    found
}

#[test]
fn the_scanner_reads_links_and_skips_the_rest() {
    assert_eq!(
        links("See docs/pack-tables.md#references-into-silvermere."),
        vec![(
            "pack-tables".to_owned(),
            "references-into-silvermere".to_owned()
        )]
    );
    assert_eq!(
        links("(docs/engine/shops.md#training), docs/install.md, docs/#x"),
        vec![("engine/shops".to_owned(), "training".to_owned())]
    );
}

#[test]
fn every_docs_anchor_in_the_repository_names_a_heading() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let site = Site::build("");
    let mut all = Vec::new();
    files(&root, &mut all);
    let mut broken = Vec::new();
    let mut checked = 0;
    for file in &all {
        // this file's own examples
        if file.ends_with("tests/anchors.rs") {
            continue;
        }
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        for (page, anchor) in links(&text) {
            checked += 1;
            let ok = site
                .page(&page)
                .is_some_and(|p| p.html.contains(&format!(" id=\"{anchor}\"")));
            if !ok {
                let shown = file.strip_prefix(&root).unwrap_or(file).display();
                broken.push(format!("{shown}: docs/{page}.md#{anchor}"));
            }
        }
    }
    assert!(checked > 0, "the scan found no links at all");
    assert!(
        broken.is_empty(),
        "links to a docs heading that doesn't exist:\n{}",
        broken.join("\n")
    );
}
