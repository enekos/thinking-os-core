//! `/` jumps to any repository the viewer can open. Listing hundreds of
//! repositories takes GitHub seconds, so the list is cached on disk and
//! refreshed in the background while the cached one is already searchable.
use super::store::{self, Part};
use crate::github::{Pr, REPO, pages, valid_repo};
use crate::mouse::{Click, Targets};
use crate::page::{BG, BLUE, FOCUS, GOLD, GREEN, INK, MUTED, fit};
use crate::process::Request;
use crate::time;
use anyhow::{Context, Result};
use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::Rect,
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear},
};
use serde::Deserialize;
use std::time::Duration;
use unicode_width::UnicodeWidthStr;

const QUERY: &str = "query($endCursor: String) { viewer { repositories(first: 100, \
    after: $endCursor, affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], \
    ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], \
    orderBy: {field: PUSHED_AT, direction: DESC}) { pageInfo { hasNextPage endCursor } \
    nodes { nameWithOwner pushedAt isArchived } } } }";
/// Older lists are still shown, then replaced when the refresh lands.
const STALE: Duration = Duration::from_secs(6 * 3600);
const MAX_REPOSITORIES: usize = 10_000;
const MAX_QUERY: usize = 140;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Repository {
    pub name_with_owner: String,
    pushed_at: Option<String>,
    #[serde(default)]
    is_archived: bool,
}

#[derive(Debug, Default)]
pub(super) struct Directory {
    repositories: Vec<Repository>,
    request: Option<Request>,
    error: Option<String>,
    loaded: bool,
}

impl Directory {
    /// The cached list at once, and a refresh when it is old or missing.
    pub fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let cached = store::load(None, Part::Repositories);
        let fresh = cached.as_ref().is_some_and(|(_, age)| *age < STALE);
        if let Some(list) = cached.and_then(|(raw, _)| parse(&raw).ok()) {
            self.repositories = list;
        }
        if !fresh || self.repositories.is_empty() {
            let mut gh = Pr::gh();
            gh.args(["graphql", "--paginate", "--slurp"])
                .args(["-f", &format!("query={QUERY}")]);
            match Request::start(&mut gh, 16 * 1024 * 1024, Duration::from_secs(90)) {
                Ok(request) => self.request = Some(request),
                Err(err) => self.error = Some(format!("{err:#}")),
            }
        }
    }

    pub fn busy(&self) -> bool {
        self.request.is_some()
    }

    /// Whether anything on screen changed.
    pub fn poll(&mut self) -> bool {
        let Some(request) = &mut self.request else {
            return false;
        };
        let result = match request.poll() {
            Ok(None) => return false,
            Ok(Some(raw)) => parse(&raw).map(|list| (list, raw)),
            Err(err) => Err(err),
        };
        self.request = None;
        match result {
            Ok((list, raw)) => {
                store::save(None, Part::Repositories, &raw);
                self.repositories = list;
                self.error = None;
            }
            Err(err) => self.error = Some(format!("Repository list failed · {err:#}")),
        }
        true
    }

    #[cfg(test)]
    pub fn with(names: &[(&str, bool)]) -> Self {
        Self {
            repositories: names
                .iter()
                .map(|(name, archived)| Repository {
                    name_with_owner: (*name).to_owned(),
                    pushed_at: None,
                    is_archived: *archived,
                })
                .collect(),
            loaded: true,
            ..Self::default()
        }
    }
}

fn parse(raw: &str) -> Result<Vec<Repository>> {
    let mut list = Vec::new();
    for mut page in pages(raw)? {
        let nodes = page
            .pointer_mut("/data/viewer/repositories/nodes")
            .context("Missing repository list")?
            .take();
        list.extend(serde_json::from_value::<Vec<Repository>>(nodes)?);
    }
    list.truncate(MAX_REPOSITORIES);
    Ok(list)
}

/// Lower ranks first. `None` when the query does not match at all.
fn score(query: &str, full: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let full = full.to_ascii_lowercase();
    let name = full.rsplit('/').next().unwrap_or_default();
    if name == query {
        Some(0)
    } else if name.starts_with(query) {
        Some(1)
    } else if name.contains(query) {
        Some(2)
    } else if full.contains(query) {
        Some(3)
    } else {
        let mut rest = full.chars();
        query.chars().all(|c| rest.any(|f| f == c)).then_some(4)
    }
}

