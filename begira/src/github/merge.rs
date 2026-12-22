//! Conflict freedom alone does not mean GitHub will permit a merge.
use super::{
    Details, Pr, Request,
    checks::{Check, State},
    send,
};
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::json;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum Method {
    Merge,
    Squash,
    Rebase,
}

impl Method {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Merge => "Merge commit",
            Self::Squash => "Squash and merge",
            Self::Rebase => "Rebase and merge",
        }
    }

    fn api_name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Info {
    viewer_permission: Option<String>,
    viewer_default_merge_method: Option<Method>,
    merge_commit_allowed: bool,
    squash_merge_allowed: bool,
    rebase_merge_allowed: bool,
    pull_request: Pull,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    head_ref_oid: String,
    base_ref_name: String,
    state: String,
    is_draft: bool,
    is_in_merge_queue: bool,
    is_merge_queue_enabled: bool,
    mergeable: String,
    merge_state_status: String,
    review_decision: Option<String>,
    viewer_did_author: Option<bool>,
    viewer_latest_review: Option<ViewerReview>,
    can_be_rebased: bool,
    base_ref: Option<Base>,
}

/// Only its presence matters.
#[derive(Debug, Deserialize)]
struct ViewerReview {}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Base {
    branch_protection_rule: Option<Rule>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rule {
    requires_conversation_resolution: bool,
    requires_linear_history: bool,
    required_status_check_contexts: Option<Vec<String>>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    Ready(Option<&'static str>),
    Blocked(String),
    Unknown(String),
    Merged,
    Closed,
}

impl Info {
    pub(crate) fn head(&self) -> &str {
        &self.pull_request.head_ref_oid
    }

    fn rule(&self) -> Option<&Rule> {
        self.pull_request
            .base_ref
            .as_ref()?
            .branch_protection_rule
            .as_ref()
    }

    pub(crate) fn decision(&self) -> Option<&str> {
        self.pull_request.review_decision.as_deref()
    }

    pub(crate) fn viewer_is_author(&self) -> Option<bool> {
        self.pull_request.viewer_did_author
    }

    pub(crate) fn viewer_reviewed(&self) -> bool {
        self.pull_request.viewer_latest_review.is_some()
    }

    pub(crate) fn is_draft(&self) -> bool {
        self.pull_request.is_draft || self.pull_request.merge_state_status == "DRAFT"
    }

    pub(crate) fn conflicting(&self) -> bool {
        let pr = &self.pull_request;
        pr.mergeable == "CONFLICTING" || pr.merge_state_status == "DIRTY"
    }

    /// States that stop a merge whatever the reviews and checks say.
    pub(crate) fn obstacle(&self) -> Option<String> {
        let pr = &self.pull_request;
        if pr.is_in_merge_queue {
            Some("Already in the merge queue".into())
        } else if self.conflicting() {
            Some("Resolve merge conflicts".into())
        } else if pr.merge_state_status == "BEHIND" {
            Some(format!("Update branch from {}", pr.base_ref_name))
        } else {
            None
        }
    }

    /// Reviews, reported checks and threads that a branch rule waits for.
    fn unmet(&self, checks: &[Check], open_threads: bool) -> Vec<String> {
        let mut reasons = Vec::new();
        match self.decision() {
            Some("REVIEW_REQUIRED") => reasons.push("Approval required".to_owned()),
            Some("CHANGES_REQUESTED") => reasons.push("Changes requested".to_owned()),
            _ => {}
        }
        for check in checks.iter().filter(|c| c.required) {
            let why = match check.state {
                State::Passed | State::Skipped | State::Neutral => continue,
                State::Failed => "failed",
                State::Cancelled => "cancelled",
                State::Unknown => "unknown",
                _ => "pending",
            };
            reasons.push(format!("Required check {why} · {}", check.name));
            break;
        }
        if open_threads
            && self
                .rule()
                .is_some_and(|r| r.requires_conversation_resolution)
        {
            reasons.push("Resolve open threads".into());
        }
        reasons
    }

    /// Repository rules and permissions that no review, check or thread shows.
    pub(crate) fn policy(&self, checks: &[Check], open_threads: bool) -> Vec<String> {
        let pr = &self.pull_request;
        let mut reasons = Vec::new();
        if pr.merge_state_status == "BLOCKED" {
            if let Some(required) = self
                .rule()
                .and_then(|r| r.required_status_check_contexts.as_ref())
                && let Some(missing) = required
                    .iter()
                    .find(|name| !checks.iter().any(|c| &c.name == *name))
            {
                reasons.push(format!("Waiting for required check · {missing}"));
            } else if self.unmet(checks, open_threads).is_empty() {
                reasons.push("Branch rules unmet · o view on GitHub".into());
            }
        }
        match self.viewer_permission.as_deref() {
            Some("ADMIN" | "MAINTAIN" | "WRITE") => {}
            Some(_) => reasons.push("Write access required".into()),
            None => reasons.push("Cannot verify write access".into()),
        }
        if pr.is_merge_queue_enabled {
            reasons.push("Use the merge queue on GitHub".into());
        }
        reasons
    }

    pub(crate) fn methods(&self) -> Vec<Method> {
        let mut methods = Vec::new();
        if self.squash_merge_allowed {
            methods.push(Method::Squash);
        }
        if self.merge_commit_allowed && !self.rule().is_some_and(|r| r.requires_linear_history) {
            methods.push(Method::Merge);
        }
        if self.rebase_merge_allowed && self.pull_request.can_be_rebased {
            methods.push(Method::Rebase);
        }
        methods.sort_by_key(|m| Some(*m) != self.viewer_default_merge_method);
        methods
    }

    pub(crate) fn verdict(
        &self,
        details: &Details,
        checks: &[Check],
        open_threads: bool,
    ) -> Verdict {
        use Verdict::*;
        let pr = &self.pull_request;
        if pr.state == "MERGED" {
            return Merged;
        }
        if pr.state == "CLOSED" {
            return Closed;
        }
        if self.is_draft() {
            return Blocked("Draft · mark ready for review".into());
        }
        if pr.state != "OPEN"
            || self.head().len() != 40
            || !self.head().bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Unknown("Missing PR state or commit · r refresh".into());
        }
        if details.head.sha.as_deref() != Some(self.head()) || details.base.name != pr.base_ref_name
        {
            return Unknown("Head or base changed · r refresh".into());
        }
        if let Some(obstacle) = self.obstacle() {
            return Blocked(obstacle);
        }
        let mut reasons = self.unmet(checks, open_threads);
        reasons.extend(self.policy(checks, open_threads));
        if !reasons.is_empty() {
            return Blocked(reasons.join(" · "));
        }
        if pr.mergeable != "MERGEABLE" {
            return Unknown("GitHub is checking for conflicts".into());
        }
        let warning = match pr.merge_state_status.as_str() {
            "CLEAN" => None,
            "UNSTABLE" => Some(match checks.first().map(|c| c.state) {
                Some(State::Failed) => "Optional CI failed",
                Some(State::Cancelled) => "Optional CI cancelled",
                Some(state) if state.in_progress() => "Optional CI running",
                _ => "CI has not passed",
            }),
            "HAS_HOOKS" => Some("Server hooks will run"),
            _ => return Unknown("Waiting for GitHub · r refresh".into()),
        };
        if self.methods().is_empty() {
            return Blocked("No allowed merge method".into());
        }
        Ready(warning)
    }

    fn payload(&self, method: Method) -> Result<serde_json::Value> {
        ensure!(
            self.methods().contains(&method),
            "Merge method no longer available"
        );
        Ok(json!({"sha":self.head(), "merge_method":method.api_name()}))
    }

    pub(crate) fn submit(&self, pr: &Pr, method: Method) -> Result<Request> {
        let mut gh = Pr::gh();
        gh.arg(format!("repos/{}/pulls/{}/merge", pr.repo, pr.number));
        send(gh, "PUT", self.payload(method)?)
    }
}

pub(crate) fn confirm(raw: &str) -> Result<()> {
    #[derive(Deserialize)]
    struct Response {
        merged: bool,
        message: Option<String>,
    }
    let response: Response = serde_json::from_str(raw)?;
    ensure!(
        response.merged,
        "{}",
        response
            .message
            .as_deref()
            .unwrap_or("GitHub did not confirm the merge")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::checks;
    const DEMO: &str = include_str!("../demo-checks.json");

    #[test]
    fn only_a_known_eligible_state_allows_a_merge() -> Result<()> {
        let details = serde_json::from_str(include_str!("../demo.json"))?;
        let mut info = checks::parse(DEMO)?.merge;
        for (status, expected) in [
            ("CLEAN", Verdict::Ready(None)),
            ("HAS_HOOKS", Verdict::Ready(Some("Server hooks will run"))),
            ("BEHIND", Verdict::Blocked("Update branch from main".into())),
            ("DIRTY", Verdict::Blocked("Resolve merge conflicts".into())),
            (
                "BLOCKED",
                Verdict::Blocked("Branch rules unmet · o view on GitHub".into()),
            ),
            (
                "UNKNOWN",
                Verdict::Unknown("Waiting for GitHub · r refresh".into()),
            ),
            (
                "FUTURE",
                Verdict::Unknown("Waiting for GitHub · r refresh".into()),
            ),
        ] {
            info.pull_request.merge_state_status = status.into();
            assert_eq!(info.verdict(&details, &[], true), expected, "{status}");
        }
        info.pull_request.merge_state_status = "CLEAN".into();
        info.pull_request.mergeable = "CONFLICTING".into();
        assert!(matches!(
            info.verdict(&details, &[], false),
            Verdict::Blocked(_)
        ));
        info.pull_request.mergeable = "UNKNOWN".into();
        assert!(matches!(
            info.verdict(&details, &[], false),
            Verdict::Unknown(_)
        ));
        assert!(checks::parse(&DEMO.replacen("abc12345", "11111111", 1)).is_err());
        Ok(())
    }

    #[test]
    fn distinguish_required_checks_reviews_and_threads_from_optional_feedback() -> Result<()> {
        let details = serde_json::from_str(include_str!("../demo.json"))?;
        let checks::Report {
            mut merge,
            mut checks,
        } = checks::parse(DEMO)?;
        assert_eq!(
            merge.verdict(&details, &checks, true),
            Verdict::Ready(Some("Optional CI running"))
        );
        let pr = &mut merge.pull_request;
        pr.merge_state_status = "BLOCKED".into();
        pr.review_decision = Some("REVIEW_REQUIRED".into());
        pr.base_ref = Some(Base {
            branch_protection_rule: Some(Rule {
                requires_conversation_resolution: true,
                requires_linear_history: true,
                required_status_check_contexts: Some(vec!["coverage".into()]),
            }),
        });
        checks
            .first_mut()
            .ok_or_else(|| anyhow::anyhow!("missing check"))?
            .required = true;
        let Verdict::Blocked(reason) = merge.verdict(&details, &checks, true) else {
            anyhow::bail!("missing block")
        };
        for text in [
            "Approval required",
            "Required check pending · Unit tests · macOS",
            "Resolve open threads",
            "Waiting for required check · coverage",
        ] {
            assert!(reason.contains(text), "{reason}");
        }
        merge.pull_request.review_decision = Some("CHANGES_REQUESTED".into());
        if let Some(first) = checks.first_mut() {
            first.state = State::Failed;
        }
        assert!(
            matches!(merge.verdict(&details, &checks, false), Verdict::Blocked(s)
            if s.contains("Changes requested") && s.contains("Required check failed") && !s.contains("threads"))
        );
        assert!(!merge.methods().contains(&Method::Merge));
        Ok(())
    }

    #[test]
    fn method_and_commit_are_explicit_and_only_github_can_confirm() -> Result<()> {
        let mut info = checks::parse(DEMO)?.merge;
        info.viewer_default_merge_method = Some(Method::Rebase);
        assert_eq!(info.methods().first(), Some(&Method::Rebase));
        for (method, name) in [
            (Method::Merge, "merge"),
            (Method::Squash, "squash"),
            (Method::Rebase, "rebase"),
        ] {
            assert_eq!(
                info.payload(method)?,
                json!({"merge_method":name, "sha":"abc1234567890123456789012345678901234567"})
            );
        }
        info.pull_request.can_be_rebased = false;
        info.merge_commit_allowed = false;
        assert_eq!(info.methods(), [Method::Squash]);
        assert!(info.payload(Method::Merge).is_err());
        assert!(info.payload(Method::Rebase).is_err());
        assert!(confirm("{}").is_err());
        assert!(confirm(r#"{"merged":false,"message":"branch protected"}"#).is_err());
        confirm(r#"{"merged":true,"sha":"different-merge-commit"}"#)
    }
}
