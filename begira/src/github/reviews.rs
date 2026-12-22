use super::{Pr, Request, User, pages, send};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::LazyLock;

const QUERY: &str = r#"query Reviews($owner:String!, $repo:String!, $number:Int!, $endCursor:String) {
  repository(owner:$owner, name:$repo) {
    pullRequest(number:$number) {
      reviewThreads(first:50, after:$endCursor) {
        totalCount pageInfo { hasNextPage endCursor }
        nodes {
          id isResolved viewerCanResolve viewerCanUnresolve
          isOutdated subjectType path diffSide startLine line originalLine
          resolvedBy { login }
          origin: comments(first:1) { nodes { diffHunk } }
          comments(first:100) { totalCount nodes { id author { login } body state createdAt publishedAt } }
        }
      }
    }
  }
}"#;

// GitHub paginates these independently. A submitted review can have a
// body, inline threads, both, or neither. Only threads have resolution state.
const BODIES: &str = r#"query ReviewBodies($owner:String!, $repo:String!, $number:Int!, $endCursor:String) {
  repository(owner:$owner, name:$repo) {
    pullRequest(number:$number) {
      reviews(first:100, after:$endCursor) {
        totalCount pageInfo { hasNextPage endCursor }
        nodes { fullDatabaseId author { login } body state submittedAt }
      }
    }
  }
}"#;

fn approval_payload(commit: &str, comment: &str) -> Value {
    let mut payload = json!({"event": "APPROVE", "commit_id": commit});
    if !comment.trim().is_empty() {
        payload["body"] = Value::String(comment.to_owned());
    }
    payload
}

impl Pr {
    pub(crate) fn approve(&self, commit: &str, comment: &str) -> Result<Request> {
        let mut gh = Self::gh();
        gh.arg(format!("repos/{}/pulls/{}/reviews", self.repo, self.number));
        send(gh, "POST", approval_payload(commit, comment))
    }

    pub(crate) fn review_bodies(&self) -> Result<Request> {
        self.graphql(BODIES)
    }

    pub(crate) fn reviews(&self) -> Result<Request> {
        self.graphql(QUERY)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum Side {
    Left,
    Right,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Thread {
    pub(crate) id: String,
    pub(crate) is_resolved: bool,
    #[serde(default)]
    viewer_can_resolve: bool,
    #[serde(default)]
    viewer_can_unresolve: bool,
    pub(crate) resolved_by: Option<User>,
    pub(crate) is_outdated: bool,
    pub(crate) subject_type: String,
    pub(crate) path: String,
    pub(crate) diff_side: Side,
    pub(crate) line: Option<u64>,
    pub(crate) start_line: Option<u64>,
    pub(crate) original_line: Option<u64>,
    pub(crate) comments: Connection<Comment>,
    #[serde(default)]
    origin: Origin,
}

/// The code a thread was opened on, which a later push may have replaced.
#[derive(Debug, Default, Deserialize)]
struct Origin {
    nodes: Vec<Hunk>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hunk {
    diff_hunk: String,
}

/// GitHub leaves a thread unresolved after a push changes its lines. That
/// needs a different response from a comment on code that is still there.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Standing {
    Open,
    Outdated,
    Resolved,
}

impl Standing {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Open => "● Open",
            Self::Outdated => "◌ Outdated",
            Self::Resolved => "✓ Resolved",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ThreadAction {
    Resolve,
    Reopen,
}

impl ThreadAction {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Resolve => "Resolve",
            Self::Reopen => "Reopen",
        }
    }

    fn payload(self, id: &str) -> Value {
        let mutation = match self {
            Self::Resolve => "resolveReviewThread",
            Self::Reopen => "unresolveReviewThread",
        };
        let query = format!(
            "mutation($id: ID!) {{
                change: {mutation}(input: {{threadId: $id}}) {{
                    thread {{ id isResolved resolvedBy {{ login }} viewerCanResolve viewerCanUnresolve }}
                }}
            }}"
        );
        json!({"query":query, "variables":{"id":id}})
    }

