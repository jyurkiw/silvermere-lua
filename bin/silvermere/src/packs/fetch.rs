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
    /// Refused for asking too often.
    limited: Option<Limited>,
}

/// A host's limit on requests, used up; and when it lets more through, if it said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Limited {
    until: Option<jiff::Timestamp>,
}

impl Limited {
    /// Reads a refusal's headers. GitHub answers 403 or 429 with `x-ratelimit-remaining: 0`,
    /// or `retry-after` when asked too fast; GitLab drops the `x-`. A 403 with neither is
    /// about rights, not the limit.
    fn read<'a>(
        status: u16,
        header: impl Fn(&str) -> Option<&'a str>,
        now: jiff::Timestamp,
    ) -> Option<Limited> {
        let either = |name: &str| header(&format!("x-{name}")).or_else(|| header(name));
        let retry = header("retry-after");
        let spent = either("ratelimit-remaining").is_some_and(|v| v.trim() == "0");
        if status != 429 && !(status == 403 && (spent || retry.is_some())) {
            return None;
        }
        let number = |v: &str| v.trim().parse::<i64>().ok();
        let at = match retry.and_then(number) {
            Some(secs) => now.as_second().checked_add(secs),
            None => either("ratelimit-reset").and_then(number),
        };
        Some(Limited {
            until: at.and_then(|s| jiff::Timestamp::from_second(s).ok()),
        })
    }
}

/// The token for a host: the variable it's read from, and its header when that's set.
#[derive(Debug, Clone, Default)]
struct Auth {
    var: Option<String>,
    header: Option<(&'static str, String)>,
}

impl Fetcher {
    fn get(&self, url: &str, auth: &Auth) -> anyhow::Result<Answer> {
        let mut req = self.agent.get(url);
        if let Some((name, value)) = &auth.header {
            req = req.header(*name, value);
        }
        let resp = req.call().map_err(|e| anyhow::anyhow!("{url}: {e}"))?;
        let status = resp.status().as_u16();
        let limited = Limited::read(
            status,
            |name| resp.headers().get(name).and_then(|v| v.to_str().ok()),
            jiff::Timestamp::now(),
        );
        let mut body = Vec::new();
        resp.into_body()
            .into_reader()
            .take(MAX_DOWNLOAD + 1)
            .read_to_end(&mut body)
            .map_err(|e| anyhow::anyhow!("{url}: {e}"))?;
        if body.len() as u64 > MAX_DOWNLOAD {
            anyhow::bail!("{url}: larger than {} MiB", MAX_DOWNLOAD >> 20);
        }
        Ok(Answer {
            status,
            body,
            limited,
        })
    }

