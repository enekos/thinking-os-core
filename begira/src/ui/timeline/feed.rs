use super::*;
use crate::github::{
    reviews::Comment,
    timeline::{Commit, Item, Review},
};
use std::collections::HashMap;

#[derive(Debug)]
pub(super) enum Kind<'a> {
    Commit(&'a Commit),
    General(&'a Comment),
    Review(&'a Review, Option<(usize, &'a ReviewBody)>),
    Inline {
        thread: &'a Thread,
        index: usize,
        comment: &'a Comment,
        reply: bool,
    },
}

#[derive(Debug)]
pub(super) struct Entry<'a> {
    pub id: &'a str,
    pub time: &'a str,
    pub kind: Kind<'a>,
}

impl Entry<'_> {
    pub fn target(&self) -> Option<ReviewTarget> {
        match self.kind {
            Kind::Inline { index, .. } => Some(ReviewTarget::Thread(index)),
            Kind::Review(_, Some((index, _))) => Some(ReviewTarget::Body(index)),
            _ => None,
        }
    }

    pub fn open_root(&self) -> bool {
        matches!(self.kind, Kind::Inline {thread, reply: false, ..} if !thread.is_resolved)
    }

    pub fn text(&self, preview: bool) -> &str {
        let comment = match self.kind {
            Kind::Commit(c) => return &c.message,
            Kind::General(c) | Kind::Inline { comment: c, .. } => c,
            Kind::Review(_, Some((_, b))) => &b.comment,
            Kind::Review(_, None) => return "Review submitted without a summary",
        };
        if preview {
            comment.preview()
        } else {
            &comment.body
        }
    }
}

#[derive(Debug)]
pub(super) struct Feed<'a> {
    pub entries: Vec<Entry<'a>>,
    pub history: Option<&'a History>,
    pub info: Option<&'a Details>,
    pub open: usize,
    pub resolved: usize,
    pub warning: Option<&'static str>,
}

impl<'a> Feed<'a> {
    pub fn new(data: &'a PullData, stale: bool) -> Self {
        let mut entries = Vec::new();
        let info = match &data.details {
            Load::Ready(info) => Some(info),
            _ => None,
        };
        let history = match &data.timeline {
            Some(Load::Ready(h)) => Some(h),
            _ => None,
        };
        let bodies: HashMap<_, _> = data
            .bodies
            .items()
            .iter()
            .enumerate()
            .map(|(i, b)| (b.full_database_id.as_str(), (i, b)))
            .collect();
        if let Some(h) = history {
            for item in &h.items {
                entries.push(match item {
                    Item::PullRequestCommit { commit: c } => Entry {
                        id: &c.oid,
                        time: &c.committed_date,
                        kind: Kind::Commit(c),
                    },
                    Item::IssueComment { comment: c } => Entry {
                        id: c.id.as_deref().unwrap_or_default(),
                        time: c.created_at.as_deref().unwrap_or_default(),
                        kind: Kind::General(c),
                    },
                    Item::PullRequestReview(r) => Entry {
                        id: &r.full_database_id,
                        time: r.submitted_at.as_deref().unwrap_or_default(),
                        kind: Kind::Review(r, bodies.get(r.full_database_id.as_str()).copied()),
                    },
                });
            }
        }
        let mut partial = false;
        let threads = data.reviews.items();
        for (index, t) in threads.iter().enumerate() {
            partial |= t.comments.total_count != t.comments.nodes.len();
            for (j, c) in t.comments.nodes.iter().enumerate() {
                entries.push(Entry {
                    id: c.id.as_deref().unwrap_or(&t.id),
                    time: c
                        .published_at
                        .as_deref()
                        .or(c.created_at.as_deref())
                        .unwrap_or_default(),
                    kind: Kind::Inline {
                        thread: t,
                        index,
                        comment: c,
                        reply: j > 0,
                    },
                });
            }
        }
        // All dates come from GitHub GraphQL as UTC ISO 8601.
        entries.sort_by(|a, b| b.time.cmp(a.time));
        let open = threads.iter().filter(|t| !t.is_resolved).count();
        let warning = if stale {
            Some("Cached data · r retry")
        } else if matches!(data.timeline, Some(Load::Error(_))) {
            Some("Timeline unavailable · r retry")
        } else if matches!(data.reviews, Load::Error(_)) {
            Some("Threads unavailable · r retry")
        } else if matches!(data.bodies, Load::Error(_)) {
            Some("Review text unavailable · r retry")
        } else if matches!(data.details, Load::Error(_)) {
            Some("PR details unavailable · r retry")
        } else if let (Some(h), Some(d), Load::Ready(_), Load::Ready(_)) =
            (history, info, &data.reviews, &data.bodies)
        {
            if Some(&h.head) != d.head.sha.as_ref() {
                Some("Head changed · r refresh")
            } else if partial || !h.complete {
                Some("Partial history · o GitHub")
            } else {
                None
            }
        } else {
            Some("Loading timeline…")
        };
        Self {
            entries,
            history,
            info,
            open,
            resolved: threads.len() - open,
            warning,
        }
    }

    pub fn reviewers(&self) -> Vec<&Review> {
        let (Some(h), Some(info)) = (self.history, self.info) else {
            return Vec::new();
        };
        h.reviewers(info.user.as_ref().map_or("", |u| u.login.as_str()))
    }

    pub fn summary(&self) -> String {
        if let Some(warning) = self.warning {
            return warning.into();
        }
        let (Some(h), Some(info)) = (self.history, self.info) else {
            return String::new();
        };
        let mut text = match self.reviewers().first() {
            Some(r) => format!("{} · @{}", h.since(r), r.human().unwrap_or_default()),
            None => "No human review yet".into(),
        };
        if !info.requested_reviewers.is_empty() {
            text = format!(
                "Requested {}  ·  {text}",
                info.requested_reviewers
                    .iter()
                    .map(|u| format!("@{}", u.login))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        text
    }
}
