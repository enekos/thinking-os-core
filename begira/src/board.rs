//! One live repository per pane. The Rex action arranges these in a grid.
mod data;
mod view;

use anyhow::{Result, ensure};
use data::{Card, Snapshot};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use std::io::{self, IsTerminal};
use std::time::{Duration, Instant};

use crate::github::{Pr, REPO, valid_repo};
use crate::hook::Listener;
use crate::mouse::{Click, Targets};
use crate::process::Request;
use crate::ui;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Filter {
    #[default]
    Open,
    Mine,
    Requested,
    Merged,
}

#[derive(Debug)]
struct Board {
    repo: String,
    snapshot: Option<Snapshot>,
    request: Option<data::Fetch>,
    with_deployments: bool,
    browser: Option<Request>,
    next: Instant,
    help: bool,
    message: Option<String>,
    filter: Filter,
    selected: usize,
    history: Option<usize>,
}

impl Board {
    fn new(repo: &str) -> Self {
        Self {
            repo: repo.into(),
            snapshot: None,
            request: None,
            browser: None,
            with_deployments: true,
            next: Instant::now(),
            help: false,
            message: None,
            filter: Filter::Open,
            selected: 0,
            history: None,
        }
    }

    fn cards(&self) -> Vec<&Card> {
        let Some(data) = &self.snapshot else {
            return vec![];
        };
        match self.filter {
            Filter::Open => data.open.iter().collect(),
            Filter::Mine => data
                .open
                .iter()
                .filter(|c| c.author() == data.viewer)
                .collect(),
            Filter::Requested => data
                .open
                .iter()
                .filter(|c| c.requested(&data.viewer))
                .collect(),
            Filter::Merged => data.merged.iter().map(|m| &m.card).collect(),
        }
    }

    fn apply(&mut self, data: Snapshot) {
        let number = self.cards().get(self.selected).map(|p| p.number);
        self.snapshot = Some(data);
        let cards = self.cards();
        self.selected = cards
            .iter()
            .position(|p| Some(p.number) == number)
            .unwrap_or_else(|| self.selected.min(cards.len().saturating_sub(1)));
        if let Some(cursor) = &mut self.history {
            *cursor = (*cursor).min(
                self.snapshot
                    .as_ref()
                    .and_then(|s| s.deployments.as_ref())
                    .map_or(0, |v| v.len().saturating_sub(1)),
            );
        }
        self.message = None;
    }

    fn start(&mut self, deployments: bool) {
        self.with_deployments = deployments;
        match data::Fetch::start(&self.repo, deployments) {
            Ok(request) => self.request = Some(request),
            Err(err) => self.message = Some(format!("{err:#}")),
        }
    }

    fn poll(&mut self) -> bool {
        if let Some(browser) = &mut self.browser {
            match browser.poll() {
                Ok(None) => {}
                Ok(Some(_)) => self.browser = None,
                Err(err) => {
                    self.browser = None;
                    self.message = Some(err.to_string());
                    return true;
                }
            }
        }
        if let Some(request) = &mut self.request {
            let result = match request.poll(&self.repo, self.with_deployments) {
                Ok(None) => return false,
                Ok(Some(data)) => Ok(data),
                Err(err) => Err(err),
            };
            self.request = None;
            match result {
                Ok(data) => self.apply(data),
                // Deployments can require separate permissions. Keep PRs usable.
                Err(_) if self.with_deployments => self.start(false),
                Err(err) => self.message = Some(format!("Refresh failed · {err:#}")),
            }
            return true;
        }
        let now = Instant::now();
        if now >= self.next {
            self.next = now + Duration::from_secs(60);
            self.start(true);
            return true;
        }
        false
    }