/// Best matches first. Among equals, active repositories pushed most
/// recently lead, which is the order GitHub returned them in.
pub(super) fn rank<'a>(query: &str, repositories: &'a [Repository]) -> Vec<&'a Repository> {
    let query = query.trim().to_ascii_lowercase();
    let mut hits = repositories
        .iter()
        .enumerate()
        .filter_map(|(i, r)| Some((score(&query, &r.name_with_owner)?, r.is_archived, i, r)))
        .collect::<Vec<_>>();
    hits.sort_by_key(|&(rank, archived, i, _)| (rank, archived, i));
    hits.into_iter().map(|hit| hit.3).collect()
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action {
    Stay,
    Close,
    Open(String),
}

#[derive(Debug, Default)]
pub(super) struct Picker {
    query: String,
    selected: usize,
}

/// A full name typed by hand opens even if the list does not hold it yet.
fn typed(query: &str) -> Option<String> {
    let query = query.trim();
    let pattern = regex::Regex::new(&format!(r"(?i)^{REPO}$")).ok()?;
    (pattern.is_match(query) && valid_repo(query)).then(|| query.to_owned())
}

impl Picker {
    pub fn select(&mut self, index: usize) {
        self.selected = index;
    }

    pub fn key(&mut self, key: KeyCode, directory: &Directory) -> Action {
        let count = rank(&self.query, &directory.repositories).len();
        match key {
            KeyCode::Esc => return Action::Close,
            KeyCode::Enter => {
                let hits = rank(&self.query, &directory.repositories);
                return match hits.get(self.selected) {
                    Some(repo) => Action::Open(repo.name_with_owner.clone()),
                    None => typed(&self.query).map_or(Action::Stay, Action::Open),
                };
            }
            KeyCode::Up | KeyCode::BackTab => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => {
                self.selected = (self.selected + 1).min(count.saturating_sub(1));
            }
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(10),
            KeyCode::PageDown => self.selected = (self.selected + 10).min(count.saturating_sub(1)),
            KeyCode::Backspace => {
                self.query.pop();
                self.selected = 0;
            }
            KeyCode::Char(c) if !c.is_control() && self.query.len() < MAX_QUERY => {
                self.query.push(c);
                self.selected = 0;
            }
            _ => {}
        }
        Action::Stay
    }

    pub fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        directory: &Directory,
        current: &str,
        targets: &mut Targets,
    ) {
        if area.width < 20 || area.height < 6 {
            return;
        }
        targets.cover(area);
        frame.render_widget(Clear, area);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(BLUE))
            .title(" Open repository ".fg(BLUE).bold())
            .style(Style::new().bg(BG));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let width = usize::from(inner.width);
        let line = |y: u16| Rect::new(inner.x, inner.y + y, inner.width, 1);
        let hits = rank(&self.query, &directory.repositories);

        let mut input = Line::from(vec![
            "/ ".fg(BLUE).bold(),
            fit(&self.query, width.saturating_sub(16)).fg(INK).bold(),
            "▏".fg(BLUE),
        ]);
        let status = if directory.busy() && directory.repositories.is_empty() {
            "↻ listing".to_owned()
        } else if directory.busy() {
            format!("{} · ↻", hits.len())
        } else {
            format!("{}/{}", hits.len(), directory.repositories.len())
        };
        let gap = width.saturating_sub(input.width() + status.width());
        input.push_span(" ".repeat(gap));
        input.push_span(status.fg(MUTED));
        frame.render_widget(input, line(0));

        let rows = inner.height.saturating_sub(2);
        let capacity = usize::from(rows);
        let start = self
            .selected
            .saturating_sub(capacity.saturating_sub(1))
            .min(hits.len().saturating_sub(capacity));
        let query = self.query.trim().to_ascii_lowercase();
        for (y, (i, repo)) in (1..=rows).zip(hits.iter().enumerate().skip(start)) {
            let selected = i == self.selected;
            let row = entry(repo, &query, current, selected, width);
            frame.render_widget(if selected { row.bg(FOCUS) } else { row }, line(y));
            targets.bind(line(y), Click::Select(i));
        }
        if hits.is_empty() {
            let text = match (&directory.error, typed(&self.query)) {
                (_, Some(name)) => format!("↵ open {name}"),
                (Some(err), None) => err.clone(),
                (None, None) if directory.busy() => "Listing your repositories…".into(),
                (None, None) => "No repository matches".into(),
            };
            frame.render_widget(fit(&text, width).fg(MUTED), line(1));
        }
        let bar = line(inner.height - 1);
        let footer = match &directory.error {
            Some(err) if !hits.is_empty() => Line::from(fit(err, width).fg(GOLD)),
            _ => targets.shortcuts(bar, "↵ open  ↑↓ select  Esc close"),
        };
        frame.render_widget(footer, bar);
    }
}

