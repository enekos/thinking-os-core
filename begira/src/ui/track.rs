//! Two rows that stay on screen: the gates between this PR and its merge,
//! and the next thing somebody has to do about them.
use super::{App, Click, KeyCode, Load, Overlay};
use crate::github::checks::{Report, State};
use crate::github::merge::Verdict;
use crate::github::reviews::Standing;
use crate::page::{BG, BLUE, GOLD, GREEN, INK, MUTED, PANEL, RAIL, RED, VIOLET, clean, fit};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};
use ratatui::{Frame, layout::Rect};
use unicode_width::UnicodeWidthStr;

const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub(super) fn spinner(beat: usize) -> &'static str {
    FRAMES[beat % FRAMES.len()]
}

/// One gate at three sizes, for wide, narrow and very narrow panes.
struct Gate {
    sizes: [Vec<Span<'static>>; 3],
    key: KeyCode,
    done: bool,
}

impl Gate {
    fn new(icon: &'static str, color: Color, labels: [String; 3], key: char, done: bool) -> Self {
        Self {
            sizes: labels.map(|label| {
                if label.is_empty() {
                    vec![icon.fg(color).bold()]
                } else {
                    vec![format!("{icon} {label}").fg(color).bold()]
                }
            }),
            key: KeyCode::Char(key),
            done,
        }
    }

    fn named(icon: &'static str, color: Color, long: &str, short: &str, key: char) -> Self {
        let labels = [long.to_owned(), short.to_owned(), String::new()];
        Self::new(icon, color, labels, key, false)
    }

    fn done(mut self) -> Self {
        self.done = true;
        self
    }

    fn width(&self, size: usize) -> usize {
        self.sizes[size].iter().map(Span::width).sum()
    }
}

#[derive(Debug)]
struct Todo {
    text: String,
    color: Color,
    key: char,
}

fn plural(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

impl Report {
    fn count(&self, matches: impl Fn(State) -> bool) -> usize {
        self.checks.iter().filter(|c| matches(c.state)).count()
    }

    fn pending(&self) -> usize {
        self.count(State::in_progress)
    }

    fn failed(&self) -> usize {
        self.count(|s| matches!(s, State::Failed | State::Cancelled))
    }
}

/// The rail after the CI gate doubles as its progress bar.
fn progress(cells: usize, done: usize, total: usize, beat: usize) -> Vec<Span<'static>> {
    let filled = (cells * done).checked_div(total).unwrap_or_default();
    // Leave a short pause before the glint starts over.
    let glint = beat % (cells + 5);
    (0..cells)
        .map(|i| {
            let color = match glint.checked_sub(i) {
                Some(0) => INK,
                Some(1 | 2) => BLUE,
                _ if i < filled => GREEN,
                _ => RAIL,
            };
            "━".fg(color)
        })
        .collect()
}

impl App {
    /// Only running checks need redraws without any input or new data.
    pub(super) fn animated(&self) -> bool {
        matches!(
            self.overlay,
            Overlay::None | Overlay::Checks(_) | Overlay::Reviews(_)
        ) && match &self.data.checks {
            Load::Loading(_) => true,
            Load::Ready(report) => report.pending() > 0,
            Load::Error(_) => false,
        }
    }

    /// Unresolved threads on current code, unresolved but outdated, resolved.
    fn standings(&self) -> (usize, usize, usize) {
        let count = |standing| {
            self.data
                .reviews
                .items()
                .iter()
                .filter(|t| t.standing() == standing)
                .count()
        };
        (
            count(Standing::Open),
            count(Standing::Outdated),
            count(Standing::Resolved),
        )
    }

    fn ci_gate(&self) -> Gate {
        let report = match &self.data.checks {
            Load::Loading(_) => {
                return Gate::named(spinner(self.beat), MUTED, "CI", "CI", 'i');
            }
            Load::Error(_) => return Gate::named("!", RED, "CI unavailable", "CI", 'i'),
            Load::Ready(report) => report,
        };
        let total = report.checks.len();
        let (failed, pending) = (report.failed(), report.pending());
        if failed > 0 {
            let labels = [
                format!("CI {failed} failed"),
                format!("CI {failed}"),
                failed.to_string(),
            ];
            Gate::new("✕", RED, labels, 'i', false)
        } else if pending > 0 {
            let count = format!("{}/{total}", total - pending);
            let labels = [format!("CI {count}"), format!("CI {count}"), count];
            Gate::new(spinner(self.beat), BLUE, labels, 'i', false)
        } else if total == 0 {
            Gate::named("–", MUTED, "No CI runs", "CI", 'i').done()
        } else if report.count(|s| s == State::Unknown) > 0 {
            Gate::named("?", GOLD, "CI unknown", "CI", 'i')
        } else {
            Gate::named("✓", GREEN, "CI passed", "CI", 'i').done()
        }
    }

