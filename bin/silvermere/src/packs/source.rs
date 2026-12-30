//! Naming where a pack comes from: `[host/]owner/repo[:folder][@ref]`, an archive link, or a
//! folder on this machine.
//!
//! - **The host:** the first part is a host when it has a dot or a port, is an IP address
//!   or `localhost`, or is a name under `[scripts.packs.hosts]`. Otherwise the source is
//!   `owner/repo` on the default host. A source written with `http://` or `https://` uses
//!   that scheme; a host without one uses `https://`, never a quiet fall-back to `http://`.
//! - **`:folder`:** the folder in the repo holding `pack.toml`. The first colon after the
//!   host part starts it; one in the host part is a port.
//! - **`@ref`:** a tag, branch or commit. With none, the newest release tag, else the
//!   default branch.
//! - **Archive links:** an `http(s)://` source ending `.tar.gz` or `.tgz`, downloaded as is.
//! - **Local folders:** a source starting `/`, `./`, `../`, `~/` or a drive (`E:/`) is a
//!   checkout on this machine, with the same `:folder` and `@ref`. With no ref it's the files
//!   as they are on disk.

use std::fmt;
use std::path::{Path, PathBuf};

use super::forge::Forge;
use crate::config::PacksCfg;

/// Where a pack comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A repository on a git host.
    Repo(Repo),
    /// An archive link: no tags, no ref.
    Archive { url: String },
    /// A folder on this machine.
    Local(Local),
}

/// A folder on this machine, usually a checkout of a pack repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    /// The repository's folder: absolute, with `/` separators on Windows too.
    pub root: String,
    /// The folder in it holding `pack.toml`; `None` for the root.
    pub folder: Option<String>,
    /// The tag, branch or commit asked for; `None` for the files as they are on disk.
    pub git_ref: Option<String>,
}

impl Local {
    /// The same checkout and ref, another folder in it.
    pub fn at(&self, folder: &str) -> Local {
        Local {
            folder: Some(folder.to_string()),
            ..self.clone()
        }
    }

    /// The folder beside this one named `name`.
    pub fn sibling(&self, name: &str) -> Local {
        self.at(&beside(self.folder.as_deref(), name))
    }
}

/// The folder `name` beside `folder` in a repository.
fn beside(folder: Option<&str>, name: &str) -> String {
    match folder.and_then(|f| f.rsplit_once('/')) {
        Some((parent, _)) => format!("{parent}/{name}"),
        None => name.to_string(),
    }
}

/// A repository on a git host, and the pack's folder and ref in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// `scheme://host[:port]`, with no trailing `/`.
    pub base: String,
    /// The host's kind when it's known (a known host, or the config says); otherwise it's
    /// asked from the server.
    pub forge: Option<Forge>,
    /// The environment variable holding a token for this host, if any.
    pub token_env: Option<String>,
    /// The repository's path on the host: `owner/repo`, or `group/subgroup/repo` on GitLab.
    pub path: String,
    /// The folder in the repository holding `pack.toml`; `None` for its root.
    pub folder: Option<String>,
    /// The tag, branch or commit asked for; `None` for the newest release.
    pub git_ref: Option<String>,
}

impl Repo {
    /// The repository's last path part, its name.
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// The same repository and ref, another folder in it: where a dependency is looked for
    /// first.
    pub fn sibling(&self, folder: &str) -> Repo {
        Repo {
            folder: Some(beside(self.folder.as_deref(), folder)),
            ..self.clone()
        }
    }

    /// Whether downloads go over plain `http://`.
    pub fn is_plain_http(&self) -> bool {
        self.base.starts_with("http://")
    }
}