    pub(crate) fn submit(self, id: &str) -> Result<Request> {
        let mut gh = Pr::gh();
        gh.arg("graphql");
        send(gh, "POST", self.payload(id))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Connection<T> {
    pub(crate) total_count: usize,
    pub(crate) nodes: Vec<T>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Comment {
    pub(crate) id: Option<String>,
    pub(crate) created_at: Option<String>,
    pub(crate) published_at: Option<String>,
    pub(crate) state: Option<String>,
    author: Option<User>,
    pub(crate) body: String,
}

impl Comment {
    pub(crate) fn author(&self) -> String {
        let login = self
            .author
            .as_ref()
            .map_or("ghost", |user| user.login.as_str());
        match login
            .trim_end_matches("[bot]")
            .to_ascii_lowercase()
            .as_str()
        {
            "coderabbitai" | "coderabbit" => "CodeRabbit".to_owned(),
            _ => format!("@{login}"),
        }
    }

    pub(crate) fn preview(&self) -> &str {
        let mut lines = self.body.lines().map(str::trim).filter(|l| !l.is_empty());
        let first = lines.next().unwrap_or_default();
        if self.author() == "CodeRabbit" && first.contains('·') {
            return lines.next().unwrap_or(first);
        }
        first
    }

    pub(super) fn prepare(&mut self) {
        if self.author() != "CodeRabbit" {
            return;
        }
        // Skip the duplicated agent instructions, but keep the proposed code.
        static DECORATIONS: LazyLock<Regex> = LazyLock::new(|| {
            // Keep the text of CodeRabbit severity badges in review summaries.
            Regex::new(concat!(
                r"(?is)<!--\s*ai-agent-prompt:start\s*-->.*?<!--\s*ai-agent-prompt:end\s*-->|",
                r#"<sub>\s*<picture>\s*(?:<source\b[^>]*>\s*)*<img\b[^>]*\balt="([^"]*)"[^>]*>\s*</picture>\s*</sub>|"#,
                r"<picture\b[^>]*>.*?</picture>|</?(?:details|summary|sub)\b[^>]*>|<!--.*?-->"
            )).expect("literal regex")
        });
        let decorated = DECORATIONS.replace_all(&self.body, "$1");
        let text = decorated.trim();
        self.body = match text.strip_prefix("** ") {
            Some(rest) => format!("**{rest}"),
            None => text.to_owned(),
        };
    }
}

impl Thread {
    pub(crate) fn standing(&self) -> Standing {
        match (self.is_resolved, self.is_outdated) {
            (true, _) => Standing::Resolved,
            (false, true) => Standing::Outdated,
            (false, false) => Standing::Open,
        }
    }

    /// The last lines of the original hunk end at the commented line.
    pub(crate) fn excerpt(&self, lines: usize) -> Vec<&str> {
        let hunk = self.origin.nodes.first().map(|h| h.diff_hunk.as_str());
        let mut tail = hunk
            .unwrap_or_default()
            .lines()
            .rev()
            .take_while(|line| !line.starts_with("@@ "))
            .take(lines)
            .collect::<Vec<_>>();
        tail.reverse();
        tail
    }

    pub(crate) fn action(&self) -> Option<ThreadAction> {
        match self.is_resolved {
            false if self.viewer_can_resolve => Some(ThreadAction::Resolve),
            true if self.viewer_can_unresolve => Some(ThreadAction::Reopen),
            _ => None,
        }
    }

    pub(crate) fn apply_change(&mut self, action: ThreadAction, raw: &str) -> Result<()> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Updated {
            id: String,
            is_resolved: bool,
            resolved_by: Option<User>,
            viewer_can_resolve: bool,
            viewer_can_unresolve: bool,
        }
        let mut response: Value = serde_json::from_str(raw)?;
        if let Some(error) = response.pointer("/errors/0") {
            anyhow::bail!("{}", error["message"].as_str().unwrap_or("GitHub error"));
        }
        let result: Updated = serde_json::from_value(
            response
                .pointer_mut("/data/change/thread")
                .context("Missing thread")?
                .take(),
        )?;
        ensure!(
            result.id == self.id && result.is_resolved == (action == ThreadAction::Resolve),
            "GitHub did not confirm the requested thread change"
        );
        self.is_resolved = result.is_resolved;
        self.resolved_by = result.resolved_by;
        self.viewer_can_resolve = result.viewer_can_resolve;
        self.viewer_can_unresolve = result.viewer_can_unresolve;
        Ok(())
    }

    pub(crate) fn change_in_demo(&mut self, action: ThreadAction) {
        self.is_resolved = action == ThreadAction::Resolve;
        self.resolved_by = self.is_resolved.then(|| User {
            login: "mira".into(),
        });
    }

    pub(crate) fn location(&self) -> String {
        if self.subject_type == "FILE" {
            return "File".into();
        }
        let Some(n) = self.line.or(self.original_line) else {
            return "No line".into();
        };
        let side = match self.diff_side {
            Side::Left => "−",
            Side::Right => "L",
        };
        if let Some(start) = self.start_line.filter(|&start| start < n) {
            format!("{side}{start}–{n}")
        } else {
            format!("{side}{n}")
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReviewBody {
    // GitHub returns BigInt as a string. Review IDs can exceed 32 bits.
    pub(crate) full_database_id: String,
    #[serde(flatten)]
    pub(crate) comment: Comment,
    state: String,
    submitted_at: Option<String>,
}

impl ReviewBody {
    pub(crate) fn verdict(&self) -> &'static str {
        match self.state.as_str() {
            "APPROVED" => "Approved",
            "CHANGES_REQUESTED" => "Changes requested",
            "DISMISSED" => "Dismissed",
            _ => "Commented",
        }
    }
}

fn connection<T: DeserializeOwned>(raw: &str, name: &str) -> Result<Vec<T>> {
    let path = format!("/data/repository/pullRequest/{name}");
    let mut items = Vec::new();
    let mut expected = None;
    for mut page in pages(raw)? {
        let value = page.pointer_mut(&path).context("Missing reviews")?.take();
        let data: Connection<T> = serde_json::from_value(value)?;
        ensure!(data.total_count <= 4000, "Too many reviews");
        ensure!(
            *expected.get_or_insert(data.total_count) == data.total_count,
            "Reviews changed while loading. Refresh to retry"
        );
        items.extend(data.nodes);
    }
    ensure!(
        Some(items.len()) == expected,
        "Incomplete GitHub review response"
    );
    Ok(items)
}

pub(crate) fn parse_bodies(raw: &str) -> Result<Vec<ReviewBody>> {
    let mut bodies = connection::<ReviewBody>(raw, "reviews")?;
    bodies.retain_mut(|review| {
        review.comment.prepare();
        review.submitted_at.is_some()
            && review.state != "PENDING"
            && !review.comment.body.trim().is_empty()
    });
    bodies.sort_by(|a, b| b.submitted_at.cmp(&a.submitted_at));
    Ok(bodies)
}

pub(crate) fn parse(raw: &str) -> Result<Vec<Thread>> {
    let mut threads = connection::<Thread>(raw, "reviewThreads")?;
    // Drafts have their own private review panel and are not public feedback.
    threads.retain_mut(|thread| {
        let comments = &mut thread.comments;
        let before = comments.nodes.len();
        comments
            .nodes
            .retain(|c| c.state.as_deref() != Some("PENDING"));
        comments.total_count = comments
            .total_count
            .saturating_sub(before - comments.nodes.len());
        before == 0 || !comments.nodes.is_empty()
    });
    for thread in &mut threads {
        for comment in &mut thread.comments.nodes {
            comment.prepare();
        }
    }
    Ok(threads)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_comments_are_not_counted_as_published_threads() -> Result<()> {
        let raw = include_str!("../demo-reviews.json")
            .replace(r#""id":"note2""#, r#""id":"note2","state":"PENDING""#)
            .replace(r#""id":"note1""#, r#""id":"note1","state":"PENDING""#);
        let threads = parse(&raw)?;
        assert_eq!(threads.len(), 2);
        let replies = &threads.first().context("missing thread")?.comments;
        assert_eq!(replies.total_count, 1);
        assert_eq!(replies.nodes.len(), 1);
        Ok(())
    }

    #[test]
    fn resolution_changes_only_after_github_confirms_the_id_and_state() -> Result<()> {
        let mut threads = parse(include_str!("../demo-reviews.json"))?;
        let t = threads.first_mut().context("missing thread")?;
        assert_eq!(t.action(), Some(ThreadAction::Resolve));
        let change = |id: &str, resolved: bool| {
            json!({"data":{"change":{"thread":{
                "id":id, "isResolved":resolved, "resolvedBy":resolved.then(||json!({"login":"devon"})),
                "viewerCanResolve":!resolved,"viewerCanUnresolve":resolved
            }}}})
        };
        let mut partial = change("thread0", true);
        partial["errors"] = json!([{"message":"Forbidden"}]);
        for invalid in [
            change("thread1", true),
            change("thread0", false),
            partial,
            Value::Null,
        ] {
            assert!(
                t.apply_change(ThreadAction::Resolve, &invalid.to_string())
                    .is_err()
            );
            assert!(!t.is_resolved && t.resolved_by.is_none());
        }
        for (action, mutation, resolved) in [
            (ThreadAction::Resolve, "resolveReviewThread", true),
            (ThreadAction::Reopen, "unresolveReviewThread", false),
        ] {
            assert_eq!(t.action(), Some(action));
            let payload = action.payload(&t.id);
            assert_eq!(payload.pointer("/variables/id"), Some(&json!("thread0")));
            let query = payload["query"].as_str().context("missing query")?;
            assert!(query.contains(&format!("change: {mutation}(input: {{threadId: $id}})")));
            t.apply_change(action, &change("thread0", resolved).to_string())?;
            assert_eq!(t.is_resolved, resolved);
            assert_eq!(t.resolved_by.is_some(), resolved);
        }
        t.viewer_can_resolve = false;
        assert_eq!(t.action(), None);
        Ok(())
    }

    #[test]
    fn approval_is_scoped_to_the_reviewed_commit_and_comment_is_optional() {
        let sha = "a".repeat(40);
        let mut expected = json!({"event":"APPROVE", "commit_id":sha});
        assert_eq!(approval_payload(&sha, "  "), expected);
        let comment = "Looks good.\n\n**Thanks!**";
        expected["body"] = json!(comment);
        assert_eq!(approval_payload(&sha, comment), expected);
    }

    #[test]
    fn keeps_bot_suggestions_and_removes_duplicate_prompt() {
        let mut c = Comment {
            author: Some(User { login: "coderabbitai[bot]".into() }),
            body:"<!-- generated -->\n**<picture>image</picture> Minor** · Performance\n\n**Check the cache first.**\n```suggestion\nlookup();\n```\n<!-- ai-agent-prompt:start -->hidden<!-- ai-agent-prompt:end -->".into(),
            ..Default::default()
        };
        c.prepare();
        assert_eq!(c.author(), "CodeRabbit");
        assert!(c.body.contains("**Minor** · Performance"));
        assert!(
            c.body.contains("lookup();")
                && !c.body.contains("hidden")
                && !c.body.contains("picture")
        );
        assert_eq!(c.preview(), "**Check the cache first.**");
    }

    #[test]
    fn only_submitted_review_text_is_listed_across_pages() -> Result<()> {
        let page = |nodes: Value| {
            json!({"data":{"repository":{"pullRequest":{"reviews":{
                "totalCount":5, "nodes":nodes
            }}}}})
        };
        let first = page(json!([
            {"fullDatabaseId":"1", "body":"  ", "state":"APPROVED", "submittedAt":"2026-01-01T10:00:00Z"},
            {"fullDatabaseId":"2", "body":"Looks good", "state":"APPROVED", "submittedAt":"2026-01-01T11:00:00Z"},
            {"fullDatabaseId":"3", "body":"Draft", "state":"PENDING", "submittedAt":null}
        ]));
        let second = page(json!([
            {"fullDatabaseId":"4", "author":{"login":"coderabbitai"}, "body":"<!-- bot -->", "state":"COMMENTED", "submittedAt":"2026-01-01T12:00:00Z"},
            {"fullDatabaseId":"6000000123", "author":{"login":"alex"}, "body":"Check the fallback", "state":"CHANGES_REQUESTED", "submittedAt":"2026-01-01T13:00:00Z"}
        ]));
        assert!(parse_bodies(&json!([first]).to_string()).is_err());
        let reviews = parse_bodies(&json!([first, second]).to_string())?;
        let [latest, earlier] = reviews.as_slice() else {
            anyhow::bail!("unexpected reviews")
        };
        assert_eq!(latest.full_database_id, "6000000123");
        assert_eq!(latest.comment.author(), "@alex");
        assert_eq!(latest.verdict(), "Changes requested");
        assert_eq!(earlier.verdict(), "Approved");
        Ok(())
    }

    #[test]
    fn review_summary_preserves_severity_badge_text() {
        let mut comment = Comment {
            author: Some(User {
                login: "coderabbitai".into(),
            }),
            body: r#"**Findings** · <sub><picture><img alt="Major" /></picture></sub> 2"#.into(),
            ..Default::default()
        };
        comment.prepare();
        assert_eq!(comment.body, "**Findings** · Major 2");
    }

    #[test]
    fn partial_review_pages_cannot_report_all_resolved() -> Result<()> {
        let make_page = |resolved| -> Value {
            json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"totalCount":2,"nodes":[
                {"id":"T1","path":"a","subjectType":"FILE","diffSide":"RIGHT","isResolved":resolved,"isOutdated":false,
                 "comments":{"totalCount":1,"nodes":[{"author":null,"body":"example"}]}}
            ]}}}}})
        };
        assert!(parse(&json!([make_page(true)]).to_string()).is_err());
        let all = parse(&json!([make_page(true), make_page(false)]).to_string())?;
        assert_eq!(all.iter().filter(|t| !t.is_resolved).count(), 1);
        Ok(())
    }
}
