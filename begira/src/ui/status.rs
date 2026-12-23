use super::{App, Click, KeyCode, Load, Overlay};
use crate::github::checks::{Check, Report, State};
use crate::github::reviews::ThreadAction;
use crate::page::{BLUE, FOCUS, GOLD, GREEN, INK, MUTED, PANEL, RED, ReviewTarget, clean};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};
use ratatui::{Frame, layout::Rect};

fn state_label(state: State) -> (&'static str, Color) {
    match state {
        State::Failed => ("✕ Failed", RED),
        State::Cancelled => ("⊘ Cancelled", RED),
        State::Running => ("◉ Running", BLUE),
        State::Queued => ("◷ Queued", GOLD),
        State::Pending => ("◷ Pending", GOLD),
        State::Unknown => ("? Unknown", MUTED),
        State::Passed => ("✓ Passed", GREEN),
        State::Skipped => ("– Skipped", MUTED),
        State::Neutral => ("– Neutral", MUTED),
    }
}

impl Load<Report> {
    pub(super) fn items(&self) -> &[Check] {
        match self {
            Self::Ready(report) => &report.checks,
            _ => &[],
        }
    }
}

fn ci_label(checks: &Load<Report>, width: u16) -> Span<'static> {
    match checks {
        Load::Loading(_) => "CI …".fg(MUTED),
        Load::Error(_) => "CI unavailable".fg(RED),
        Load::Ready(report) => {
            let checks = &report.checks;
            let Some(first) = checks.first() else {
                return "CI · No runs".fg(MUTED);
            };
            let (label, color) = state_label(first.state);
            let text = match first.state {
                State::Failed if width >= 38 => {
                    let failures = checks.iter().filter(|c| c.state == State::Failed).count();
                    format!("CI ✕ {failures} failed")
                }
                state if state.in_progress() && width >= 54 => {
                    let done = checks.iter().filter(|c| !c.state.in_progress()).count();
                    format!("CI {label} {done}/{} done", checks.len())
                }
                State::Passed if width >= 38 => {
                    let passed = checks.iter().filter(|c| c.state == State::Passed).count();
                    format!("CI ✓ {passed} passed")
                }
                _ => format!("CI {label}"),
            };
            text.fg(color).bold()
        }
    }
}