impl fmt::Display for Source {
    /// The full form kept in `packs.lock`: the host spelled out, so changing `default_host`
    /// later doesn't move an installed pack. The ref is kept apart.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Archive { url } => f.write_str(url),
            Source::Local(l) => {
                f.write_str(&l.root)?;
                match &l.folder {
                    Some(folder) => write!(f, ":{folder}"),
                    None => Ok(()),
                }
            }
            Source::Repo(r) => {
                write!(f, "{}/{}", r.base, r.path)?;
                if let Some(folder) = &r.folder {
                    write!(f, ":{folder}")?;
                }
                Ok(())
            }
        }
    }
}

/// Why a source couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("source `{text}`: {problem}")]
pub struct SourceError {
    pub text: String,
    pub problem: String,
}

/// Reads `text` as a source, with the hosts `cfg` names.
pub fn parse(text: &str, cfg: &PacksCfg) -> Result<Source, SourceError> {
    let bad = |problem: &str| SourceError {
        text: text.to_string(),
        problem: problem.to_string(),
    };
    let text_t = text.trim();
    if is_local(text_t) {
        return parse_local(text_t).map(Source::Local).map_err(|p| bad(&p));
    }
    if text_t.is_empty() || text_t.chars().any(char::is_whitespace) {
        return Err(bad("write it like owner/repo[:folder][@ref]"));
    }
    let (scheme, rest) = match text_t.split_once("://") {
        Some((s @ ("http" | "https"), rest)) => (Some(s), rest),
        Some(_) => return Err(bad("only http:// and https:// links work")),
        None => (None, text_t),
    };
    if scheme.is_some() && (rest.ends_with(".tar.gz") || rest.ends_with(".tgz")) {
        if rest.contains('@') {
            return Err(bad("an archive link has no @ref"));
        }
        return Ok(Source::Archive {
            url: text_t.to_string(),
        });
    }
    let (first, after) = rest.split_once('/').unwrap_or((rest, ""));
    let configured = cfg.hosts.get(first);
    // the host, its kind and token, and what's left after it
    let (base, forge, token_env, rest) = if let Some(s) = scheme {
        let base = format!("{s}://{first}");
        let forge = Forge::known(first).or_else(|| configured_forge(cfg, &base));
        (base, forge, None, after)
    } else if is_host(first) {
        let base = format!("https://{first}");
        (
            base.clone(),
            Forge::known(first).or_else(|| configured_forge(cfg, &base)),
            None,
            after,
        )
    } else if let Some(h) = configured {
        let base = h.url.trim_end_matches('/').to_string();
        let forge = match &h.kind {
            Some(k) => Some(Forge::from_word(k).ok_or_else(|| {
                bad(&format!("host `{first}` has kind = \"{k}\"; it's one of github, gitea, gitlab or bitbucket"))
            })?),
            None => host_of(&base).and_then(Forge::known),
        };
        (base, forge, h.token_env.clone(), after)
    } else {
        let base = cfg.default_host.trim_end_matches('/').to_string();
        let forge = host_of(&base)
            .and_then(Forge::known)
            .or_else(|| configured_forge(cfg, &base));
        (base, forge, None, rest)
    };
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err(bad("the host must be an http:// or https:// address"));
    }
    // owner/repo[:folder][@ref]
    let (rest, git_ref) = match rest.split_once('@') {
        Some((r, g)) if !g.is_empty() && !g.contains('@') => (r, Some(g.to_string())),
        Some(_) => return Err(bad("write the ref after one @, like @v1.2.0")),
        None => (rest, None),
    };
    let (path, folder) = match rest.split_once(':') {
        Some((p, f)) => (p, Some(f.trim_matches('/'))),
        None => (rest, None),
    };
    let path = path.trim_end_matches('/');
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 2 || parts.iter().any(|p| !safe_part(p)) {
        return Err(bad("name the repository as owner/repo"));
    }
    let folder = match folder {
        Some("") | None => None,
        Some(f) if f.split('/').all(safe_part) => Some(f.to_string()),
        Some(_) => return Err(bad("the folder is a path inside the repository")),
    };
    if git_ref.as_deref().is_some_and(|g| !ref_chars(g)) {
        return Err(bad("a ref is a tag, branch or commit name"));
    }
    Ok(Source::Repo(Repo {
        base,
        forge,
        token_env,
        path: path.to_string(),
        folder,
        git_ref,
    }))
}

