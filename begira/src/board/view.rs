use super::{
    Board, Card, Click, Filter, KeyCode, Targets,
    data::{Deployment, Merge, latest},
};
use crate::page::{BG, BLUE, GOLD, GREEN, INK, MUTED, PANEL, RED, clean, fit};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::{Line, Span},
    widgets::Block,
};
use unicode_width::UnicodeWidthStr;

type Row = Line<'static>;

fn right(line: &mut Row, width: usize, item: Span<'static>) {
    let gap = width.saturating_sub(line.width() + item.width());
    if gap > 0 {
        line.push_span(" ".repeat(gap));
        line.push_span(item);
    }
}

fn badge(state: &str) -> (&'static str, Color) {
    match state {
        "SUCCESS" => ("✓", GREEN),
        "FAILURE" | "ERROR" => ("✕", RED),
        "PENDING" | "QUEUED" | "WAITING" => ("◷", GOLD),
        "IN_PROGRESS" => ("◉", BLUE),
        "INACTIVE" => ("○", MUTED),
        _ => ("–", MUTED),
    }
}

fn env(name: &str) -> &str {
    match name {
        "development" => "dev",
        "staging" => "stage",
        "production" => "prod",
        _ => name,
    }
}

fn environments(events: Option<&[Deployment]>, width: usize) -> Row {
    let Some(events) = events else {
        return Line::from(" Deployments unavailable".fg(GOLD));
    };
    if events.is_empty() {
        return Line::from(" No GitHub deployments".fg(MUTED));
    }
    let deployments = latest(events);
    let mut row = Line::default();
    for versions in [true, false] {
        row = Line::default();
        for d in &deployments {
            let (icon, color) = badge(d.state());
            row.push_span(
                format!(" {icon} {}", fit(env(&d.environment), 14))
                    .fg(color)
                    .bold(),
            );
            if versions {
                row.push_span(format!(" {}", fit(d.version(), 13)).fg(INK));
            }
            row.push_span(" ");
        }
        if row.width() <= width {
            break;
        }
    }
    row
}

fn card_heading(card: &Card, selected: bool, width: usize, viewer: &str) -> Row {
    let marker = if selected { "›" } else { " " };
    let mut row = Line::from(format!("{marker} #{} ", card.number).fg(BLUE).bold());
    let by = if card.author() == viewer {
        "you".to_owned()
    } else {
        format!("@{}", fit(card.author(), 15))
    };
    let title_min = if card.author() == viewer { 5 } else { 19 };
    let show_by = width >= by.width() + row.width() + title_min;
    let room = width.saturating_sub(row.width() + if show_by { by.width() + 2 } else { 0 });
    row.push_span(fit(&card.title, room).fg(INK).bold());
    if show_by {
        right(
            &mut row,
            width,
            by.fg(if card.author() == viewer { BLUE } else { MUTED }),
        );
    }
    row
}

fn card_status(card: &Card, viewer: &str, merged: bool, width: usize) -> Row {
    let (review, c) = match card.verdict() {
        Some("APPROVED") => ("✓ Approved", GREEN),
        Some("CHANGES_REQUESTED") => ("! Changes", RED),
        _ if merged => ("Merged", BLUE),
        _ if card.is_draft => ("Draft", MUTED),
        _ if card.requested(viewer) => ("Your review", GOLD),
        Some("REVIEW_REQUIRED") => ("Needs review", GOLD),
        Some("COMMENTED") => ("Commented", BLUE),
        _ => ("Awaiting", MUTED),
    };
    let (open, resolved, partial) = card.counts();
    let more = if partial { "+" } else { "" };
    let mut row = Line::from(format!("  {review}").fg(c));
    let open_color = if open > 0 { GOLD } else { MUTED };
    if width >= 47 {
        row.push_span(format!("  ● {open}{more} open").fg(open_color));
        row.push_span(format!("  ✓ {resolved}{more} resolved").fg(MUTED));
    } else {
        row.push_span(format!("  ●{open}{more}").fg(open_color));
        row.push_span(format!("  ✓{resolved}{more}").fg(MUTED));
    }
    let (ci, color) = badge(card.ci().unwrap_or_default());
    if row.width() + 6 <= width {
        row.push_span(format!("  CI {ci}").fg(color));
    }
    let rollout = deployment_badges(card);
    let gap = width.saturating_sub(row.width() + rollout.width());
    if gap > 0 {
        row.push_span(" ".repeat(gap));
        row.spans.extend(rollout.spans);
    }
    row
}

fn deployment_badges(card: &Card) -> Row {
    let mut rollout = Line::default();
    match card.rollouts() {
        None => rollout.push_span("Deploy ?".fg(MUTED)),
        Some(events) if events.is_empty() => rollout.push_span("No deploy".fg(MUTED)),
        Some(events) => {
            for d in &events {
                let (icon, color) = badge(d.state());
                rollout.push_span(format!(" {icon}{}", fit(env(&d.environment), 10)).fg(color));
            }
        }
    }
    rollout
}

