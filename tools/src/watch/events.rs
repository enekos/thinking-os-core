use crate::watch::model::{Checks, Lifecycle, Pr, Review, Snapshot};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Merged,
    Approved,
    ChangesRequested,
    ChecksRed,
    ChecksGreen,
    Closed,
    ReviewRequested,
    IssueAssigned,
    IssueState,
    IssueDone,
    IssueUnblocked,
    IssuePriority,
    IssueCommented,
}

const KINDS: [Kind; 13] = [
    Kind::Merged,
    Kind::Approved,
    Kind::ChangesRequested,
    Kind::ChecksRed,
    Kind::ChecksGreen,
    Kind::Closed,
    Kind::ReviewRequested,
    Kind::IssueAssigned,
    Kind::IssueState,
    Kind::IssueDone,
    Kind::IssueUnblocked,
    Kind::IssuePriority,
    Kind::IssueCommented,
];

impl Kind {
    pub fn tag(self) -> &'static str {
        match self {
            Kind::Merged => "pr.merged",
            Kind::Approved => "pr.approved",
            Kind::ChangesRequested => "pr.changes_requested",
            Kind::ChecksRed => "pr.checks_red",
            Kind::ChecksGreen => "pr.checks_green",
            Kind::Closed => "pr.closed",
            Kind::ReviewRequested => "pr.review_requested",
            Kind::IssueAssigned => "issue.assigned",
            Kind::IssueState => "issue.state_changed",
            Kind::IssueDone => "issue.done",
            Kind::IssueUnblocked => "issue.unblocked",
            Kind::IssuePriority => "issue.priority_raised",
            Kind::IssueCommented => "issue.commented",
        }
    }

    pub fn parse(tag: &str) -> Option<Kind> {
        KINDS.into_iter().find(|k| {
            k.tag() == tag
                || k.tag()
                    .split_once('.')
                    .is_some_and(|(_, short)| short == tag)
        })
    }

    /// A recovery and a plain state move are timeline, not work.
    pub fn actionable(self) -> bool {
        !matches!(self, Kind::ChecksGreen | Kind::IssueState)
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.tag())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    GithubPr,
    GithubIssue,
    LinearIssue,
}

impl Source {
    pub fn tag(self) -> &'static str {
        match self {
            Self::GithubPr => "github_pr",
            Self::GithubIssue => "github_issue",
            Self::LinearIssue => "linear_issue",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    GithubReference,
    LinearAttachment,
    Title,
    Branch,
}

impl Evidence {
    pub fn tag(self) -> &'static str {
        match self {
            Self::GithubReference => "github_reference",
            Self::LinearAttachment => "linear_attachment",
            Self::Title => "title",
            Self::Branch => "branch",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueLink {
    pub id: String,
    pub evidence: Evidence,
    pub state: Option<String>,
}

impl fmt::Display for IssueLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.id)?;
        if let Some(state) = &self.state {
            write!(f, " ({state})")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub ts: String,
    pub kind: Kind,
    pub subject: String,
    pub source: Source,
    pub scope: String,
    pub issues: Vec<IssueLink>,
    pub title: String,
    pub url: String,
    pub detail: String,
}

impl Event {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.detail.is_empty() {
            parts.push(self.detail.clone());
        }
        parts.extend(self.issues.iter().map(ToString::to_string));
        parts.join(" · ")
    }

    pub fn slug(&self) -> String {
        self.subject
            .strip_prefix("gh:")
            .unwrap_or(&self.subject)
            .to_string()
    }