    fn thread_gate(&self) -> Gate {
        match &self.data.reviews {
            Load::Loading(_) => return Gate::named("…", MUTED, "Threads", "Threads", 'c'),
            Load::Error(_) => {
                return Gate::named("!", RED, "Threads unavailable", "Threads", 'c');
            }
            Load::Ready(_) => {}
        }
        let (open, outdated, resolved) = self.standings();
        if open + outdated == 0 {
            return if resolved == 0 {
                Gate::named("–", MUTED, "No threads", "Threads", 'c')
            } else {
                Gate::named(
                    "✓",
                    GREEN,
                    &format!("{resolved} resolved"),
                    &resolved.to_string(),
                    'c',
                )
            }
            .done();
        }
        let mut sizes = [vec![], vec![], vec![]];
        for (n, icon, word, color) in [
            (open, "●", "unresolved", GOLD),
            (outdated, "◌", "outdated", VIOLET),
        ] {
            if n == 0 {
                continue;
            }
            for (size, spans) in sizes.iter_mut().enumerate() {
                if !spans.is_empty() {
                    spans.push(if size == 0 { "  " } else { " " }.into());
                }
                let text = match size {
                    0 => format!("{icon} {n} {word}"),
                    1 => format!("{icon} {n}"),
                    _ => format!("{icon}{n}"),
                };
                spans.push(text.fg(color).bold());
            }
        }
        Gate {
            sizes,
            key: KeyCode::Char('c'),
            done: false,
        }
    }

    fn review_gate(&self) -> Gate {
        if matches!(&self.data.details, Load::Ready(info) if info.draft && !info.merged) {
            return Gate::named("○", GOLD, "Draft", "Draft", 'D');
        }
        let decision = match &self.data.checks {
            Load::Ready(report) => report.merge.decision(),
            _ => None,
        };
        let count = self.data.bodies.items().len();
        match (decision, &self.data.bodies) {
            (Some("APPROVED"), _) => Gate::named("✓", GREEN, "Approved", "Review", 't').done(),
            (Some("CHANGES_REQUESTED"), _) => {
                Gate::named("✕", RED, "Changes requested", "Changes", 'c')
            }
            (Some("REVIEW_REQUIRED"), _) => Gate::named("○", GOLD, "Needs approval", "Review", 't'),
            (_, Load::Error(_)) => Gate::named("!", RED, "Reviews unavailable", "Review", 'c'),
            (_, Load::Loading(_)) => Gate::named("…", MUTED, "Review", "Review", 'c'),
            _ if count > 0 => {
                Gate::named("◆", BLUE, &plural(count, "review"), "Review", 'c').done()
            }
            // Nothing asks for a review here, so this gate does not hold anyone up.
            _ => Gate::named("–", MUTED, "No reviews", "Review", 't').done(),
        }
    }

    fn merge_gate(&self) -> Gate {
        match self.data.merge_verdict(self.stale) {
            Verdict::Ready(_) => Gate::named("✓", GREEN, "Mergeable", "Merge", 'M'),
            Verdict::Merged => Gate::named("✓", VIOLET, "Merged", "Merged", 'M'),
            Verdict::Closed => Gate::named("✕", RED, "Closed", "Closed", 'M'),
            Verdict::Unknown(_) => Gate::named("?", MUTED, "Merge", "Merge", 'M'),
            Verdict::Blocked(_) => match &self.data.checks {
                Load::Ready(report) if report.merge.conflicting() => {
                    Gate::named("✕", RED, "Conflicts", "Conflicts", 'M')
                }
                _ => Gate::named("○", MUTED, "Merge blocked", "Merge", 'M'),
            },
        }
    }

