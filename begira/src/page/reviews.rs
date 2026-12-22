use super::{
    BLUE, Click, FAINT, GREEN, INK, MUTED, PANEL, Page, RED, ReviewTarget, Reviews, VIOLET, accent,
    clean, fit,
};
use crate::github::reviews::{Side, Standing, Thread};
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use std::collections::HashMap;
use unicode_width::UnicodeWidthStr;

type Anchor = Option<(Side, u64)>;

/// A tinted card with a colored edge. Outdated threads get a broken edge so
/// they differ from open ones without relying on color.
struct Look {
    bar: &'static str,
    accent: Color,
    head: Color,
    body: Color,
}

impl Look {
    fn thread(standing: Standing) -> Self {
        let (bar, head, body) = match standing {
            Standing::Open => ("▎", Color::Rgb(56, 47, 40), Color::Rgb(33, 32, 36)),
            Standing::Outdated => ("┊", Color::Rgb(41, 37, 62), Color::Rgb(26, 27, 43)),
            Standing::Resolved => ("▎", Color::Rgb(27, 45, 47), Color::Rgb(21, 30, 38)),
        };
        Self {
            bar,
            accent: accent(standing),
            head,
            body,
        }
    }

    fn body(accent: Color) -> Self {
        Self {
            bar: "▎",
            accent,
            head: PANEL,
            body: Color::Rgb(21, 28, 41),
        }
    }
}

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
        self.rows.push(Line::from("PR reviews".fg(INK).bold()));
        for (i, review) in feedback.bodies.iter().enumerate() {
            self.body_rows.push(self.rows.len());
            let target = ReviewTarget::Body(i);
            self.actions.insert(self.rows.len(), Click::Review(target));
            let name = clean(&review.comment.author());
            let accent = if name == "CodeRabbit" { VIOLET } else { BLUE };
            let look = Look::body(accent);
            self.wrap(
                Line::from(vec![
                    look.bar.fg(accent),
                    format!(" {name}").fg(accent).bold(),
                    format!("  {}", review.verdict()).fg(MUTED),
                ])
                .bg(look.head),
            );
            let mut body = Self {
                width: self.width.saturating_sub(2).max(1),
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
            self.review_card(body, &look);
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
        for (standing, title, why) in [
            (Standing::Open, "Outside the current diff", ""),
            (
                Standing::Outdated,
                "Outdated threads",
                "The code changed after these comments",
            ),
            (Standing::Resolved, "Resolved outside the diff", ""),
        ] {
            let mut first = true;
            for (i, t) in index.threads.iter().enumerate() {
                if self.thread_rows.get(i) != Some(&0) || t.standing() != standing {
                    continue;
                }
                if std::mem::take(&mut first) {
                    self.detached.get_or_insert(self.rows.len());
                    self.rows.push(Line::default());
                    let mut heading = Line::from(title.fg(accent(standing)).bold());
                    if heading.width() + why.len() + 2 <= usize::from(self.width) {
                        heading.push_span(format!("  {why}").fg(MUTED));
                    }
                    self.rows.push(heading);
                } else if standing != Standing::Resolved {
                    self.rows.push(Line::default());
                }
                self.thread(index, i);
            }
        }
    }

    fn thread(&mut self, index: &ReviewIndex, i: usize) {
        let detached = self.detached.is_some();
        let (Some(t), Some(row)) = (index.threads.get(i), self.thread_rows.get_mut(i)) else {
            return;
        };
        *row = self.rows.len();
        let start = *row;
        let target = ReviewTarget::Thread(i);
        let standing = t.standing();
        let look = Look::thread(standing);
        let width = usize::from(self.width);
        let label = match standing {
            Standing::Open => "● Unresolved",
            _ => standing.label(),
        };
        let mut header = Line::from(vec![
            look.bar.fg(look.accent),
            format!(" {label}").fg(look.accent).bold(),
        ]);
        let mut place = t.location();
        if t.is_outdated {
            place = format!("was {place}");
        }
        if detached {
            let room = width.saturating_sub(header.width() + place.width() + 4);
            place = format!("{}  {place}", fit(&t.path, room.max(8)));
        }
        header.push_span(format!("  {place}").fg(if standing == Standing::Resolved {
            MUTED
        } else {
            INK
        }));
        if standing == Standing::Resolved && index.expanded != Some(i) {
            // One quiet row says who and what. The rest is a click away.
            if let Some(first) = t.comments.nodes.first() {
                header.push_span(format!("  {}", clean(&first.author())).fg(MUTED));
                let room = width.saturating_sub(header.width() + 2);
                if room >= 8 {
                    let text = fit(&super::preview(first.preview()), room);
                    header.push_span(format!("  {text}").fg(FAINT));
                }
            }
            self.wrap(header);
        } else {
            let count = t.comments.total_count;
            let count = format!("{count} comment{} ", if count == 1 { "" } else { "s" });
            if header.width() + count.len() + 2 <= width {
                header.push_span(" ".repeat(width - header.width() - count.len()));
                header.push_span(count.fg(MUTED));
            }
            self.wrap(header.bg(look.head));
        }
        for row in start..self.rows.len() {
            self.actions.insert(row, Click::Review(target));
        }
        if standing == Standing::Resolved && index.expanded != Some(i) {
            return;
        }
        let mut body = Self {
            width: self.width.saturating_sub(2).max(1),
            ..Default::default()
        };
        if detached {
            body.excerpt(t);
        }
        body.rows
            .append(&mut Self::thread_comments(t, body.width).rows);
        self.review_card(body, &look);
        if let Some(action) = t.action() {
            self.actions.insert(self.rows.len(), Click::Resolution(i));
            self.rows.push(
                Line::from(vec![
                    look.bar.fg(look.accent),
                    " ".into(),
                    " x ".fg(BLUE).bg(PANEL).bold(),
                    format!("{} ", action.label()).fg(INK).bg(PANEL),
                ])
                .bg(look.body),
            );
        }
    }

    /// An outdated comment makes little sense without the code it was about.
    fn excerpt(&mut self, t: &Thread) {
        const LINES: usize = 3;
        let lines = t.excerpt(LINES);
        for code in &lines {
            let color = match code.as_bytes().first() {
                Some(b'+') => GREEN,
                Some(b'-') => RED,
                _ => MUTED,
            };
            let code = fit(&code.replace('\t', "    "), usize::from(self.width));
            self.rows.push(Line::from(code.fg(color).dim()));
        }
        if !lines.is_empty() {
            self.rows.push(Line::default());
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
            if let Some(when) = comment
                .published_at
                .as_deref()
                .or(comment.created_at.as_deref())
                .and_then(crate::time::since)
                && author.width() + when.len() + 2 <= usize::from(body.width)
            {
                author.push_span(format!("  {when}").fg(MUTED));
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

    fn review_card(&mut self, body: Self, look: &Look) {
        for mut line in body.rows {
            line.spans
                .insert(0, format!("{} ", look.bar).fg(look.accent));
            if line.style.bg.is_none() {
                line = line.bg(look.body);
            }
            self.rows.push(line);
        }
    }
}
