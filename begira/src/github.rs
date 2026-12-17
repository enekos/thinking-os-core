use std::collections::HashSet;
pub(crate) mod checks;
pub(crate) mod draft;
pub(crate) mod merge;
pub(crate) mod readiness;
pub(crate) mod reviews;
pub(crate) mod timeline;
use serde_json::{Value, json};
use std::fmt;
use std::io::Seek;
use std::num::NonZeroU64;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result};
use regex::Regex;
use serde::Deserialize;

use crate::process::{self, Request};

pub(crate) const REPO: &str = r"[a-z0-9][a-z0-9-]{0,38}/[a-z0-9_.-]{1,100}";
const MAX_MENTIONS: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) struct Pr {
    pub(crate) repo: String,
    pub(crate) number: NonZeroU64,
    pub(crate) review_id: Option<NonZeroU64>,
}

impl fmt::Display for Pr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.repo, self.number)
    }
}

pub(crate) fn origin(dir: &Path) -> Option<String> {
    static REMOTE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)^(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)({REPO})/?$"
        ))
        .expect("literal regex")
    });
    let url = process::run(
        Command::new("git")
            .current_dir(dir)
            .args(["remote", "get-url", "origin"]),
    )
    .ok()?;
    let slug = REMOTE.captures(url.trim())?.get(1)?.as_str();
    Some(
        slug.strip_suffix(".git")
            .unwrap_or(slug)
            .to_ascii_lowercase(),
    )
}

#[derive(Debug, PartialEq)]
pub(crate) struct Mention {
    pub(crate) pr: Pr,
    // Both issues and PRs use #numbers. Confirm ambiguous links before splitting.
    pub(crate) ambiguous: bool,
}

static REFERENCES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?ix)(?:^|[^\w./@:\-])(?:
        (?:https?://)?(?:www\.)?github\.com/(?P<url>{REPO})/pull/
        |(?P<slug>{REPO})\#
        |(?:(?P<prefix>{REPO})\s+)?(?P<pr>pr|pull\s+request)\s*:?\s*\#?\s*
        |\#
    )(?P<num>[1-9][0-9]{{0,19}})\b(?:\#pullrequestreview-(?P<review>[1-9][0-9]{{0,19}})\b)?(?:\s+(?:in|on|for)\s+(?P<suffix>{REPO})\b)?"
    ))
    .expect("literal regex")
});

pub(crate) fn valid_repo(s: &str) -> bool {
    !matches!(s.split_once('/'), Some((_, "" | "." | "..")))
}

pub(crate) fn mentions(
    text: &str,
    mut local: impl FnMut(NonZeroU64) -> Option<String>,
) -> Vec<Mention> {
    let mut found = Vec::<Mention>::new();

    // A cross-repository Markdown link can include a local-looking "#42"
    // as its label. Prefer the actual URL for that number in the same message.
    let hits = REFERENCES.captures_iter(text).take(64).collect::<Vec<_>>();
    let linked = hits
        .iter()
        .filter(|c| c.name("url").is_some())
        .filter_map(|c| c.name("num").map(|m| m.as_str()))
        .collect::<HashSet<_>>();
    for caps in hits {
        let Some(number) = caps.name("num").and_then(|n| n.as_str().parse().ok()) else {
            continue;
        };
        let explicit = caps
            .name("url")
            .or_else(|| caps.name("slug"))
            .or_else(|| caps.name("prefix"))
            .or_else(|| caps.name("suffix"));
        let repo = match explicit {
            Some(m) if valid_repo(m.as_str()) => m.as_str().to_ascii_lowercase(),
            Some(_) => continue,
            None if caps
                .name("num")
                .is_some_and(|m| linked.contains(m.as_str())) =>
            {
                continue;
            }
            None => match local(number) {
                Some(repo) => repo,
                None => continue,
            },
        };
        let review_id = caps.name("review").and_then(|id| id.as_str().parse().ok());
        let pr = Pr {
            repo,
            number,
            review_id,
        };
        // Even "PR 42" needs checking when we inferred the repository.
        let ambiguous =
            explicit.is_none() || caps.name("url").is_none() && caps.name("pr").is_none();
        if let Some(old) = found.iter_mut().find(|old| old.pr.same_pull(&pr)) {
            old.pr.review_id = old.pr.review_id.or(review_id);
            old.ambiguous &= ambiguous;
        } else {
            found.push(Mention { pr, ambiguous });
            if found.len() == MAX_MENTIONS {
                break;
            }
        }
    }
    found
}

