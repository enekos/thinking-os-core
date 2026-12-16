//! Draft inline comments belong to one GitHub pending review. Never send an
//! event on creation, or attach a comment using just a pull request ID.
use super::{Details, Pr, Request, pages, reviews::Side, send};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

const REVIEW: &str = r#"fragment Draft on PullRequestReview {
  id state viewerDidAuthor body commit { oid }
  comments(first:100) { totalCount nodes { id path line originalLine diffHunk body } }
}"#;

const QUERY: &str = r#"query PendingReview($owner:String!, $repo:String!, $number:Int!) {
  repository(owner:$owner, name:$repo) {
    pullRequest(number:$number) {
      id state headRefOid baseRefName viewerDidAuthor
      pending: reviews(first:1, states:[PENDING]) { totalCount nodes { ...Draft } }
    }
  }
}"#;

impl Pr {
    pub(crate) fn draft(&self) -> Result<Request> {
        self.graphql(&format!("{QUERY}\n{REVIEW}"))
    }
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct List<T> {
    total_count: usize,
    nodes: Vec<T>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Commit {
    oid: String,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Note {
    id: String,
    pub(crate) path: String,
    pub(crate) line: Option<u64>,
    pub(crate) original_line: Option<u64>,
    diff_hunk: Option<String>,
    pub(crate) body: String,
}

impl Note {
    pub(crate) fn excerpt(&self) -> Option<&str> {
        self.diff_hunk.as_deref()?.lines().next_back()
    }

    pub(crate) fn matches(&self, path: &str, line: u64, side: Side) -> bool {
        self.line == Some(line)
            && self.path == path
            && self
                .excerpt()
                .is_some_and(|code| code.starts_with('-') == (side == Side::Left))
    }
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Review {
    id: String,
    state: String,
    viewer_did_author: bool,
    body: String,
    commit: Option<Commit>,
    comments: List<Note>,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    id: String,
    state: String,
    head_ref_oid: String,
    base_ref_name: String,
    pub(crate) viewer_did_author: bool,
    pending: List<Review>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Event {
    Comment,
    Approve,
    RequestChanges,
}

impl Event {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Comment => "Comment",
            Self::Approve => "Approve",
            Self::RequestChanges => "Request changes",
        }
    }

    fn states(self) -> (&'static str, &'static str) {
        match self {
            Self::Comment => ("COMMENT", "COMMENTED"),
            Self::Approve => ("APPROVE", "APPROVED"),
            Self::RequestChanges => ("REQUEST_CHANGES", "CHANGES_REQUESTED"),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Action {
    Add { path: String, line: u64, side: Side },
    Submit(Event),
}

impl Snapshot {
    pub(crate) fn parse(raw: &str) -> Result<Self> {
        let mut pages = pages(raw)?;
        ensure!(pages.len() == 1, "Unexpected pending review response");
        let value = pages
            .first_mut()
            .and_then(|p| p.pointer_mut("/data/repository/pullRequest"))
            .context("Missing review details")?
            .take();
        let data: Self = serde_json::from_value(value)?;
        ensure!(
            data.pending.total_count == data.pending.nodes.len() && data.pending.total_count <= 1,
            "Cannot identify one pending review"
        );
        if let Some(review) = data.review() {
            ensure!(
                review.state == "PENDING" && review.viewer_did_author,
                "Cannot verify pending review owner"
            );
        }
        Ok(data)
    }

    pub(crate) fn demo() -> Self {
        Self {
            id: "demo".into(),
            state: "OPEN".into(),
            base_ref_name: "main".into(),
            head_ref_oid: "abc1234567890123456789012345678901234567".into(),
            viewer_did_author: false,
            pending: List {
                total_count: 0,
                nodes: vec![],
            },
        }
    }

    fn review(&self) -> Option<&Review> {
        self.pending.nodes.first()
    }

    pub(crate) fn count(&self) -> Option<usize> {
        self.review().map(|r| r.comments.total_count)
    }

    pub(crate) fn notes(&self) -> &[Note] {
        self.review().map_or(&[], |r| r.comments.nodes.as_slice())
    }

    pub(crate) fn summary(&self) -> &str {
        self.review().map_or("", |r| r.body.as_str())
    }

    pub(crate) fn check(&self, info: &Details) -> Result<()> {
        ensure!(
            self.state == "OPEN" && info.state == "open" && !info.merged,
            "Only open PRs can be reviewed"
        );
        ensure!(
            self.head_ref_oid.len() == 40
                && self.head_ref_oid.bytes().all(|b| b.is_ascii_hexdigit())
                && info.head.sha.as_ref() == Some(&self.head_ref_oid)
                && info.base.name == self.base_ref_name,
            "Head or base changed · r refresh"
        );
        if let Some(review) = self.review() {
            ensure!(
                review
                    .commit
                    .as_ref()
                    .is_some_and(|c| c.oid == self.head_ref_oid),
                "Review is on an older commit · o GitHub"
            );
            ensure!(
                review.comments.total_count == review.comments.nodes.len(),
                "Incomplete review · o GitHub"
            );
        }
        Ok(())
    }

    fn payload(&self, action: &Action, body: &str) -> Result<Value> {
        let (query, input) = match action {
            Action::Add { path, line, side } => {
                ensure!(!body.trim().is_empty(), "Write a comment first");
                ensure!(
                    !path.is_empty() && *line > 0 && i32::try_from(*line).is_ok(),
                    "Invalid diff location"
                );
                ensure!(
                    self.notes().len() < 100,
                    "Review has 100 comments · submit it first"
                );
                let side = match side {
                    Side::Left => "LEFT",
                    Side::Right => "RIGHT",
                };
                let mut thread = json!({"path":path,"line":line,"side":side,"body":body});
                if let Some(review) = self.review() {
                    thread["pullRequestReviewId"] = json!(review.id);
                    (
                        format!(
                            r#"mutation Append($input:AddPullRequestReviewThreadInput!) {{
                       addPullRequestReviewThread(input:$input) {{
                         thread {{ comments(first:1) {{ nodes {{ pullRequestReview {{ ...Draft }} }} }} }}
                       }}
                    }} {REVIEW}"#
                        ),
                        thread,
                    )
                } else {
                    (
                        format!(
                            r#"mutation Start($input:AddPullRequestReviewInput!) {{
                       addPullRequestReview(input:$input) {{ pullRequestReview {{ ...Draft }} }}
                    }} {REVIEW}"#
                        ),
                        json!({"pullRequestId":self.id,"commitOID":self.head_ref_oid,"threads":[thread]}),
                    )
                }
            }
            Action::Submit(event) => {
                let review = self.review().context("No pending review")?;
                ensure!(
                    !self.viewer_did_author || *event == Event::Comment,
                    "Use Comment on your own PR"
                );
                ensure!(
                    *event != Event::RequestChanges || !body.trim().is_empty(),
                    "Add a summary to request changes"
                );
                let mut input = json!({"pullRequestReviewId":review.id,"event":event.states().0});
                if !body.trim().is_empty() {
                    input["body"] = json!(body);
                }
                (
                    r#"mutation Submit($input:SubmitPullRequestReviewInput!) {
                   submitPullRequestReview(input:$input) { pullRequestReview { id state } }
                }"#
                    .to_owned(),
                    input,
                )
            }
        };
        Ok(json!({"query":query,"variables":{"input":input}}))
    }

    fn verified_payload(&self, fresh: &str, action: &Action, body: &str) -> Result<Value> {
        ensure!(
            &Self::parse(fresh)? == self,
            "PR or pending review changed · r refresh"
        );
        self.payload(action, body)
    }

    pub(crate) fn write(&self, fresh: &str, action: &Action, body: &str) -> Result<Request> {
        let mut gh = Pr::gh();
        gh.arg("graphql");
        send(gh, "POST", self.verified_payload(fresh, action, body)?)
    }

    pub(crate) fn apply(&mut self, action: &Action, body: &str, raw: &str) -> Result<()> {
        let mut data: Value = serde_json::from_str(raw)?;
        ensure!(
            data.pointer("/errors/0").is_none(),
            "GitHub returned a review error"
        );
        match action {
            Action::Add {
                path: expected,
                line,
                ..
            } => {
                let path = if self.review().is_some() {
                    "/data/addPullRequestReviewThread/thread/comments/nodes/0/pullRequestReview"
                } else {
                    "/data/addPullRequestReview/pullRequestReview"
                };
                let review: Review = serde_json::from_value(
                    data.pointer_mut(path)
                        .context("Missing pending review")?
                        .take(),
                )?;
                ensure!(
                    review.state == "PENDING"
                        && review.viewer_did_author
                        && review
                            .commit
                            .as_ref()
                            .is_some_and(|c| c.oid == self.head_ref_oid)
                        && self.review().is_none_or(|old| old.id == review.id)
                        && review.comments.total_count == self.notes().len() + 1
                        && review.comments.nodes.len() == review.comments.total_count
                        && review
                            .comments
                            .nodes
                            .iter()
                            .any(|note| &note.path == expected
                                && note.line.or(note.original_line) == Some(*line)
                                && note.body.trim() == body.trim()
                                && !self.notes().iter().any(|old| old.id == note.id)),
                    "GitHub did not confirm the pending comment"
                );
                self.pending = List {
                    total_count: 1,
                    nodes: vec![review],
                };
            }
            Action::Submit(event) => {
                let review = self.review().context("No pending review")?;
                let result = data
                    .pointer("/data/submitPullRequestReview/pullRequestReview")
                    .context("Missing review")?;
                ensure!(
                    result["id"] == review.id && result["state"] == event.states().1,
                    "GitHub did not confirm submission"
                );
                self.pending.nodes.clear();
                self.pending.total_count = 0;
            }
        }
        Ok(())
    }

    pub(crate) fn simulate(&mut self, action: &Action, body: &str, excerpt: &str) -> Result<()> {
        self.payload(action, body)?;
        match action {
            Action::Add { path, line, .. } => {
                if self.review().is_none() {
                    self.pending.nodes.push(Review {
                        id: "demo".into(),
                        state: "PENDING".into(),
                        viewer_did_author: true,
                        body: String::new(),
                        commit: Some(Commit {
                            oid: self.head_ref_oid.clone(),
                        }),
                        comments: List {
                            total_count: 0,
                            nodes: vec![],
                        },
                    });
                    self.pending.total_count = 1;
                }
                let notes = &mut self
                    .pending
                    .nodes
                    .first_mut()
                    .context("No demo review")?
                    .comments;
                notes.total_count += 1;
                notes.nodes.push(Note {
                    id: notes.total_count.to_string(),
                    path: path.clone(),
                    line: Some(*line),
                    original_line: None,
                    diff_hunk: Some(excerpt.to_owned()),
                    body: body.into(),
                });
            }
            Action::Submit(_) => {
                self.pending.nodes.clear();
                self.pending.total_count = 0;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HEAD: &str = "abc1234567890123456789012345678901234567";

    fn read(reviews: Vec<Value>) -> String {
        json!([{"data":{"repository":{"pullRequest":{
            "id":"pr1","headRefOid":HEAD,"baseRefName":"main","state":"OPEN","viewerDidAuthor":false,
            "pending":{"totalCount":reviews.len(),"nodes":reviews}
        }}}}]).to_string()
    }
    fn pending(notes: Vec<Value>) -> Value {
        json!({"id":"review1","commit":{"oid":HEAD},"state":"PENDING","body":"","viewerDidAuthor":true,
            "comments":{"totalCount":notes.len(),"nodes":notes}})
    }

    #[test]
    fn start_resume_append_and_submit_share_one_private_review() -> Result<()> {
        let mut data = Snapshot::parse(&read(vec![]))?;
        let first = Action::Add {
            path: "src/lib.rs".into(),
            side: Side::Left,
            line: 12,
        };
        let second = Action::Add {
            path: "test.rs".into(),
            side: Side::Right,
            line: 28,
        };
        let submit = Action::Submit(Event::Comment);
        assert!(data.payload(&submit, "").is_err());
        assert!(data.payload(&first, " ").is_err());
        let start = data.payload(&first, "Why remove this?")?;
        assert_eq!(
            start["variables"]["input"],
            json!({"pullRequestId":"pr1","commitOID":HEAD,"threads":[{
                "path":"src/lib.rs","line":12,"side":"LEFT","body":"Why remove this?"
            }]})
        );
        let one = json!({"id":"note1","path":"src/lib.rs","line":12,"body":"Why remove this?"});
        let review = pending(vec![one.clone()]);
        let saved = json!({"data":{"addPullRequestReview":{"pullRequestReview":review}}});
        data.apply(&first, "Why remove this?", &saved.to_string())?;
        let mut resumed = Snapshot::parse(&read(vec![review]))?;
        assert_eq!(resumed, data);
        let append = resumed.payload(&second, "Add a test")?;
        assert_eq!(
            append["variables"]["input"],
            json!({"pullRequestReviewId":"review1",
            "path":"test.rs","line":28,"side":"RIGHT","body":"Add a test"})
        );
        let two = json!({"id":"note2","path":"test.rs","line":28,"body":"Add a test"});
        let added = json!({"data":{"addPullRequestReviewThread":{"thread":{"comments":{"nodes":[
            {"pullRequestReview":pending(vec![one,two])}
        ]}}}}});
        resumed.apply(&second, "Add a test", &added.to_string())?;
        assert_eq!(resumed.count(), Some(2));
        assert_eq!(
            resumed.payload(&submit, "")?["variables"]["input"],
            json!({"pullRequestReviewId":"review1","event":"COMMENT"})
        );
        assert!(
            resumed
                .payload(&Action::Submit(Event::RequestChanges), "")
                .is_err()
        );
        for (verdict, event) in [
            (Event::Approve, "APPROVE"),
            (Event::RequestChanges, "REQUEST_CHANGES"),
        ] {
            let payload = resumed.payload(&Action::Submit(verdict), "Summary")?;
            assert_eq!(
                payload["variables"]["input"],
                json!({"pullRequestReviewId":"review1","event":event,"body":"Summary"})
            );
        }
        let response = json!({"data":{"submitPullRequestReview":{"pullRequestReview":{"id":"review1","state":"COMMENTED"}}}});
        assert!(
            resumed
                .apply(
                    &submit,
                    "",
                    &response.to_string().replace("review1", "other")
                )
                .is_err()
        );
        assert_eq!(resumed.count(), Some(2));
        resumed.apply(&submit, "", &response.to_string())?;
        assert_eq!(resumed.count(), None);
        Ok(())
    }

    #[test]
    fn stale_incomplete_and_foreign_drafts_are_never_submitted() -> Result<()> {
        let details = serde_json::from_str(include_str!("../demo.json"))?;
        let mut review = pending(vec![]);
        review["viewerDidAuthor"] = json!(false);
        assert!(Snapshot::parse(&read(vec![review.clone()])).is_err());
        review["viewerDidAuthor"] = json!(true);
        review["comments"]["totalCount"] = json!(1);
        assert!(
            Snapshot::parse(&read(vec![review.clone()]))?
                .check(&details)
                .is_err()
        );
        review["comments"]["totalCount"] = json!(0);
        review["commit"]["oid"] = json!("old");
        assert!(
            Snapshot::parse(&read(vec![review]))?
                .check(&details)
                .is_err()
        );
        let original = read(vec![pending(vec![])]);
        let mut data = Snapshot::parse(&original)?;
        data.check(&details)?;
        let submit = Action::Submit(Event::Comment);
        for fresh in [
            original.replace("review1", "review2"),
            original.replace(HEAD, "new"),
            read(vec![]),
        ] {
            assert!(data.verified_payload(&fresh, &submit, "").is_err());
        }
        assert!(
            data.apply(&submit, "", r#"{"errors":[{"message":"Denied"}]}"#)
                .is_err()
        );
        assert_eq!(data.count(), Some(0));
        data.viewer_did_author = true;
        assert!(data.payload(&Action::Submit(Event::Approve), "").is_err());
        Ok(())
    }
}