fn merge_row(merge: &Merge, viewer: &str, width: usize) -> Row {
    let end = if width >= 46 { 16 } else { 10 };
    let when = merge
        .merged_at
        .get(5..end)
        .unwrap_or_default()
        .replace('T', " ");
    let mut row = Line::from(format!(" {when}").fg(MUTED));
    let rollout = deployment_badges(&merge.card);
    let room = width.saturating_sub(row.width());
    let badges = rollout.width() + 2;
    let show_rollout = room >= badges + 23;
    let title = card_heading(
        &merge.card,
        false,
        if show_rollout { room - badges } else { room },
        viewer,
    );
    row.spans.extend(title.spans);
    if show_rollout {
        let gap = width.saturating_sub(row.width() + rollout.width());
        row.push_span(" ".repeat(gap));
        row.spans.extend(rollout.spans);
    }
    row
}

fn divider(label: &str, counter: &str, width: usize) -> Row {
    let mut section = Line::from(format!(" {label} ").fg(BLUE).bold());
    let gap = width.saturating_sub(section.width() + counter.width() + 2);
    section.push_span("─".repeat(gap).fg(PANEL));
    section.push_span(format!(" {counter} ").fg(MUTED));
    section
}

fn deployment_row(d: &Deployment, width: usize, selected: bool) -> Row {
    let (icon, color) = badge(d.state());
    let status = match d.state() {
        "UNREPORTED" => "no status".into(),
        other => other.to_lowercase().replace('_', " "),
    };
    let marker = if selected { "›" } else { " " };
    let mut row = Line::from(
        format!("{marker} {icon} {:<7} ", fit(env(&d.environment), 12))
            .fg(color)
            .bold(),
    );
    row.push_span(format!("{:<12} ", fit(&status, 12)).fg(color));
    row.push_span(fit(d.version(), 16).fg(INK));
    right(&mut row, width, format!("{}Z", d.time()).fg(MUTED));
    if selected { row.bg(PANEL) } else { row }
}

