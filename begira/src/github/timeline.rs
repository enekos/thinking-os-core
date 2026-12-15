//! GitHub's filtered timeline excludes individual inline comments. The reader
//! merges those from reviewThreads so replies keep their current thread state.
use super::{Pr, Request, User, pages, reviews::Comment, send};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;

impl Pr {
    pub(crate) fn timeline(&self) -> Result<Request> {
        self.graphql(include_str!("timeline.graphql"))
    }

    pub(crate) fn request_review(&self, login: &str) -> Result<Request> {
        let mut gh = Self::gh();
        gh.arg(format!(
            "repos/{}/pulls/{}/requested_reviewers",
            self.repo, self.number
        ));
        send(gh, "POST", json!({"reviewers": [login]}))
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct Actor {
    #[serde(rename = "__typename")]
    kind: String,
    pub(crate) login: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Author {
    pub(crate) name: Option<String>,
    pub(crate) user: Option<User>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Commit {
    pub(crate) oid: String,
    pub(crate) committed_date: String,
    pub(crate) message: String,
    pub(crate) author: Option<Author>,
}

#[derive(Debug, Deserialize)]
struct Revision {
    oid: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Review {
    pub(crate) full_database_id: String,
    pub(crate) author: Option<Actor>,
    pub(crate) submitted_at: Option<String>,
    pub(crate) state: String,
    commit: Option<Revision>,
}

impl Review {
    pub(crate) fn human(&self) -> Option<&str> {
        self.author
            .as_ref()
            .filter(|a| a.kind == "User")
            .map(|a| a.login.as_str())
    }

    pub(crate) fn revision(&self) -> Option<&str> {
        self.commit.as_ref().map(|c| c.oid.as_str())
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "__typename")]
pub(crate) enum Item {
    PullRequestCommit {
        commit: Commit,
    },
    IssueComment {
        #[serde(flatten)]
        comment: Comment,
    },
    PullRequestReview(Review),
}

#[derive(Debug)]
pub(crate) struct History {
    pub(crate) viewer: String,
    pub(crate) head: String,
    pub(crate) items: Vec<Item>,
    pub(crate) complete: bool,
}

impl History {
    pub(crate) fn reviewers<'a>(&'a self, author: &str) -> Vec<&'a Review> {
        let mut reviews: Vec<_> = self
            .items
            .iter()
            .filter_map(|item| match item {
                Item::PullRequestReview(review)
                    if review.human().is_some_and(|login| login != author) =>
                {
                    Some(review)
                }
                _ => None,
            })
            .collect();
        reviews.sort_by(|a, b| b.submitted_at.cmp(&a.submitted_at));
        let mut seen = HashSet::new();
        reviews.retain(|r| seen.insert(r.human()) && r.state != "DISMISSED");
        reviews
    }

    pub(crate) fn since(&self, review: &Review) -> String {
        let Some(oid) = review.revision() else {
            return "Reviewed".into();
        };
        if oid == self.head {
            return "Reviewed latest commit".into();
        }
        let mut commits = self.items.iter().rev().filter_map(|item| match item {
            Item::PullRequestCommit { commit } => Some(commit.oid.as_str()),
            _ => None,
        });
        // A force-push may remove the reviewed revision entirely.
        if commits.next() != Some(self.head.as_str()) {
            return "Different revision".into();
        }
        let Some(index) = commits.position(|sha| sha == oid) else {
            return "Different revision".into();
        };
        let later = index + 1;
        format!(
            "{later} commit{} since review",
            if later == 1 { "" } else { "s" }
        )
    }

    pub(crate) fn commit_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i, Item::PullRequestCommit { .. }))
            .count()
    }
}

#[derive(Deserialize)]
struct Count {
    #[serde(rename = "totalCount")]
    total: usize,
}

#[derive(Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    more: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    nodes: Vec<Option<Item>>,
    page_info: PageInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    head_ref_oid: String,
    commits: Count,
    comments: Count,
    reviews: Count,
    timeline_items: Connection,
}