    fn of(ts: &str, kind: Kind, pr: &Pr, detail: String) -> Event {
        Event {
            ts: ts.to_string(),
            kind,
            subject: pr.id.clone(),
            source: Source::GithubPr,
            scope: pr.repo.clone(),
            issues: Vec::new(),
            title: pr.title.clone(),
            url: pr.url.clone(),
            detail,
        }
    }
}

pub struct Window {
    pub ts: String,
    pub merged_from: String,
    pub complete: bool,
}

fn joined(names: &[String]) -> String {
    names
        .iter()
        .map(|n| format!("@{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn diff(prev: &Snapshot, curr: &Snapshot, win: &Window) -> Vec<Event> {
    let mut out = Vec::new();
    for pr in curr.sorted() {
        let was = prev.prs.get(&pr.id);
        if pr.mine {
            let was_merged = was
                .map(|p| p.lifecycle == Lifecycle::Merged)
                .unwrap_or(false);
            if pr.lifecycle == Lifecycle::Merged && !was_merged {
                let detail = if pr.merged_by.is_empty() {
                    String::new()
                } else {
                    format!("merged by @{}", pr.merged_by)
                };
                out.push(Event::of(&win.ts, Kind::Merged, pr, detail));
            }
            let was_closed = was
                .map(|p| p.lifecycle == Lifecycle::Closed)
                .unwrap_or(false);
            if pr.lifecycle == Lifecycle::Closed && !was_closed {
                out.push(Event::of(
                    &win.ts,
                    Kind::Closed,
                    pr,
                    "closed unmerged".into(),
                ));
            }

            if pr.lifecycle == Lifecycle::Open {
                let was_review = was.map(|p| p.review).unwrap_or(Review::None);
                if pr.review != was_review {
                    match pr.review {
                        Review::Approved => out.push(Event::of(
                            &win.ts,
                            Kind::Approved,
                            pr,
                            joined(&pr.review_by),
                        )),
                        Review::ChangesRequested => out.push(Event::of(
                            &win.ts,
                            Kind::ChangesRequested,
                            pr,
                            joined(&pr.review_by),
                        )),
                        Review::None => {}
                    }
                }
                let was_checks = was.map(|p| p.checks).unwrap_or(Checks::Unknown);
                if pr.checks == Checks::Red && was_checks != Checks::Red {
                    out.push(Event::of(
                        &win.ts,
                        Kind::ChecksRed,
                        pr,
                        pr.failing.join(", "),
                    ));
                }
                if pr.checks == Checks::Green && was_checks == Checks::Red {
                    out.push(Event::of(&win.ts, Kind::ChecksGreen, pr, String::new()));
                }
            }
        } else if pr.review_requested_of_me
            && !was.map(|p| p.review_requested_of_me).unwrap_or(false)
        {
            out.push(Event::of(
                &win.ts,
                Kind::ReviewRequested,
                pr,
                format!("@{}", pr.author),
            ));
        }
    }

    if win.complete {
        for pr in prev.prs.values() {
            let gone = !curr.prs.contains_key(&pr.id);
            let watchable = pr.mine
                && pr.lifecycle == Lifecycle::Open
                && pr.updated.as_str() >= win.merged_from.as_str();
            if gone && watchable {
                out.push(Event::of(
                    &win.ts,
                    Kind::Closed,
                    pr,
                    "closed unmerged".into(),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::fixtures::{pr, snapshot};

    fn window() -> Window {
        Window {
            ts: "2026-09-16T10:04:00Z".into(),
            merged_from: "2026-09-02".into(),
            complete: true,
        }
    }

    fn kinds(events: &[Event]) -> Vec<Kind> {
        events.iter().map(|e| e.kind).collect()
    }

    #[test]
    fn a_merge_fires_once_and_names_who_merged() {
        let before = pr("join-com/data", 7276, "fix: THU-3461 anchor");
        let mut after = before.clone();
        after.lifecycle = Lifecycle::Merged;
        after.merged_by = "mergequeue".into();

        let first = diff(&snapshot(&[before]), &snapshot(&[after.clone()]), &window());
        assert_eq!(kinds(&first), vec![Kind::Merged]);
        assert_eq!(first[0].detail, "merged by @mergequeue");
        assert_eq!(first[0].subject, "gh:join-com/data#7276");

        let again = diff(&snapshot(&[after.clone()]), &snapshot(&[after]), &window());
        assert!(again.is_empty());
    }

    #[test]
    fn an_approval_and_a_later_change_request_both_fire() {
        let open = pr("join-com/data", 7277, "fix: salary conflict");
        let mut approved = open.clone();
        approved.review = Review::Approved;
        approved.review_by = vec!["mohammed-ali-1".into()];
        let events = diff(
            &snapshot(&[open]),
            &snapshot(&[approved.clone()]),
            &window(),
        );
        assert_eq!(kinds(&events), vec![Kind::Approved]);
        assert_eq!(events[0].detail, "@mohammed-ali-1");

        let mut blocked = approved.clone();
        blocked.review = Review::ChangesRequested;
        blocked.review_by = vec!["reviewer".into()];
        let events = diff(&snapshot(&[approved]), &snapshot(&[blocked]), &window());
        assert_eq!(kinds(&events), vec![Kind::ChangesRequested]);
    }

    #[test]
    fn checks_fire_on_the_transition_in_both_directions() {
        let green = pr("join-com/data", 7280, "feat: prompts");
        let mut red = green.clone();
        red.checks = Checks::Red;
        red.failing = vec!["ci/circleci: test".into()];

        let down = diff(
            &snapshot(std::slice::from_ref(&green)),
            &snapshot(std::slice::from_ref(&red)),
            &window(),
        );
        assert_eq!(kinds(&down), vec![Kind::ChecksRed]);
        assert_eq!(down[0].detail, "ci/circleci: test");

        let still = diff(
            &snapshot(&[red.clone()]),
            &snapshot(&[red.clone()]),
            &window(),
        );
        assert!(still.is_empty());

        let up = diff(&snapshot(&[red]), &snapshot(&[green]), &window());
        assert_eq!(kinds(&up), vec![Kind::ChecksGreen]);
        assert!(!up[0].kind.actionable());
    }

    #[test]
    fn a_pending_run_is_not_a_recovery() {
        let mut red = pr("join-com/data", 7280, "feat: prompts");
        red.checks = Checks::Red;
        let mut pending = red.clone();
        pending.checks = Checks::Pending;
        assert!(diff(&snapshot(&[red]), &snapshot(&[pending]), &window()).is_empty());
    }

    #[test]
    fn a_pr_that_vanishes_from_an_otherwise_complete_poll_was_closed() {
        let open = pr("join-com/data", 7100, "chore: obsolete");
        let events = diff(
            &snapshot(std::slice::from_ref(&open)),
            &snapshot(&[]),
            &window(),
        );
        assert_eq!(kinds(&events), vec![Kind::Closed]);

        let mut stale = open;
        stale.updated = "2026-01-04".into();
        assert!(diff(&snapshot(&[stale]), &snapshot(&[]), &window()).is_empty());
    }

    #[test]
    fn an_incomplete_poll_never_invents_a_close() {
        let open = pr("join-com/data", 7100, "chore: obsolete");
        let mut win = window();
        win.complete = false;
        assert!(diff(&snapshot(&[open]), &snapshot(&[]), &win).is_empty());
    }

    #[test]
    fn someone_elses_pr_only_produces_a_review_request() {
        let mut theirs = pr("join-com/frontend", 13400, "feat: their work");
        theirs.mine = false;
        theirs.author = "colleague".into();
        theirs.review_requested_of_me = true;
        theirs.checks = Checks::Red;
        theirs.review = Review::Approved;

        let events = diff(&snapshot(&[]), &snapshot(&[theirs.clone()]), &window());
        assert_eq!(kinds(&events), vec![Kind::ReviewRequested]);
        assert_eq!(events[0].detail, "@colleague");

        let again = diff(
            &snapshot(&[theirs.clone()]),
            &snapshot(&[theirs]),
            &window(),
        );
        assert!(again.is_empty());
    }

    #[test]
    fn a_merged_pr_stops_being_graded_on_review_and_checks() {
        let mut before = pr("join-com/data", 7276, "fix: anchor");
        before.checks = Checks::Red;
        let mut after = before.clone();
        after.lifecycle = Lifecycle::Merged;
        after.checks = Checks::Green;
        after.review = Review::Approved;
        assert_eq!(
            kinds(&diff(&snapshot(&[before]), &snapshot(&[after]), &window())),
            vec![Kind::Merged]
        );
    }

    #[test]
    fn database_accepts_every_canonical_tag_and_preserves_text() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        for kind in KINDS {
            let source = if kind.tag().starts_with("pr.") {
                Source::GithubPr
            } else {
                Source::LinearIssue
            };
            let title = "fix:\tfirst\nline → ✓";
            let back: String = db
                .query_row(
                    "INSERT INTO events(observed_at,source,kind,subject_id,title,url,detail)
                 VALUES ('2026-11-30T12:34:56Z',?1,?2,'subject',?3,'','') RETURNING title",
                    rusqlite::params![source.tag(), kind.tag(), title],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(back, title);
        }
    }
}
