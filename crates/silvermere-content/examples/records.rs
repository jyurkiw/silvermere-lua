//! `records fmt <pack>...`: lays out the packs' JSON files the way [`File::write`] does.
//! `records schema <folder>`: writes the JSON Schema of each kind there.

use std::path::Path;
use std::{env, fs, process};

use silvermere_content::{File, Kind, schema};

fn format(root: &Path, dir: &Path) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            format(root, &path)?;
            continue;
        }
        let inside = path.strip_prefix(root).unwrap_or(&path);
        let Some(kind) = Kind::inside(&inside.to_string_lossy().replace('\\', "/")) else {
            continue;
        };
        let at = |e: String| format!("{}: {e}", path.display());
        let text = fs::read_to_string(&path).map_err(|e| at(e.to_string()))?;
        let laid_out = File::read(kind, &text).map_err(at)?.write();
        if laid_out != text {
            fs::write(&path, laid_out).map_err(|e| at(e.to_string()))?;
            println!("{}", path.display());
        }
    }
    Ok(())
}

fn schemas(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for &kind in Kind::ALL {
        let path = dir.join(format!("{}.schema.json", kind.folder()));
        fs::write(&path, schema(kind)).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let done = match args.split_first() {
        Some((c, packs)) if c == "fmt" && !packs.is_empty() => packs
            .iter()
            .try_for_each(|p| format(Path::new(p), Path::new(p))),
        Some((c, [dir])) if c == "schema" => schemas(Path::new(dir)),
        _ => Err("records fmt <pack>... | records schema <folder>".into()),
    };
    if let Err(e) = done {
        eprintln!("{e}");
        process::exit(1);
    }
}
