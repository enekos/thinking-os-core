use super::{
    Board, Card, Click, KeyCode, TABS, Tab, Tag, Targets,
    data::{Deployment, Merge, Snapshot, latest},
};
use crate::page::{BG, BLUE, GOLD, GREEN, INK, MUTED, PANEL, RED, VIOLET, clean, fit};
use crate::time;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType},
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

/// `None` while the catalog loads, `Some(None)` when it cannot be read.
fn environments(events: Option<Option<&[Deployment]>>, width: usize) -> Row {
    let Some(events) = events else {
        return Line::from(" Loading deployments…".fg(MUTED));
    };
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

/// A PR opened today reads differently from one open for a month.
fn opened(card: &Card) -> Option<Span<'static>> {
    let created = card.created_at.as_deref()?;
    let days = (time::now() - time::parse(created)?) / 86_400;
    let color = match days {
        ..1 => GREEN,
        1..7 => INK,
        7..30 => GOLD,
        _ => RED,
    };
    Some(format!("◷ {}", time::age(created)?).fg(color).bold())
}

fn card_heading(card: &Card, selected: bool, width: usize, viewer: &str, age: bool) -> Row {
    let marker = if selected { "›" } else { " " };
    let mut row = Line::from(format!("{marker} #{} ", card.number).fg(BLUE).bold());
    let by = if card.author() == viewer {
        "you".to_owned()
    } else {
        format!("@{}", fit(card.author(), 15))
    };
    let title_min = if card.author() == viewer { 5 } else { 19 };
    let show_by = width >= by.width() + row.width() + title_min;
    let mut meta = Line::default();
    if let Some(age) = opened(card).filter(|_| age)
        && width >= age.width() + by.width() + row.width() + title_min + 12
    {
        meta.push_span(age);
        meta.push_span("  ");
    }
    if show_by {
        meta.push_span(by.fg(if card.author() == viewer { BLUE } else { MUTED }));
    }
    let room = width.saturating_sub(row.width() + if show_by { meta.width() + 2 } else { 0 });
    row.push_span(fit(&card.title, room).fg(INK).bold());
    let gap = width.saturating_sub(row.width() + meta.width());
    if show_by && gap > 0 {
        row.push_span(" ".repeat(gap));
        row.spans.extend(meta.spans);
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
        false,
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

fn deployment_row(d: &Deployment, pull: Option<&Card>, width: usize, selected: bool) -> Row {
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
    let when = match time::since(d.at()).filter(|_| width >= 64) {
        Some(age) => format!("{age} · {}Z", d.time()),
        None => format!("{}Z", d.time()),
    };
    let room = width.saturating_sub(row.width() + when.width() + 2);
    pull_note(&mut row, pull, room);
    right(&mut row, width, when.fg(MUTED));
    if selected { row.bg(PANEL) } else { row }
}

/// The PR a tag or deployment ends at, in whatever room the row has left.
fn pull_note(row: &mut Row, pull: Option<&Card>, room: usize) {
    let Some(card) = pull else {
        return;
    };
    let number = format!("  #{}", card.number);
    let used = number.width();
    if room >= used + 2 {
        row.push_span(number.fg(BLUE));
        if room >= used + 12 {
            row.push_span(format!(" {}", fit(&card.title, room - used - 1)).fg(MUTED));
        }
    }
}

fn compact(n: usize) -> String {
    match n {
        ..1000 => n.to_string(),
        1000..10_000 => format!("{}.{}k", n / 1000, n % 1000 / 100),
        _ => format!("{}k", n / 1000),
    }
}

fn release_badge(tag: &Tag) -> Span<'static> {
    match &tag.release {
        Some(r) if r.is_draft => "Draft".fg(MUTED),
        Some(r) if r.is_prerelease => "Pre-release".fg(GOLD),
        Some(r) if r.is_latest => "Latest".fg(GREEN).bold(),
        _ => "".fg(MUTED),
    }
}

/// Environments whose newest deployment came from this tag.
fn deployed<'a>(tag: &Tag, live: &[&'a Deployment]) -> Vec<&'a Deployment> {
    live.iter().copied().filter(|d| d.of(tag)).collect()
}

