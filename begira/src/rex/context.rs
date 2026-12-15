//! A coding agent can work in a different checkout from its foreground
//! process. Only use evidence from this source pane, never another session.
use crate::github::{REPO, origin, valid_repo};
use regex::Regex;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

#[derive(Debug)]
enum Source {
    Repo(String),
    Checkout(PathBuf),
}

#[derive(Debug, Default)]
pub(super) struct Context {
    cwd: PathBuf,
    checkout: Option<(PathBuf, Option<String>)>,
    active: Option<Source>,
    linked: HashMap<NonZeroU64, String>,
}

static HINTS: LazyLock<Regex> = LazyLock::new(|| {
    let slug = format!("(?i:{REPO})");
    Regex::new(&format!(r#"(?x)
        (?:\bgithub\.com/|\brepos/)(?P<link>{slug})/pulls?/(?P<num>[1-9][0-9]*)\b
        |(?:^|[\s(])(?P<slug>{slug})\#(?P<id>[1-9][0-9]*)\b
        |(?:--repo[=\s]+|\s-R\s+|GH_REPO=|\bTo\s+(?:https://|git@)github\.com[:/])['"]?(?P<repo>{slug})\b
        |(?:\bcd\s+|\bgit\s+-C\s+|--cwd[=\s]+|\bworkdir[=:]\s*|\bworktree\s+at\s+)
          (?:"(?P<double>[^"\n]+)"|'(?P<single>[^'\n]+)'|(?P<path>[^\s;&|()]+))
    "#)).expect("literal regex")
});

impl Context {
    pub(super) fn finish(&mut self) {
        self.active = None;
        self.checkout = None;
    }

    // Tool rows may supply context, but only a conversation message can open a PR.
    pub(super) fn observe(&mut self, text: &str, cwd: &Path) {
        if self.cwd != cwd {
            *self = Self {
                cwd: cwd.into(),
                ..Self::default()
            };
        }
        for hit in HINTS.captures_iter(text) {
            if let Some(name) = hit
                .name("link")
                .or_else(|| hit.name("slug"))
                .or_else(|| hit.name("repo"))
            {
                let name = name.as_str().trim_end_matches(".git").to_ascii_lowercase();
                if !valid_repo(&name) {
                    continue;
                }
                if let Some(number) = hit
                    .name("num")
                    .or_else(|| hit.name("id"))
                    .and_then(|id| id.as_str().parse().ok())
                {
                    if self.linked.len() >= 64 {
                        self.linked.clear();
                    }
                    self.linked.insert(number, name);
                } else {
                    self.active = Some(Source::Repo(name));
                }
            } else if let Some(path) = hit
                .name("single")
                .or_else(|| hit.name("double"))
                .or_else(|| hit.name("path"))
            {
                // Treat the captured path as data. Never evaluate shell text.
                let path = path.as_str();
                let path = match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
                    (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
                    _ => cwd.join(path),
                };
                self.active = Some(Source::Checkout(path));
            }
        }
    }

    pub(super) fn resolve(&mut self, number: NonZeroU64) -> Option<String> {
        if let Some(repo) = self.linked.get(&number) {
            return Some(repo.clone());
        }
        let path = match &self.active {
            Some(Source::Repo(repo)) => return Some(repo.clone()),
            Some(Source::Checkout(dir)) => dir,
            None => &self.cwd,
        };
        if self
            .checkout
            .as_ref()
            .is_none_or(|(previous, _)| previous != path)
        {
            self.checkout = Some((path.to_owned(), origin(path)));
        }
        self.checkout.as_ref()?.1.clone()
    }
}
