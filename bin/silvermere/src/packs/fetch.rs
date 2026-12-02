//! Fetching from git hosts over HTTP(S): telling an unknown host's kind, choosing the ref
//! to install, and downloading the archive.

use std::io::Read;
use std::time::Duration;

use super::forge::{Forge, newest_tag};
use super::source::Repo;

/// The most a downloaded archive may be, compressed.
pub const MAX_DOWNLOAD: u64 = 64 * 1024 * 1024;

/// An HTTP client for packs.
pub struct Fetcher {
    agent: ureq::Agent,
}

impl Default for Fetcher {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_global(Some(Duration::from_secs(300)))
            .http_status_as_error(false)
            .user_agent(concat!(
                "silvermere/",
                env!("CARGO_PKG_VERSION"),
                " (scripts install)"
            ))
            .build()
            .into();
        Fetcher { agent }
    }
}

/// What a host answered.
struct Answer {
    status: u16,
    body: Vec<u8>,
}

impl Fetcher {
    fn get(&self, url: &str, auth: Option<(&str, String)>) -> anyhow::Result<Answer> {
        let mut req = self.agent.get(url);
        if let Some((name, value)) = auth {
            req = req.header(name, value);
        }
        let resp = req.call().map_err(|e| anyhow::anyhow!("{url}: {e}"))?;
        let status = resp.status().as_u16();
        let mut body = Vec::new();
        resp.into_body()
            .into_reader()
            .take(MAX_DOWNLOAD + 1)
            .read_to_end(&mut body)
            .map_err(|e| anyhow::anyhow!("{url}: {e}"))?;
        if body.len() as u64 > MAX_DOWNLOAD {
            anyhow::bail!("{url}: larger than {} MiB", MAX_DOWNLOAD >> 20);
        }
        Ok(Answer { status, body })
    }

    /// A successful answer's body, or an error saying what the host answered.
    fn ok(&self, url: &str, auth: Option<(&str, String)>) -> anyhow::Result<Vec<u8>> {
        let a = self.get(url, auth)?;
        match a.status {
            200..=299 => Ok(a.body),
            401 | 403 => anyhow::bail!(
                "{url}: {} (a private repository needs a token: see token_env in [scripts.packs.hosts])",
                a.status
            ),
            404 => anyhow::bail!("{url}: not found (404)"),
            s => anyhow::bail!("{url}: the host answered {s}"),
        }
    }

    fn json(&self, url: &str, auth: Option<(&str, String)>) -> anyhow::Result<serde_json::Value> {
        let body = self.ok(url, auth)?;
        serde_json::from_slice(&body).map_err(|e| anyhow::anyhow!("{url}: not JSON: {e}"))
    }

    /// The repository's host kind: the one it's known as, else asked from the host
    /// (`/api/v1/version` answers on Gitea and Forgejo, `/api/v4/version` on GitLab, which
    /// may want a token first).
    pub fn forge(&self, repo: &Repo) -> anyhow::Result<Forge> {
        if let Some(f) = repo.forge {
            return Ok(f);
        }
        if self
            .get(&format!("{}/api/v1/version", repo.base), None)
            .is_ok_and(|a| a.status == 200)
        {
            return Ok(Forge::Gitea);
        }
        if self
            .get(&format!("{}/api/v4/version", repo.base), None)
            .is_ok_and(|a| matches!(a.status, 200 | 401))
        {
            return Ok(Forge::GitLab);
        }
        anyhow::bail!(
            "can't tell what kind of host {} is; name it under [scripts.packs.hosts] with kind = \"gitea\", \"gitlab\", \"github\" or \"bitbucket\"",
            repo.base
        )
    }

    /// The token header for `repo`, from its host's `token_env` or the kind's default.
    fn auth(repo: &Repo, forge: Forge) -> Option<(&'static str, String)> {
        let var = repo.token_env.as_deref().or(forge.default_token_env())?;
        let token = std::env::var(var).ok().filter(|t| !t.is_empty())?;
        Some(forge.auth_header(&token))
    }

    /// The ref to install: the one asked for, else the newest release tag, else the default
    /// branch.
    pub fn resolve_ref(&self, repo: &Repo, forge: Forge) -> anyhow::Result<String> {
        if let Some(r) = &repo.git_ref {
            return Ok(r.clone());
        }
        let tags_url = forge.tags_url(&repo.base, &repo.path);
        let tags = forge.tag_names(&self.json(&tags_url, Self::auth(repo, forge))?);
        if let Some(t) = newest_tag(&tags) {
            return Ok(t);
        }
        let repo_url = forge.repo_url(&repo.base, &repo.path);
        forge
            .default_branch(&self.json(&repo_url, Self::auth(repo, forge))?)
            .ok_or_else(|| anyhow::anyhow!("{repo_url}: no tags and no default branch"))
    }

    /// The repository's `.tar.gz` at `git_ref`.
    pub fn archive(&self, repo: &Repo, forge: Forge, git_ref: &str) -> anyhow::Result<Vec<u8>> {
        let url = forge.archive_url(&repo.base, &repo.path, git_ref);
        self.ok(&url, Self::auth(repo, forge))
    }

    /// An archive link's bytes.
    pub fn link(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        self.ok(url, None)
    }
}