fn tag_row(
    tag: &Tag,
    live: &[&Deployment],
    pull: Option<&Card>,
    name: usize,
    width: usize,
    selected: bool,
) -> Row {
    let marker = if selected { "›" } else { " " };
    let icon = if tag.release.is_some() { "◆" } else { "◇" };
    let mut row = Line::from(format!("{marker} {icon} ").fg(BLUE).bold());
    row.push_span(format!("{:<name$}", fit(&tag.name, name)).fg(INK).bold());
    let badge_text = release_badge(tag);
    if width >= name + 24 && badge_text.width() > 0 {
        row.push_span("  ");
        row.push_span(badge_text);
    }
    let mut tail = Line::default();
    for d in deployed(tag, live) {
        let (icon, color) = badge(d.state());
        tail.push_span(format!("{icon}{} ", fit(env(&d.environment), 10)).fg(color));
    }
    if width >= 56 {
        tail.push_span(format!(" {}", tag.oid.get(..7).unwrap_or_default()).fg(MUTED));
    }
    let age = tag.date().and_then(time::since).unwrap_or_default();
    tail.push_span(format!(" {age:>8}").fg(INK));
    let room = width.saturating_sub(row.width() + tail.width() + 2);
    pull_note(&mut row, pull, room);
    let gap = width.saturating_sub(row.width() + tail.width());
    if gap > 0 {
        row.push_span(" ".repeat(gap));
        row.spans.extend(tail.spans);
    }
    if selected { row.bg(PANEL) } else { row }
}

fn name_width(tags: &[Tag], width: usize) -> usize {
    tags.iter()
        .map(|t| clean(&t.name).width())
        .max()
        .unwrap_or_default()
        .clamp(6, (width / 3).max(6))
}

/// One environment: what runs there, since when, and how recent attempts went.
fn tile(
    frame: &mut Frame,
    area: Rect,
    current: &Deployment,
    attempts: &[&Deployment],
    pull: Option<String>,
    focused: bool,
) {
    let (icon, color) = badge(current.state());
    let inner = usize::from(area.width.saturating_sub(4));
    let name = format!(" {icon} {} ", fit(env(&current.environment), inner));
    let title = if focused {
        name.fg(BG).bg(color).bold()
    } else {
        name.fg(color).bold()
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if focused { color } else { PANEL }))
        .title(title);
    frame.render_widget(block, area);
    let line = |y| Rect::new(area.x + 2, area.y + y, area.width.saturating_sub(4), 1);
    let age = time::since(current.at()).unwrap_or_else(|| current.time());
    let mut version = Line::from(
        fit(current.version(), inner.saturating_sub(age.width() + 1))
            .fg(INK)
            .bold(),
    );
    right(&mut version, inner, age.fg(MUTED));
    frame.render_widget(version, line(1));
    let note = pull.unwrap_or_else(|| match current.state() {
        "UNREPORTED" => "no status".into(),
        other => other.to_lowercase().replace('_', " "),
    });
    let dots = attempts.len().min(inner.saturating_sub(note.width() + 2));
    let mut trend = Line::default();
    for d in attempts.iter().take(dots).rev() {
        let (_, color) = badge(d.state());
        let dot = match d.state() {
            "SUCCESS" | "FAILURE" | "ERROR" => "●",
            "IN_PROGRESS" => "◉",
            _ => "○",
        };
        trend.push_span(dot.fg(color));
    }
    right(&mut trend, inner, fit(&note, inner).fg(MUTED));
    frame.render_widget(trend, line(2));
}

