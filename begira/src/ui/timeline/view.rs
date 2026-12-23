use super::{
    Feed, PullData, View,
    feed::{Entry, Kind},
    request::ReviewRequest,
};
use crate::github::reviews::ThreadAction;
use crate::mouse::{Click, Targets};
use crate::page::{BLUE, FOCUS, GOLD, GREEN, INK, MUTED, PANEL, Page, RED, VIOLET, clean, fit};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::Line,
    widgets::Block,
};
use unicode_width::UnicodeWidthStr;

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

impl Entry<'_> {
    fn label(&self) -> (String, Color, String, String) {
        match self.kind {
            Kind::Commit(c) => {
                let name = c
                    .author
                    .as_ref()
                    .and_then(|a| {
                        a.user
                            .as_ref()
                            .map(|u| format!("@{}", u.login))
                            .or_else(|| a.name.clone())
                    })
                    .unwrap_or_default();
                (format!("◆ {}", short(&c.oid)), BLUE, name, "Commit".into())
            }
            Kind::General(c) => ("◌ Comment".into(), VIOLET, c.author(), String::new()),
            Kind::Review(r, _) => {
                let (state, color) = match r.state.as_str() {
                    "APPROVED" => ("✓ Approved", GREEN),
                    "CHANGES_REQUESTED" => ("! Changes requested", RED),
                    "DISMISSED" => ("– Dismissed", MUTED),
                    _ => ("◇ Review", BLUE),
                };
                let name = r
                    .author
                    .as_ref()
                    .map_or_else(|| "ghost".into(), |a| format!("@{}", a.login));
                (
                    state.into(),
                    color,
                    name,
                    r.revision().map(short).unwrap_or_default().into(),
                )
            }
            Kind::Inline {
                thread: t,
                comment,
                reply,
                ..
            } => {
                let (state, color) = if t.is_resolved {
                    ("✓ Resolved", GREEN)
                } else {
                    ("● Open", GOLD)
                };
                let who = format!("{}{}", if reply { "↳ " } else { "" }, comment.author());
                let path = t.path.rsplit('/').next().unwrap_or(&t.path);
                let label = if t.is_outdated {
                    format!("{state} · outdated")
                } else {
                    state.to_owned()
                };
                (label, color, who, format!("{path} {}", t.location()))
            }
        }
    }

    fn header(&self, width: usize, selected: bool) -> Line<'static> {
        let (state, color, who, context) = self.label();
        let stamp = self.time.get(5..16).unwrap_or_default().replace('T', " ");
        let mut line = Line::from(if selected {
            "› ".fg(BLUE)
        } else {
            "  ".fg(MUTED)
        });
        line.push_span(clean(&state).fg(color).bold());
        let room = width.saturating_sub(line.width() + 1);
        let date = if room >= stamp.width() + who.width() + 2 {
            stamp.as_str()
        } else {
            ""
        };
        let rest = room.saturating_sub(date.width() + usize::from(!date.is_empty()));
        line.push_span(
            format!(" {}", fit(&who, rest)).fg(if who.contains("CodeRabbit") {
                VIOLET
            } else {
                INK
            }),
        );
        if rest > who.width() + context.width() + 1 {
            line.push_span(format!("  {}", clean(&context)).fg(MUTED));
        }
        let gap = width.saturating_sub(line.width() + date.width());
        if !date.is_empty() {
            line.push_span(" ".repeat(gap));
            line.push_span(date.to_owned().fg(MUTED));
        }
        if selected { line.bg(FOCUS) } else { line }
    }

    fn preview(&self) -> String {
        let line = self.text(true).lines().next().unwrap_or_default().trim();
        if matches!(self.kind, Kind::Commit(_)) {
            clean(line)
        } else {
            crate::page::preview(line)
        }
    }
}

fn row(x: u16, y: u16, width: u16) -> Rect {
    Rect::new(x, y, width, 1)
}

