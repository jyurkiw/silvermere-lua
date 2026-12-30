//! `scripts install` and `scripts list`.
//!
//! Installing fetches the pack and the packs it depends on, unpacks them into
//! `scripts/packs/<name>/`, then runs the same check `scripts check` and the server's start
//! run. A pack that fails it is removed again and nothing changes; one that passes is
//! recorded in `packs.lock`, and its new record names in `ids.lock`.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use silvermere_script::pack::{Depend, PACKS_DIR};
use silvermere_script::{API_VERSION, Manifest, StockNames};

use super::archive::{self, ArchiveError};
use super::fetch::Fetcher;
use super::local;
use super::lock::{Locked, PacksLock};
use super::source::{self, Local, Repo, Source};
use crate::config::{PacksCfg, ScriptsCfg};
use crate::script_world;

/// A pack fetched and unpacked, not yet written.
pub(super) struct Fetched {
    pub manifest: Manifest,
    pub files: Vec<(String, Vec<u8>)>,
    pub locked: Locked,
    /// Where it came from, for finding its own dependencies beside it.
    pub source: Source,
}

/// Fetches packs, keeping each repository's newest ref and each downloaded archive, so packs
/// from one repository share the asking and the download.
pub(super) struct Getter<'a> {
    pub fetcher: &'a Fetcher,
    /// The ref to install for a repository whose source names none, by its address.
    pub refs: HashMap<String, String>,
    pub archives: HashMap<String, Vec<u8>>,
    pub out: &'a mut dyn Write,
}

impl Getter<'_> {
    /// Fetches the pack at `src`, which must be named `want` when given.
    pub fn fetch(&mut self, src: &Source, want: Option<&str>) -> anyhow::Result<Fetched> {
        let (unpacked, git_ref, kind) = match src {
            Source::Repo(repo) => {
                let forge = self.fetcher.forge(repo)?;
                let address = format!("{}/{}", repo.base, repo.path);
                let git_ref = match (&repo.git_ref, self.refs.get(&address)) {
                    (Some(asked), _) => asked.clone(),
                    (None, Some(known)) => known.clone(),
                    (None, None) => {
                        let newest = self.fetcher.resolve_ref(repo, forge)?;
                        self.refs.insert(address.clone(), newest.clone());
                        newest
                    }
                };
                let key = format!("{address}@{git_ref}");
                if !self.archives.contains_key(&key) {
                    if repo.is_plain_http() {
                        let _ = writeln!(
                            self.out,
                            "warning: downloading {} over plain http; anyone on the way can change it",
                            repo.base
                        );
                    }
                    let bytes = self.fetcher.archive(repo, forge, &git_ref)?;
                    self.archives.insert(key.clone(), bytes);
                }
                let unpacked = archive::unpack(&self.archives[&key], repo.folder.as_deref())?;
                (unpacked, git_ref, forge.word().to_string())
            }
            Source::Archive { url } => {
                let bytes = self.fetcher.link(url)?;
                (
                    archive::unpack(&bytes, None)?,
                    String::new(),
                    "archive".to_string(),
                )
            }
            Source::Local(l) => {
                let unpacked = match &l.git_ref {
                    None => local::read(l)?,
                    Some(r) => {
                        let key = format!("{}@{r}", l.root);
                        if !self.archives.contains_key(&key) {
                            let bytes = local::archive_at(&l.root, r)?;
                            self.archives.insert(key.clone(), bytes);
                        }
                        archive::unpack(&self.archives[&key], l.folder.as_deref())?
                    }
                };
                (
                    unpacked,
                    l.git_ref.clone().unwrap_or_default(),
                    "local".to_string(),
                )
            }
        };
        let Some((_, text)) = unpacked.files.iter().find(|(p, _)| p == "pack.toml") else {
            anyhow::bail!("{src}: no pack.toml there");
        };
        let manifest = Manifest::parse(&String::from_utf8_lossy(text))
            .map_err(|e| anyhow::anyhow!("{src}: pack.toml: {e}"))?;
        if let Some(w) = want
            && manifest.name != w
        {
            anyhow::bail!("{src}: the pack there is `{}`, not `{w}`", manifest.name);
        }
        if !manifest.requires.allows(API_VERSION) {
            anyhow::bail!(
                "{}: needs script API {}, and this silvermere has {API_VERSION}",
                manifest.name,
                manifest.requires
            );
        }
        let locked = Locked {
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            source: src.to_string(),
            git_ref,
            commit: unpacked.commit.clone(),
            kind,
            sha256: archive::checksum(&unpacked.files),
        };
        Ok(Fetched {
            manifest,
            files: unpacked.files,
            locked,
            source: src.clone(),
        })
    }

    /// Fetches dependency `dep` of the pack from `from`: beside it in the same repository
    /// first, then from the source the manifest gives. From a local checkout, the folder that
    /// source names is looked for in the checkout before anything is downloaded.
    pub fn fetch_dep(
        &mut self,
        from: &Source,
        dep: &Depend,
        cfg: &PacksCfg,
    ) -> anyhow::Result<Fetched> {
        let name = dep.name();
        if let Source::Local(l) = from {
            return self.fetch_local_dep(l, dep, cfg);
        }
        let beside = match from {
            Source::Repo(r) => Some(self.fetch(&Source::Repo(r.sibling(name)), Some(name))),
            Source::Archive { .. } | Source::Local(_) => None,
        };
        match (beside, dep.source()) {
            (Some(Ok(f)), _) => Ok(f),
            (_, Some(source)) => {
                let src = source::parse(source, cfg)?;
                if matches!(src, Source::Local(_)) {
                    // a downloaded pack has no say over this machine's folders
                    anyhow::bail!("needs pack `{name}` from {src}, a folder on this machine");
                }
                self.fetch(&src, Some(name))
            }
            (Some(Err(e)), None)
                if e.downcast_ref::<ArchiveError>()
                    .is_some_and(|a| matches!(a, ArchiveError::NoFolder(_))) =>
            {
                anyhow::bail!(
                    "needs pack `{name}`, which isn't beside it in {from} and has no source in pack.toml"
                )
            }
            (Some(Err(e)), None) => Err(e),
            (None, None) => {
                anyhow::bail!(
                    "needs pack `{name}`; an archive link's dependencies need a source in pack.toml"
                )
            }
        }
    }
}