    fn key(
        &mut self,
        key: KeyCode,
        terminal: &mut DefaultTerminal,
        listener: Option<&Listener>,
    ) -> Result<bool> {
        if self.help || key == KeyCode::Char('?') {
            self.help = !self.help;
            return Ok(true);
        }
        let last = if self.history.is_some() {
            self.snapshot
                .as_ref()
                .and_then(|s| s.deployments.as_ref())
                .map_or(0, |v| v.len())
                .saturating_sub(1)
        } else {
            self.cards().len().saturating_sub(1)
        };
        let cursor = self.history.as_mut().unwrap_or(&mut self.selected);
        match key {
            KeyCode::Char('j') | KeyCode::Down => *cursor = (*cursor + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => *cursor = cursor.saturating_sub(1),
            KeyCode::PageUp => *cursor = cursor.saturating_sub(5),
            KeyCode::PageDown => *cursor = (*cursor + 5).min(last),
            KeyCode::Char('g') | KeyCode::Home => *cursor = 0,
            KeyCode::Char('G') | KeyCode::End => *cursor = last,
            KeyCode::Char('r') => self.next = Instant::now(),
            KeyCode::Char('d' | 'q') | KeyCode::Esc if self.history.is_some() => {
                self.history = None
            }
            KeyCode::Char('d') => self.history = Some(0),
            KeyCode::Char('q') | KeyCode::Esc => return Ok(false),
            KeyCode::Char('m' | 'v' | 't') | KeyCode::Tab => {
                let next = match key {
                    KeyCode::Char('m') => Filter::Mine,
                    KeyCode::Char('v') => Filter::Requested,
                    KeyCode::Tab => Filter::Merged,
                    _ => Filter::Open,
                };
                self.history = None;
                self.filter = if self.filter == next {
                    Filter::Open
                } else {
                    next
                };
                self.selected = 0;
            }
            KeyCode::Enter | KeyCode::Char('c' | 'o' | 'T') if self.history.is_none() => {
                if let Some(card) = self.cards().get(self.selected) {
                    let pr = Pr {
                        repo: self.repo.clone(),
                        number: card.number,
                        review_id: None,
                    };
                    if key == KeyCode::Char('o') {
                        if self.browser.is_none() {
                            match pr.open_browser() {
                                Ok(request) => self.browser = Some(request),
                                Err(err) => self.message = Some(err.to_string()),
                            }
                        }
                    } else {
                        // Don't leave a child blocked on a full pipe while reading.
                        self.request = None;
                        let start = match key {
                            KeyCode::Char('c') => ui::Start::Reviews,
                            KeyCode::Char('T') => ui::Start::Timeline,
                            _ => ui::Start::Reader,
                        };
                        ui::inspect(terminal, pr, start, listener)?;
                        self.next = Instant::now();
                    }
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn click(&mut self, action: Click) -> Option<KeyCode> {
        match action {
            Click::Key(key) => Some(key),
            Click::Select(i) => {
                if let Some(cursor) = &mut self.history {
                    *cursor = i;
                    return None;
                }
                self.selected = i;
                Some(KeyCode::Enter)
            }
            Click::Merge(i) => {
                self.filter = Filter::Merged;
                self.selected = i;
                Some(KeyCode::Enter)
            }
            _ => None,
        }
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let _mouse = ui::Mouse::capture()?;
        let mut targets = Targets::default();
        let listener = Listener::bind().ok();
        let mut dirty = true;
        loop {
            if listener
                .as_ref()
                .is_some_and(|l| l.pending_repo(&self.repo))
            {
                self.next = Instant::now();
            }
            dirty |= self.poll();
            if dirty {
                targets.clear();
                terminal.draw(|frame| self.draw(frame, &mut targets))?;
                dirty = false;
            }
            let delay = if self.request.is_some() || self.browser.is_some() {
                50
            } else {
                250
            };
            if event::poll(Duration::from_millis(delay))? {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => {
                        if k.code == KeyCode::Char('c')
                            && k.modifiers.contains(KeyModifiers::CONTROL)
                            || !self.key(k.code, terminal, listener.as_ref())?
                        {
                            break;
                        }
                    }
                    Event::Mouse(mouse) => {
                        let Some(action) = targets.hit(mouse) else {
                            continue;
                        };
                        if let Some(key) = self.click(action)
                            && !self.key(key, terminal, listener.as_ref())?
                        {
                            break;
                        }
                    }
                    Event::Resize(_, _) => {}
                    _ => continue,
                }
                dirty = true;
            }
        }
        Ok(())
    }
}

pub(crate) fn run(repo: &str) -> Result<()> {
    ensure!(
        regex::Regex::new(&format!(r"(?i)^{REPO}$"))?.is_match(repo) && valid_repo(repo),
        "Expected owner/repo"
    );
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "Open the board in an interactive terminal"
    );
    ratatui::run(|terminal| Board::new(repo).run(terminal))
}

#[cfg(test)]
mod tests;
