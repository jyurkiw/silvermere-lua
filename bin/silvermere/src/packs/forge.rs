//! The git hosts packs come from: where each keeps a repository's archive, tags and
//! default branch, and how to read its answers.

use serde_json::Value;

/// A kind of git host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forge {
    GitHub,
    /// Gitea and Forgejo, which share an API.
    Gitea,
    GitLab,
    Bitbucket,
}

impl Forge {
    /// The kind of a well-known host, by its host name.
    pub fn known(host: &str) -> Option<Forge> {
        match host {
            "github.com" => Some(Forge::GitHub),
            "gitlab.com" => Some(Forge::GitLab),
            "bitbucket.org" => Some(Forge::Bitbucket),
            _ => None,
        }
    }

    /// The kind a config or lock file names.
    pub fn from_word(w: &str) -> Option<Forge> {
        match w.to_ascii_lowercase().as_str() {
            "github" => Some(Forge::GitHub),
            "gitea" | "forgejo" => Some(Forge::Gitea),
            "gitlab" => Some(Forge::GitLab),
            "bitbucket" => Some(Forge::Bitbucket),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Forge::GitHub => "github",
            Forge::Gitea => "gitea",
            Forge::GitLab => "gitlab",
            Forge::Bitbucket => "bitbucket",
        }
    }

    /// Where the API lives for a repository on `base`.
    fn api(self, base: &str) -> String {
        match self {
            // github.com and bitbucket.org keep their APIs on a host of their own
            Forge::GitHub if base == "https://github.com" => "https://api.github.com".into(),
            Forge::GitHub => format!("{base}/api/v3"),
            Forge::Bitbucket if base == "https://bitbucket.org" => {
                "https://api.bitbucket.org/2.0".into()
            }
            Forge::Bitbucket => format!("{base}/rest/api/1.0"),
            Forge::Gitea => format!("{base}/api/v1"),
            Forge::GitLab => format!("{base}/api/v4"),
        }
    }

    /// The `.tar.gz` of the repository at `git_ref`.
    pub fn archive_url(self, base: &str, path: &str, git_ref: &str) -> String {
        match self {
            Forge::GitHub | Forge::Gitea => format!("{base}/{path}/archive/{git_ref}.tar.gz"),
            Forge::GitLab => {
                let name = path.rsplit('/').next().unwrap_or(path);
                let file = git_ref.replace('/', "-");
                format!("{base}/{path}/-/archive/{git_ref}/{name}-{file}.tar.gz")
            }
            Forge::Bitbucket => format!("{base}/{path}/get/{git_ref}.tar.gz"),
        }
    }

    /// The repository's tags, one page of the most the host gives.
    pub fn tags_url(self, base: &str, path: &str) -> String {
        let api = self.api(base);
        match self {
            Forge::GitHub => format!("{api}/repos/{path}/tags?per_page=100"),
            Forge::Gitea => format!("{api}/repos/{path}/tags?limit=50"),
            Forge::GitLab => format!(
                "{api}/projects/{}/repository/tags?per_page=100",
                encode(path)
            ),
            Forge::Bitbucket => format!("{api}/repositories/{path}/refs/tags?pagelen=100"),
        }
    }

    /// The repository itself, whose answer names its default branch.
    pub fn repo_url(self, base: &str, path: &str) -> String {
        let api = self.api(base);
        match self {
            Forge::GitHub | Forge::Gitea => format!("{api}/repos/{path}"),
            Forge::GitLab => format!("{api}/projects/{}", encode(path)),
            Forge::Bitbucket => format!("{api}/repositories/{path}"),
        }
    }

    /// The tag names in a tags answer, in the host's order.
    pub fn tag_names(self, json: &Value) -> Vec<String> {
        let list = match self {
            Forge::Bitbucket => json.get("values"),
            _ => Some(json),
        };
        list.and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The default branch in a repository answer.
    pub fn default_branch(self, json: &Value) -> Option<String> {
        match self {
            Forge::Bitbucket => json.pointer("/mainbranch/name"),
            _ => json.get("default_branch"),
        }
        .and_then(Value::as_str)
        .map(str::to_string)
    }

    /// The header a token goes in, and its value.
    pub fn auth_header(self, token: &str) -> (&'static str, String) {
        match self {
            Forge::GitLab => ("PRIVATE-TOKEN", token.to_string()),
            Forge::Gitea => ("Authorization", format!("token {token}")),
            Forge::GitHub | Forge::Bitbucket => ("Authorization", format!("Bearer {token}")),
        }
    }

    /// The environment variable a token falls back to when the host names none.
    pub fn default_token_env(self) -> Option<&'static str> {
        match self {
            Forge::GitHub => Some("GITHUB_TOKEN"),
            Forge::GitLab => Some("GITLAB_TOKEN"),
            _ => None,
        }
    }
}

/// `group/sub/repo` as one URL path part, as GitLab's API takes a project.
fn encode(path: &str) -> String {
    path.replace('/', "%2F")
}

