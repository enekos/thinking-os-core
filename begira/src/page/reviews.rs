use super::{BLUE, GOLD, GREEN, MUTED, PANEL, Page, ReviewTarget, Reviews, VIOLET, clean};
use crate::github::reviews::{Side, Thread};
use ratatui::style::Stylize;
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
            let name = clean(&review.comment.author());
            let accent = if name == "CodeRabbit" { VIOLET } else { BLUE };
            self.wrap(
                Line::from(vec![
                    format!("╭ {name}").fg(accent).bold(),
                    format!("  {}", review.verdict()).fg(MUTED),
                ])
                .bg(PANEL),
            );
            let mut body = Self {
                width: self.width.saturating_sub(3).max(1),
                ..Default::default()
            };
            body.markdown(&review.comment.body);
            if feedback.expanded != Some(ReviewTarget::Body(i)) && body.rows.len() > PREVIEW_ROWS {
                body.rows.truncate(PREVIEW_ROWS);
                body.rows
                    .push(Line::from("…  c to open full review".fg(MUTED)));
            }
            self.review_card(body, accent);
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
        let (accent, state) = if t.is_resolved {
            (GREEN, "✓ Resolved")
        } else {
            (GOLD, "● Unresolved")
        };
        let collapsed = t.is_resolved && index.expanded != Some(i);
        let mut header = Line::from(vec![
            format!("╭ {state}").fg(accent).bold(),
            format!("  {}", t.location()).fg(MUTED),
        ])
        .bg(PANEL);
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
            header.push_span("  · c to open".fg(MUTED));
            self.wrap(header);
            return;
        }
        self.wrap(header);
        let mut body = Self {
            width: self.width.saturating_sub(3).max(1),
            ..Default::default()
        };
        for (j, comment) in t.comments.nodes.iter().enumerate() {
            let name = clean(&comment.author());
            let color = if name == "CodeRabbit" { VIOLET } else { BLUE };
            let arrow = if j == 0 { "" } else { "↳ " };
            body.wrap(Line::from(format!("{arrow}{name}").fg(color).bold()));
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
        self.review_card(body, accent);
    }

    fn review_card(&mut self, body: Self, accent: ratatui::style::Color) {
        for mut line in body.rows {
            line.spans.insert(0, "│  ".fg(accent));
            self.rows.push(line);
        }
        self.rows.push(Line::from("╰─".fg(accent)));
    }
}