    /// The gates and the columns each one occupies.
    pub(super) fn track(&self, width: u16) -> (Line<'static>, Vec<(usize, usize, KeyCode)>) {
        let width = usize::from(width);
        let gates = [
            self.ci_gate(),
            self.thread_gate(),
            self.review_gate(),
            self.merge_gate(),
        ];
        let links = gates.len() - 1;
        let used = |size: usize| gates.iter().map(|gate| gate.width(size)).sum::<usize>();
        // Labels keep a rail of at least two cells. Icons sit a space apart.
        let size = (0..2)
            .find(|size| used(*size) + links * 4 <= width)
            .unwrap_or(2);
        let spare = width.saturating_sub(used(size));
        let mut line = Line::default().bg(PANEL);
        let mut hits = vec![];
        for (i, mut gate) in gates.into_iter().enumerate() {
            let len = gate.width(size);
            if line.width() + len > width {
                break;
            }
            hits.push((line.width(), len, gate.key));
            line.spans.append(&mut gate.sizes[size]);
            if i == links {
                break;
            }
            let link = spare / links + usize::from(i < spare % links);
            let Some(cells) = link.checked_sub(2).filter(|n| *n > 0) else {
                line.push_span(" ".repeat(link.min(1)));
                continue;
            };
            line.push_span(" ");
            match &self.data.checks {
                Load::Ready(report) if i == 0 && report.pending() > 0 => {
                    let total = report.checks.len();
                    let done = total - report.pending();
                    line.spans.extend(progress(cells, done, total, self.beat));
                }
                _ => line.push_span("━".repeat(cells).fg(if gate.done { GREEN } else { RAIL })),
            }
            line.push_span(" ");
        }
        (line, hits)
    }

    /// What is left, most urgent first. The wording depends on whose PR it is.
    fn todos(&self) -> Vec<Todo> {
        let verdict = self.data.merge_verdict(self.stale);
        let mut todos = vec![];
        let mut add = |text: String, color, key| todos.push(Todo { text, color, key });
        let info = match (&verdict, &self.data.details) {
            (Verdict::Merged, _) => {
                add("Already merged".into(), VIOLET, 'r');
                return todos;
            }
            (Verdict::Closed, _) => {
                add("Reopen this PR to merge".into(), RED, 'o');
                return todos;
            }
            (_, Load::Ready(info)) => Some(info),
            _ => None,
        };
        let report = match &self.data.checks {
            Load::Ready(report) => Some(report),
            _ => None,
        };
        let theirs = report.is_some_and(|r| r.merge.viewer_is_author() == Some(false));
        let say = |mine: &str, other: String| {
            if theirs {
                other
            } else {
                format!("{mine} {other}")
            }
        };
        let draft =
            info.is_some_and(|info| info.draft) || report.is_some_and(|r| r.merge.is_draft());
        let decision = report.and_then(|r| r.merge.decision());
        let (open, outdated, _) = self.standings();
        if self.stale {
            // Every step below may already be done.
            add("Cached data, refresh".into(), GOLD, 'r');
        }
        if let Some(report) = report {
            if theirs && !draft && !report.merge.viewer_reviewed() && decision != Some("APPROVED") {
                add("Review this PR".into(), BLUE, 'd');
            }
            if let Some(obstacle) = report.merge.obstacle() {
                add(obstacle, RED, 'M');
            }
            let failed = report.failed();
            if failed > 0 {
                let mut text = say("Fix", plural(failed, "failed check"));
                if failed == 1
                    && let Some(check) = report.checks.first()
                {
                    text = format!("{text}: {}", clean(&check.name));
                }
                add(text, RED, 'i');
            }
        }
        if decision == Some("CHANGES_REQUESTED") && open == 0 {
            add(say("Address", "requested changes".into()), RED, 'c');
        }
        if open > 0 {
            add(say("Answer", plural(open, "unresolved thread")), GOLD, 'u');
        }
        if outdated > 0 {
            add(
                say("Close out", plural(outdated, "outdated thread")),
                VIOLET,
                'c',
            );
        }
        if draft {
            let text = if theirs {
                "Still a draft"
            } else {
                "Mark ready for review"
            };
            add(text.into(), GOLD, 'D');
        }
        // Rules that only GitHub can explain go ahead of checks nobody can hurry.
        if let Some(report) = report {
            if decision == Some("REVIEW_REQUIRED") && !draft {
                add(say("Get", "an approval".into()), GOLD, 't');
            }
            if !draft && matches!(verdict, Verdict::Blocked(_)) && report.merge.obstacle().is_none()
            {
                for rule in report.merge.policy(&report.checks, open + outdated > 0) {
                    // The row draws its own key after each step.
                    match rule.strip_suffix(" · o view on GitHub") {
                        Some(rule) => add(rule.into(), GOLD, 'o'),
                        None => add(rule, GOLD, 'M'),
                    }
                }
            }
        }
        if let Verdict::Unknown(reason) = &verdict
            && !self.stale
        {
            add(reason.trim_end_matches(" · r refresh").into(), MUTED, 'r');
        }
        if let Some(pending) = report.map(Report::pending).filter(|n| *n > 0) {
            add(format!("Wait for {}", plural(pending, "check")), BLUE, 'i');
        }
        let (text, color, key) = match verdict {
            Verdict::Blocked(reason) if todos.is_empty() => (reason, RED, 'M'),
            Verdict::Ready(_) if todos.is_empty() => ("Ready to merge".into(), GREEN, 'M'),
            _ => return todos,
        };
        todos.push(Todo { text, color, key });
        todos
    }