impl Board {
    pub(super) fn draw(&self, frame: &mut Frame, targets: &mut Targets) {
        let area = frame.area();
        frame.render_widget(Block::default().bg(BG).fg(INK), area);
        if area.width < 22 || area.height < 7 {
            frame.render_widget("Resize pane", area);
            return;
        }
        let width = usize::from(area.width - 2);
        let height = usize::from(area.height);
        let row = |y| Rect::new(1, y, area.width - 2, 1);
        let name = self.repo.rsplit('/').next().unwrap_or_default();
        let mut header = Line::from(format!(" {} ", fit(name, width / 2)).fg(BG).bg(BLUE).bold());
        if let Some(data) = &self.snapshot {
            let mine = data
                .open
                .iter()
                .filter(|c| c.author() == data.viewer)
                .count();
            let requests = data
                .open
                .iter()
                .filter(|c| c.requested(&data.viewer))
                .count();
            for (key, label) in [
                ('t', format!("  {} open", data.open.len())),
                ('m', format!("  {mine} mine")),
                ('v', format!("  {requests} requested")),
            ] {
                if header.width() + label.width() <= width {
                    targets.key(row(0), header.width(), label.width(), KeyCode::Char(key));
                    header.push_span(label.fg(INK));
                }
            }
        }
        let sync = if self.request.is_some() {
            "↻ Sync".fg(BLUE)
        } else if self.message.is_some() {
            "! Stale".fg(RED)
        } else {
            "● Live".fg(GREEN)
        };
        if width > header.width() + sync.width() {
            targets.key(
                row(0),
                width - sync.width(),
                sync.width(),
                KeyCode::Char('r'),
            );
        }
        right(&mut header, width, sync);
        frame.render_widget(header, row(0));
        if self.help {
            targets.clear();
            targets.bind(area, Click::Key(KeyCode::Esc));
            let help = [
                "  ↑↓ j/k    Select a PR",
                "  Enter     Read PR and diff",
                "  c         Comments and reviews",
                "  T         Timeline and review requests",
                "  a, y      Approve in PR or comments",
                "  o         Open on GitHub",
                "  m / v     Mine / review requested",
                "  t / Tab   Open / recently merged",
                "  d         Deployment history",
                "  r         Refresh now",
                "  q         Back or close this pane",
                "  ● open    ✓ resolved   + partial count",
                "  ✓ pass    ✕ fail   ◷ queued   ◉ running",
                "  ○ inactive   – no reported status",
            ];
            for (y, key) in (1..area.height - 1).zip(help) {
                frame.render_widget(key.fg(INK), row(y));
            }
            frame.render_widget("Any key to go back".fg(BLUE), row(area.height - 1));
            return;
        }
        let Some(data) = &self.snapshot else {
            let text = self
                .message
                .as_deref()
                .map(clean)
                .unwrap_or_else(|| "Loading pull requests and deployments…".into());
            frame.render_widget(text.fg(MUTED), row(2));
            let bar = row(area.height - 1);
            frame.render_widget(targets.shortcuts(bar, "r retry  q close"), bar);
            return;
        };
        frame.render_widget(
            environments(data.deployments.as_deref(), width).bg(PANEL),
            row(1),
        );
        targets.bind(row(1), Click::Key(KeyCode::Char('d')));
        let cards = self.cards();
        let deploy = self.history.is_some();
        let label = if deploy {
            "Deployments · UTC"
        } else {
            match self.filter {
                Filter::Open => "Open PRs",
                Filter::Mine => "My PRs",
                Filter::Requested => "Review requested",
                Filter::Merged => "Recently merged",
            }
        };
        let (index, count, step) = if let Some(cursor) = self.history {
            (cursor, data.deployments.as_ref().map_or(0, Vec::len), 1)
        } else {
            (self.selected, cards.len(), 2)
        };
        let counter = if count == 0 {
            "0".to_owned()
        } else {
            format!("{}/{}", index + 1, count)
        };
        frame.render_widget(divider(label, &counter, width), row(2));
        let show_detail = height >= 12;
        let mut bottom = area.height - 1; // First row reserved for the footer or merges.
        if !deploy && self.filter == Filter::Open {
            // Reserve a full open card even in a short split.
            let recent = data.merged.iter().take(3.min(height.saturating_sub(7)));
            if recent.len() > 0 {
                bottom -= 1 + u16::try_from(recent.len()).unwrap_or_default();
                let hint = if width >= 36 {
                    "UTC · Tab details"
                } else {
                    "Tab"
                };
                frame.render_widget(divider("Latest merges", hint, width), row(bottom));
                targets.bind(row(bottom), Click::Key(KeyCode::Tab));
                for (y, (i, merge)) in (bottom + 1..).zip(recent.enumerate()) {
                    targets.bind(row(y), Click::Merge(i));
                    frame.render_widget(merge_row(merge, &data.viewer, width), row(y));
                }
            }
        }
        let capacity = (usize::from(bottom) - 3 - usize::from(show_detail)) / step;
        let start = index
            .saturating_sub(capacity / 2)
            .min(count.saturating_sub(capacity));
        if count == 0 {
            let message = if deploy && data.deployments.is_none() {
                "Deployments unavailable"
            } else if deploy {
                "No deployments reported"
            } else {
                "No PRs in this view"
            };
            frame.render_widget(format!("  {message}").fg(MUTED), row(4));
        }
        let mut y = 3;
        for i in start..(start + capacity).min(count) {
            let selected = i == index;
            targets.bind(row(y), Click::Select(i));
            if deploy {
                if let Some(d) = data.deployments.as_ref().and_then(|v| v.get(i)) {
                    frame.render_widget(deployment_row(d, width, selected), row(y));
                }
                y += 1;
            } else if let Some(c) = cards.get(i) {
                let title = card_heading(c, selected, width, &data.viewer);
                let state = card_status(c, &data.viewer, self.filter == Filter::Merged, width);
                let bg = if selected { PANEL } else { BG };
                frame.render_widget(title.bg(bg), row(y));
                frame.render_widget(state.bg(bg), row(y + 1));
                targets.bind(row(y + 1), Click::Select(i));
                y += 2;
            }
        }
        if show_detail {
            let detail = if deploy {
                data.deployments
                    .as_ref()
                    .and_then(|v| v.get(index))
                    .map(|d| {
                        let pr = data
                            .merged
                            .iter()
                            .map(|m| &m.card)
                            .chain(&data.open)
                            .find(|p| p.sha() == Some(d.commit_oid.as_str()))
                            .map(|p| format!("  #{}", p.number))
                            .unwrap_or_default();
                        format!(
                            "{} · {}{}  {} UTC",
                            clean(&d.environment),
                            d.commit_oid.get(..8).unwrap_or_default(),
                            pr,
                            d.time()
                        )
                    })
            } else {
                cards.get(index).map(|p| {
                    let summary = match p.rollouts() {
                        None => "deploy unavailable".into(),
                        Some(rows) if rows.is_empty() => "no deploy".into(),
                        Some(rows) => rows
                            .into_iter()
                            .map(|d| format!("{}{}", badge(d.state()).0, env(&d.environment)))
                            .collect::<Vec<_>>()
                            .join(" "),
                    };
                    let sha = p.sha().and_then(|s| s.get(..7)).unwrap_or("—");
                    let room = width.saturating_sub(summary.width() + sha.len() + 7);
                    format!("{sha}  {summary}  {}", fit(&p.head_ref_name, room))
                })
            };
            if let Some(text) = detail {
                frame.render_widget(fit(&text, width).fg(MUTED), row(bottom - 1));
            }
        }
        let bar = row(area.height - 1);
        let footer = if let Some(msg) = &self.message {
            Line::from(fit(msg, width).fg(RED))
        } else if deploy {
            targets.shortcuts(bar, "d back  r refresh  ↑↓ history")
        } else {
            let hint = [
                "↵ read  c reviews  T timeline  d deploys  m mine  v requests  Tab  ?",
                "↵ read  c  T timeline  d deploys  m mine  Tab  ?",
                "↵ read  c  T timeline  d  m  Tab  ?",
                "↵ read  c  d  m  ?",
            ]
            .into_iter()
            .find(|h| h.width() <= width)
            .unwrap_or("?");
            targets.shortcuts(bar, hint)
        };
        frame.render_widget(footer, row(area.height - 1));
    }
}