const HINTS: [&str; 6] = [
    "↵ read  c reviews  T timeline  d deploys  R tags  m mine  v requests  / repos  ←→ tabs  ?",
    "↵ read  c reviews  T timeline  d deploys  R tags  m mine  / repos  Tab  ?",
    "↵ read  c  T timeline  d deploys  R tags  m  / repos  ?",
    "↵ read  c  T timeline  d  m  /  Tab  ?",
    "↵ read  c  d  m  /  ?",
    "↵ read  c  d  m  ?",
];
const NESTED_HINTS: [&str; 6] = [
    "q back  ↵ read  c reviews  T timeline  d deploys  R tags  m mine  / repos  ←→ tabs  ?",
    "q back  ↵ read  c reviews  T timeline  d deploys  R tags  m  / repos  ?",
    "q back  ↵ read  c  T timeline  d deploys  R tags  /  ?",
    "q back  ↵ read  c  T  d  R  /  ?",
    "q back  ↵ read  /  ?",
    "q back  ↵ read  ?",
];

impl Board {
    /// Branch, CI and last push of the default branch.
    fn identity(&self, data: &Snapshot, width: usize) -> Row {
        let (owner, name) = self.repo.split_once('/').unwrap_or(("", &self.repo));
        let mut header = Line::from(format!(" {} ", fit(name, width / 2)).fg(BG).bg(BLUE).bold());
        let about = &data.about;
        let mut parts = vec![vec![fit(owner, 24).fg(MUTED)]];
        if let Some(branch) = &about.branch {
            let mut part = vec![fit(branch, 24).fg(VIOLET).bold()];
            if let Some(state) = &about.ci {
                let (icon, color) = badge(state);
                part.push(format!(" {icon}").fg(color).bold());
            }
            if let Some(sha) = about.head.as_deref().and_then(|s| s.get(..7)) {
                part.push(format!(" {sha}").fg(MUTED));
            }
            parts.push(part);
        }
        if let Some(pushed) = about.pushed.as_deref().and_then(time::since) {
            parts.push(vec![format!("pushed {pushed}").fg(INK)]);
        }
        if about.archived {
            parts.push(vec!["Archived".fg(GOLD).bold()]);
        }
        for part in parts {
            let size: usize = part.iter().map(Span::width).sum();
            // Leave room for the sync indicator.
            if header.width() + size + 12 > width {
                break;
            }
            header.push_span(
                if header.spans.len() == 1 {
                    "  "
                } else {
                    "  ·  "
                }
                .fg(MUTED),
            );
            header.spans.extend(part);
        }
        header
    }

    fn tab_bar(&self, data: &Snapshot, area: Rect, counter: &str, targets: &mut Targets) -> Row {
        let width = usize::from(area.width);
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
        let active = self.tab();
        let label = |tab: Tab, counts: bool| -> (String, Color) {
            let (name, count, color) = match tab {
                Tab::Open => ("Open", Some(data.open.len()), MUTED),
                Tab::Mine => ("Mine", Some(mine), MUTED),
                Tab::Requested => (
                    "Requested",
                    Some(requests),
                    if requests > 0 { GOLD } else { MUTED },
                ),
                Tab::Merged => ("Merged", None, MUTED),
                Tab::Deploys => ("Deploys", None, MUTED),
                Tab::Tags => (
                    "Tags",
                    self.catalog
                        .as_ref()
                        .map(|c| c.tags.total)
                        .filter(|n| *n > 0),
                    MUTED,
                ),
            };
            match count.filter(|_| counts || tab == active) {
                Some(n) => (format!("{name} {}", compact(n)), color),
                None => (name.to_owned(), color),
            }
        };
        let counts = TABS
            .iter()
            .map(|t| label(*t, true).0.width() + 3)
            .sum::<usize>()
            <= width;
        let mut bar = Line::default();
        for (key, tab) in ('1'..).zip(TABS) {
            let (text, color) = label(tab, counts);
            let cell = format!(" {text} ");
            if bar.width() + cell.width() > width {
                break;
            }
            targets.key(area, bar.width(), cell.width(), KeyCode::Char(key));
            if tab == active {
                bar.push_span(cell.fg(BG).bg(BLUE).bold());
            } else {
                let (name, count) = text.split_once(' ').unwrap_or((&text, ""));
                bar.push_span(format!(" {name}").fg(INK));
                bar.push_span(format!(" {count}").fg(color));
                if count.is_empty() {
                    // Keep every cell as wide as its click target.
                    bar.spans.pop();
                    bar.push_span(" ");
                } else {
                    bar.push_span(" ");
                }
            }
            bar.push_span(" ");
        }
        right(&mut bar, width, counter.to_owned().fg(MUTED));
        bar
    }

