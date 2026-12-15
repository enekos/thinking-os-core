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
    tag: Option<Tag>,
}

#[derive(Debug, Deserialize)]
struct Tag {
    name: String,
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
    pub fn time(&self) -> String {
        let utc = self
            .latest_status
            .as_ref()
            .map_or(&self.created_at, |s| &s.created);
        utc.get(5..16).unwrap_or_default().replace('T', " ")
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

#[derive(Debug, Deserialize)]
struct Repository {
    open: Open,
    merged: Nodes<Card>,
    deployments: Option<Nodes<Deployment>>,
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
    pub merged: Vec<Card>,
    pub deployments: Option<Vec<Deployment>>,
}

pub(super) fn fetch(repo: &str, deployments: bool) -> Result<Request> {
    let (owner, name) = repo.split_once('/').context("Expected owner/repo")?;
    Request::start(
        Pr::gh()
            .args(["graphql", "--paginate", "--slurp"])
            .args(["-f", &format!("query={}", include_str!("query.graphql"))])
            .args([
                "-f",
                &format!("owner={owner}"),
                "-f",
                &format!("name={name}"),
                "-F",
                &format!("deploy={deployments}"),
            ]),
        8 * 1024 * 1024,
        Duration::from_secs(45),
    )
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
        first.get_or_insert((
            viewer.login,
            repository.merged.nodes,
            repository.deployments.map(|d| d.nodes),
        ));
    }
    ensure!(Some(open.len()) == expected, "Incomplete list of open PRs");
    let (viewer, merged, deployments) = first.context("No repository data")?;
    open.sort_by_key(|p| {
        (
            !p.requested(&viewer),
            p.author() != viewer,
            p.author().ends_with("[bot]"),
            p.is_draft,
        )
    });
    Ok(Snapshot {
        viewer,
        open,
        merged,
        deployments,
    })
}