    /// A successful answer's body, or an error saying what the host answered.
    fn ok(&self, url: &str, auth: &Auth) -> anyhow::Result<Vec<u8>> {
        let a = self.get(url, auth)?;
        if let Some(l) = a.limited {
            anyhow::bail!(
                "{url}: {}",
                limit_message(l, auth, &jiff::tz::TimeZone::system())
            );
        }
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

    fn json(&self, url: &str, auth: &Auth) -> anyhow::Result<serde_json::Value> {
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
            .get(&format!("{}/api/v1/version", repo.base), &Auth::default())
            .is_ok_and(|a| a.status == 200)
        {
            return Ok(Forge::Gitea);
        }
        if self
            .get(&format!("{}/api/v4/version", repo.base), &Auth::default())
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
    fn auth(repo: &Repo, forge: Forge) -> Auth {
        let var = repo.token_env.as_deref().or(forge.default_token_env());
        let token = var
            .and_then(|v| std::env::var(v).ok())
            .filter(|t| !t.is_empty());
        Auth {
            var: var.map(str::to_string),
            header: token.map(|t| forge.auth_header(&t)),
        }
    }

    /// The ref to install: the one asked for, else the newest release tag, else the default
    /// branch.
    pub fn resolve_ref(&self, repo: &Repo, forge: Forge) -> anyhow::Result<String> {
        if let Some(r) = &repo.git_ref {
            return Ok(r.clone());
        }
        let tags_url = forge.tags_url(&repo.base, &repo.path);
        let tags = forge.tag_names(&self.json(&tags_url, &Self::auth(repo, forge))?);
        if let Some(t) = newest_tag(&tags) {
            return Ok(t);
        }
        let repo_url = forge.repo_url(&repo.base, &repo.path);
        forge
            .default_branch(&self.json(&repo_url, &Self::auth(repo, forge))?)
            .ok_or_else(|| anyhow::anyhow!("{repo_url}: no tags and no default branch"))
    }

    /// The repository's `.tar.gz` at `git_ref`.
    pub fn archive(&self, repo: &Repo, forge: Forge, git_ref: &str) -> anyhow::Result<Vec<u8>> {
        let url = forge.archive_url(&repo.base, &repo.path, git_ref);
        self.ok(&url, &Self::auth(repo, forge))
    }

    /// An archive link's bytes.
    pub fn link(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        self.ok(url, &Auth::default())
    }
}

/// What to tell the sysop about a used-up limit: when to try again, and how to be allowed
/// more. The time is the server's own.
fn limit_message(l: Limited, auth: &Auth, tz: &jiff::tz::TimeZone) -> String {
    let when = l.until.map_or_else(
        || "try again later".to_string(),
        |t| {
            let at = t.to_zoned(tz.clone()).strftime("%H:%M:%S").to_string();
            format!("it takes more at {at}")
        },
    );
    let more = match (&auth.header, &auth.var) {
        (None, Some(var)) => format!(". A token allows more: put one in {var}"),
        _ => String::new(),
    };
    format!("the host's limit on requests is used up; {when}{more}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    fn read(status: u16, headers: &[(&str, &'static str)]) -> Option<Limited> {
        let header = |name: &str| headers.iter().find(|(n, _)| *n == name).map(|(_, v)| *v);
        Limited::read(status, header, jiff::Timestamp::from_second(1_000).unwrap())
    }

    fn until(secs: i64) -> Option<Limited> {
        Some(Limited {
            until: Some(jiff::Timestamp::from_second(secs).unwrap()),
        })
    }

    #[test]
    fn a_used_up_limit_is_told_from_a_private_repository() {
        let spent = [
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "5000"),
        ];
        assert_eq!(read(403, &spent), until(5_000));
        assert_eq!(read(429, &spent), until(5_000));
        // GitLab's names, and a wait in seconds
        assert_eq!(read(429, &[("ratelimit-reset", "5000")]), until(5_000));
        assert_eq!(read(403, &[("retry-after", "60")]), until(1_060));
        assert_eq!(read(429, &[]), Some(Limited { until: None }));
        // no right to it, with requests left; and the last one allowed
        assert_eq!(read(403, &[("x-ratelimit-remaining", "12")]), None);
        assert_eq!(read(403, &[]), None);
        assert_eq!(read(200, &spent), None);
    }

    #[test]
    fn the_message_says_when_and_offers_a_token_only_without_one() {
        let utc = jiff::tz::TimeZone::UTC;
        let l = until(5_000).unwrap();
        let mut auth = Auth {
            var: Some("GITHUB_TOKEN".into()),
            header: None,
        };
        assert_eq!(
            limit_message(l, &auth, &utc),
            "the host's limit on requests is used up; it takes more at 01:23:20. \
             A token allows more: put one in GITHUB_TOKEN"
        );
        auth.header = Some(("Authorization", "Bearer x".into()));
        assert_eq!(
            limit_message(Limited { until: None }, &auth, &utc),
            "the host's limit on requests is used up; try again later"
        );
    }

    // over HTTP, as GitHub answers
    #[test]
    fn a_403_with_nothing_remaining_reports_the_limit() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/tags", listener.local_addr().unwrap());
        let host = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            stream
                .write_all(
                    b"HTTP/1.1 403 rate limit exceeded\r\nX-RateLimit-Remaining: 0\r\n\
                      X-RateLimit-Reset: 5000\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        });
        let e = Fetcher::default().link(&url).unwrap_err().to_string();
        host.join().unwrap();
        assert!(e.contains("limit on requests is used up"), "{e}");
        assert!(!e.contains("private"), "{e}");
    }
}