fn entry(
    repo: &Repository,
    query: &str,
    current: &str,
    selected: bool,
    width: usize,
) -> Line<'static> {
    let full = &repo.name_with_owner;
    let marker = if selected { "› " } else { "  " };
    let mut tail = Vec::<Span<'static>>::new();
    if full.eq_ignore_ascii_case(current) {
        tail.push("here ".fg(GREEN));
    }
    if repo.is_archived {
        tail.push("archived ".fg(GOLD));
    }
    if let Some(age) = repo.pushed_at.as_deref().and_then(time::since) {
        tail.push(format!("{age:>8}").fg(MUTED));
    }
    let tail_width: usize = tail.iter().map(Span::width).sum();
    let room = width.saturating_sub(marker.width() + tail_width + 1);
    let shown = fit(full, room);
    let mut row = Line::from(marker.fg(BLUE).bold());
    let (owner_len, _) = full
        .split_once('/')
        .map_or((0, ""), |(o, n)| (o.len() + 1, n));
    // Highlight a contiguous match. Names are ASCII, so byte offsets agree.
    let found = (!query.is_empty() && shown.is_ascii() && shown.len() == full.len())
        .then(|| shown.to_ascii_lowercase().find(query))
        .flatten();
    let mut cuts = vec![0, owner_len.min(shown.len()), shown.len()];
    if let Some(at) = found {
        cuts.extend([at, at + query.len()]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    for pair in cuts.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let Some(text) = shown.get(from..to) else {
            continue;
        };
        let span = if found.is_some_and(|at| from >= at && to <= at + query.len()) {
            text.to_owned().fg(BLUE).bold()
        } else if from < owner_len {
            text.to_owned().fg(MUTED)
        } else {
            text.to_owned().fg(INK).bold()
        };
        row.push_span(span);
    }
    let gap = width.saturating_sub(row.width() + tail_width);
    row.push_span(" ".repeat(gap));
    row.spans.extend(tail);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_prefix_names_beat_owner_and_fuzzy_matches() {
        let directory = Directory::with(&[
            ("join-com/data-pipeline", false),
            ("join-com/metadata", false),
            ("join-com/data", false),
            ("data-org/tools", false),
            ("join-com/old-data", true),
            ("join-com/dashboard-api", false),
        ]);
        let names = |q: &str| {
            rank(q, &directory.repositories)
                .iter()
                .map(|r| r.name_with_owner.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("data"),
            [
                "join-com/data",
                "join-com/data-pipeline",
                "join-com/metadata",
                "join-com/old-data",
                "data-org/tools"
            ]
        );
        assert_eq!(
            names("DAPI"),
            ["join-com/data-pipeline", "join-com/dashboard-api"]
        );
        assert_eq!(names("").len(), 6);
        assert!(names("zzz").is_empty());
    }

    #[test]
    fn keys_edit_the_query_move_and_open() {
        let directory = Directory::with(&[("acme/harbor", false), ("acme/hull", false)]);
        let mut picker = Picker::default();
        for c in "hu".chars() {
            assert_eq!(picker.key(KeyCode::Char(c), &directory), Action::Stay);
        }
        assert_eq!(
            picker.key(KeyCode::Enter, &directory),
            Action::Open("acme/hull".into())
        );
        picker.key(KeyCode::Backspace, &directory);
        picker.key(KeyCode::Down, &directory);
        picker.key(KeyCode::Down, &directory);
        assert_eq!(picker.selected, 1);
        for c in "zz/x".chars() {
            picker.key(KeyCode::Char(c), &directory);
        }
        // `hzz/x` is not a list entry, but a plausible owner/repo opens.
        assert_eq!(
            picker.key(KeyCode::Enter, &directory),
            Action::Open("hzz/x".into())
        );
        assert_eq!(picker.key(KeyCode::Esc, &directory), Action::Close);
    }
}