pub(crate) fn parse(raw: &str) -> Result<History> {
    let mut items = Vec::new();
    let mut expected = None;
    let mut more = true;
    let mut seen = HashSet::new();
    let mut counts = [0; 3];
    for mut page in pages(raw)? {
        let viewer = page
            .pointer("/data/viewer/login")
            .and_then(|v| v.as_str())
            .context("Missing timeline viewer")?
            .to_owned();
        let pull: Pull = serde_json::from_value(
            page.pointer_mut("/data/repository/pullRequest")
                .context("Missing timeline")?
                .take(),
        )?;
        // timelineItems.totalCount also counts items excluded by itemTypes.
        let state = (
            viewer,
            pull.head_ref_oid,
            [pull.commits.total, pull.comments.total, pull.reviews.total],
        );
        ensure!(
            more && expected.get_or_insert_with(|| state.clone()) == &state,
            "Timeline changed during refresh"
        );
        more = pull.timeline_items.page_info.more;
        for mut item in pull.timeline_items.nodes.into_iter().flatten() {
            let (kind, id) = match &mut item {
                Item::PullRequestCommit { commit } => (0, &commit.oid),
                Item::IssueComment { comment } => {
                    comment.prepare();
                    (1, comment.id.as_ref().context("Missing comment ID")?)
                }
                Item::PullRequestReview(r) => (2, &r.full_database_id),
            };
            ensure!(
                seen.insert((kind, id.clone())),
                "Duplicate activity during refresh"
            );
            counts[kind] += 1;
            if matches!(&item, Item::PullRequestReview(r) if r.submitted_at.is_none() || r.state == "PENDING")
            {
                continue;
            }
            items.push(item);
        }
    }
    ensure!(!more, "Incomplete timeline pagination");
    let (viewer, head, totals) = expected.context("Missing timeline")?;
    Ok(History {
        viewer,
        head,
        items,
        complete: counts == totals,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn checks_filtered_counts_and_rejects_inconsistent_pages() -> Result<()> {
        let mut pages: Vec<Value> = serde_json::from_str(include_str!("../demo-timeline.json"))?;
        let mut first = pages.pop().context("missing page")?;
        let mut second = first.clone();
        let pointer = "/data/repository/pullRequest/timelineItems";
        let a = first.pointer_mut(pointer).context("missing timeline")?;
        let b = second.pointer_mut(pointer).context("missing timeline")?;
        a["pageInfo"]["hasNextPage"] = json!(true);
        b["nodes"] = Value::Array(
            a["nodes"]
                .as_array_mut()
                .context("missing items")?
                .split_off(2),
        );
        assert!(parse(&json!([first]).to_string()).is_err());
        let h = parse(&json!([first, second]).to_string())?;
        assert!(h.complete);
        assert_eq!(h.commit_count(), 2);
        let mut incomplete = second.clone();
        incomplete
            .pointer_mut(pointer)
            .context("missing timeline")?["nodes"] = json!([]);
        assert!(!parse(&json!([first, incomplete]).to_string())?.complete);
        second["data"]["repository"]["pullRequest"]["headRefOid"] = json!("new-head");
        assert!(parse(&json!([first, second]).to_string()).is_err());
        Ok(())
    }

    #[test]
    fn only_latest_human_reviews_count_and_rewritten_commits_are_unknown() -> Result<()> {
        let mut data: Value = serde_json::from_str(include_str!("../demo-timeline.json"))?;
        let pull = &mut data[0]["data"]["repository"]["pullRequest"];
        let items = pull["timelineItems"]["nodes"]
            .as_array_mut()
            .context("missing nodes")?;
        for (i, (kind, login, state)) in [
            ("User", "mira", "COMMENTED"),
            ("Bot", "coderabbitai", "COMMENTED"),
            ("User", "devon", "APPROVED"),
            ("User", "alex", "DISMISSED"),
            ("User", "kim", "PENDING"),
            ("User", "jo", "CHANGES_REQUESTED"),
        ]
        .into_iter()
        .enumerate()
        {
            items.push(json!({"__typename":"PullRequestReview","fullDatabaseId":format!("r{i}"),
                "author":{"__typename":kind,"login":login},"state":state,
                "submittedAt":format!("2026-03-19T13:3{i}:00Z"),
                "commit":{"oid":if login=="devon" {"abc1234567890123456789012345678901234567"}else{"old"}}
            }));
        }
        pull["reviews"]["totalCount"] = json!(7);
        let history = parse(&data.to_string())?;
        assert!(history.complete);
        let reviewers = history.reviewers("mira");
        let [jo, devon] = reviewers.as_slice() else {
            anyhow::bail!("wrong candidates")
        };
        assert_eq!(jo.human(), Some("jo"));
        assert_eq!(history.since(jo), "Different revision");
        assert_eq!(history.since(devon), "Reviewed latest commit");
        Ok(())
    }
}