impl Pr {
    pub(crate) fn parse(input: &str) -> Result<Self> {
        let cwd = std::env::current_dir()?;
        let text = if input.parse::<NonZeroU64>().is_ok() {
            format!("#{input}")
        } else {
            input.to_owned()
        };
        let mut refs = mentions(&text, |_| origin(&cwd));
        anyhow::ensure!(
            refs.len() == 1,
            "Use a GitHub PR URL, owner/repo#123 or a number inside a GitHub checkout"
        );
        refs.pop().map(|m| m.pr).context("Missing pull request")
    }

    pub(crate) fn same_pull(&self, other: &Self) -> bool {
        self.repo == other.repo && self.number == other.number
    }

    pub(crate) fn url(&self) -> String {
        let mut url = format!("https://github.com/{}/pull/{}", self.repo, self.number);
        if let Some(id) = self.review_id {
            url.push_str(&format!("#pullrequestreview-{id}"));
        }
        url
    }

    pub(crate) fn open_browser(&self) -> Result<Request> {
        browse(&self.url())
    }

    pub(crate) fn gh() -> Command {
        let mut gh = Command::new("gh");
        gh.env("GH_PROMPT_DISABLED", "1")
            .env("GH_PAGER", "cat")
            .env("NO_COLOR", "1")
            .args(["api", "--hostname", "github.com"]);
        gh
    }

    fn api(&self) -> Command {
        let mut gh = Self::gh();
        gh.arg(format!("repos/{}/pulls/{}", self.repo, self.number));
        gh
    }

    fn graphql(&self, query: &str) -> Result<Request> {
        let (owner, repo) = self
            .repo
            .split_once('/')
            .context("Missing repository owner")?;
        let mut gh = Self::gh();
        gh.args(["graphql", "--paginate", "--slurp"])
            .arg("-f")
            .arg(format!("query={query}"))
            .arg("-f")
            .arg(format!("owner={owner}"))
            .arg("-f")
            .arg(format!("repo={repo}"))
            .arg("-F")
            .arg(format!("number={}", self.number));
        Request::start(&mut gh, 8 * 1024 * 1024, Duration::from_secs(40))
    }

    pub(crate) fn labels(&self) -> Result<Request> {
        let mut gh = Self::gh();
        gh.arg(format!("repos/{}/labels?per_page=100", self.repo))
            .args(["--paginate", "--slurp"]);
        Request::start(&mut gh, 4 * 1024 * 1024, Duration::from_secs(25))
    }

    pub(crate) fn add_label(&self, name: &str) -> Result<Request> {
        let mut gh = Self::gh();
        gh.arg(format!("repos/{}/issues/{}/labels", self.repo, self.number));
        send(gh, "POST", json!({"labels":[name]}))
    }

    pub(crate) fn edit_description(&self, body: &str) -> Result<Request> {
        send(self.api(), "PATCH", json!({"body":body}))
    }

    pub(crate) fn exists(&self) -> bool {
        process::run(self.api().arg("--silent")).is_ok()
    }

    pub(crate) fn metadata(&self) -> Result<Request> {
        Request::start(&mut self.api(), 2 * 1024 * 1024, Duration::from_secs(20))
    }

    pub(crate) fn diff(&self) -> Result<Request> {
        Request::start(
            self.api()
                .args(["-H", "Accept: application/vnd.github.diff"]),
            8 * 1024 * 1024,
            Duration::from_secs(30),
        )
    }
}

/// Callers build the URL from validated repository names and escaped paths.
pub(crate) fn browse(url: &str) -> Result<Request> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Request::start(Command::new(opener).arg(url), 8192, Duration::from_secs(10))
}