impl App {
    pub(super) fn status(&self, width: u16) -> Line<'static> {
        let mut line = Line::default().bg(PANEL);
        let ci = ci_label(&self.data.checks, width);
        let count = self.data.bodies.items().len();
        let body_label = match &self.data.bodies {
            Load::Loading(_) => "PR reviews …".fg(MUTED),
            Load::Error(_) => "PR reviews unavailable".fg(RED),
            Load::Ready(_) => match count {
                0 if matches!(&self.data.checks, Load::Ready(report) if report.merge.approved()) => {
                    "✓ Approved".fg(GREEN)
                }
                0 => "No reviews".fg(MUTED),
                1 => "1 PR review".fg(BLUE),
                _ => format!("{count} PR reviews").fg(BLUE),
            },
        };
        let (reviews, extra) = match &self.data.reviews {
            Load::Loading(_) => ("Reviews …".fg(MUTED), String::new()),
            Load::Error(_) => ("Reviews unavailable".fg(RED), String::new()),
            Load::Ready(threads) if threads.is_empty() => (body_label.clone(), String::new()),
            Load::Ready(threads) => {
                let open = threads.iter().filter(|t| !t.is_resolved).count();
                let resolved = threads.len() - open;
                if open == 0 {
                    (
                        format!("✓ All {resolved} resolved").fg(GREEN),
                        String::new(),
                    )
                } else {
                    (
                        format!("● {open} unresolved").fg(GOLD).bold(),
                        format!("   ✓ {resolved} resolved"),
                    )
                }
            }
        };
        let width = usize::from(width);
        if ci.width() + reviews.width() + 3 > width {
            line.push_span(ci);
            if let Load::Ready(threads) = &self.data.reviews {
                let open = threads.iter().filter(|t| !t.is_resolved).count();
                line.push_span(format!("  {open} open").fg(if open > 0 { GOLD } else { GREEN }));
            }
        } else {
            line.push_span(ci);
            line.push_span("   ");
            line.push_span(reviews);
        }
        if line.width() + extra.chars().count() <= width {
            line.push_span(extra.fg(MUTED));
        }
        if !self.data.reviews.items().is_empty()
            && (count > 0 || matches!(self.data.bodies, Load::Error(_)))
            && line.width() + body_label.width() + 3 <= width
        {
            line.push_span("   ");
            line.push_span(body_label);
        }
        line
    }

    pub(super) fn draw_status(&mut self, frame: &mut Frame, bar: Rect) {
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
            frame.render_widget(label.fg(crate::page::BG).bg(GOLD).bold(), area);
            bar.width = bar.width.saturating_sub(w + 1);
        }
        let line = self.status(bar.width);
        let width = usize::from(bar.width);
        if !self.overlay.editing() {
            let ci = line.spans.first().map_or(0, Span::width).min(width);
            self.targets.key(bar, 0, ci, KeyCode::Char('i'));
            self.targets
                .key(bar, ci, line.width().min(width) - ci, KeyCode::Char('c'));
        }
        let space = width.saturating_sub(line.width() + 2);
        frame.render_widget(line, bar);
        if matches!(self.overlay, Overlay::None)
            && let Some(hint) = ["t timeline  i checks", "t timeline"]
                .into_iter()
                .find(|h| h.len() <= space)
        {
            let w = u16::try_from(hint.len()).unwrap_or_default();
            let at = Rect::new(bar.right() - w, bar.y, w, 1);
            frame.render_widget(self.targets.shortcuts(at, hint).bg(PANEL), at);
        }
    }

    pub(super) fn review_order(&self) -> Vec<ReviewTarget> {
        let threads = self.data.reviews.items();
        let mut order = (0..threads.len())
            .map(ReviewTarget::Thread)
            .chain((0..self.data.bodies.items().len()).map(ReviewTarget::Body))
            .collect::<Vec<_>>();
        order.sort_by_key(|target| match *target {
            ReviewTarget::Body(i) => (1, false, i),
            ReviewTarget::Thread(i) => {
                let t = &threads[i];
                (
                    if t.is_resolved { 2 } else { 0 },
                    t.is_outdated,
                    self.page.review_row(*target).unwrap_or_default(),
                )
            }
        });
        order
    }

    pub(super) fn jump_review(&mut self, target: ReviewTarget) {
        let expand = match target {
            ReviewTarget::Body(_) => Some(target),
            ReviewTarget::Thread(i) => self
                .data
                .reviews
                .items()
                .get(i)
                .filter(|t| t.is_resolved)
                .map(|_| target),
        };
        if self.expanded != expand {
            self.expanded = expand;
            self.page.width = 0;
        }
        if let Some(top) = self.page.review_top(target) {
            self.top = top;
        }
        self.pending_review = None;
        self.review_focus = Some(target);
        self.jump_to_diff = false;
        self.overlay = Overlay::None;
    }

    pub(super) fn next_unresolved(&mut self, back: bool) {
        let Load::Ready(threads) = &self.data.reviews else {
            self.overlay = Overlay::Reviews(0);
            return;
        };
        let mut rows = self
            .page
            .thread_rows
            .iter()
            .copied()
            .enumerate()
            .filter(|(i, _)| threads.get(*i).is_some_and(|t| !t.is_resolved))
            .collect::<Vec<_>>();
        rows.sort_by_key(|(_, r)| *r);
        if back {
            rows.reverse();
        }
        let pos = self
            .review_focus
            .and_then(|target| self.page.review_row(target))
            .unwrap_or(self.top);
        if let Some((i, _)) = rows
            .iter()
            .find(|(_, row)| if back { *row < pos } else { *row > pos })
            .or(rows.first())
        {
            self.jump_review(ReviewTarget::Thread(*i));
        } else {
            self.overlay = Overlay::Reviews(0);
        }
    }

    fn review_lines(
        &self,
        offset: usize,
        slots: usize,
        selected: usize,
        width: u16,
    ) -> Vec<Line<'static>> {
        let mut lines = vec![];
        for (n, target) in self
            .review_order()
            .into_iter()
            .enumerate()
            .skip(offset)
            .take(slots)
        {
            let mut header = Line::from(if selected == n { "› " } else { "  " });
            let preview = match target {
                ReviewTarget::Body(i) => {
                    let Some(review) = self.data.bodies.items().get(i) else {
                        continue;
                    };
                    header.push_span("◆ PR review ".fg(BLUE));
                    header.push_span(clean(&review.comment.author()).fg(BLUE).bold());
                    header.push_span(format!("  {}", review.verdict()).fg(MUTED));
                    review.comment.preview()
                }
                ReviewTarget::Thread(i) => {
                    let Some(t) = self.data.reviews.items().get(i) else {
                        continue;
                    };
                    header.push_span(if t.is_resolved {
                        "✓ Resolved ".fg(GREEN)
                    } else {
                        "● Open ".fg(GOLD)
                    });
                    let first = t.comments.nodes.first();
                    let name = first.map(|c| clean(&c.author())).unwrap_or_default();
                    header.push_span(format!("{name}  ").fg(BLUE).bold());
                    if t.is_outdated {
                        header.push_span("Outdated  ".fg(GOLD));
                    }
                    let file = t.path.rsplit('/').next().unwrap_or_default();
                    header.push_span(format!("{} {}", clean(file), t.location()).fg(INK));
                    let n_replies = t.comments.total_count.saturating_sub(1);
                    if n_replies > 0 {
                        header.push_span(format!("   ↳ {n_replies}").fg(MUTED));
                    }
                    first.map(|c| c.preview()).unwrap_or_default()
                }
            };
            let preview = crate::page::fit(
                &crate::page::preview(preview),
                usize::from(width).saturating_sub(4),
            );
            let text = Line::from(format!("  │ {preview}")).fg(MUTED);
            if selected == n {
                lines.extend([header.bg(FOCUS), text.bg(FOCUS)]);
            } else {
                lines.extend([header, text]);
            }
        }
        if lines.is_empty() {
            match &self.data.reviews {
                Load::Error(e) => lines.push(clean(e).fg(RED).into()),
                Load::Loading(_) => lines.push("Loading inline threads…".fg(MUTED).into()),
                _ => {}
            }
            match &self.data.bodies {
                Load::Error(e) => lines.push(clean(e).fg(RED).into()),
                Load::Loading(_) => lines.push("Loading PR reviews…".fg(MUTED).into()),
                _ => {}
            }
            if lines.is_empty() {
                lines.push("No reviews or inline threads".fg(MUTED).into());
            }
        }
        lines
    }

    pub(super) fn draw_status_panel(
        &mut self,
        frame: &mut Frame,
        width: u16,
        margin: u16,
        selected: usize,
    ) {
        let row = |y| Rect::new(margin, y, width, 1);
        let review = matches!(self.overlay, Overlay::Reviews(_));
        let slots = if review {
            (self.height / 2).max(1)
        } else {
            self.height
        };
        let offset = (selected + 1).saturating_sub(slots);
        let mut lines = Vec::<Line>::new();
        if review {
            lines = self.review_lines(offset, slots, selected, width);
        } else {
            match &self.data.checks {
                Load::Loading(_) => lines.push("Loading checks…".fg(MUTED).into()),
                Load::Error(e) => lines.push(clean(e).fg(RED).into()),
                Load::Ready(report) if report.checks.is_empty() => {
                    lines.push("No checks reported on the latest commit.".fg(MUTED).into())
                }
                Load::Ready(report) => {
                    for (n, check) in report.checks.iter().enumerate().skip(offset).take(slots) {
                        let (label, color) = state_label(check.state);
                        let item = Line::from(vec![
                            format!(" {label:<12} ").fg(color),
                            if check.required {
                                "Required  ".fg(GOLD)
                            } else {
                                "".fg(MUTED)
                            },
                            clean(&check.name).fg(INK),
                        ]);
                        lines.push(if selected == n { item.bg(FOCUS) } else { item });
                    }
                }
            }
        }
        let count = if review {
            self.data.reviews.items().len() + self.data.bodies.items().len()
        } else {
            self.data.checks.items().len()
        };
        for (y, line) in (2..frame.area().height - 1).zip(lines) {
            frame.render_widget(line, row(y));
            let index = offset + usize::from(y - 2) / if review { 2 } else { 1 };
            if index < count {
                self.targets.bind(row(y), Click::Select(index));
            }
        }
        let bar = row(frame.area().height - 1);
        let hint = if review {
            let error = match (&self.data.reviews, &self.data.bodies) {
                (Load::Error(_), Load::Error(_)) => Some("Reviews unavailable · r retry"),
                (Load::Error(_), _) => Some("Inline threads unavailable · r retry"),
                (_, Load::Error(_)) => Some("PR reviews unavailable · r retry"),
                _ => None,
            };
            if let Some(msg) = error {
                self.targets.bind(bar, Click::Key(KeyCode::Char('r')));
                frame.render_widget(msg.fg(RED), bar);
                return;
            }
            let action = self
                .selected_thread()
                .and_then(|i| self.data.reviews.items().get(i))
                .and_then(|t| t.action());
            match (action, width) {
                (Some(ThreadAction::Resolve), 54..) => {
                    "Enter open  x resolve  t timeline  a approve  Esc back"
                }
                (Some(ThreadAction::Reopen), 54..) => {
                    "Enter open  x reopen  t timeline  a approve  Esc back"
                }
                (Some(ThreadAction::Resolve), 37..) => "x resolve  t time  a approve  Esc back",
                (Some(ThreadAction::Reopen), 37..) => "x reopen  t time  a approve  Esc back",
                (Some(ThreadAction::Resolve), _) => "x resolve  Esc  a approve",
                (Some(ThreadAction::Reopen), _) => "x reopen  Esc  a approve",
                (None, 43..) => "Enter open  t timeline  a approve  Esc back",
                _ => "Esc back  a approve  t timeline",
            }
        } else {
            "Esc back  ↑↓ checks"
        };
        frame.render_widget(self.targets.shortcuts(bar, hint), bar);
    }
}