    /// Returns the rows used.
    fn tiles(&self, frame: &mut Frame, top: u16, targets: &mut Targets) -> u16 {
        let area = frame.area();
        let width = area.width - 2;
        let Some(events) = self.deployments().filter(|e| !e.is_empty()) else {
            return 0;
        };
        let live = latest(events);
        let shown = live.len().min(usize::from(width / 20).max(1));
        let count = u16::try_from(shown).unwrap_or(1);
        let each = ((width - (count - 1)) / count).min(36);
        for (i, current) in live.iter().take(shown).enumerate() {
            let x = 1 + u16::try_from(i).unwrap_or_default() * (each + 1);
            let rect = Rect::new(x, top, each, 4);
            let attempts = events
                .iter()
                .filter(|d| d.environment == current.environment)
                .take(10)
                .collect::<Vec<_>>();
            let pull = self
                .pull_at(&current.commit_oid)
                .map(|p| format!("#{}", p.number));
            let focused = self.environment.as_deref() == Some(current.environment.as_str());
            tile(frame, rect, current, &attempts, pull, focused);
            targets.bind(rect, Click::Environment(i));
        }
        4
    }

    pub(super) fn draw(&self, frame: &mut Frame, targets: &mut Targets) {
        self.draw_board(frame, targets);
        let area = frame.area();
        if let Some(picker) = &self.picker
            && area.height > 2
        {
            let rect = Rect::new(0, 1, area.width, area.height - 1);
            picker.draw(frame, rect, &self.directory, &self.repo, targets);
        }
    }

