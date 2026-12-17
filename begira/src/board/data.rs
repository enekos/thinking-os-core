//! Repository rollouts describe the environment. Only a deployment attached
//! to the exact head or merge commit describes an individual PR.
//!
//! A board loads in three requests. Pull requests and the catalog of tags and
//! deployments run side by side. Review decisions and per-commit deployments
//! are slow for GitHub to compute, so they follow once the PRs are known.
use crate::github::{Pr, User, pages};
use crate::process::Request;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU64;
use std::time::Duration;

#[derive(Clone, Debug, Deserialize)]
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

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Status {
    pub state: String,
    #[serde(rename = "createdAt")]
    pub created: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Deployment {
    pub environment: String,
    pub commit_oid: String,
    pub created_at: String,
    pub latest_status: Option<Status>,
    #[serde(rename = "ref")]
    tag: Option<RefName>,
}

#[derive(Clone, Debug, Deserialize)]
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
    fn build_mut(&mut self) -> Option<&mut Build> {
        match &mut self.merge_commit {
            Some(build) => Some(build),
            None => self
                .commits
                .as_mut()?
                .nodes
                .first_mut()
                .map(|n| &mut n.commit),
        }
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
    description: Option<String>,
    #[serde(default)]
    is_archived: bool,
    default_branch_ref: Option<BranchRef>,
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
    pub about: About,
}

/// Tags, releases and the repository's deployment log.
#[derive(Debug, Default)]
pub(super) struct Catalog {
    pub tags: Tags,
    /// `None` when the token cannot read deployments.
    pub deployments: Option<Vec<Deployment>>,
}

impl Catalog {
    /// Merges newer than the latest tag, and whether older ones may exist
    /// beyond the merge history kept here.
    pub fn unreleased(&self, merged: &[Merge]) -> Option<(usize, bool)> {
        let tag = self.tags.rows.first()?;
        let cut = tag.committed.as_deref()?;
        let count = merged
            .iter()
            .filter(|m| m.merged_at.as_str() > cut && m.card.sha() != Some(tag.oid.as_str()))
            .count();
        Some((count, count == MERGE_HISTORY))
    }
}

/// Review decisions by PR and deployments by commit. Keyed this way they
/// stay correct when a newer snapshot arrives before the next details.
#[derive(Debug, Default)]
pub(super) struct Details {
    decisions: HashMap<NonZeroU64, Option<String>>,
    builds: HashMap<String, Vec<Deployment>>,
}

impl Snapshot {
    fn cards_mut(&mut self) -> impl Iterator<Item = &mut Card> {
        self.open
            .iter_mut()
            .chain(self.merged.iter_mut().map(|m| &mut m.card))
    }

    pub fn enrich(&mut self, details: &Details) {
        for card in self.cards_mut() {
            if let Some(decision) = details.decisions.get(&card.number) {
                card.review_decision.clone_from(decision);
            }
            if let Some(build) = card.build_mut()
                && let Some(rows) = details.builds.get(&build.oid)
            {
                build.deployments = Some(Nodes {
                    nodes: rows.clone(),
                });
            }
        }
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

const LIMIT: usize = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(45);

/// Tags pinned under the open PRs. The Tags tab asks for more.
pub(super) const PINNED_TAGS: usize = 3;
pub(super) const LISTED_TAGS: usize = 30;
/// Cards whose review decision and deployments are looked up.
const DETAILED: usize = 120;

fn graphql(repo: &str, query: &str) -> Result<std::process::Command> {
    let (owner, name) = repo.split_once('/').context("Expected owner/repo")?;
    let mut gh = Pr::gh();
    gh.arg("graphql")
        .args(["-f", &format!("query={query}")])
        .args([
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
        ]);
    Ok(gh)
}

fn request(repo: &str, cursor: Option<&str>) -> Result<Request> {
    let mut gh = graphql(repo, include_str!("pulls.graphql"))?;
    gh.args(["--paginate", "--slurp"])
        .args(["-F", &format!("moreMerges={}", cursor.is_some())]);
    if let Some(after) = cursor {
        gh.args(["-f", &format!("mergeCursor={after}")]);
    }
    Request::start(&mut gh, LIMIT, TIMEOUT)
}

pub(super) fn catalog(repo: &str, tags: usize, deployments: bool) -> Result<Request> {
    let mut gh = graphql(repo, include_str!("catalog.graphql"))?;
    gh.args([
        "-F",
        &format!("tags={tags}"),
        "-F",
        &format!("deploy={deployments}"),
    ]);
    Request::start(&mut gh, LIMIT, TIMEOUT)
}

fn is_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// One alias per PR and per commit, so a single round trip covers the board.
fn details_query(snapshot: &Snapshot, deployments: bool) -> Option<String> {
    let mut query = String::from(
        "query Details($owner: String!, $name: String!) {\n  repository(owner: $owner, name: $name) {\n",
    );
    let mut commits = HashSet::new();
    let cards = snapshot
        .open
        .iter()
        .chain(snapshot.merged.iter().map(|m| &m.card))
        .take(DETAILED);
    let mut any = false;
    for card in cards {
        any = true;
        let n = card.number;
        query.push_str(&format!(
            "    p{n}: pullRequest(number: {n}) {{ reviewDecision }}\n"
        ));
        if let Some(sha) = card.sha().filter(|s| deployments && is_sha(s))
            && commits.insert(sha)
        {
            query.push_str(&format!(
                "    c{sha}: object(oid: \"{sha}\") {{ ... on Commit {{ deployments(first: 12, \
                 orderBy: {{field: CREATED_AT, direction: DESC}}) {{ nodes {{ ...Rollout }} }} }} }}\n"
            ));
        }
    }
    query.push_str("  }\n}\n");
    // GitHub rejects a fragment that no field spreads.
    if !commits.is_empty() {
        query.push_str(
            "fragment Rollout on Deployment {\n  environment commitOid createdAt ref { name }\n  \
             latestStatus { state createdAt }\n}\n",
        );
    }
    any.then_some(query)
}

pub(super) fn details(
    repo: &str,
    snapshot: &Snapshot,
    deployments: bool,
) -> Option<Result<Request>> {
    let query = details_query(snapshot, deployments)?;
    Some(graphql(repo, &query).and_then(|mut gh| Request::start(&mut gh, LIMIT, TIMEOUT)))
}

/// A response without `--slurp`: one object, possibly carrying errors.
fn single(raw: &str) -> Result<Value> {
    let page: Value = serde_json::from_str(raw)?;
    if let Some(message) = page.pointer("/errors/0/message").and_then(Value::as_str) {
        bail!("GitHub: {message}");
    }
    Ok(page)
}

#[derive(Debug, Deserialize)]
struct CatalogRepository {
    tags: Option<TagPage>,
    releases: Option<Nodes<Release>>,
    deployments: Option<Nodes<Deployment>>,
}

pub(super) fn parse_catalog(raw: &str) -> Result<Catalog> {
    let mut page = single(raw)?;
    let repository: CatalogRepository = serde_json::from_value(
        page.pointer_mut("/data/repository")
            .context("Missing repository response")?
            .take(),
    )?;
    Ok(Catalog {
        tags: tags(repository.tags, repository.releases),
        deployments: repository.deployments.map(|d| d.nodes),
    })
}

#[derive(Debug, Deserialize)]
struct Decision {
    #[serde(rename = "reviewDecision")]
    decision: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Deployed {
    deployments: Option<Nodes<Deployment>>,
}

pub(super) fn parse_details(raw: &str) -> Result<Details> {
    let mut page = single(raw)?;
    let Some(Value::Object(fields)) = page.pointer_mut("/data/repository").map(Value::take) else {
        bail!("Missing repository response");
    };
    let mut details = Details::default();
    for (alias, value) in fields {
        if value.is_null() {
            continue;
        }
        if let Some(number) = alias.strip_prefix('p').and_then(|n| n.parse().ok()) {
            let Decision { decision } = serde_json::from_value(value)?;
            details.decisions.insert(number, decision);
        } else if let Some(sha) = alias.strip_prefix('c').filter(|s| is_sha(s)) {
            let Deployed { deployments } = serde_json::from_value(value)?;
            if let Some(rows) = deployments {
                details.builds.insert(sha.to_owned(), rows.nodes);
            }
        }
    }
    Ok(details)
}

#[derive(Debug)]
pub(super) struct Fetch {
    request: Request,
    partial: Option<(Snapshot, String)>,
}

impl Fetch {
    pub fn start(repo: &str) -> Result<Self> {
        Ok(Self {
            request: request(repo, None)?,
            partial: None,
        })
    }

    /// The snapshot, with the first response to cache for the next start.
    pub fn poll(&mut self, repo: &str) -> Result<Option<(Snapshot, String)>> {
        let Some(raw) = self.request.poll()? else {
            return Ok(None);
        };
        let (snapshot, first) = match self.partial.take() {
            None => (parse(&raw)?, raw),
            Some((mut data, first)) => {
                let mut page = pages(&raw)?.pop().context("Missing merge page")?;
                let merged = page
                    .pointer_mut("/data/repository/merged")
                    .context("Missing merge data")?;
                data.append_merges(serde_json::from_value(merged.take())?)?;
                (data, first)
            }
        };
        if let Some(after) = snapshot.cursor.as_deref() {
            self.request = request(repo, Some(after))?;
            self.partial = Some((snapshot, first));
            return Ok(None);
        }
        Ok(Some((snapshot, first)))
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
            first = Some((viewer.login, repository.merged, about));
        }
    }
    ensure!(Some(open.len()) == expected, "Incomplete list of open PRs");
    let (viewer, merged, about) = first.context("No repository data")?;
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
    fn details_follow_prs_by_number_and_deployments_by_commit() -> Result<()> {
        let sha = "a".repeat(40);
        let mut raw = page(1, json!([]));
        let mut card = merge(9, 20, 20);
        card["reviewDecision"] = Value::Null;
        card["mergeCommit"] = json!({"oid": sha});
        raw["data"]["repository"]["open"]["nodes"] = json!([card.clone()]);
        raw["data"]["repository"]["merged"]["nodes"] = json!([]);
        let mut snapshot = parse(&json!([raw]).to_string())?;
        let query = details_query(&snapshot, true).context("no query")?;
        assert!(query.contains("p9: pullRequest(number: 9)"));
        assert!(query.contains(&format!("c{sha}: object(oid: \"{sha}\")")));
        assert!(query.contains("fragment Rollout"));
        let bare = details_query(&snapshot, false).context("no query")?;
        assert!(!bare.contains("object(") && !bare.contains("fragment"));
        assert_eq!(snapshot.open[0].rollouts().map(|r| r.len()), None);

        let details = parse_details(
            &json!({"data":{"repository":{
                "p9":{"reviewDecision":"APPROVED"},
                format!("c{sha}"):{"deployments":{"nodes":[{"environment":"production","commitOid":sha,
                    "createdAt":"2026-03-20T12:05:00Z","ref":null,"latestStatus":{"state":"SUCCESS","createdAt":"2026-03-20T12:06:00Z"}}]}},
                "p10":null
            }}})
            .to_string(),
        )?;
        snapshot.enrich(&details);
        let card = &snapshot.open[0];
        assert_eq!(card.verdict(), Some("APPROVED"));
        assert_eq!(card.rollouts().map(|r| r.len()), Some(1));
        assert!(parse_details(r#"{"errors":[{"message":"denied"}]}"#).is_err());
        Ok(())
    }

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