impl Getter<'_> {
    /// [`Getter::fetch_dep`] for a pack from a local checkout. A pack that's in the checkout but
    /// can't be read is an error, never a reason to download another copy of it.
    fn fetch_local_dep(
        &mut self,
        from: &Local,
        dep: &Depend,
        cfg: &PacksCfg,
    ) -> anyhow::Result<Fetched> {
        let name = dep.name();
        let given = dep.source().map(|s| source::parse(s, cfg)).transpose()?;
        let mut places = vec![from.sibling(name)];
        if let Some(Source::Repo(Repo {
            folder: Some(f), ..
        })) = &given
        {
            places.push(from.at(f));
        }
        for place in places {
            match self.fetch(&Source::Local(place), Some(name)) {
                Err(e)
                    if matches!(
                        e.downcast_ref::<ArchiveError>(),
                        Some(ArchiveError::NoFolder(_))
                    ) => {}
                found => return found,
            }
        }
        match given {
            Some(src) => {
                let _ = writeln!(
                    self.out,
                    "pack `{name}` isn't in {}: getting it from {src}",
                    from.root
                );
                self.fetch(&src, Some(name))
            }
            None => anyhow::bail!(
                "needs pack `{name}`, which isn't beside it in {} and has no source in pack.toml",
                from.root
            ),
        }
    }
}