impl View {
    pub(in crate::ui) fn draw(
        &mut self,
        frame: &mut Frame,
        bar: Rect,
        data: &PullData,
        stale: bool,
        refreshing: bool,
        targets: &mut Targets,
    ) {
        let (width, margin) = (bar.width, bar.x);
        let area = frame.area();
        let at = |y| row(margin, y, width);
        if let Some(req) = &self.request {
            req.draw(frame, width, margin, targets);
            return;
        }
        let feed = Feed::new(data, stale);
        let room = usize::from(width);
        let mut title = Line::from("Timeline".fg(BLUE).bold()).bg(PANEL);
        if matches!(data.reviews, super::Load::Ready(_)) {
            title.push_span(format!("  ● {} open", feed.open).fg(if feed.open == 0 {
                MUTED
            } else {
                GOLD
            }));
            let resolved = format!("  ✓ {} resolved", feed.resolved);
            if title.width() + resolved.width() <= room {
                title.push_span(resolved.fg(GREEN));
            } else {
                title.push_span(format!("  ✓ {}", feed.resolved).fg(GREEN));
            }
        }
        if let Some(h) = feed.history {
            let count = h.commit_count();
            let commits = format!("  ◆ {count} commit{}", if count == 1 { "" } else { "s" });
            if title.width() + commits.width() <= room {
                title.push_span(commits.fg(BLUE));
            }
        }
        let pos = self.index(&feed);
        let action = feed.entries.get(pos).and_then(|entry| match entry.kind {
            Kind::Inline { thread, .. } => thread.action(),
            _ => None,
        });
        let footer = at(area.height - 1);
        let counter = format!("  {}/{}", pos + 1, feed.entries.len());
        if !feed.entries.is_empty() && title.width() + counter.width() + 5 <= room {
            title.push_span(" ".repeat(room - title.width() - counter.width() - 5));
            title.push_span(counter.fg(MUTED));
        }
        let end = if refreshing { "  ↻" } else { "  UTC" };
        if title.width() + end.width() <= room {
            title.push_span(end.fg(MUTED));
        }
        frame.render_widget(title, at(1));
        if self
            .anchor
            .as_ref()
            .is_some_and(|id| !feed.entries.iter().any(|entry| entry.id == id))
        {
            self.anchor = None;
            self.detail = None;
        }
        if let Some(scroll) = &mut self.detail
            && let Some(entry) = feed.entries.get(pos)
        {
            frame.render_widget(entry.header(room, true), at(2));
            let mut page = Page {
                width,
                ..Default::default()
            };
            if let Kind::Inline { thread: t, .. } = entry.kind {
                page.wrap(Line::from(
                    format!("{}  {}", clean(&t.path), t.location()).fg(BLUE),
                ));
                if let Some(user) = &t.resolved_by {
                    page.wrap(Line::from(
                        format!("Resolved by @{}", clean(&user.login)).fg(GREEN),
                    ));
                }
            }
            if matches!(entry.kind, Kind::Commit(_)) {
                for line in entry.text(false).lines() {
                    page.wrap(Line::from(clean(line).fg(INK)));
                }
            } else {
                page.markdown(entry.text(false));
            }
            *scroll = (*scroll).min(page.rows.len().saturating_sub(usize::from(area.height - 4)));
            for (y, line) in (3..area.height - 1).zip(page.rows.iter().skip(*scroll)) {
                frame.render_widget(line, at(y));
            }
            let hint = match action {
                Some(ThreadAction::Resolve) => "x resolve  Esc timeline  ↑↓ scroll",
                Some(ThreadAction::Reopen) => "x reopen  Esc timeline  ↑↓ scroll",
                None => "Esc timeline  ↑↓ scroll",
            };
            frame.render_widget(targets.shortcuts(footer, hint), footer);
            return;
        }
        let summary = feed.summary();
        frame.render_widget(
            fit(&summary, room).fg(if feed.warning.is_some() { GOLD } else { MUTED }),
            at(2),
        );
        let slots = (usize::from(area.height - 4) / 2).max(1);
        let first = pos
            .saturating_sub(slots / 2)
            .min(feed.entries.len().saturating_sub(slots));
        for (y, (i, event)) in (3..area.height - 1)
            .step_by(2)
            .zip(feed.entries.iter().enumerate().skip(first).take(slots))
        {
            targets.bind(at(y), Click::Select(i));
            frame.render_widget(event.header(room, pos == i), at(y));
            if y + 1 < area.height - 1 {
                let mut preview = Line::from(vec![
                    "  │ ".fg(MUTED),
                    fit(&event.preview(), room.saturating_sub(4)).fg(INK),
                ]);
                if i == pos {
                    preview = preview.bg(FOCUS)
                }
                targets.bind(at(y + 1), Click::Select(i));
                frame.render_widget(preview, at(y + 1));
            }
        }
        if feed.entries.is_empty() && feed.warning.is_none() {
            frame.render_widget("No activity yet".fg(MUTED), at(3));
        }
        let hint = match action {
            Some(ThreadAction::Resolve) if width >= 51 => {
                "x resolve  Space text  u next  R request  Esc back"
            }
            Some(ThreadAction::Reopen) if width >= 51 => {
                "x reopen  Space text  u next  R request  Esc back"
            }
            Some(ThreadAction::Resolve) => "x resolve  Esc  u next  R request",
            Some(ThreadAction::Reopen) => "x reopen  Esc  u next  R request",
            None => [
                "↵ open  Space text  u/U open threads  R request review  r refresh  Esc back",
                "↵ open  Space text  u open  R request review  Esc back",
                "↵ open  u next  R request  Esc back",
                "u next  R request  Esc",
                "u  R  Esc",
            ]
            .into_iter()
            .find(|h| h.width() <= room)
            .unwrap_or("Esc"),
        };
        frame.render_widget(targets.shortcuts(footer, hint), footer);
    }
}

impl ReviewRequest {
    fn draw(&self, frame: &mut Frame, width: u16, margin: u16, targets: &mut Targets) {
        let area = frame.area();
        let at = |y| row(margin, y, width);
        frame.render_widget(Block::default().bg(PANEL), at(1));
        frame.render_widget(
            format!("Request review · {}", short(&self.head))
                .fg(BLUE)
                .bold(),
            at(1),
        );
        frame.render_widget(
            format!("{} open threads · choose one reviewer", self.open).fg(if self.open > 0 {
                GOLD
            } else {
                MUTED
            }),
            at(2),
        );
        let n = usize::from(area.height - 4);
        let offset = (self.selected + 1).saturating_sub(n);
        for (y, (i, choice)) in
            (3..area.height - 1).zip(self.choices.iter().enumerate().skip(offset))
        {
            let mut line = Line::from(
                format!(
                    "{} @{}",
                    if self.selected == i { "›" } else { " " },
                    clean(&choice.login)
                )
                .fg(INK),
            );
            line.push_span(format!("  {}", choice.status).fg(MUTED));
            if i == self.selected {
                line = line.bg(FOCUS).bold()
            }
            if !self.sending() {
                targets.bind(at(y), Click::Select(i));
            }
            frame.render_widget(line, at(y));
        }
        let bar = at(area.height - 1);
        if self.sending() {
            frame.render_widget("Requesting review…".fg(BLUE), bar);
        } else {
            frame.render_widget(targets.shortcuts(bar, "y send  Esc cancel  ↑↓ select"), bar);
        }
    }
}