    fn draw_board(&self, frame: &mut Frame, targets: &mut Targets) {
        let area = frame.area();
        frame.render_widget(Block::default().bg(BG).fg(INK), area);
        if area.width < 22 || area.height < 7 {
            frame.render_widget("Resize pane", area);
            return;
        }
        let width = usize::from(area.width - 2);
        let height = usize::from(area.height);
        let row = |y| Rect::new(1, y, area.width - 2, 1);
        // Short or narrow panes keep the dense layout of a four-repository grid.
        let rich = height >= 24 && width >= 60;
        let name = self.repo.rsplit('/').next().unwrap_or_default();
        let mut header = Line::from(format!(" {} ", fit(name, width / 2)).fg(BG).bg(BLUE).bold());
        if let Some(data) = &self.snapshot {
            if rich {
                header = self.identity(data, width);
            } else {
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
        }
        let sync = if self.syncing() {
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
                "  ↑↓ j/k    Select a row",
                "  ←→ h/l    Next or previous tab",
                "  1 – 6     Open, mine, requested, merged, deploys, tags",
                "  Enter     Read PR and diff, or open a release",
                "  c         Comments and reviews",
                "  T         Timeline and review requests",
                "  a, y      Approve in PR or comments",
                "  o         Open on GitHub",
                "  m / v     Mine / review requested",
                "  t / Tab   Open / recently merged",
                "  d         Deployment history · e one environment",
                "  R         Tags and releases",
                "  /         Open another repository",
                "  r         Refresh now",
                "  q         Back or close this pane",
                "  ◷ age     Time since the PR was opened",
                "  ● open    ✓ resolved   + partial count",
                "  ✓ pass    ✕ fail   ◷ queued   ◉ running",
                "  ○ inactive   – no reported status",
                "  ◆ release   ◇ tag without a release",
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
                .unwrap_or_else(|| "Loading pull requests…".into());
            frame.render_widget(text.fg(MUTED), row(2));
            let bar = row(area.height - 1);
            let keys = if self.nested {
                "r retry  / repos  q back"
            } else {
                "r retry  / repos  q close"
            };
            frame.render_widget(targets.shortcuts(bar, keys), bar);
            return;
        };
        let mut top = 1;
        if rich
            && height >= 28
            && let Some(about) = &data.about.description
        {
            frame.render_widget(fit(about, width).fg(MUTED).italic(), row(top));
            top += 1;
        }
        let tiles = if rich {
            self.tiles(frame, top, targets)
        } else {
            0
        };
        if tiles == 0 {
            frame.render_widget(
                environments(
                    self.catalog.as_ref().map(|c| c.deployments.as_deref()),
                    width,
                )
                .bg(PANEL),
                row(top),
            );
            targets.bind(row(top), Click::Key(KeyCode::Char('d')));
            top += 1;
        }
        top += tiles;
        let cards = self.cards();
        let tab = self.tab();
        let rollouts = self.rollouts();
        let tags = self.releases();
        let live = self.deployments().map(latest).unwrap_or_default();
        let (index, count, step) = match tab {
            Tab::Deploys => (self.history.unwrap_or_default(), rollouts.len(), 1),
            Tab::Tags => (self.tags.unwrap_or_default(), tags.len(), 1),
            _ => (self.selected, cards.len(), 2),
        };
        let counter = if count == 0 {
            "0".to_owned()
        } else {
            format!("{}/{}", index + 1, count)
        };
        if rich {
            let bar = self.tab_bar(data, row(top), &counter, targets);
            frame.render_widget(bar, row(top));
        } else {
            let label = match (tab, &self.environment) {
                (Tab::Deploys, Some(name)) => format!("Deployments · {} · UTC", fit(env(name), 12)),
                (Tab::Deploys, None) => "Deployments · UTC".into(),
                (Tab::Tags, _) => "Tags and releases".into(),
                (Tab::Open, _) => "Open PRs".into(),
                (Tab::Mine, _) => "My PRs".into(),
                (Tab::Requested, _) => "Review requested".into(),
                (Tab::Merged, _) => "Recently merged".into(),
            };
            frame.render_widget(divider(&label, &counter, width), row(top));
        }
        top += 1;
        let show_detail = height >= 12;
        let mut bottom = area.height - 1; // First row reserved for the footer or a pinned section.
        if tab == Tab::Open {
            let pinned = if rich {
                tags.iter().take(if height >= 32 { 3 } else { 2 })
            } else {
                tags.iter().take(0)
            };
            if pinned.len() > 0 {
                bottom -= 1 + u16::try_from(pinned.len()).unwrap_or_default();
                let hint = match self.unreleased() {
                    Some((0, _)) => "Nothing merged since · R all".to_owned(),
                    Some((n, more)) => {
                        format!("{n}{} merged since · R all", if more { "+" } else { "" })
                    }
                    None => "R all".to_owned(),
                };
                frame.render_widget(divider("Latest tags", &hint, width), row(bottom));
                targets.bind(row(bottom), Click::Key(KeyCode::Char('R')));
                let name = name_width(tags, width);
                for (y, (i, tag)) in (bottom + 1..).zip(pinned.enumerate()) {
                    targets.bind(row(y), Click::Tag(i));
                    let pull = self.pull_at(&tag.oid);
                    frame.render_widget(tag_row(tag, &live, pull, name, width, false), row(y));
                }
            }
            // Reserve a full open card even in a short split.
            let free = usize::from(bottom).saturating_sub(usize::from(top) + 3);
            let recent = data.merged.iter().take(3.min(free));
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
        let capacity =
            usize::from(bottom).saturating_sub(usize::from(top) + usize::from(show_detail)) / step;
        let start = index
            .saturating_sub(capacity / 2)
            .min(count.saturating_sub(capacity));
        if count == 0 {
            let message = match tab {
                Tab::Deploys | Tab::Tags if self.catalog.is_none() => "Loading…",
                Tab::Deploys if self.deployments().is_none() => "Deployments unavailable",
                Tab::Deploys => "No deployments reported",
                Tab::Tags => "No tags in this repository",
                _ => "No PRs in this view",
            };
            frame.render_widget(format!("  {message}").fg(MUTED), row(top + 1));
        }
        let name = name_width(tags, width);
        let mut y = top;
        for i in start..(start + capacity).min(count) {
            let selected = i == index;
            targets.bind(row(y), Click::Select(i));
            match tab {
                Tab::Deploys => {
                    if let Some(d) = rollouts.get(i) {
                        let pull = self.pull_at(&d.commit_oid);
                        frame.render_widget(deployment_row(d, pull, width, selected), row(y));
                    }
                    y += 1;
                }
                Tab::Tags => {
                    if let Some(tag) = tags.get(i) {
                        let pull = self.pull_at(&tag.oid);
                        frame.render_widget(
                            tag_row(tag, &live, pull, name, width, selected),
                            row(y),
                        );
                    }
                    y += 1;
                }
                _ => {
                    if let Some(c) = cards.get(i) {
                        let merged = tab == Tab::Merged;
                        let title = card_heading(c, selected, width, &data.viewer, !merged);
                        let state = card_status(c, &data.viewer, merged, width);
                        let bg = if selected { PANEL } else { BG };
                        frame.render_widget(title.bg(bg), row(y));
                        frame.render_widget(state.bg(bg), row(y + 1));
                        targets.bind(row(y + 1), Click::Select(i));
                    }
                    y += 2;
                }
            }
        }
        if show_detail {
            let pull = |sha: &str| {
                self.pull_at(sha)
                    .map(|p| format!("  #{}", p.number))
                    .unwrap_or_default()
            };
            let detail = match tab {
                Tab::Deploys => rollouts.get(index).map(|d| {
                    format!(
                        "{} · {}{}  {} UTC",
                        clean(&d.environment),
                        d.commit_oid.get(..8).unwrap_or_default(),
                        pull(&d.commit_oid),
                        d.time()
                    )
                }),
                Tab::Tags => tags.get(index).map(|tag| {
                    let title = tag
                        .release
                        .as_ref()
                        .map(|r| r.name.as_deref().filter(|n| !n.trim().is_empty()))
                        .map_or("No release notes", |name| {
                            name.unwrap_or("Untitled release")
                        });
                    let when = tag
                        .date()
                        .and_then(time::minute)
                        .map(|at| format!("  {at} UTC"))
                        .unwrap_or_default();
                    format!(
                        "{}{}{when}  {}",
                        tag.oid.get(..8).unwrap_or_default(),
                        pull(&tag.oid),
                        clean(title)
                    )
                }),
                _ => cards.get(index).map(|p| {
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
                    let opened = p
                        .created_at
                        .as_deref()
                        .and_then(time::day)
                        .filter(|_| width >= 60)
                        .map(|day| format!("  opened {day}"))
                        .unwrap_or_default();
                    let room =
                        width.saturating_sub(summary.width() + sha.len() + opened.width() + 7);
                    format!("{sha}  {summary}{opened}  {}", fit(&p.head_ref_name, room))
                }),
            };
            if let Some(text) = detail {
                frame.render_widget(fit(&text, width).fg(MUTED), row(bottom - 1));
            }
        }
        let bar = row(area.height - 1);
        let footer = if let Some(msg) = &self.message {
            Line::from(fit(msg, width).fg(RED))
        } else {
            let hints: &[&'static str] = match tab {
                Tab::Deploys => &[
                    "d back  ↵ read PR  e environment  o GitHub  r refresh  ←→ tabs",
                    "d back  ↵ read PR  e environment  r refresh",
                    "d back  e environment  ↑↓ history",
                    "d back  r refresh  ↑↓ history",
                ],
                Tab::Tags => &[
                    "R back  ↵ open release  r refresh  ↑↓ tags  ←→ tabs",
                    "R back  ↵ open release  r refresh",
                    "R back  ↵ open",
                ],
                _ if self.nested => &NESTED_HINTS,
                _ => &HINTS,
            };
            let hint = hints
                .iter()
                .copied()
                .find(|h| h.width() <= width)
                .unwrap_or("?");
            targets.shortcuts(bar, hint)
        };
        frame.render_widget(footer, row(area.height - 1));
    }
}
