//! One live repository per pane. The Rex action arranges these in a grid.
mod data;
mod view;

use anyhow::{Result, ensure};
use data::{Card, Deployment, Snapshot, Tag};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{execute, terminal::SetTitle};
use std::io::{self, IsTerminal};
use std::time::{Duration, Instant};

use crate::github::{Pr, REPO, valid_repo};
use crate::hook::Listener;
use crate::mouse::{Click, Targets};
use crate::process::Request;
use crate::rex::Inbox;
use crate::ui;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Filter {
    #[default]
    Open,
    Mine,
    Requested,
    Merged,
}

/// The tab bar, left to right. Number keys follow this order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tab {
    Open,
    Mine,
    Requested,
    Merged,
    Deploys,
    Tags,
}

const TABS: [Tab; 6] = [
    Tab::Open,
    Tab::Mine,
    Tab::Requested,
    Tab::Merged,
    Tab::Deploys,
    Tab::Tags,
];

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
    /// Deployment history for one environment only.
    environment: Option<String>,
    tags: Option<usize>,
    /// Opened from a PR reader, which owns the terminal and gets it back.
    nested: bool,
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
            environment: None,
            tags: None,
            nested: false,
        }
    }

    fn tab(&self) -> Tab {
        if self.history.is_some() {
            return Tab::Deploys;
        }
        if self.tags.is_some() {
            return Tab::Tags;
        }
        match self.filter {
            Filter::Open => Tab::Open,
            Filter::Mine => Tab::Mine,
            Filter::Requested => Tab::Requested,
            Filter::Merged => Tab::Merged,
        }
    }

    fn show(&mut self, tab: Tab) {
        self.history = None;
        self.tags = None;
        self.environment = None;
        self.selected = 0;
        match tab {
            Tab::Open => self.filter = Filter::Open,
            Tab::Mine => self.filter = Filter::Mine,
            Tab::Requested => self.filter = Filter::Requested,
            Tab::Merged => self.filter = Filter::Merged,
            Tab::Deploys => self.history = Some(0),
            Tab::Tags => self.tags = Some(0),
        }
    }

    /// Deployment attempts, newest first, for the chosen environment.
    fn rollouts(&self) -> Vec<&Deployment> {
        self.snapshot
            .as_ref()
            .and_then(|s| s.deployments.as_ref())
            .map(|rows| {
                rows.iter()
                    .filter(|d| {
                        self.environment
                            .as_ref()
                            .is_none_or(|env| *env == d.environment)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn releases(&self) -> &[Tag] {
        self.snapshot.as_ref().map_or(&[], |s| &s.tags.rows)
    }

    /// Cycle All → each environment → All.
    fn next_environment(&mut self) {
        let Some(data) = &self.snapshot else {
            return;
        };
        let names = data
            .deployments
            .as_deref()
            .map(data::latest)
            .unwrap_or_default()
            .into_iter()
            .map(|d| d.environment.clone())
            .collect::<Vec<_>>();
        let next = match &self.environment {
            None => 0,
            Some(env) => names.iter().position(|n| n == env).map_or(0, |i| i + 1),
        };
        self.environment = names.get(next).cloned();
        self.history = Some(0);
    }

    /// The PR whose head or merge commit a deployment or tag points at.
    fn pull_at(&self, sha: &str) -> Option<&Card> {
        let data = self.snapshot.as_ref()?;
        data.merged
            .iter()
            .map(|m| &m.card)
            .chain(&data.open)
            .find(|p| p.sha() == Some(sha))
    }

    fn browse(&mut self, url: &str) {
        if self.browser.is_none() {
            match crate::github::browse(url) {
                Ok(request) => self.browser = Some(request),
                Err(err) => self.message = Some(err.to_string()),
            }
        }
    }

    fn read(
        &mut self,
        number: std::num::NonZeroU64,
        start: ui::Start,
        terminal: &mut DefaultTerminal,
        listener: Option<&Listener>,
    ) -> Result<()> {
        let pr = Pr {
            repo: self.repo.clone(),
            number,
            review_id: None,
        };
        // Don't leave a child blocked on a full pipe while reading.
        self.request = None;
        ui::inspect(terminal, pr, start, listener)?;
        if self.nested {
            execute!(io::stdout(), SetTitle(&self.repo))?;
        }
        self.next = Instant::now();
        Ok(())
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
        let rollouts = self.rollouts().len();
        if let Some(cursor) = &mut self.history {
            *cursor = (*cursor).min(rollouts.saturating_sub(1));
        }
        let tags = self.releases().len();
        if let Some(cursor) = &mut self.tags {
            *cursor = (*cursor).min(tags.saturating_sub(1));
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
        let tab = self.tab();
        let last = match tab {
            Tab::Deploys => self.rollouts().len(),
            Tab::Tags => self.releases().len(),
            _ => self.cards().len(),
        }
        .saturating_sub(1);
        let cursor = match (&mut self.history, &mut self.tags) {
            (Some(cursor), _) | (None, Some(cursor)) => cursor,
            (None, None) => &mut self.selected,
        };
        let at = *cursor;
        match key {
            KeyCode::Char('j') | KeyCode::Down => *cursor = (*cursor + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => *cursor = cursor.saturating_sub(1),
            KeyCode::PageUp => *cursor = cursor.saturating_sub(5),
            KeyCode::PageDown => *cursor = (*cursor + 5).min(last),
            KeyCode::Char('g') | KeyCode::Home => *cursor = 0,
            KeyCode::Char('G') | KeyCode::End => *cursor = last,
            KeyCode::Char('r') => self.next = Instant::now(),
            KeyCode::Char(n @ '1'..='6') => {
                if let Some(tab) = TABS.get(usize::from(n as u8 - b'1')) {
                    self.show(*tab);
                }
            }
            KeyCode::Right | KeyCode::Left | KeyCode::Char('l' | 'h') => {
                let now = TABS.iter().position(|t| *t == tab).unwrap_or_default();
                let step = if matches!(key, KeyCode::Right | KeyCode::Char('l')) {
                    1
                } else {
                    TABS.len() - 1
                };
                self.show(TABS[(now + step) % TABS.len()]);
            }
            KeyCode::Char('e') if tab == Tab::Deploys => self.next_environment(),
            KeyCode::Char('d') if tab == Tab::Deploys => self.show(Tab::Open),
            KeyCode::Char('R') if tab == Tab::Tags => self.show(Tab::Open),
            KeyCode::Char('q') | KeyCode::Esc if matches!(tab, Tab::Deploys | Tab::Tags) => {
                self.show(Tab::Open)
            }
            KeyCode::Char('d') => self.show(Tab::Deploys),
            KeyCode::Char('R') => self.show(Tab::Tags),
            KeyCode::Char('q') | KeyCode::Esc => return Ok(false),
            KeyCode::Enter | KeyCode::Char('o') if tab == Tab::Tags => {
                if let Some(tag) = self.releases().get(at) {
                    let url = format!(
                        "https://github.com/{}/releases/tag/{}",
                        self.repo,
                        escape(&tag.name)
                    );
                    self.browse(&url);
                }
            }
            KeyCode::Char('o') if tab == Tab::Deploys => {
                let url = format!("https://github.com/{}/deployments", self.repo);
                self.browse(&url);
            }
            KeyCode::Enter if tab == Tab::Deploys => {
                let number = self
                    .rollouts()
                    .get(at)
                    .and_then(|d| self.pull_at(&d.commit_oid))
                    .map(|card| card.number);
                match number {
                    Some(number) => self.read(number, ui::Start::Reader, terminal, listener)?,
                    None => self.message = Some("No listed PR ends at this commit".into()),
                }
            }
            KeyCode::Char('m' | 'v' | 't') | KeyCode::Tab => {
                let next = match key {
                    KeyCode::Char('m') => Filter::Mine,
                    KeyCode::Char('v') => Filter::Requested,
                    KeyCode::Tab => Filter::Merged,
                    _ => Filter::Open,
                };
                let next = if tab == Tab::Deploys || tab == Tab::Tags || self.filter != next {
                    next
                } else {
                    Filter::Open
                };
                self.show(Tab::Open);
                self.filter = next;
            }
            KeyCode::Enter | KeyCode::Char('c' | 'o' | 'T')
                if !matches!(tab, Tab::Deploys | Tab::Tags) =>
            {
                if let Some(number) = self.cards().get(self.selected).map(|card| card.number) {
                    if key == KeyCode::Char('o') {
                        let url = format!("https://github.com/{}/pull/{number}", self.repo);
                        self.browse(&url);
                    } else {
                        let start = match key {
                            KeyCode::Char('c') => ui::Start::Reviews,
                            KeyCode::Char('T') => ui::Start::Timeline,
                            _ => ui::Start::Reader,
                        };
                        self.read(number, start, terminal, listener)?;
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
                if let Some(cursor) = self.history.as_mut().or(self.tags.as_mut()) {
                    *cursor = i;
                    return None;
                }
                self.selected = i;
                Some(KeyCode::Enter)
            }
            Click::Environment(i) => {
                let name = self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.deployments.as_deref())
                    .map(data::latest)
                    .and_then(|rows| rows.get(i).map(|d| d.environment.clone()));
                self.show(Tab::Deploys);
                self.environment = name;
                None
            }
            Click::Tag(i) => {
                self.show(Tab::Tags);
                self.tags = Some(i);
                None
            }
            Click::Merge(i) => {
                self.filter = Filter::Merged;
                self.selected = i;
                Some(KeyCode::Enter)
            }
            _ => None,
        }
    }

    /// Returns the PRs mentioned in Rex while the board had the pane.
    fn run(
        &mut self,
        terminal: &mut DefaultTerminal,
        listener: Option<&Listener>,
        inbox: Option<&Inbox>,
    ) -> Result<Vec<Pr>> {
        let mut targets = Targets::default();
        let mut dirty = true;
        loop {
            if let Some(inbox) = inbox {
                let mentioned = inbox.receive()?;
                if !mentioned.is_empty() {
                    return Ok(mentioned);
                }
            }
            if listener.is_some_and(|l| l.pending_repo(&self.repo)) {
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
                            || !self.key(k.code, terminal, listener)?
                        {
                            break;
                        }
                    }
                    Event::Mouse(mouse) => {
                        let Some(action) = targets.hit(mouse) else {
                            continue;
                        };
                        if let Some(key) = self.click(action)
                            && !self.key(key, terminal, listener)?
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
        Ok(vec![])
    }
}

/// Tag names may hold characters that end a URL path.
fn escape(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The repository behind a PR that is already on screen. The reader keeps
/// mouse capture and the push listener.
pub(crate) fn nested(
    terminal: &mut DefaultTerminal,
    repo: &str,
    listener: Option<&Listener>,
    inbox: Option<&Inbox>,
) -> Result<Vec<Pr>> {
    let mut board = Board::new(repo);
    board.nested = true;
    execute!(io::stdout(), SetTitle(repo))?;
    board.run(terminal, listener, inbox)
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
    ratatui::run(|terminal| {
        let _mouse = ui::Mouse::capture()?;
        let listener = Listener::bind().ok();
        Board::new(repo)
            .run(terminal, listener.as_ref(), None)
            .map(drop)
    })
}

#[cfg(test)]
mod tests;
