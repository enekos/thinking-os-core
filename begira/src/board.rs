//! One live repository per pane. The Rex action arranges these in a grid.
mod data;
mod picker;
mod store;
mod view;

use anyhow::{Result, ensure};
use data::{Card, Catalog, Deployment, Details, Snapshot, Tag};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{execute, terminal::SetTitle};
use std::io::{self, IsTerminal};
use std::time::{Duration, Instant};
use store::Part;

use crate::github::{Pr, REPO, valid_repo};
use crate::hook::Listener;
use crate::mouse::{Click, Targets};
use crate::process::Request;
use crate::rex::Inbox;
use crate::theme::Theme;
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

/// A request that can drop deployments and retry when the token may not
/// read them.
#[derive(Debug)]
struct Pending {
    request: Request,
    deployments: bool,
}

#[derive(Debug)]
struct Board {
    repo: String,
    theme: Theme,
    snapshot: Option<Snapshot>,
    /// `None` until the first catalog response.
    catalog: Option<Catalog>,
    details: Option<Details>,
    request: Option<data::Fetch>,
    catalog_request: Option<Pending>,
    details_request: Option<Pending>,
    /// The Tags tab was opened, so keep the long tag list.
    all_tags: bool,
    picker: Option<picker::Picker>,
    directory: picker::Directory,
    browser: Option<Request>,
    next: Instant,
    help: Option<crate::help::Help>,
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
            theme: Theme::default(),
            snapshot: None,
            catalog: None,
            details: None,
            request: None,
            catalog_request: None,
            details_request: None,
            all_tags: false,
            picker: None,
            directory: picker::Directory::default(),
            browser: None,
            next: Instant::now(),
            help: None,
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
            Tab::Tags => {
                self.tags = Some(0);
                self.want_all_tags();
            }
        }
    }

    /// The pinned tags come first. Fetch the longer list once it is shown.
    fn want_all_tags(&mut self) {
        if self.all_tags {
            return;
        }
        self.all_tags = true;
        let short = self.catalog.as_ref().is_some_and(|c| {
            c.tags.rows.len() < data::LISTED_TAGS && c.tags.total > c.tags.rows.len()
        });
        if short || self.catalog_request.is_some() {
            self.start_catalog(true);
        }
    }

    fn deployments(&self) -> Option<&[Deployment]> {
        self.catalog.as_ref()?.deployments.as_deref()
    }

    fn unreleased(&self) -> Option<(usize, bool)> {
        let merged = &self.snapshot.as_ref()?.merged;
        self.catalog.as_ref()?.unreleased(merged)
    }

    /// Deployment attempts, newest first, for the chosen environment.
    fn rollouts(&self) -> Vec<&Deployment> {
        self.deployments()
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
        self.catalog.as_ref().map_or(&[], |c| &c.tags.rows)
    }

    /// Cycle All → each environment → All.
    fn next_environment(&mut self) {
        let names = self
            .deployments()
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
        self.catalog_request = None;
        self.details_request = None;
        ui::inspect(terminal, pr, start, listener, &mut self.theme)?;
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

    fn apply(&mut self, mut data: Snapshot) {
        let number = self.cards().get(self.selected).map(|p| p.number);
        // Until fresh details land, keep what is known by PR and commit.
        if let Some(details) = &self.details {
            data.enrich(details);
        }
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
        self.clamp_tags();
        self.message = None;
    }

    fn clamp_tags(&mut self) {
        let tags = self.releases().len();
        if let Some(cursor) = &mut self.tags {
            *cursor = (*cursor).min(tags.saturating_sub(1));
        }
    }

    fn apply_catalog(&mut self, catalog: Catalog) {
        self.catalog = Some(catalog);
        let rollouts = self.rollouts().len();
        if let Some(cursor) = &mut self.history {
            *cursor = (*cursor).min(rollouts.saturating_sub(1));
        }
        self.clamp_tags();
    }

    fn apply_details(&mut self, details: Details) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.enrich(&details);
        }
        self.details = Some(details);
    }

    /// Paint the last responses at once. The refresh that follows replaces them.
    fn restore(&mut self) {
        let repo = self.repo.clone();
        let repo = Some(repo.as_str());
        if let Some(snapshot) =
            store::load(repo, Part::Pulls).and_then(|(raw, _)| data::parse(&raw).ok())
        {
            self.apply(snapshot);
        }
        if let Some(catalog) =
            store::load(repo, Part::Catalog).and_then(|(raw, _)| data::parse_catalog(&raw).ok())
        {
            self.apply_catalog(catalog);
        }
        if let Some(details) =
            store::load(repo, Part::Details).and_then(|(raw, _)| data::parse_details(&raw).ok())
        {
            self.apply_details(details);
        }
    }

    fn start(&mut self) {
        match data::Fetch::start(&self.repo) {
            Ok(request) => self.request = Some(request),
            Err(err) => self.message = Some(format!("{err:#}")),
        }
    }

    fn start_catalog(&mut self, deployments: bool) {
        let tags = if self.all_tags {
            data::LISTED_TAGS
        } else {
            data::PINNED_TAGS
        };
        match data::catalog(&self.repo, tags, deployments) {
            Ok(request) => {
                self.catalog_request = Some(Pending {
                    request,
                    deployments,
                });
            }
            Err(err) => self.message = Some(format!("{err:#}")),
        }
    }

    fn start_details(&mut self, deployments: bool) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        self.details_request = match data::details(&self.repo, snapshot, deployments) {
            Some(Ok(request)) => Some(Pending {
                request,
                deployments,
            }),
            Some(Err(_)) | None => None,
        };
    }

    fn poll_pulls(&mut self) -> bool {
        let Some(request) = &mut self.request else {
            return false;
        };
        let result = match request.poll(&self.repo) {
            Ok(None) => return false,
            Ok(Some(data)) => Ok(data),
            Err(err) => Err(err),
        };
        self.request = None;
        match result {
            Ok((data, raw)) => {
                store::save(Some(&self.repo), Part::Pulls, &raw);
                self.apply(data);
                self.start_details(true);
            }
            Err(err) => self.message = Some(format!("Refresh failed · {err:#}")),
        }
        true
    }

    fn poll_catalog(&mut self) -> bool {
        let Some(pending) = &mut self.catalog_request else {
            return false;
        };
        let deployments = pending.deployments;
        let result = match pending.request.poll() {
            Ok(None) => return false,
            Ok(Some(raw)) => data::parse_catalog(&raw).map(|c| (c, raw)),
            Err(err) => Err(err),
        };
        self.catalog_request = None;
        match result {
            Ok((catalog, raw)) => {
                store::save(Some(&self.repo), Part::Catalog, &raw);
                self.apply_catalog(catalog);
            }
            // Deployments can require separate permissions. Keep tags usable.
            Err(_) if deployments => self.start_catalog(false),
            Err(err) => self.message = Some(format!("Tags failed · {err:#}")),
        }
        true
    }

    fn poll_details(&mut self) -> bool {
        let Some(pending) = &mut self.details_request else {
            return false;
        };
        let deployments = pending.deployments;
        let result = match pending.request.poll() {
            Ok(None) => return false,
            Ok(Some(raw)) => data::parse_details(&raw).map(|d| (d, raw)),
            Err(err) => Err(err),
        };
        self.details_request = None;
        match result {
            Ok((details, raw)) => {
                store::save(Some(&self.repo), Part::Details, &raw);
                self.apply_details(details);
            }
            Err(_) if deployments => self.start_details(false),
            // Review decisions only refine the badges. Keep the board as is.
            Err(_) => {}
        }
        true
    }

    fn syncing(&self) -> bool {
        self.request.is_some() || self.catalog_request.is_some() || self.details_request.is_some()
    }

    /// Everything about the previous repository goes. The repository list stays.
    fn switch(&mut self, repo: String) {
        let mut next = Self::new(&repo);
        next.nested = self.nested;
        next.theme = self.theme;
        next.directory = std::mem::take(&mut self.directory);
        *self = next;
        if io::stdout().is_terminal() {
            drop(execute!(io::stdout(), SetTitle(&self.repo)));
        }
        self.restore();
    }

    fn open_picker(&mut self) {
        self.directory.load();
        self.picker = Some(picker::Picker::default());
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
        let mut changed = self.directory.poll();
        changed |= self.poll_pulls();
        changed |= self.poll_catalog();
        changed |= self.poll_details();
        let now = Instant::now();
        if self.request.is_none() && now >= self.next {
            self.next = now + Duration::from_secs(60);
            self.start();
            if self.catalog_request.is_none() {
                self.start_catalog(true);
            }
            changed = true;
        }
        changed
    }

    fn key(
        &mut self,
        key: KeyCode,
        terminal: &mut DefaultTerminal,
        listener: Option<&Listener>,
    ) -> Result<bool> {
        if let Some(picker) = &mut self.picker {
            match picker.key(key, &self.directory) {
                picker::Action::Stay => {}
                picker::Action::Close => self.picker = None,
                picker::Action::Open(repo) => {
                    self.picker = None;
                    if !repo.eq_ignore_ascii_case(&self.repo) {
                        self.switch(repo);
                    }
                }
            }
            return Ok(true);
        }
        if key == KeyCode::Char('C') {
            self.theme.toggle();
            return Ok(true);
        }
        if let Some(help) = &mut self.help {
            if !help.key(key) {
                self.help = None;
            }
            return Ok(true);
        }
        if key == KeyCode::Char('?') {
            self.help = Some(crate::help::Help::default());
            return Ok(true);
        }
        if key == KeyCode::Char('/') {
            self.open_picker();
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
        if let Some(picker) = &mut self.picker {
            return match action {
                Click::Key(key) => Some(key),
                Click::Select(i) => {
                    picker.select(i);
                    Some(KeyCode::Enter)
                }
                _ => None,
            };
        }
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
                    .deployments()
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
            let delay = if self.syncing() || self.browser.is_some() || self.directory.busy() {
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
    theme: &mut Theme,
) -> Result<Vec<Pr>> {
    let mut board = Board::new(repo);
    board.nested = true;
    board.theme = *theme;
    board.restore();
    execute!(io::stdout(), SetTitle(repo))?;
    let result = board.run(terminal, listener, inbox);
    *theme = board.theme;
    result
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
    let theme = Theme::detect();
    ratatui::run(|terminal| {
        let _mouse = ui::Mouse::capture()?;
        let listener = Listener::bind().ok();
        let mut board = Board::new(repo);
        board.theme = theme;
        board.restore();
        board.run(terminal, listener.as_ref(), None).map(drop)
    })
}

#[cfg(test)]
mod tests;
