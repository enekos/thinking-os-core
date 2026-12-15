//! Chronological PR activity, with live resolution state on every inline reply.
mod feed;
mod request;
mod view;

use super::{
    App, Details, KeyCode, Load, Overlay, PullData, Request, ReviewBody, ReviewTarget, Thread,
};
use crate::github::timeline::History;
use feed::Feed;
use request::ReviewRequest;

#[derive(Debug, Default)]
pub(super) struct View {
    // Following the newest entry until the user picks a specific event also
    // keeps the selection stable as new replies arrive during a refresh.
    anchor: Option<String>,
    detail: Option<usize>,
    request: Option<ReviewRequest>,
}

impl View {
    fn index(&self, feed: &Feed<'_>) -> usize {
        self.anchor
            .as_ref()
            .and_then(|id| feed.entries.iter().position(|e| e.id == id))
            .unwrap_or_default()
    }

    pub(super) fn target(&self, data: &PullData) -> Option<ReviewTarget> {
        let feed = Feed::new(data, false);
        feed.entries.get(self.index(&feed))?.target()
    }

    pub(super) fn requesting(&self) -> bool {
        self.request.is_some()
    }
    pub(super) fn sending(&self) -> bool {
        self.request.as_ref().is_some_and(ReviewRequest::sending)
    }
}

impl App {
    pub(super) fn show_timeline(&mut self) {
        if let Some(pr) = self.prs.get(self.selected) {
            self.data
                .timeline
                .get_or_insert_with(|| Load::start(pr.timeline()));
        }
        self.overlay = Overlay::Timeline(Box::default());
    }

    pub(super) fn timeline_click(&mut self, i: usize) {
        let Overlay::Timeline(view) = &mut self.overlay else {
            return;
        };
        if let Some(request) = &mut view.request {
            if !request.sending() && i < request.choices.len() {
                request.selected = i;
            }
            return;
        }
        let feed = Feed::new(&self.data, self.stale);
        if let Some(event) = feed.entries.get(i) {
            view.anchor = Some(event.id.to_owned());
            self.timeline_key(KeyCode::Enter);
        }
    }

    pub(super) fn timeline_key(&mut self, key: KeyCode) {
        let Overlay::Timeline(view) = &mut self.overlay else {
            return;
        };
        if let Some(menu) = &mut view.request {
            if let Some(pr) = self.prs.get(self.selected) {
                match menu.key(key, pr, self.demo) {
                    Ok(request::Action::Close) => view.request = None,
                    Ok(request::Action::Stay) => (),
                    Ok(request::Action::Demo(login)) => {
                        self.notice = Some(format!("Demo · Review requested from @{login}"));
                        view.request = None;
                    }
                    Err(e) => {
                        self.notice = Some(e.to_string());
                        view.request = None;
                    }
                }
            }
            return;
        }
        let feed = Feed::new(&self.data, self.stale);
        let pos = view.index(&feed);
        let last = feed.entries.len().saturating_sub(1);
        let step = (self.height.saturating_sub(1) / 2).max(1);
        if key == KeyCode::Char('r') {
            self.next_refresh = std::time::Instant::now();
            return;
        }
        if let Some(scroll) = &mut view.detail {
            let page = self.height.saturating_sub(3).max(1);
            match key {
                KeyCode::Char('q' | ' ' | 't') | KeyCode::Esc | KeyCode::Enter => {
                    view.detail = None
                }
                KeyCode::Char('j') | KeyCode::Down => *scroll = scroll.saturating_add(1),
                KeyCode::Char('k') | KeyCode::Up => *scroll = scroll.saturating_sub(1),
                KeyCode::PageUp => *scroll = scroll.saturating_sub(page),
                KeyCode::PageDown => *scroll = scroll.saturating_add(page),
                KeyCode::Char('g') | KeyCode::Home => *scroll = 0,
                KeyCode::Char('G') | KeyCode::End => *scroll = usize::MAX,
                _ => {}
            }
            return;
        }
        let next = match key {
            KeyCode::Char('q' | 't') | KeyCode::Esc => {
                self.overlay = Overlay::None;
                return;
            }
            KeyCode::Char('c') => {
                self.overlay = Overlay::Reviews(0);
                return;
            }
            KeyCode::Char('R') => {
                match ReviewRequest::open(&feed) {
                    Ok(menu) => view.request = Some(menu),
                    Err(e) => self.notice = Some(e.to_string()),
                }
                return;
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(entry) = feed.entries.get(pos) {
                    if key == KeyCode::Enter
                        && let Some(target) = entry.target()
                    {
                        self.jump_review(target);
                    } else {
                        view.anchor = Some(entry.id.into());
                        view.detail = Some(0);
                    }
                }
                return;
            }
            KeyCode::Char('j') | KeyCode::Down => (pos + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => pos.saturating_sub(1),
            KeyCode::PageDown => (pos + step).min(last),
            KeyCode::PageUp => pos.saturating_sub(step),
            KeyCode::Char('g') | KeyCode::Home => {
                view.anchor = None;
                return;
            }
            KeyCode::Char('G') | KeyCode::End => last,
            KeyCode::Char('u' | 'U') => {
                let len = feed.entries.len();
                let back = key == KeyCode::Char('U');
                let found = (1..=len)
                    .map(|d| {
                        if back {
                            (pos + len - d) % len
                        } else {
                            (pos + d) % len
                        }
                    })
                    .find(|i| feed.entries.get(*i).is_some_and(feed::Entry::open_root));
                let Some(i) = found else {
                    self.notice = Some(feed.warning.unwrap_or("No open threads").into());
                    return;
                };
                i
            }
            _ => return,
        };
        view.anchor = feed.entries.get(next).map(|e| e.id.to_owned());
    }
}
