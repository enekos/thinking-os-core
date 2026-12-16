//! A confirmed action always has a fixed destination, even if another
//! GitHub client changes the draft flag while the panel is open.
use super::{Details, Pr, Request, send};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Readiness {
    Draft,
    Ready,
}

impl Readiness {
    pub(crate) fn is_draft(self) -> bool {
        self == Self::Draft
    }

    fn payload(self, id: &str) -> Value {
        let operation = match self {
            Self::Draft => "convertPullRequestToDraft",
            Self::Ready => "markPullRequestReadyForReview",
        };
        json!({
            "query": format!("mutation($id:ID!) {{ change: {operation}(input:{{pullRequestId:$id}}) {{ pullRequest {{ id state isDraft }} }} }}"),
            "variables": {"id": id}
        })
    }

    fn check(self, pr: &Pr, shown: &Details, raw: &str) -> Result<Value> {
        let latest: Value = serde_json::from_str(raw)?;
        let id = shown
            .node_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .context("Missing PR ID · refresh")?;
        ensure!(
            latest["node_id"] == id
                && latest["number"] == pr.number.get()
                && latest["state"] == "open"
                && latest["merged"] == false
                && latest["draft"] == !self.is_draft()
                && shown.draft != self.is_draft(),
            "PR status changed · cancel and refresh"
        );
        ensure!(
            shown
                .head
                .sha
                .as_ref()
                .is_some_and(|sha| !sha.is_empty() && latest["head"]["sha"] == *sha),
            "New commit · cancel and refresh"
        );
        Ok(self.payload(id))
    }

    pub(crate) fn submit(self, pr: &Pr, shown: &Details, raw: &str) -> Result<Request> {
        let payload = self.check(pr, shown, raw)?;
        let mut gh = Pr::gh();
        gh.arg("graphql");
        send(gh, "POST", payload)
    }

    pub(crate) fn confirm(self, shown: &mut Details, raw: &str) -> Result<()> {
        let result: Value = serde_json::from_str(raw)?;
        let updated = &result["data"]["change"]["pullRequest"];
        ensure!(
            result
                .get("errors")
                .is_none_or(|errors| errors.as_array().is_some_and(Vec::is_empty))
                && shown
                    .node_id
                    .as_ref()
                    .is_some_and(|id| updated["id"] == *id)
                && updated["state"] == "OPEN"
                && updated["isDraft"] == self.is_draft(),
            "Status unconfirmed · check GitHub before retrying"
        );
        shown.draft = self.is_draft();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_requires_the_same_open_pr_head_and_confirmed_destination() -> Result<()> {
        let pr = Pr::parse("acme/harbor#182")?;
        let mut shown: Details = serde_json::from_str(include_str!("../demo.json"))?;
        shown.node_id = Some("PR_1".into());
        for (target, operation) in [
            (Readiness::Draft, "convertPullRequestToDraft"),
            (Readiness::Ready, "markPullRequestReadyForReview"),
        ] {
            let draft = target.is_draft();
            let latest = json!({"node_id":"PR_1","number":182,"state":"open","merged":false,"draft":!draft,"head":{"sha":shown.head.sha}});
            let payload = target.check(&pr, &shown, &latest.to_string())?;
            assert!(
                payload["query"]
                    .as_str()
                    .is_some_and(|s| s.contains(operation))
            );
            assert_eq!(payload["variables"]["id"], "PR_1");
            for (field, value) in [
                ("node_id", json!("PR_2")),
                ("number", json!(183)),
                ("state", json!("closed")),
                ("merged", json!(true)),
                ("draft", json!(draft)),
                ("draft", Value::Null),
                ("head", json!({"sha":"different"})),
            ] {
                let mut stale = latest.clone();
                stale[field] = value;
                assert!(target.check(&pr, &shown, &stale.to_string()).is_err());
            }
            let success = json!({"data":{"change":{"pullRequest":{"id":"PR_1","state":"OPEN","isDraft":draft}}}});
            let mut denied = success.clone();
            denied["errors"] = json!([{"message":"Forbidden"}]);
            let mut mismatch = success.clone();
            mismatch["data"]["change"]["pullRequest"]["isDraft"] = json!(!draft);
            let mut other = success.clone();
            other["data"]["change"]["pullRequest"]["id"] = json!("PR_2");
            for bad in [denied, mismatch, other, Value::Null] {
                assert!(target.confirm(&mut shown, &bad.to_string()).is_err());
                assert_ne!(shown.draft, draft);
            }
            target.confirm(&mut shown, &success.to_string())?;
            assert_eq!(shown.draft, draft);
        }
        Ok(())
    }
}
