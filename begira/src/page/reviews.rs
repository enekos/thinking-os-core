use super::{BLUE, Click, GOLD, GREEN, MUTED, PANEL, Page, ReviewTarget, Reviews, VIOLET, clean};
use crate::github::reviews::{Side, Thread};
use crate::theme::{
    OLD_BODY, OLD_HEAD, OPEN_BODY, OPEN_HEAD, RESOLVED_BODY, RESOLVED_HEAD, REVIEW_BODY,
};
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use std::collections::HashMap;

type Anchor = Option<(Side, u64)>;

pub(super) struct ReviewIndex<'a> {
    threads: &'a [Thread],
    anchors: HashMap<&'a str, HashMap<Anchor, Vec<usize>>>,
    expanded: Option<usize>,
}

impl<'a> ReviewIndex<'a> {
    pub(super) fn new(threads: &'a [Thread], expanded: Option<usize>) -> Self {
        let mut index = Self {
            threads,
            anchors: HashMap::new(),
            expanded,
        };
        for (i, t) in threads.iter().enumerate() {
            if t.is_outdated {
                continue;
            }
            let key = match (t.subject_type.as_str(), t.line) {
                ("FILE", _) => None,
                ("LINE", Some(n)) => Some((t.diff_side, n)),
                _ => continue,
            };
            index
                .anchors
                .entry(&t.path)
                .or_default()
                .entry(key)
                .or_default()
                .push(i);
        }
        index
    }
}

impl Page {
    pub(super) fn review_bodies(&mut self, feedback: &Reviews<'_>) {
        const PREVIEW_ROWS: usize = 6;
        if feedback.bodies.is_empty() {
            return;
        }
        self.rows
            .push(Line::from("PR reviews".fg(super::INK).bold()));
        for (i, review) in feedback.bodies.iter().enumerate() {
            self.body_rows.push(self.rows.len());
            let target = ReviewTarget::Body(i);
            self.actions.insert(self.rows.len(), Click::Review(target));
            let name = clean(&review.comment.author());
            let accent = if name == "CodeRabbit" { VIOLET } else { BLUE };
            self.wrap(
                Line::from(vec![
                    format!("┌ {name}").fg(accent).bold(),
                    format!("  {}", review.verdict()).fg(MUTED),
                ])
                .bg(PANEL),
            );
            let mut body = Self {
                width: self.width.saturating_sub(3).max(1),
                ..Default::default()
            };
            body.markdown(&review.comment.body);
            let truncated = feedback.expanded != Some(target) && body.rows.len() > PREVIEW_ROWS;
            if truncated {
                body.rows.truncate(PREVIEW_ROWS);
                body.rows
                    .push(Line::from("…  c to open full review".fg(MUTED)));
                self.actions
                    .insert(self.rows.len() + PREVIEW_ROWS, Click::Review(target));
            }
            self.review_card(body, accent, REVIEW_BODY);
        }
        self.rows.push(Line::default());
    }

    pub(super) fn inline(&mut self, index: &mut ReviewIndex, key: Anchor) {
        let Some(file) = self.files.last() else {
            return;
        };
        let Some(entries) = index
            .anchors
            .get_mut(file.name.as_str())
            .and_then(|m| m.remove(&key))
        else {
            return;
        };
        for i in entries {
            if index.threads.get(i).is_some_and(|t| !t.is_resolved)
                && let Some(file) = self.files.last_mut()
            {
                file.unresolved += 1;
            }
            self.thread(index, i);
        }
    }

    pub(super) fn detached_threads(&mut self, index: &ReviewIndex) {
        for (i, t) in index.threads.iter().enumerate() {
            if self.thread_rows.get(i) != Some(&0) {
                continue;
            }
            if self.detached.is_none() {
                self.detached = Some(self.rows.len());
                self.rows.push(Line::default());
                self.rows
                    .push(Line::from("Outside the current diff".fg(BLUE).bold()));
            }
            self.wrap(Line::from(clean(&t.path).fg(MUTED)));
            self.thread(index, i);
        }
    }

    fn thread(&mut self, index: &ReviewIndex, i: usize) {
        let (Some(t), Some(row)) = (index.threads.get(i), self.thread_rows.get_mut(i)) else {
            return;
        };
        *row = self.rows.len();
        let target = ReviewTarget::Thread(i);
        self.actions.insert(*row, Click::Review(target));
        let (accent, state) = if t.is_resolved {
            (GREEN, "✓ Resolved")
        } else {
            (GOLD, "● Unresolved")
        };
        let (head_bg, body_bg) = if t.is_resolved {
            (RESOLVED_HEAD, RESOLVED_BODY)
        } else if t.is_outdated {
            (OLD_HEAD, OLD_BODY)
        } else {
            (OPEN_HEAD, OPEN_BODY)
        };
        let collapsed = t.is_resolved && index.expanded != Some(i);
        let mut header = Line::from(vec![
            format!("┌ {state}").fg(accent).bold(),
            format!("  {}", t.location()).fg(MUTED),
        ])
        .bg(head_bg);
        if t.is_outdated {
            header.push_span("  Outdated".fg(VIOLET));
        }
        if collapsed {
            let author = t
                .comments
                .nodes
                .first()
                .map(|c| clean(&c.author()))
                .unwrap_or_default();
            header.push_span(format!("  {author}").fg(BLUE));
            header.push_span("  · c to open".fg(super::FAINT));
            let start = self.rows.len();
            self.wrap(header);
            for row in start + 1..self.rows.len() {
                self.actions.insert(row, Click::Review(target));
            }
            return;
        }
        self.wrap(header);
        let body = Self::thread_comments(t, self.width.saturating_sub(3).max(1));
        self.review_card(body, accent, body_bg);
        if let Some(action) = t.action() {
            let at = self.rows.len() - 1;
            self.actions.insert(at, Click::Resolution(i));
            if let Some(line) = self.rows.last_mut() {
                line.push_span(" x ".fg(BLUE).bg(PANEL).bold());
                line.push_span(format!("{} ", action.label()).fg(super::INK).bg(PANEL));
            }
        }
    }

    pub(crate) fn thread_comments(t: &Thread, width: u16) -> Self {
        let mut body = Self {
            width,
            ..Default::default()
        };
        for (j, comment) in t.comments.nodes.iter().enumerate() {
            let name = clean(&comment.author());
            let color = if name == "CodeRabbit" { VIOLET } else { BLUE };
            if j > 0 {
                body.rows.push(Line::default());
            }
            let arrow = if j == 0 { "" } else { "↳ " };
            let mut author = Line::from(format!("{arrow}{name}").fg(color).bold());
            if let Some(time) = comment
                .published_at
                .as_ref()
                .or(comment.created_at.as_ref())
                .and_then(|stamp| stamp.get(..16))
            {
                let stamp = format!("  {} UTC", clean(time).replace('T', " "));
                if author.width() + stamp.len() <= usize::from(body.width) {
                    author.push_span(stamp.fg(MUTED));
                }
            }
            body.wrap(author);
            body.markdown(&comment.body);
        }
        let missing = t
            .comments
            .total_count
            .saturating_sub(t.comments.nodes.len());
        if missing > 0 {
            body.wrap(Line::from(
                format!("{missing} more replies on GitHub").fg(MUTED),
            ));
        }
        body
    }

    fn review_card(&mut self, body: Self, accent: Color, background: Color) {
        for mut line in body.rows {
            line.spans.insert(0, "│  ".fg(accent));
            if line.style.bg.is_none() {
                line = line.bg(background);
            }
            self.rows.push(line);
        }
        self.rows.push(Line::from("└─".fg(accent)));
    }
}