/// Installs the pack `source` names and what it depends on, checked against `stock`.
/// Returns what was installed, the named pack first.
pub fn install(
    scripts: &ScriptsCfg,
    source_text: &str,
    stock: StockNames,
    fetcher: &Fetcher,
    spaces: &crate::pack_tables::SpaceArgs,
    out: &mut dyn Write,
) -> anyhow::Result<Vec<Locked>> {
    let dir = &scripts.dir;
    let packs_dir = dir.join(PACKS_DIR);
    let mut lock = PacksLock::read(dir)?;
    let src = source::parse(source_text, &scripts.packs)?;
    let mut getter = Getter {
        fetcher,
        refs: HashMap::new(),
        archives: HashMap::new(),
        out,
    };
    let top = getter.fetch(&src, None)?;
    if packs_dir.join(&top.manifest.name).exists() {
        anyhow::bail!(
            "pack `{}` is already installed in {}; remove its folder to install it again",
            top.manifest.name,
            packs_dir.display()
        );
    }
    let mut plan = vec![top];
    add_dependencies(&mut getter, &mut plan, &packs_dir, &scripts.packs)?;
    let out = getter.out;
    let mut blocked = Vec::new();
    apply(
        scripts,
        stock,
        &plan,
        "installed",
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
    let installed: Vec<Locked> = plan.into_iter().map(|f| f.locked).collect();
    for l in &installed {
        lock.put(l.clone());
        let _ = writeln!(out, "installed {}", describe(l));
    }
    lock.write(dir)?;
    if !blocked.is_empty() {
        anyhow::bail!("{}", crate::pack_tables::blocked_message(&blocked));
    }
    let them = if installed.len() == 1 { "it" } else { "them" };
    let _ = writeln!(out, "restart the server to load {them}");
    if !scripts.enabled {
        let _ = writeln!(
            out,
            "scripts are off: set `enabled = true` under [scripts] in silvermere.toml, \
             or the server won't load {them}"
        );
    }
    Ok(installed)
}

/// Adds to `plan` the packs that its packs need and theirs, each fetched from beside
/// the pack that named it. A pack already installed or already planned is left alone.
pub(super) fn add_dependencies(
    getter: &mut Getter,
    plan: &mut Vec<Fetched>,
    packs_dir: &Path,
    cfg: &PacksCfg,
) -> anyhow::Result<()> {
    let mut i = 0;
    while i < plan.len() {
        let deps = plan[i].manifest.depends.clone();
        let src = plan[i].source.clone();
        for dep in &deps {
            let name = dep.name();
            if packs_dir.join(name).exists() || plan.iter().any(|f| f.manifest.name == name) {
                continue;
            }
            let f = getter
                .fetch_dep(&src, dep, cfg)
                .map_err(|e| anyhow::anyhow!("{}: {e:#}", plan[i].manifest.name))?;
            plan.push(f);
        }
        i += 1;
    }
    Ok(())
}

/// The step [pply] runs once the check has passed: every installed pack, then the ones
/// being installed or updated. An error undoes the install.
pub(super) type SpaceStep<'a> = dyn FnMut(&[Manifest], &[&Manifest]) -> anyhow::Result<()> + 'a;

/// Writes each planned pack into `scripts/packs/<name>/`, setting aside a folder already
/// there, then runs the check the server's start runs. If anything fails, the new folders go
/// and the set-aside ones come back, so nothing changes; `what` says what would have
/// happened ("installed", "updated"). `spaces` then makes the database spaces the packs ask
/// for (pack tables); if it fails, nothing changes either. On success, saves `ids.lock`.
pub(super) fn apply(
    scripts: &ScriptsCfg,
    stock: StockNames,
    plan: &[Fetched],
    what: &str,
    spaces: &mut SpaceStep<'_>,
) -> anyhow::Result<()> {
    let dir = &scripts.dir;
    let packs_dir = dir.join(PACKS_DIR);
    let mut written: Vec<PathBuf> = Vec::new();
    let mut set_aside: Vec<(PathBuf, PathBuf)> = Vec::new();
    let undo = |written: &[PathBuf], set_aside: &[(PathBuf, PathBuf)]| {
        remove_all(written);
        for (old, dest) in set_aside {
            let _ = std::fs::rename(old, dest);
        }
    };
    let result = (|| -> anyhow::Result<()> {
        for f in plan {
            let name = &f.manifest.name;
            let dest = packs_dir.join(name);
            let staging = packs_dir.join(format!(".installing-{name}"));
            let _ = std::fs::remove_dir_all(&staging);
            archive::write_folder(&f.files, &staging)?;
            if dest.exists() {
                let old = packs_dir.join(format!(".old-{name}"));
                let _ = std::fs::remove_dir_all(&old);
                std::fs::rename(&dest, &old)?;
                set_aside.push((old, dest.clone()));
            }
            std::fs::rename(&staging, &dest)?;
            written.push(dest);
        }
        Ok(())
    })();
    if let Err(e) = result {
        undo(&written, &set_aside);
        return Err(e.context("unpacking into the scripts folder"));
    }
    let checked = script_world::define(scripts, dir, stock).and_then(|ok| {
        let installed =
            silvermere_script::read_packs(dir).map_err(|p| anyhow::anyhow!("{}", p.join("\n")))?;
        let planned: Vec<&Manifest> = plan.iter().map(|f| &f.manifest).collect();
        spaces(&installed, &planned)?;
        Ok(ok)
    });
    match checked {
        Ok((_, ids)) => {
            script_world::save_lock(dir, &ids);
            for (old, _) in &set_aside {
                let _ = std::fs::remove_dir_all(old);
            }
            Ok(())
        }
        Err(e) => {
            undo(&written, &set_aside);
            anyhow::bail!(
                "the check failed, so nothing was {what}:
{e:#}"
            );
        }
    }
}

fn remove_all(folders: &[PathBuf]) {
    for f in folders {
        let _ = std::fs::remove_dir_all(f);
    }
}

/// `armsman 1.2.0 (v1.2.0, 5acae41) from https://...`
pub(super) fn describe(l: &Locked) -> String {
    let mut at = Vec::new();
    if !l.git_ref.is_empty() {
        at.push(l.git_ref.clone());
    }
    if let Some(c) = &l.commit {
        at.push(c.chars().take(7).collect());
    }
    let at = if at.is_empty() {
        String::new()
    } else {
        format!(" ({})", at.join(", "))
    };
    format!("{} {}{at} from {}", l.name, l.version, l.source)
}

/// Lists the installed packs: each from `packs.lock`, flagging a pack edited since it was
/// installed, one copied in by hand, and one whose folder is gone.
pub fn list(dir: &Path, out: &mut dyn Write) -> anyhow::Result<()> {
    let lock = PacksLock::read(dir)?;
    let packs_dir = dir.join(PACKS_DIR);
    let mut names: Vec<String> = lock.packs.iter().map(|p| p.name.clone()).collect();
    if let Ok(entries) = std::fs::read_dir(&packs_dir) {
        for e in entries.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !n.starts_with('.') && e.file_type().is_ok_and(|t| t.is_dir()) && !names.contains(&n)
            {
                names.push(n);
            }
        }
    }
    names.sort();
    if names.is_empty() {
        let _ = writeln!(out, "no packs installed in {}", packs_dir.display());
        return Ok(());
    }
    for name in names {
        let folder = packs_dir.join(&name);
        let line = match (lock.get(&name), folder.is_dir()) {
            (Some(l), true) => {
                let now = archive::checksum(&archive::read_folder(&folder)?);
                let note = if now == l.sha256 {
                    ""
                } else {
                    "  [edited since it was installed]"
                };
                format!("{}{note}", describe(l))
            }
            (Some(l), false) => format!(
                "{}  [in packs.lock, but its folder is missing]",
                describe(l)
            ),
            (None, _) => {
                let version = std::fs::read_to_string(folder.join("pack.toml"))
                    .ok()
                    .and_then(|t| Manifest::parse(&t).ok())
                    .map_or_else(|| "?".to_string(), |m| m.version);
                format!("{name} {version}  [not in packs.lock: copied in by hand]")
            }
        };
        let _ = writeln!(out, "{line}");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::packs::archive::tests::tar_gz;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A git host in a thread: answers each path (query dropped) from `routes`, 404
    /// otherwise, and keeps the paths it was asked for.
    pub(crate) struct Host {
        pub base: String,
        pub asked: Arc<Mutex<Vec<String>>>,
    }

    pub(crate) fn host(routes: Vec<(String, Vec<u8>)>) -> Host {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    continue;
                }
                // the rest of the request's head
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let path = first.split_whitespace().nth(1).unwrap_or("/");
                let path = path.split('?').next().unwrap_or(path).to_string();
                log.lock().unwrap().push(path.clone());
                let (status, body) = match routes.iter().find(|(p, _)| *p == path) {
                    Some((_, b)) => ("200 OK", b.clone()),
                    None => ("404 Not Found", b"not found".to_vec()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        Host { base, asked }
    }

    pub(crate) const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    pub(crate) fn manifest(name: &str, depends: &str) -> Vec<u8> {
        format!(
            "name = \"{name}\"\nversion = \"1.2.0\"\nrequires = \">=1\"\ndepends = [{depends}]\n"
        )
        .into_bytes()
    }

    /// A Gitea-like host with `jeff/classes`: tags v1.0.0 and v1.2.0, and the v1.2.0 archive.
    fn classes_host(armsman_lua: &str) -> Host {
        let archive = tar_gz(
            "classes",
            Some(SHA),
            &[
                ("armsman/pack.toml", &manifest("armsman", "\"weapons\"")),
                ("armsman/armsman.lua", armsman_lua.as_bytes()),
                ("weapons/pack.toml", &manifest("weapons", "")),
                (
                    "weapons/weapons.lua",
                    b"sm.define.text{ id = 'axe_lore', text = 'x' }",
                ),
            ],
        );
        host(vec![
            ("/api/v1/version".into(), b"{\"version\":\"1.21\"}".to_vec()),
            (
                "/api/v1/repos/jeff/classes/tags".into(),
                b"[{\"name\":\"v1.0.0\"},{\"name\":\"v1.2.0\"}]".to_vec(),
            ),
            ("/jeff/classes/archive/v1.2.0.tar.gz".into(), archive),
        ])
    }

    pub(crate) struct Scripts(pub PathBuf);

    impl Scripts {
        pub(crate) fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("sm-install-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Scripts(d)
        }

        pub(crate) fn cfg(&self) -> ScriptsCfg {
            ScriptsCfg {
                dir: self.0.clone(),
                ..ScriptsCfg::default()
            }
        }
    }

    impl Drop for Scripts {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn run_install(s: &Scripts, source: &str) -> (anyhow::Result<Vec<Locked>>, String) {
        let mut out = Vec::new();
        let r = install(
            &s.cfg(),
            source,
            StockNames::default(),
            &Fetcher::default(),
            &crate::pack_tables::SpaceArgs::default(),
            &mut out,
        );
        (r, String::from_utf8(out).unwrap())
    }

    // packs installed with scripts off would never load: the sysop is told how to turn them on
    #[test]
    fn install_warns_when_scripts_are_off() {
        let h = classes_host("x = 1");
        let host = h.base.trim_start_matches("http://");
        let source = format!("http://{host}/jeff/classes:armsman");

        let off = Scripts::new("off");
        let (r, out) = run_install(&off, &source);
        r.unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        assert!(
            out.contains("scripts are off: set `enabled = true` under [scripts]")
                && out.contains("won't load them"),
            "{out}"
        );

        let on = Scripts::new("on");
        let mut out = Vec::new();
        install(
            &ScriptsCfg {
                enabled: true,
                ..on.cfg()
            },
            &source,
            StockNames::default(),
            &Fetcher::default(),
            &crate::pack_tables::SpaceArgs::default(),
            &mut out,
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("restart the server to load them"), "{out}");
        assert!(!out.contains("scripts are off"), "{out}");
    }

    /// A checkout in a temporary folder: `classes/armsman` needs `commons`, which its
    /// manifest says is on a git host, and which is in the checkout under `systems/`.
    pub(crate) fn checkout(name: &str) -> Scripts {
        let c = Scripts::new(name);
        let needs = "{ name = \"commons\", source = \"http://127.0.0.1:1/j/m:systems/commons\" }";
        for (path, bytes) in [
            ("classes/armsman/pack.toml", manifest("armsman", needs)),
            ("classes/armsman/a.lua", b"x = 1\r\ny = 2\r\n".to_vec()),
            ("systems/commons/pack.toml", manifest("commons", "")),
            ("systems/commons/c.lua", b"z = 3".to_vec()),
        ] {
            let p = c.0.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        }
        c
    }

    pub(crate) fn git(dir: &Path, args: &[&str]) {
        let made = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            made.status.success(),
            "{}",
            String::from_utf8_lossy(&made.stderr)
        );
    }

    // nothing listens on the host commons names, so a download would fail the install
    #[test]
    fn a_local_folder_installs_with_its_dependencies_and_no_download() {
        let c = checkout("local-src");
        let s = Scripts::new("local");
        let (r, out) = run_install(&s, &format!("{}:classes/armsman", c.0.display()));
        let installed = r.unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        let names: Vec<&str> = installed.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["armsman", "commons"]);
        assert_eq!(installed[0].kind, "local");
        assert!(
            installed[1].source.ends_with(":systems/commons"),
            "{installed:?}"
        );
        assert_eq!(
            std::fs::read(s.0.join("packs/armsman/a.lua")).unwrap(),
            b"x = 1\ny = 2\n"
        );
    }

    #[test]
    fn a_folder_with_no_pack_says_to_name_one() {
        let c = checkout("local-root");
        let s = Scripts::new("local-none");
        let (r, _) = run_install(&s, &c.0.display().to_string());
        let e = format!("{:#}", r.unwrap_err());
        assert!(
            e.contains("no pack.toml") && e.contains("name a pack's folder"),
            "{e}"
        );
        let (r, _) = run_install(&s, &format!("{}/gone:a", c.0.display()));
        assert!(format!("{:#}", r.unwrap_err()).contains("no such folder"));
    }

    // a broken copy in the checkout stops the install instead of being replaced by another
    #[test]
    fn a_broken_local_dependency_is_not_downloaded() {
        let c = checkout("local-broken");
        std::fs::write(c.0.join("systems/commons/pack.toml"), "name = 3").unwrap();
        let s = Scripts::new("local-broken-s");
        let (r, _) = run_install(&s, &format!("{}:classes/armsman", c.0.display()));
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains("pack.toml") && !e.contains("127.0.0.1"), "{e}");
    }

    #[test]
    fn a_ref_in_a_local_checkout_is_what_was_committed() {
        let c = checkout("local-git");
        git(&c.0, &["init", "-q"]);
        git(&c.0, &["add", "."]);
        git(&c.0, &["commit", "-qm", "one"]);
        git(&c.0, &["tag", "v1"]);
        std::fs::write(c.0.join("classes/armsman/a.lua"), "x = 'later'").unwrap();
        let s = Scripts::new("local-ref");
        // the path into the checkout, without the colon
        let (r, out) = run_install(&s, &format!("{}/classes/armsman@v1", c.0.display()));
        let installed = r.unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        assert_eq!(installed.len(), 2);
        assert_eq!(installed[0].git_ref, "v1");
        assert_eq!(installed[0].commit.as_ref().map(String::len), Some(40));
        assert!(installed[0].source.ends_with(":classes/armsman"));
        let lua = std::fs::read_to_string(s.0.join("packs/armsman/a.lua")).unwrap();
        assert!(!lua.contains("later"), "{lua}");
        let (r, _) = run_install(
            &Scripts::new("local-noref"),
            &format!("{}:classes/armsman@nope", c.0.display()),
        );
        assert!(format!("{:#}", r.unwrap_err()).contains("@nope: git:"));
    }

    #[test]
    fn a_downloaded_pack_cant_name_a_local_folder() {
        let c = checkout("local-reach");
        let dep = format!(
            "{{ name = \"commons\", source = '{}:systems/commons' }}",
            c.0.display()
        );
        let h = host(vec![(
            "/evil.tar.gz".into(),
            tar_gz("evil", None, &[("pack.toml", &manifest("evil", &dep))]),
        )]);
        let s = Scripts::new("local-reach-s");
        let (r, _) = run_install(&s, &format!("{}/evil.tar.gz", h.base));
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains("a folder on this machine"), "{e}");
    }

    #[test]
    fn a_pack_and_what_it_needs_install_from_the_newest_tag() {
        let h = classes_host(
            "sm.define.text{ id = 'tactics', text = 'x' } sm.id.text('weapons:axe_lore')",
        );
        let s = Scripts::new("good");
        let host = h.base.trim_start_matches("http://");
        let (r, out) = run_install(&s, &format!("http://{host}/jeff/classes:armsman"));
        let installed = r.unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        let names: Vec<&str> = installed.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["armsman", "weapons"]);
        assert!(out.contains("plain http"), "{out}");
        assert!(
            out.contains(&format!("installed armsman 1.2.0 (v1.2.0, {})", &SHA[..7])),
            "{out}"
        );
        assert!(s.0.join("packs/armsman/armsman.lua").is_file());
        assert!(s.0.join("packs/weapons/weapons.lua").is_file());
        // one download for both packs
        let asked = h.asked.lock().unwrap().clone();
        assert_eq!(
            asked.iter().filter(|p| p.ends_with(".tar.gz")).count(),
            1,
            "{asked:?}"
        );
        // and its tags asked for once
        assert_eq!(
            asked.iter().filter(|p| p.ends_with("/tags")).count(),
            1,
            "{asked:?}"
        );

        let lock = PacksLock::read(&s.0).unwrap();
        let a = lock.get("armsman").unwrap();
        assert_eq!(a.source, format!("{}/jeff/classes:armsman", h.base));
        assert_eq!((a.git_ref.as_str(), a.kind.as_str()), ("v1.2.0", "gitea"));
        assert_eq!(a.commit.as_deref(), Some(SHA));
        let ids = std::fs::read_to_string(s.0.join("ids.lock")).unwrap();
        assert!(
            ids.contains("text armsman:tactics") && ids.contains("text weapons:axe_lore"),
            "{ids}"
        );

        // listed, and an edit by hand shows
        std::fs::write(s.0.join("packs/weapons/weapons.lua"), "-- edited").unwrap();
        let mut listed = Vec::new();
        list(&s.0, &mut listed).unwrap();
        let listed = String::from_utf8(listed).unwrap();
        assert!(listed.contains("armsman 1.2.0 (v1.2.0"), "{listed}");
        assert!(
            listed.contains("weapons 1.2.0") && listed.contains("[edited since it was installed]"),
            "{listed}"
        );

        // and a second install of the same pack is refused
        let (r, _) = run_install(&s, &format!("http://{host}/jeff/classes:armsman"));
        assert!(r.unwrap_err().to_string().contains("already installed"));
    }

    #[test]
    fn a_pack_that_fails_the_check_leaves_nothing_behind() {
        let h = classes_host("error('broken on purpose')");
        let s = Scripts::new("bad");
        std::fs::write(s.0.join("ids.lock"), "text old = 20000\n").unwrap();
        let (r, out) = run_install(&s, &format!("{}/jeff/classes:armsman@v1.2.0", h.base));
        let e = format!("{:#}", r.unwrap_err());
        assert!(
            e.contains("the check failed") && e.contains("broken on purpose"),
            "{e}\n{out}"
        );
        assert!(!s.0.join("packs/armsman").exists() && !s.0.join("packs/weapons").exists());
        assert_eq!(PacksLock::read(&s.0).unwrap(), PacksLock::default());
        assert_eq!(
            std::fs::read_to_string(s.0.join("ids.lock")).unwrap(),
            "text old = 20000\n"
        );
        // with a ref given, no tags were asked for
        assert!(!h.asked.lock().unwrap().iter().any(|p| p.ends_with("/tags")));
    }

    #[test]
    fn with_no_tags_the_default_branch_is_installed() {
        let archive = tar_gz(
            "solo",
            None,
            &[("pack.toml", &manifest("solo", "")), ("solo.lua", b"x = 1")],
        );
        let h = host(vec![
            ("/api/v1/version".into(), b"{}".to_vec()),
            ("/api/v1/repos/jeff/solo/tags".into(), b"[]".to_vec()),
            (
                "/api/v1/repos/jeff/solo".into(),
                b"{\"default_branch\":\"trunk\"}".to_vec(),
            ),
            ("/jeff/solo/archive/trunk.tar.gz".into(), archive),
        ]);
        let s = Scripts::new("branch");
        let (r, out) = run_install(&s, &format!("{}/jeff/solo", h.base));
        let l = r.unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        assert_eq!(l[0].git_ref, "trunk");
        assert_eq!(l[0].commit, None);
        assert!(s.0.join("packs/solo/solo.lua").is_file());
    }

    #[test]
    fn a_missing_dependency_or_folder_is_named() {
        let archive = tar_gz(
            "c",
            None,
            &[
                ("lonely/pack.toml", &manifest("lonely", "\"ghost\"")),
                ("lonely/a.lua", b""),
            ],
        );
        let h = host(vec![
            ("/api/v1/version".into(), b"{}".to_vec()),
            ("/jeff/c/archive/v1.tar.gz".into(), archive),
        ]);
        let s = Scripts::new("missing");
        let (r, _) = run_install(&s, &format!("{}/jeff/c:lonely@v1", h.base));
        let e = format!("{:#}", r.unwrap_err());
        assert!(e.contains("needs pack `ghost`"), "{e}");
        let (r, _) = run_install(&s, &format!("{}/jeff/c:nothere@v1", h.base));
        assert!(format!("{:#}", r.unwrap_err()).contains("no folder `nothere`"));
        assert!(!s.0.join("packs").join("lonely").exists());
    }

    #[test]
    fn an_unknown_host_that_isnt_a_forge_says_how_to_name_it() {
        let h = host(vec![]);
        let s = Scripts::new("unknown");
        let (r, _) = run_install(&s, &format!("{}/jeff/c", h.base));
        assert!(format!("{:#}", r.unwrap_err()).contains("can't tell what kind of host"));
    }

    #[test]
    fn list_flags_hand_copied_and_missing_packs() {
        let s = Scripts::new("list");
        let mut out = Vec::new();
        list(&s.0, &mut out).unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .starts_with("no packs installed")
        );
        std::fs::create_dir_all(s.0.join("packs/copied")).unwrap();
        std::fs::write(s.0.join("packs/copied/pack.toml"), manifest("copied", "")).unwrap();
        let mut lock = PacksLock::default();
        lock.put(Locked {
            name: "gone".into(),
            version: "2.0.0".into(),
            source: "https://github.com/j/c:gone".into(),
            git_ref: "v2.0.0".into(),
            commit: None,
            kind: "github".into(),
            sha256: String::new(),
        });
        lock.write(&s.0).unwrap();
        let mut out = Vec::new();
        list(&s.0, &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("copied 1.2.0  [not in packs.lock: copied in by hand]"),
            "{out}"
        );
        assert!(out.contains("gone 2.0.0 (v2.0.0) from https://github.com/j/c:gone  [in packs.lock, but its folder is missing]"), "{out}");
    }
}