/// Whether a ref has only characters a tag, branch or commit name needs.
fn ref_chars(r: &str) -> bool {
    r.chars()
        .all(|c| c.is_ascii_alphanumeric() || "._-/+".contains(c))
}

/// How long the drive at the start of a path is: 2 for `E:/x` or `E:\x`, else 0. A port never
/// follows a one-letter host this way.
fn drive_len(text: &str) -> usize {
    match text.as_bytes() {
        [d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic() => 2,
        _ => 0,
    }
}

/// Whether a source is a path on this machine.
fn is_local(text: &str) -> bool {
    let first = text.split(['/', '\\', ':', '@']).next().unwrap_or("");
    drive_len(text) > 0
        || matches!(first, "." | ".." | "~")
        || text.starts_with('/')
        || text.starts_with('\\')
}

/// Reads `path[:folder][@ref]`. A path inside a repository is split into the repository and
/// the folder, so `E:/modules/classes/armsman` finds its dependencies as
/// `E:/modules:classes/armsman` does.
fn parse_local(text: &str) -> Result<Local, String> {
    let (drive, rest) = text.split_at(drive_len(text));
    let (rest, git_ref) = match rest.split_once('@') {
        // an @ in the path's own name
        Some(_) if Path::new(text).is_dir() => (rest, None),
        Some((r, g)) if !g.is_empty() && !g.starts_with('-') && ref_chars(g) => {
            (r, Some(g.to_string()))
        }
        Some(_) => return Err("write a tag, branch or commit after one @, at the end".into()),
        None => (rest, None),
    };
    let (path, folder) = match rest.split_once(':') {
        Some((p, f)) => (p, Some(f.replace('\\', "/"))),
        None => (rest, None),
    };
    let folder = match folder.as_deref().map(|f| f.trim_matches('/')) {
        Some("") | None => None,
        Some(f) if f.split('/').all(safe_part) => Some(f.to_string()),
        Some(_) => return Err("the folder is a path inside the repository".into()),
    };
    let path = match path.strip_prefix('~') {
        Some(under) if drive.is_empty() => std::env::home_dir()
            .ok_or("this machine's home folder isn't known")?
            .join(under.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(format!("{drive}{path}")),
    };
    let path = std::path::absolute(&path).map_err(|e| e.to_string())?;
    let (root, folder) = match folder {
        Some(f) => (path, Some(f)),
        None => split_repository(path),
    };
    Ok(Local {
        root: slashes(&root),
        folder,
        git_ref,
    })
}

/// A path inside a git checkout as the checkout and the folder in it; any other path whole.
fn split_repository(path: PathBuf) -> (PathBuf, Option<String>) {
    // `.git` is a file in a worktree
    let Some(root) = path.ancestors().find(|a| a.join(".git").exists()) else {
        return (path, None);
    };
    let inside = path.strip_prefix(root).map(slashes).unwrap_or_default();
    (root.to_path_buf(), (!inside.is_empty()).then_some(inside))
}

/// A path as `packs.lock` keeps it: `/` separators, none at the end.
fn slashes(path: &Path) -> String {
    let mut s = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        s = s.replace('\\', "/");
    }
    let end = s.trim_end_matches('/').len().max(1);
    s.truncate(end);
    s
}

/// A path part that can't climb out or be empty.
fn safe_part(p: &str) -> bool {
    !p.is_empty() && p != "." && p != ".." && !p.contains('\\')
}

/// Whether the source's first part names a host by itself: a dot, a port, an IP address or
/// `localhost`.
fn is_host(first: &str) -> bool {
    first.contains('.')
        || first.contains(':')
        || first == "localhost"
        || first.parse::<std::net::IpAddr>().is_ok()
}

/// The host part of a base URL.
fn host_of(base: &str) -> Option<&str> {
    base.split_once("://")
        .map(|(_, h)| h.split('/').next().unwrap_or(h))
}

/// The kind a configured host with this base URL states.
fn configured_forge(cfg: &PacksCfg, base: &str) -> Option<Forge> {
    cfg.hosts
        .values()
        .find(|h| h.url.trim_end_matches('/') == base)
        .and_then(|h| h.kind.as_deref())
        .and_then(Forge::from_word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HostCfg;

    fn cfg() -> PacksCfg {
        let mut c = PacksCfg::default();
        c.hosts.insert(
            "pi".into(),
            HostCfg {
                url: "http://192.168.1.50:3000/".into(),
                kind: Some("gitea".into()),
                token_env: Some("PI_TOKEN".into()),
            },
        );
        c
    }

    fn repo(text: &str) -> Repo {
        match parse(text, &cfg()).unwrap() {
            Source::Repo(r) => r,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn owner_repo_is_on_the_default_host() {
        let r = repo("jyurkiw/silvermere-modules:armsman@v1.2.0");
        assert_eq!(r.base, "https://github.com");
        assert_eq!(r.forge, Some(Forge::GitHub));
        assert_eq!(r.path, "jyurkiw/silvermere-modules");
        assert_eq!(r.folder.as_deref(), Some("armsman"));
        assert_eq!(r.git_ref.as_deref(), Some("v1.2.0"));
        assert_eq!(r.name(), "silvermere-modules");
        let r = repo("jyurkiw/classes");
        assert_eq!((r.folder, r.git_ref), (None, None));
    }

    #[test]
    fn a_dot_a_port_an_ip_or_localhost_is_a_host() {
        let r = repo("gitlab.com/group/sub/classes:armsman");
        assert_eq!(r.base, "https://gitlab.com");
        assert_eq!(r.forge, Some(Forge::GitLab));
        assert_eq!(r.path, "group/sub/classes");
        assert_eq!(
            repo("bitbucket.org/j/classes").forge,
            Some(Forge::Bitbucket)
        );
        let r = repo("pi.lan:3000/jeff/classes:war-mage@v2");
        assert_eq!(r.base, "https://pi.lan:3000");
        assert_eq!(r.forge, None);
        assert_eq!(r.folder.as_deref(), Some("war-mage"));
        assert_eq!(
            repo("192.168.1.50:3000/jeff/classes").base,
            "https://192.168.1.50:3000"
        );
        assert_eq!(repo("localhost/jeff/classes").base, "https://localhost");
    }

    #[test]
    fn a_configured_host_gives_its_url_kind_and_token() {
        let r = repo("pi/jeff/classes:packs/war-mage");
        assert_eq!(r.base, "http://192.168.1.50:3000");
        assert_eq!(r.forge, Some(Forge::Gitea));
        assert_eq!(r.token_env.as_deref(), Some("PI_TOKEN"));
        assert_eq!(r.folder.as_deref(), Some("packs/war-mage"));
        assert!(r.is_plain_http());
        // the same host written out keeps its configured kind
        assert_eq!(
            repo("http://192.168.1.50:3000/jeff/classes").forge,
            Some(Forge::Gitea)
        );
    }

    #[test]
    fn a_scheme_is_kept_and_a_bare_host_is_https() {
        let r = repo("http://gitea/jeff/classes");
        assert_eq!(r.base, "http://gitea");
        assert!(r.is_plain_http());
        assert!(!repo("gitea.lan/jeff/classes").is_plain_http());
    }

    #[test]
    fn the_default_host_can_be_changed() {
        let mut c = cfg();
        c.default_host = "https://codeberg.org/".into();
        let Source::Repo(r) = parse("jeff/classes", &c).unwrap() else {
            panic!()
        };
        assert_eq!(r.base, "https://codeberg.org");
        assert_eq!(r.forge, None);
    }

    #[test]
    fn archive_links_are_taken_as_they_are() {
        let s = parse("https://example.com/packs/armsman-1.2.tar.gz", &cfg()).unwrap();
        assert_eq!(
            s,
            Source::Archive {
                url: "https://example.com/packs/armsman-1.2.tar.gz".into()
            }
        );
        assert!(parse("https://example.com/a.tgz@v1", &cfg()).is_err());
    }

    #[test]
    fn the_lock_keeps_the_full_form() {
        let s = parse("jyurkiw/silvermere-modules:armsman@v1.2.0", &cfg()).unwrap();
        assert_eq!(
            s.to_string(),
            "https://github.com/jyurkiw/silvermere-modules:armsman"
        );
        let s = parse("pi/jeff/classes", &cfg()).unwrap();
        assert_eq!(s.to_string(), "http://192.168.1.50:3000/jeff/classes");
    }

    #[test]
    fn a_dependency_is_looked_for_beside_the_pack() {
        let r = repo("jyurkiw/silvermere-modules:armsman@v1");
        let d = r.sibling("armsman-weapons");
        assert_eq!(d.folder.as_deref(), Some("armsman-weapons"));
        assert_eq!(d.git_ref.as_deref(), Some("v1"));
        let r = repo("jeff/classes:packs/armsman");
        assert_eq!(
            r.sibling("weapons").folder.as_deref(),
            Some("packs/weapons")
        );
    }

    fn local(text: &str) -> Local {
        match parse(text, &cfg()).unwrap() {
            Source::Local(l) => l,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn a_path_is_a_local_folder() {
        let l = local("/srv/no such/modules/:classes/armsman@otr/ghost");
        assert!(l.root.ends_with("/srv/no such/modules"), "{}", l.root);
        assert_eq!(l.folder.as_deref(), Some("classes/armsman"));
        assert_eq!(l.git_ref.as_deref(), Some("otr/ghost"));
        assert_eq!(
            l.sibling("weapons").folder.as_deref(),
            Some("classes/weapons")
        );
        // relative to where the command runs, and kept whole in the lock
        let here = slashes(&std::env::current_dir().unwrap());
        assert_eq!(local("./no-such:a").root, format!("{here}/no-such"));
        assert_eq!(
            Source::Local(local("./no-such:a")).to_string(),
            format!("{here}/no-such:a")
        );
        assert!(!local("~/no-such:a").root.contains('~'));
        // one letter and a port is still a host
        assert_eq!(repo("e:3000/jeff/classes").base, "https://e:3000");
        for bad in [
            "/srv/m:../etc",
            "/srv/m@",
            "/srv/m@--output=x",
            "/srv/m@v1:a",
        ] {
            assert!(parse(bad, &cfg()).is_err(), "{bad}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_is_not_a_host() {
        for text in [
            "Q:/repos/modules:classes/armsman",
            "Q:\\repos\\modules:classes\\armsman",
        ] {
            let l = local(text);
            assert_eq!(l.root, "Q:/repos/modules");
            assert_eq!(l.folder.as_deref(), Some("classes/armsman"));
        }
    }

    #[test]
    fn bad_sources_are_refused_with_why() {
        for (text, why) in [
            ("", "owner/repo"),
            ("justaname", "owner/repo"),
            ("ftp://host/a/b", "http://"),
            ("jeff/classes:../etc", "folder"),
            ("jeff/../classes", "owner/repo"),
            ("jeff/classes@", "@"),
            ("jeff/classes@v1@v2", "@"),
            ("jeff/classes@v1;rm", "ref"),
            ("jeff/my classes", "owner/repo"),
        ] {
            let e = parse(text, &cfg()).unwrap_err();
            assert!(e.to_string().contains(why), "{text}: {e}");
        }
    }
}
