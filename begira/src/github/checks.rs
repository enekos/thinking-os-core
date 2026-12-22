use super::{Pr, Request, Value, merge::Info, pages};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;

const QUERY: &str = r#"query Checks($owner:String!, $repo:String!, $number:Int!, $endCursor:String) {
  repository(owner:$owner, name:$repo) {
    viewerPermission viewerDefaultMergeMethod
    mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed
    pullRequest(number:$number) {
      headRefOid baseRefName state isDraft isInMergeQueue isMergeQueueEnabled
      mergeable mergeStateStatus reviewDecision canBeRebased
      viewerDidAuthor viewerLatestReview { state }
      baseRef { branchProtectionRule { requiresConversationResolution requiresLinearHistory requiredStatusCheckContexts } }
      commits(last:1) { nodes { commit { oid statusCheckRollup {
        contexts(first:100, after:$endCursor) {
          totalCount pageInfo { hasNextPage endCursor }
          nodes {
            __typename
            ... on CheckRun { name status conclusion isRequired(pullRequestNumber:$number) }
            ... on StatusContext { context state isRequired(pullRequestNumber:$number) }
          }
        }
      } } } }
    }
  }
}"#;

impl Pr {
    pub(crate) fn checks(&self) -> Result<Request> {
        self.graphql(QUERY)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum State {
    Failed,
    Cancelled,
    Running,
    Queued,
    Pending,
    Unknown,
    Passed,
    Skipped,
    Neutral,
}

impl State {
    pub(crate) fn in_progress(self) -> bool {
        matches!(self, Self::Running | Self::Queued | Self::Pending)
    }
}

#[derive(Debug)]
pub(crate) struct Report {
    pub(crate) merge: Info,
    pub(crate) checks: Vec<Check>,
}

#[derive(Debug)]
pub(crate) struct Check {
    pub(crate) required: bool,
    pub(crate) name: String,
    pub(crate) state: State,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum ContextNode {
    CheckRun {
        #[serde(rename = "isRequired")]
        required: bool,
        name: String,
        status: String,
        conclusion: Option<String>,
    },
    StatusContext {
        #[serde(rename = "isRequired")]
        required: bool,
        context: String,
        state: String,
    },
}

impl From<ContextNode> for Check {
    fn from(node: ContextNode) -> Self {
        let (name, s, required) = match node {
            ContextNode::CheckRun {
                name,
                status,
                conclusion,
                required,
            } if status == "COMPLETED" => (name, conclusion.unwrap_or_default(), required),
            ContextNode::CheckRun {
                name,
                status,
                required,
                ..
            } => (name, status, required),
            ContextNode::StatusContext {
                context,
                state,
                required,
            } => (context, state, required),
        };
        let state = match s.as_str() {
            "SUCCESS" => State::Passed,
            "NEUTRAL" => State::Neutral,
            "SKIPPED" => State::Skipped,
            "CANCELLED" | "STALE" => State::Cancelled,
            "ERROR" | "FAILURE" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => {
                State::Failed
            }
            "IN_PROGRESS" => State::Running,
            "QUEUED" | "REQUESTED" => State::Queued,
            "PENDING" | "EXPECTED" | "WAITING" => State::Pending,
            _ => State::Unknown,
        };
        Self {
            name,
            state,
            required,
        }
    }
}

pub(crate) fn parse(raw: &str) -> Result<Report> {
    let mut pages = pages(raw)?;
    let (head, checks) = parse_checks(&mut pages)?;
    let repo = pages
        .last_mut()
        .and_then(|p| p.pointer_mut("/data/repository"))
        .context("Missing repository")?;
    let merge: Info = serde_json::from_value(repo.take()).context("Missing merge information")?;
    ensure!(
        merge.head() == head,
        "Head changed while loading merge status · r refresh"
    );
    Ok(Report { merge, checks })
}

fn parse_checks(pages: &mut [Value]) -> Result<(String, Vec<Check>)> {
    let mut checks = Vec::new();
    let mut head = None;
    let mut expected = None;
    let pages_len = pages.len();
    for page in pages {
        let commit = page
            .pointer_mut("/data/repository/pullRequest/commits/nodes/0/commit")
            .context("Missing head commit")?;
        let oid = commit
            .get("oid")
            .and_then(Value::as_str)
            .context("Missing head OID")?;
        ensure!(
            head.get_or_insert_with(|| oid.to_owned()) == oid,
            "Head changed while loading checks. Refresh to retry"
        );
        let rollup = commit
            .get_mut("statusCheckRollup")
            .context("Missing check status")?;
        if rollup.is_null() && pages_len == 1 {
            expected = Some(0);
            break;
        }
        let total = rollup
            .pointer("/contexts/totalCount")
            .and_then(Value::as_u64)
            .context("Missing check count")?;
        ensure!(
            *expected.get_or_insert(total) == total,
            "Checks changed while loading. Refresh to retry"
        );
        let nodes: Vec<ContextNode> = serde_json::from_value(
            rollup
                .pointer_mut("/contexts/nodes")
                .context("Missing checks")?
                .take(),
        )?;
        checks.extend(nodes.into_iter().map(Check::from));
    }
    ensure!(
        u64::try_from(checks.len()).ok() == expected,
        "Incomplete checks"
    );
    checks.sort_by_key(|check| check.state);
    Ok((head.context("Missing head")?, checks))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read_checks(raw: &str) -> Result<Vec<Check>> {
        Ok(parse_checks(&mut pages(raw)?)?.1)
    }

    fn page(sha: &str, rollup: Value) -> Value {
        json!({"data":{"repository":{"pullRequest":{"commits":{"nodes":[{"commit":{"oid":sha,"statusCheckRollup":rollup}}]}}}}})
    }

    #[test]
    fn null_rollup_has_no_checks_but_missing_data_is_an_error() -> Result<()> {
        assert!(read_checks(&json!([page("a", Value::Null)]).to_string())?.is_empty());
        assert!(read_checks(r#"[{"errors":[{"message":"cannot read"}]}]"#).is_err());
        assert!(read_checks("[{}]").is_err());
        Ok(())
    }

    #[test]
    fn merges_pages_before_reporting_the_worst_state() -> Result<()> {
        let runs = json!({"contexts":{"totalCount":3,"nodes":[
            {"isRequired":false,"__typename":"CheckRun","name":"lint","status":"COMPLETED","conclusion":"SUCCESS"},
            {"isRequired":false,"__typename":"CheckRun","name":"docs","status":"COMPLETED","conclusion":"SKIPPED"}]}});
        let status = json!({"contexts":{"totalCount":3,"nodes":[
            {"isRequired":false,"__typename":"StatusContext","context":"integration","state":"ERROR"}]}});
        let checks =
            read_checks(&json!([page("a", runs.clone()), page("a", status.clone())]).to_string())?;
        assert_eq!(
            checks.iter().map(|c| c.state).collect::<Vec<_>>(),
            [State::Failed, State::Passed, State::Skipped]
        );
        assert!(read_checks(&json!([page("a", runs.clone())]).to_string()).is_err());
        assert!(read_checks(&json!([page("a", runs), page("b", status)]).to_string()).is_err());
        Ok(())
    }
}