/// The release to install when a source gives no ref: the highest version tag (`v1.2.0`,
/// `1.2`), a release over a pre-release (`v1.3.0-rc1`). When no tag is a version, the
/// first the host lists (newest first on Gitea and GitLab). `None` with no tags at all.
pub fn newest_tag(tags: &[String]) -> Option<String> {
    let versions: Vec<_> = tags
        .iter()
        .filter_map(|t| version_of(t).map(|v| (v, t)))
        .collect();
    // any release beats every pre-release; a pre-release only when there's no release
    let releases = versions.iter().any(|((_, release), _)| *release);
    let versioned = versions
        .into_iter()
        .filter(|((_, release), _)| *release || !releases)
        .max_by(|a, b| a.0.cmp(&b.0));
    match versioned {
        Some((_, t)) => Some(t.clone()),
        None => tags.first().cloned(),
    }
}

/// A tag's version, ordered: its numbers, then a release over a pre-release.
fn version_of(tag: &str) -> Option<(Vec<u64>, bool)> {
    let t = tag.strip_prefix('v').unwrap_or(tag);
    let (nums, pre) = match t.split_once('-') {
        Some((n, p)) if !p.is_empty() => (n, true),
        Some(_) => return None,
        None => (t, false),
    };
    let parts: Option<Vec<u64>> = nums.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty()).map(|p| (p, !pre))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn archives_are_where_each_host_keeps_them() {
        assert_eq!(
            Forge::GitHub.archive_url("https://github.com", "jyurkiw/m", "v1"),
            "https://github.com/jyurkiw/m/archive/v1.tar.gz"
        );
        assert_eq!(
            Forge::Gitea.archive_url("http://pi:3000", "jeff/c", "main"),
            "http://pi:3000/jeff/c/archive/main.tar.gz"
        );
        assert_eq!(
            Forge::GitLab.archive_url("https://gitlab.com", "g/s/c", "v1"),
            "https://gitlab.com/g/s/c/-/archive/v1/c-v1.tar.gz"
        );
        assert_eq!(
            Forge::Bitbucket.archive_url("https://bitbucket.org", "j/c", "v1"),
            "https://bitbucket.org/j/c/get/v1.tar.gz"
        );
    }

    #[test]
    fn tags_and_repos_come_from_each_hosts_api() {
        assert_eq!(
            Forge::GitHub.tags_url("https://github.com", "j/m"),
            "https://api.github.com/repos/j/m/tags?per_page=100"
        );
        assert_eq!(
            Forge::Gitea.repo_url("http://pi:3000", "j/c"),
            "http://pi:3000/api/v1/repos/j/c"
        );
        assert_eq!(
            Forge::GitLab.tags_url("https://gitlab.com", "g/s/c"),
            "https://gitlab.com/api/v4/projects/g%2Fs%2Fc/repository/tags?per_page=100"
        );
        assert_eq!(
            Forge::Bitbucket.repo_url("https://bitbucket.org", "j/c"),
            "https://api.bitbucket.org/2.0/repositories/j/c"
        );
    }

    #[test]
    fn answers_are_read_per_host() {
        let tags = json!([{ "name": "v1.0.0" }, { "name": "v1.1.0" }]);
        assert_eq!(Forge::GitHub.tag_names(&tags), ["v1.0.0", "v1.1.0"]);
        let bb = json!({ "values": [{ "name": "1.0" }] });
        assert_eq!(Forge::Bitbucket.tag_names(&bb), ["1.0"]);
        assert_eq!(
            Forge::Gitea
                .default_branch(&json!({ "default_branch": "main" }))
                .as_deref(),
            Some("main")
        );
        assert_eq!(
            Forge::Bitbucket
                .default_branch(&json!({ "mainbranch": { "name": "trunk" } }))
                .as_deref(),
            Some("trunk")
        );
    }

    #[test]
    fn the_newest_tag_is_the_highest_release() {
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            newest_tag(&t(&["v1.2.0", "v1.10.0", "v1.9.3"])).as_deref(),
            Some("v1.10.0")
        );
        assert_eq!(
            newest_tag(&t(&["v2.0.0-rc1", "v1.9.0"])).as_deref(),
            Some("v1.9.0")
        );
        assert_eq!(
            newest_tag(&t(&["v2.0.0-rc1", "v2.0.0"])).as_deref(),
            Some("v2.0.0")
        );
        assert_eq!(newest_tag(&t(&["1.2", "foo"])).as_deref(), Some("1.2"));
        assert_eq!(newest_tag(&t(&["beta", "alpha"])).as_deref(), Some("beta"));
        assert_eq!(newest_tag(&[]), None);
    }

    #[test]
    fn kinds_are_named_in_config_and_lock() {
        assert_eq!(Forge::from_word("Forgejo"), Some(Forge::Gitea));
        assert_eq!(Forge::from_word("gitlab").map(Forge::word), Some("gitlab"));
        assert_eq!(Forge::from_word("svn"), None);
        assert_eq!(Forge::known("pi.lan"), None);
    }
}
