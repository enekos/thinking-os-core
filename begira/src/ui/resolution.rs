use super::{App, KeyCode, Load, Overlay, Request, ReviewTarget};
use crate::github::reviews::ThreadAction;
use crate::page::{BLUE, GOLD, INK, MUTED, PANEL, Page, clean};
use anyhow::{Context, Result};
use ratatui::{Frame, layout::Rect, style::Stylize, text::Line};

#[derive(Debug)]
pub(super) struct Resolution {
    id: String,
    action: ThreadAction,
    previous: Overlay,
    top: usize,
    pub(super) request: Option<Request>,
}

impl App {
    pub(super) fn selected_thread(&self) -> Option<usize> {
        let target = match &self.overlay {
            Overlay::Reviews(i) => self.review_order().get(*i).copied(),
            Overlay::Timeline(view) => view.target(&self.data),
            Overlay::None => self.review_focus,
            _ => None,
        };
        match target {
            Some(ReviewTarget::Thread(i)) => Some(i),
            _ => None,
        }
    }

    pub(super) fn ask_resolution(&mut self, index: Option<usize>) {
        let Some(t) = index.and_then(|i| self.data.reviews.items().get(i)) else {
            self.notice = Some("Select an inline thread with c or u".into());
            return;
        };
        let Some(action) = t.action() else {
            self.notice = Some("No permission to change this thread".into());
            return;
        };
        self.overlay = Overlay::Resolve(Box::new(Resolution {
            id: t.id.clone(),
            action,
            previous: std::mem::take(&mut self.overlay),
            top: 0,
            request: None,
        }));
    }

    pub(super) fn draw_resolution(&mut self, frame: &mut Frame, width: u16, margin: u16) {
        let Overlay::Resolve(change) = &mut self.overlay else {
            return;
        };
        let Some(t) = self.data.reviews.items().iter().find(|t| t.id == change.id) else {
            return;
        };
        let bottom = frame.area().height - 1;
        let row = |y| Rect::new(margin, y, width, 1);
        let room = usize::from(width);
        let action = change.action.label();
        let mut title = Line::from(format!("{action} thread?").fg(GOLD).bold()).bg(PANEL);
        if self.demo {
            title.push_span("   Demo · local only".fg(MUTED));
        }
        frame.render_widget(title, row(1));
        frame.render_widget(
            format!("{}  {}", t.location(), clean(&t.path)).fg(BLUE),
            row(2),
        );
        let mut start = 3;
        if bottom > 5 && t.comments.total_count > 1 {
            frame.render_widget(
                format!(
                    "Applies to all {} comments in this thread",
                    t.comments.total_count
                )
                .fg(MUTED),
                row(start),
            );
            start += 1;
        }
        let body = Page::thread_comments(t, width);
        let visible = usize::from(bottom - start);
        change.top = change.top.min(body.rows.len().saturating_sub(visible));
        for (y, line) in (start..bottom).zip(body.rows.iter().skip(change.top)) {
            frame.render_widget(line, row(y));
        }
        if change.request.is_some() {
            frame.render_widget("Saving on GitHub…".fg(GOLD), row(bottom));
            return;
        }
        let yes = if room < 18 {
            "y Yes".to_owned()
        } else {
            format!("y {action}")
        };
        let back = if room >= yes.len() + 13 {
            "Esc cancel"
        } else {
            "Esc"
        };
        let scroll = if body.rows.len() > visible && room >= 34 {
            "  ↑↓ scroll"
        } else {
            ""
        };
        let start = room.saturating_sub(yes.len());
        self.targets.key(row(bottom), 0, back.len(), KeyCode::Esc);
        self.targets
            .key(row(bottom), start, yes.len(), KeyCode::Char('y'));
        frame.render_widget(
            Line::from(vec![
                back.fg(INK).bg(PANEL),
                scroll.fg(MUTED),
                " ".repeat(start.saturating_sub(back.len() + scroll.chars().count()))
                    .into(),
                yes.bg(BLUE).fg(crate::page::BG).bold(),
            ]),
            row(bottom),
        );
    }

    pub(super) fn resolution_key(&mut self, key: KeyCode) {
        let Overlay::Resolve(change) = &mut self.overlay else {
            return;
        };
        if change.request.is_some() {
            return;
        }
        match key {
            KeyCode::Esc | KeyCode::Char('n' | 'q') => {
                self.overlay = std::mem::take(&mut change.previous);
            }
            KeyCode::Down | KeyCode::Char('j') => change.top = change.top.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => change.top = change.top.saturating_sub(1),
            KeyCode::Char('y') if self.demo => self.finish_resolution(Ok(None)),
            KeyCode::Char('y') => match change.action.submit(&change.id) {
                Ok(req) => change.request = Some(req),
                Err(err) => self.finish_resolution(Err(err)),
            },
            _ => {}
        }
    }

    pub(super) fn poll_resolution(&mut self) -> bool {
        let Overlay::Resolve(change) = &mut self.overlay else {
            return false;
        };
        let Some(request) = &mut change.request else {
            return false;
        };
        let result = request.poll();
        if matches!(result, Ok(None)) {
            return false;
        }
        self.finish_resolution(result);
        true
    }

    fn finish_resolution(&mut self, result: Result<Option<String>>) {
        let Overlay::Resolve(change) = &mut self.overlay else {
            return;
        };
        let action = change.action;
        let updated = result.and_then(|response| {
            let Load::Ready(threads) = &mut self.data.reviews else {
                anyhow::bail!("Threads unavailable");
            };
            let (index, t) = threads
                .iter_mut()
                .enumerate()
                .find(|(_, t)| t.id == change.id)
                .context("Thread no longer available")?;
            if self.demo {
                t.change_in_demo(action);
            } else {
                t.apply_change(action, &response.context("Missing GitHub response")?)?;
            }
            Ok(ReviewTarget::Thread(index))
        });
        self.overlay = std::mem::take(&mut change.previous);
        let target = match updated {
            Ok(target) => target,
            Err(error) => {
                self.notice = Some(format!("Change unconfirmed · {error} · r refresh"));
                return;
            }
        };
        // Keep the thread selected when the open/resolved sections reorder.
        if matches!(self.overlay, Overlay::Reviews(_)) {
            if let Some(i) = self.review_order().iter().position(|t| *t == target) {
                self.overlay = Overlay::Reviews(i);
            }
        } else if matches!(self.overlay, Overlay::None) {
            self.review_focus = Some(target);
            self.jump_to_diff = false;
        }
        if self.expanded == Some(target) {
            self.expanded = None;
        }
        self.page.width = 0;
        let status = if action == ThreadAction::Resolve {
            "resolved"
        } else {
            "reopened"
        };
        // Resolving or reopening a conversation can change merge eligibility.
        self.next_refresh = std::time::Instant::now();
        self.notice = Some(format!("Thread {status}"));
    }
}