    /// The to-do row, ending in the merge button.
    pub(super) fn next_line(&self, width: u16) -> (Line<'static>, Vec<(usize, usize, KeyCode)>) {
        let width = usize::from(width);
        let ready = matches!(self.data.merge_verdict(self.stale), Verdict::Ready(_));
        let action = match (ready, width) {
            (_, ..24) => " M ",
            (true, _) => " M Merge ",
            (false, _) => " M Why? ",
        };
        let room = width.saturating_sub(action.len() + 1);
        let mut line = Line::default().bg(PANEL);
        let mut hits = vec![];
        let todos = self.todos();
        let count = todos.len();
        for (i, todo) in todos.into_iter().enumerate() {
            let left = count - i;
            let text = clean(&todo.text);
            let start = line.width();
            if i == 0 {
                line.push_span("▸ ".fg(todo.color).bold());
                line.push_span(fit(&text, room.saturating_sub(2)).fg(todo.color).bold());
            } else {
                // Keep space for the count of whatever does not fit.
                let reserve = if left > 1 { 4 } else { 0 };
                // The separator and the shortcut take four cells and two.
                let space = room.saturating_sub(start + 6 + reserve);
                if space < text.width().min(18) {
                    if start + 4 <= room {
                        line.push_span(format!("  +{left}").fg(MUTED));
                        hits.push((start, line.width() - start, KeyCode::Char('M')));
                    }
                    break;
                }
                let color = if todo.color == MUTED { MUTED } else { INK };
                line.push_span("  · ".fg(RAIL));
                line.push_span(fit(&text, space).fg(color));
            }
            if line.width() + 2 <= room {
                line.push_span(format!(" {}", todo.key).fg(BLUE).bold());
            }
            hits.push((start, line.width() - start, KeyCode::Char(todo.key)));
        }
        let gap = width.saturating_sub(line.width() + action.len());
        line.push_span(" ".repeat(gap));
        hits.push((line.width(), action.len(), KeyCode::Char('M')));
        line.push_span(if ready {
            action.fg(BG).bg(GREEN).bold()
        } else {
            action.fg(BLUE).bg(RAIL).bold()
        });
        (line, hits)
    }

    pub(super) fn draw_next(&mut self, frame: &mut Frame, bar: Rect) {
        let (line, hits) = self.next_line(bar.width);
        for (start, len, key) in hits {
            self.targets.key(bar, start, len, key);
        }
        frame.render_widget(line, bar);
    }

    pub(super) fn draw_track(&mut self, frame: &mut Frame, bar: Rect) {
        let mut bar = bar;
        if matches!(self.overlay, Overlay::None | Overlay::Reviews(_))
            && let Load::Ready(snapshot) = &self.data.draft
            && let Some(n) = snapshot.count()
        {
            let label = if bar.width >= 34 {
                format!(" R Submit ({n}) ")
            } else {
                format!(" R {n} ")
            };
            let w = u16::try_from(label.len())
                .unwrap_or_default()
                .min(bar.width);
            let area = Rect::new(bar.right() - w, bar.y, w, 1);
            self.targets.bind(area, Click::Key(KeyCode::Char('R')));
            frame.render_widget(label.fg(BG).bg(GOLD).bold(), area);
            bar.width = bar.width.saturating_sub(w + 1);
        }
        let (line, hits) = self.track(bar.width);
        if !self.overlay.editing() {
            for (start, len, key) in hits {
                self.targets.key(bar, start, len, key);
            }
        }
        frame.render_widget(line, bar);
    }
}
