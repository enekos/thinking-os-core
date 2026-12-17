//! Repository rollouts describe the environment. Only a deployment attached
//! to the exact head or merge commit describes an individual PR.
use crate::github::{Pr, User, pages};
use crate::process::Request;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::HashSet;
use std::num::NonZeroU64;
use std::time::Duration;

#[derive(Debug, Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Threads {
    total_count: usize,
    nodes: Vec<Thread>,
}

#[derive(Debug, Deserialize)]
struct Thread {
    #[serde(rename = "isResolved")]
    resolved: bool,
}

#[derive(Debug, Deserialize)]
struct Reviewer {
    #[serde(rename = "requestedReviewer")]
    user: Option<Requested>,
}

// Team review requests don't identify an individual reviewer.
#[derive(Debug, Deserialize)]
struct Requested {
    login: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Status {
    pub state: String,
    #[serde(rename = "createdAt")]
    pub created: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Deployment {
    pub environment: String,
    pub commit_oid: String,
    pub created_at: String,
    pub latest_status: Option<Status>,
    #[serde(rename = "ref")]
    tag: Option<RefName>,
}

#[derive(Debug, Deserialize)]
struct RefName {
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Release {
    tag_name: String,
    pub name: Option<String>,
    #[serde(default)]
    pub is_draft: bool,
    #[serde(default)]
    pub is_prerelease: bool,
    #[serde(default)]
    pub is_latest: bool,
    published_at: Option<String>,
}

// An annotated tag points at a tag object, which points at the commit.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Point {
    oid: String,
    committed_date: Option<String>,
    target: Option<Box<Point>>,
}

#[derive(Debug, Deserialize)]
struct TagRef {
    name: String,
    target: Option<Point>,
}

#[derive(Debug, Deserialize)]
struct TagPage {
    #[serde(rename = "totalCount")]
    total: usize,
    nodes: Vec<TagRef>,
}

#[derive(Debug)]
pub(super) struct Tag {
    pub name: String,
    pub oid: String,
    committed: Option<String>,
    pub release: Option<Release>,
}

impl Tag {
    /// Publication of the release, or the commit date of a bare tag.
    pub fn date(&self) -> Option<&str> {
        self.release
            .as_ref()
            .and_then(|r| r.published_at.as_deref())
            .or(self.committed.as_deref())
    }
}

#[derive(Debug, Default)]
pub(super) struct Tags {
    /// The repository can hold thousands. Only the newest are listed.
    pub total: usize,
    pub rows: Vec<Tag>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BranchTarget {
    oid: Option<String>,
    committed_date: Option<String>,
    status_check_rollup: Option<Rollup>,
}

#[derive(Debug, Deserialize)]
struct BranchRef {
    name: String,
    target: Option<BranchTarget>,
}

#[derive(Debug, Default)]
pub(super) struct About {
    pub description: Option<String>,
    pub archived: bool,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub pushed: Option<String>,
    pub ci: Option<String>,
}

impl Deployment {
    pub fn version(&self) -> &str {
        self.tag.as_ref().map_or_else(
            || self.commit_oid.get(..7).unwrap_or(&self.commit_oid),
            |t| &t.name,
        )
    }
    pub fn state(&self) -> &str {
        self.latest_status
            .as_ref()
            .map_or("UNREPORTED", |s| &s.state)
    }
    pub fn at(&self) -> &str {
        self.latest_status
            .as_ref()
            .map_or(&self.created_at, |s| &s.created)
    }
    pub fn time(&self) -> String {
        self.at().get(5..16).unwrap_or_default().replace('T', " ")
    }
    /// Deployed from this tag, or from the commit the tag names.
    pub fn of(&self, tag: &Tag) -> bool {
        self.commit_oid == tag.oid || self.tag.as_ref().is_some_and(|r| r.name == tag.name)
    }
}

// Connections are newest first. Keep the latest attempt, including failures.
pub(super) fn latest(deployments: &[Deployment]) -> Vec<&Deployment> {
    let mut seen = HashSet::new();
    let mut rows = deployments
        .iter()
        .filter(|d| seen.insert(&d.environment))
        .collect::<Vec<_>>();
    rows.sort_by_key(|d| match d.environment.as_str() {
        "dev" | "development" => 0,
        "staging" | "stage" => 1,
        "production" | "prod" => 2,
        _ => 3,
    });
    rows
}

#[derive(Debug, Deserialize)]
struct CommitNode {
    commit: Build,
}

#[derive(Debug, Deserialize)]
struct Rollup {
    state: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Build {
    oid: String,
    status_check_rollup: Option<Rollup>,
    deployments: Option<Nodes<Deployment>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Card {
    pub number: NonZeroU64,
    pub title: String,
    pub is_draft: bool,
    review_decision: Option<String>,
    latest_reviews: Nodes<Rollup>,
    pub head_ref_name: String,
    pub created_at: Option<String>,
    author: Option<User>,
    review_threads: Threads,
    review_requests: Option<Nodes<Reviewer>>,
    commits: Option<Nodes<CommitNode>>,
    merge_commit: Option<Build>,
}

impl Card {
    pub fn author(&self) -> &str {
        self.author.as_ref().map_or("ghost", |u| &u.login)
    }
    pub fn requested(&self, viewer: &str) -> bool {
        self.review_requests.as_ref().is_some_and(|requests| {
            requests.nodes.iter().any(|r| {
                r.user
                    .as_ref()
                    .is_some_and(|u| u.login.as_deref() == Some(viewer))
            })
        })
    }
    pub fn verdict(&self) -> Option<&str> {
        self.review_decision.as_deref().or_else(|| {
            ["CHANGES_REQUESTED", "APPROVED", "COMMENTED"]
                .into_iter()
                .find(|state| self.latest_reviews.nodes.iter().any(|r| r.state == *state))
        })
    }

    pub fn counts(&self) -> (usize, usize, bool) {
        let threads = &self.review_threads;
        let resolved = threads.nodes.iter().filter(|t| t.resolved).count();
        (
            threads.nodes.len() - resolved,
            resolved,
            threads.nodes.len() < threads.total_count,
        )
    }
    fn build(&self) -> Option<&Build> {
        self.merge_commit
            .as_ref()
            .or_else(|| self.commits.as_ref()?.nodes.first().map(|n| &n.commit))
    }
    pub fn ci(&self) -> Option<&str> {
        self.build()?
            .status_check_rollup
            .as_ref()
            .map(|s| s.state.as_str())
    }
    pub fn sha(&self) -> Option<&str> {
        self.build().map(|b| b.oid.as_str())
    }
    pub fn rollouts(&self) -> Option<Vec<&Deployment>> {
        let build = self.build()?;
        let mut rows = latest(&build.deployments.as_ref()?.nodes);
        rows.retain(|d| d.commit_oid == build.oid);
        Some(rows)
    }
}

#[derive(Debug, Deserialize)]
struct Open {
    #[serde(rename = "totalCount")]
    total: usize,
    nodes: Vec<Card>,
}

const MERGE_HISTORY: usize = 10;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Merge {
    pub merged_at: String,
    updated_at: String,
    #[serde(flatten)]
    pub card: Card,
}

#[derive(Debug, Deserialize)]
struct PageInfo {
    more: bool,
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergePage {
    nodes: Vec<Merge>,
    page_info: PageInfo,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    open: Open,
    merged: MergePage,
    deployments: Option<Nodes<Deployment>>,
    description: Option<String>,
    #[serde(default)]
    is_archived: bool,
    default_branch_ref: Option<BranchRef>,
    tags: Option<TagPage>,
    releases: Option<Nodes<Release>>,
}

fn tags(page: Option<TagPage>, releases: Option<Nodes<Release>>) -> Tags {
    let Some(page) = page else {
        return Tags::default();
    };
    let mut releases = releases.map(|r| r.nodes).unwrap_or_default();
    let rows = page
        .nodes
        .into_iter()
        .filter_map(|node| {
            let target = node.target?;
            let commit = match target.target {
                Some(inner) => *inner,
                None => target,
            };
            let release = releases
                .iter()
                .position(|r| r.tag_name == node.name)
                .map(|i| releases.swap_remove(i));
            Some(Tag {
                name: node.name,
                oid: commit.oid,
                committed: commit.committed_date,
                release,
            })
        })
        .collect();
    Tags {
        total: page.total,
        rows,
    }
}

#[derive(Debug, Deserialize)]
struct Data {
    viewer: User,
    repository: Repository,
}

#[derive(Debug)]
pub(super) struct Snapshot {
    pub viewer: String,
    pub open: Vec<Card>,
    pub merged: Vec<Merge>,
    cursor: Option<String>,
    pub deployments: Option<Vec<Deployment>>,
    pub tags: Tags,
    pub about: About,
}

impl Snapshot {
    /// Merges newer than the latest tag, and whether older ones may exist
    /// beyond the merge history kept here.
    pub fn unreleased(&self) -> Option<(usize, bool)> {
        let tag = self.tags.rows.first()?;
        let cut = tag.committed.as_deref()?;
        let count = self
            .merged
            .iter()
            .filter(|m| m.merged_at.as_str() > cut && m.card.sha() != Some(tag.oid.as_str()))
            .count();
        Some((count, count == MERGE_HISTORY))
    }

    fn append_merges(&mut self, page: MergePage) -> Result<()> {
        // GitHub orders this connection by update time. An old PR can move
        // ahead of a recent merge when someone adds a comment. A merge time
        // cannot be later than its update time, so the last update on this
        // page bounds every remaining candidate.
        let cutoff = page.nodes.last().map(|m| m.updated_at.clone());
        self.merged.extend(page.nodes);
        self.merged.sort_by(|a, b| {
            b.merged_at
                .cmp(&a.merged_at)
                .then_with(|| b.card.number.cmp(&a.card.number))
        });
        self.merged.dedup_by_key(|m| m.card.number);
        self.merged.truncate(MERGE_HISTORY);
        let covered = self.merged.len() == MERGE_HISTORY
            && self
                .merged
                .last()
                .zip(cutoff.as_ref())
                .is_some_and(|(m, bound)| &m.merged_at > bound);
        self.cursor = if page.page_info.more && !covered {
            let next = page.page_info.cursor.context("Missing merge cursor")?;
            ensure!(
                cutoff.is_some() && self.cursor.as_ref() != Some(&next),
                "Merge pagination stalled"
            );
            Some(next)
        } else {
            None
        };
        Ok(())
    }
}

fn request(repo: &str, deployments: bool, cursor: Option<&str>) -> Result<Request> {
    let (owner, name) = repo.split_once('/').context("Expected owner/repo")?;
    let mut gh = Pr::gh();
    gh.args(["graphql", "--paginate", "--slurp"])
        .args(["-f", &format!("query={}", include_str!("query.graphql"))])
        .args([
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
            "-F",
            &format!("deploy={deployments}"),
            "-F",
            &format!("moreMerges={}", cursor.is_some()),
        ]);
    if let Some(after) = cursor {
        gh.args(["-f", &format!("mergeCursor={after}")]);
    }
    Request::start(&mut gh, 8 * 1024 * 1024, Duration::from_secs(45))
}

#[derive(Debug)]
pub(super) struct Fetch {
    request: Request,
    partial: Option<Snapshot>,
}

impl Fetch {
    pub fn start(repo: &str, deployments: bool) -> Result<Self> {
        Ok(Self {
            request: request(repo, deployments, None)?,
            partial: None,
        })
    }

    pub fn poll(&mut self, repo: &str, deployments: bool) -> Result<Option<Snapshot>> {
        let Some(raw) = self.request.poll()? else {
            return Ok(None);
        };
        let snapshot = match self.partial.take() {
            None => parse(&raw)?,
            Some(mut data) => {
                let mut page = pages(&raw)?.pop().context("Missing merge page")?;
                let merged = page
                    .pointer_mut("/data/repository/merged")
                    .context("Missing merge data")?;
                data.append_merges(serde_json::from_value(merged.take())?)?;
                data
            }
        };
        if let Some(after) = snapshot.cursor.as_deref() {
            self.request = request(repo, deployments, Some(after))?;
            self.partial = Some(snapshot);
            return Ok(None);
        }
        Ok(Some(snapshot))
    }
}

pub(super) fn parse(raw: &str) -> Result<Snapshot> {
    let mut open = Vec::new();
    let mut expected = None;
    let mut first = None;
    let mut seen = HashSet::new();
    for mut page in pages(raw)? {
        let Data { viewer, repository } = serde_json::from_value(
            page.get_mut("data")
                .context("Missing repository response")?
                .take(),
        )?;
        let batch = repository.open;
        ensure!(
            *expected.get_or_insert(batch.total) == batch.total,
            "Open PR count changed during refresh"
        );
        for pr in batch.nodes {
            ensure!(seen.insert(pr.number), "PRs changed during refresh");
            open.push(pr);
        }
        if first.is_none() {
            let branch = repository.default_branch_ref;
            let target = branch.as_ref().and_then(|b| b.target.as_ref());
            let about = About {
                description: repository.description.filter(|d| !d.trim().is_empty()),
                archived: repository.is_archived,
                head: target.and_then(|t| t.oid.clone()),
                pushed: target.and_then(|t| t.committed_date.clone()),
                ci: target
                    .and_then(|t| t.status_check_rollup.as_ref())
                    .map(|s| s.state.clone()),
                branch: branch.map(|b| b.name),
            };
            first = Some((
                viewer.login,
                repository.merged,
                repository.deployments.map(|d| d.nodes),
                tags(repository.tags, repository.releases),
                about,
            ));
        }
    }
    ensure!(Some(open.len()) == expected, "Incomplete list of open PRs");
    let (viewer, merged, deployments, tags, about) = first.context("No repository data")?;
    open.sort_by_key(|p| {
        (
            p.author() != viewer,
            !p.requested(&viewer),
            p.author().ends_with("[bot]"),
            p.is_draft,
        )
    });
    let mut snapshot = Snapshot {
        viewer,
        open,
        merged: Vec::new(),
        cursor: None,
        deployments,
        tags,
        about,
    };
    snapshot.append_merges(merged)?;
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::tests::{merge, page};
    use serde_json::json;

    #[test]
    fn old_merges_with_recent_comments_can_fill_the_first_page() -> Result<()> {
        let mut raw = page(0, json!([]));
        let old: Vec<_> = (1..=15).map(|day| merge(day.into(), day, 28)).collect();
        raw["data"]["repository"]["merged"] = json!({
            "nodes":old, "pageInfo":{"more":true,"cursor":"more-merges"}
        });
        let mut snapshot = parse(&json!([raw]).to_string())?;
        assert_eq!(snapshot.cursor.as_deref(), Some("more-merges"));
        let newer: Vec<_> = (16..=27)
            .rev()
            .map(|day| merge(day.into(), day, day))
            .collect();
        snapshot.append_merges(serde_json::from_value(json!({
            "nodes":newer, "pageInfo":{"more":true,"cursor":"older"}
        }))?)?;
        assert!(snapshot.cursor.is_none());
        assert_eq!(snapshot.merged.len(), MERGE_HISTORY);
        assert_eq!(
            snapshot
                .merged
                .iter()
                .take(3)
                .map(|m| m.card.number.get())
                .collect::<Vec<_>>(),
            [27, 26, 25]
        );
        Ok(())
    }
}
