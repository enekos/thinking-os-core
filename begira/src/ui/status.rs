use super::{App, Load, Overlay};
use crate::github::checks::{Check, State};
use crate::page::{BLUE, GOLD, GREEN, INK, MUTED, PANEL, RED, clean};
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

fn ci_label(checks: &Load<Vec<Check>>, width: u16) -> Span<'static> {
    match checks {
        Load::Loading(_) => "CI …".fg(MUTED),
        Load::Error(_) => "CI unavailable".fg(RED),
        Load::Ready(checks) => {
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
        let ci = ci_label(&self.checks, width);
        let (reviews, extra) = match &self.reviews {
            Load::Loading(_) => ("Reviews …".fg(MUTED), String::new()),
            Load::Error(_) => ("Reviews unavailable".fg(RED), String::new()),
            Load::Ready(threads) if threads.is_empty() => ("No threads".fg(MUTED), String::new()),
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
            if let Load::Ready(threads) = &self.reviews {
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
        let hint = "c threads   i checks";
        if line.width() + hint.len() + 2 <= width {
            line.push_span(" ".repeat(width - line.width() - hint.len()));
            line.push_span(hint.fg(MUTED));
        }
        line
    }

    pub(super) fn thread_order(&self) -> Vec<usize> {
        let Load::Ready(threads) = &self.reviews else {
            return vec![];
        };
        let mut order = (0..threads.len()).collect::<Vec<_>>();
        order.sort_by_key(|i| {
            threads.get(*i).map(|t| {
                (
                    t.is_resolved,
                    t.is_outdated,
                    self.page.thread_rows.get(*i).copied(),
                )
            })
        });
        order
    }

    pub(super) fn jump_thread(&mut self, index: usize) {
        let expand = self
            .reviews
            .items()
            .get(index)
            .filter(|t| t.is_resolved)
            .map(|_| index);
        if self.expanded != expand {
            self.expanded = expand;
            self.page.width = 0;
        }
        if let Some(row) = self.page.thread_rows.get(index) {
            self.top = row.saturating_sub(1);
        }
        self.thread_focus = Some(index);
        self.jump_to_diff = false;
        self.overlay = Overlay::None;
    }

    pub(super) fn next_unresolved(&mut self, back: bool) {
        let Load::Ready(threads) = &self.reviews else {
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
            .thread_focus
            .and_then(|i| self.page.thread_rows.get(i))
            .copied()
            .unwrap_or(self.top);
        if let Some((i, _)) = rows
            .iter()
            .find(|(_, row)| if back { *row < pos } else { *row > pos })
            .or(rows.first())
        {
            self.jump_thread(*i);
        } else {
            self.overlay = Overlay::Reviews(0);
        }
    }

    pub(super) fn draw_status_panel(
        &self,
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
            match &self.reviews {
                Load::Loading(_) => lines.push("Loading review threads…".fg(MUTED).into()),
                Load::Error(e) => lines.push(clean(e).fg(RED).into()),
                Load::Ready(list) if list.is_empty() => {
                    lines.push("No inline review threads".fg(MUTED).into())
                }
                Load::Ready(list) => {
                    for (n, i) in self
                        .thread_order()
                        .into_iter()
                        .enumerate()
                        .skip(offset)
                        .take(slots)
                    {
                        let Some(t) = list.get(i) else { continue };
                        let mut header = Line::from(if selected == n { "› " } else { "  " });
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
                        let preview = first.map(|c| c.preview()).unwrap_or_default();
                        let text =
                            Line::from(format!("  {}", clean(preview).replace("**", ""))).fg(MUTED);
                        if selected == n {
                            lines.extend([header.bg(PANEL), text.bg(PANEL)]);
                        } else {
                            lines.extend([header, text]);
                        }
                    }
                }
            }
        } else {
            match &self.checks {
                Load::Loading(_) => lines.push("Loading checks…".fg(MUTED).into()),
                Load::Error(e) => lines.push(clean(e).fg(RED).into()),
                Load::Ready(list) if list.is_empty() => {
                    lines.push("No checks reported on the latest commit.".fg(MUTED).into())
                }
                Load::Ready(list) => {
                    for (n, check) in list.iter().enumerate().skip(offset).take(slots) {
                        let (label, color) = state_label(check.state);
                        let item = Line::from(vec![
                            format!(" {label:<12} ").fg(color),
                            clean(&check.name).fg(INK),
                        ]);
                        lines.push(if selected == n { item.bg(PANEL) } else { item });
                    }
                }
            }
        }
        for (y, line) in (2..frame.area().height - 1).zip(lines) {
            frame.render_widget(line, row(y));
        }
        let hint = if review {
            "↑↓ select   Enter open   Esc back"
        } else {
            "↑↓ checks   Esc back"
        };
        frame.render_widget(hint.fg(MUTED), row(frame.area().height - 1));
    }
}