// Stream the JSON via an anonymous file. PR text and label names never
// become shell syntax, command arguments, or a filename interpreted by gh.
fn send(mut gh: Command, method: &str, payload: Value) -> Result<Request> {
    let mut input = tempfile::tempfile()?;
    serde_json::to_writer(&mut input, &payload)?;
    input.rewind()?;
    gh.args(["--method", method, "--input", "-"]);
    Request::with_input(
        &mut gh,
        2 * 1024 * 1024,
        Duration::from_secs(25),
        input.into(),
    )
}

pub(crate) fn pages(raw: &str) -> Result<Vec<Value>> {
    let pages: Vec<Value> = serde_json::from_str(raw)?;
    anyhow::ensure!(!pages.is_empty(), "GitHub returned no pages");
    for page in &pages {
        if let Some(message) = page.pointer("/errors/0/message").and_then(Value::as_str) {
            anyhow::bail!("GitHub: {message}");
        }
    }
    Ok(pages)
}

#[derive(Debug, Deserialize)]
pub(crate) struct Details {
    pub(crate) node_id: Option<String>,
    pub(crate) title: String,
    pub(crate) body: Option<String>,
    pub(crate) state: String,
    #[serde(default)]
    pub(crate) merged: bool,
    #[serde(default)]
    pub(crate) draft: bool,
    pub(crate) labels: Vec<Label>,
    pub(crate) user: Option<User>,
    #[serde(default)]
    pub(crate) requested_reviewers: Vec<User>,
    pub(crate) head: Branch,
    pub(crate) base: Branch,
    pub(crate) additions: u64,
    pub(crate) deletions: u64,
    pub(crate) changed_files: u64,
    pub(crate) created_at: Option<String>,
    pub(crate) updated_at: Option<String>,
    pub(crate) merged_at: Option<String>,
    pub(crate) closed_at: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct User {
    pub(crate) login: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Label {
    pub(crate) name: String,
    pub(crate) color: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Repository {
    pub(crate) full_name: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Branch {
    pub(crate) sha: Option<String>,
    pub(crate) repo: Option<Repository>,
    #[serde(rename = "ref")]
    pub(crate) name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_links_in_prose_and_coalesces_markdown() {
        let refs = mentions(
            "See [Acme/Kit#12](https://github.com/acme/kit/pull/12/files#diff-aa), github.com/o/.dot/pull/3?x=1 and y/r#45.",
            |_| None,
        );
        assert_eq!(
            refs.iter()
                .map(|m| (m.pr.to_string(), m.ambiguous))
                .collect::<Vec<_>>(),
            [
                ("acme/kit#12".to_string(), false),
                ("o/.dot#3".to_string(), false),
                ("y/r#45".to_string(), true)
            ]
        );
        for m in refs {
            assert_eq!(Pr::parse(&m.pr.to_string()).ok().as_ref(), Some(&m.pr));
        }
    }

    #[test]
    fn link_destination_wins_over_the_label_in_a_different_repo() {
        let refs = mentions("[PR #18](https://github.com/x/y/pull/18)", |_| {
            Some("o/r".to_string())
        });
        assert_eq!(refs.len(), 1);
        assert!(refs.first().is_some_and(|m| m.pr.repo == "x/y"));
    }

    #[test]
    fn resolves_numbered_prs_from_prose_or_the_checkout() {
        let refs = mentions(
            "PR: #3 in Org/Core, org/cli PR 48 and pull request #7",
            |_| Some("default/repo".to_owned()),
        );
        assert_eq!(
            refs.iter().map(|m| m.pr.to_string()).collect::<Vec<_>>(),
            ["org/core#3", "org/cli#48", "default/repo#7"]
        );
        assert_eq!(
            refs.iter().map(|m| m.ambiguous).collect::<Vec<_>>(),
            [false, false, true]
        );
    }

    #[test]
    fn rejects_other_hosts_issues_bad_ids_and_paths() {
        for s in [
            "https://evilgithub.com/a/b/pull/1",
            "https://evil.tld/a/b#19",
            "github.com/a/b/issues/1",
            "x/..#1",
            "a/b#0",
            "o/r#18446744073709551616",
            "o/r#3rd",
            "https://github.com/a/b/pull/0",
            "PR #41",
        ] {
            assert!(mentions(s, |_| None).is_empty(), "{s}");
        }
    }
}
