mod draft;
mod edit;
mod merge;
mod refresh;
use refresh::{PERIOD, PullData};
mod resolution;
mod status;
mod timeline;
use crate::github::{
    checks::{self, Report},
    draft::Snapshot,
    reviews::{self, ReviewBody, Thread},
};
use edit::Edit;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ratatui::crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    },
    execute,
    terminal::SetTitle,
};
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};

use crate::github::{Details, Pr};
use crate::hook::Listener;
use crate::mouse::{Click, Targets};
use crate::page::{BG, BLUE, Diagrams, GREEN, INK, MUTED, PANEL, Page, RED, ReviewTarget, Reviews};
use crate::process::Request;
use crate::rex::Inbox;
use unicode_width::UnicodeWidthStr;

#[derive(Debug)]
pub(crate) enum Load<T> {
    Loading(Request),
    Ready(T),
    Error(String),
}

impl<T> Load<Vec<T>> {
    fn items(&self) -> &[T] {
        match self {
            Self::Ready(items) => items,
            _ => &[],
        }
    }
}

impl<T> Load<T> {
    fn start(request: Result<Request>) -> Self {
        match request {
            Ok(r) => Self::Loading(r),
            Err(e) => Self::Error(format!("{e:#}")),
        }
    }

    pub(crate) fn poll(&mut self, parse: impl FnOnce(String) -> Result<T>) -> bool {
        let Self::Loading(req) = self else {
            return false;
        };
        let result = match req.poll() {
            Ok(None) => return false,
            Ok(Some(s)) => parse(s),
            Err(err) => Err(err),
        };
        *self = match result {
            Ok(v) => Self::Ready(v),
            Err(e) => Self::Error(format!("{e:#}")),
        };
        true
    }
}

#[derive(Debug, Default)]
enum Overlay {
    #[default]
    None,
    Help,
    Files(usize),
    Reviews(usize),
    Checks(usize),
    Timeline(Box<timeline::View>),
    Edit(Box<Edit>),
    Resolve(Box<resolution::Resolution>),
    Merge(Box<merge::Panel>),
    Draft(Box<draft::Panel>),
}

impl Overlay {
    fn editing(&self) -> bool {
        matches!(
            self,
            Self::Edit(_) | Self::Resolve(_) | Self::Merge(_) | Self::Draft(_)
        ) || matches!(self, Self::Timeline(v) if v.requesting())
    }
}

#[derive(Debug)]
struct App {
    prs: Vec<Pr>,
    from_board: bool,
    selected: usize,
    demo: bool,
    data: PullData,
    refreshing: Option<PullData>,
    next_refresh: Instant,
    stale: bool,
    page: Page,
    diagrams: Diagrams,
    top: usize,
    height: usize,
    overlay: Overlay,
    pending_review: Option<String>,
    expanded: Option<ReviewTarget>,
    review_focus: Option<ReviewTarget>,
    notice: Option<String>,
    browser: Option<Request>,
    targets: Targets,
    last_click: Option<(event::MouseEvent, Option<Click>, Instant)>,
    wants_editor: bool,
    wants_board: bool,
    jump_to_diff: bool,
}

impl App {
    fn new(prs: Vec<Pr>, demo: bool) -> Result<Self> {
        let pr = prs.first().context("Missing pull request")?;
        Ok(Self {
            pending_review: pr.review_id.map(|id| id.to_string()),
            data: PullData::new(pr, demo)?,
            refreshing: None,
            next_refresh: Instant::now() + PERIOD,
            stale: false,
            prs,
            from_board: false,
            selected: 0,
            demo,
            page: Page::default(),
            diagrams: Diagrams::default(),
            top: 0,
            height: 1,
            overlay: Overlay::None,
            expanded: None,
            review_focus: None,
            notice: None,
            browser: None,
            targets: Targets::default(),
            last_click: None,
            wants_editor: false,
            wants_board: false,
            jump_to_diff: false,
        })
    }

    fn start_at(&mut self, start: Start) {
        match start {
            Start::Reader => {}
            Start::Reviews => self.overlay = Overlay::Reviews(0),
            Start::Timeline => self.show_timeline(),
        }
    }

    fn load(&mut self, index: usize) -> Result<()> {
        let pr = self.prs.get(index).context("Missing pull request")?;
        self.selected = index;
        self.pending_review = pr.review_id.map(|id| id.to_string());
        self.data = PullData::new(pr, self.demo)?;
        self.refreshing = None;
        self.next_refresh = Instant::now() + PERIOD;
        self.stale = false;
        self.overlay = Overlay::None;
        self.expanded = None;
        self.review_focus = None;
        self.notice = None;
        self.top = 0;
        self.jump_to_diff = false;
        self.targets.clear();
        self.page = Page::default();
        self.diagrams = Diagrams::default();
        Ok(())
    }

    fn receive(&mut self, incoming: Vec<Pr>) -> Result<bool> {
        if incoming.is_empty() {
            return Ok(false);
        }
        let current = self.prs.get(self.selected).cloned();
        for pr in incoming.into_iter().rev() {
            self.prs.retain(|p| !p.same_pull(&pr));
            self.prs.insert(0, pr);
        }
        self.prs.truncate(32);
        // An explicit review link may point at a newly submitted review.
        if self.prs.first().is_some_and(|new| {
            new.review_id.is_some() || !current.as_ref().is_some_and(|old| old.same_pull(new))
        }) {
            self.load(0)?;
        } else {
            self.selected = 0;
        }
        Ok(true)
    }

    fn open_pr(&mut self) {
        let Some(pr) = self.prs.get(self.selected) else {
            return;
        };
        if self.demo {
            self.notice = Some(format!("Demo · {}", pr.url()));
        } else if self.browser.is_none() {
            match pr.open_browser() {
                Ok(request) => self.browser = Some(request),
                Err(err) => self.notice = Some(format!("Browser error · {err}")),
            }
        }
    }

    fn update(&mut self) -> bool {
        let mut browser_error = false;
        if let Some(request) = &mut self.browser {
            match request.poll() {
                Ok(None) => {}
                Ok(Some(_)) => self.browser = None,
                Err(err) => {
                    self.browser = None;
                    self.notice = Some(format!("Browser error · {err}"));
                    browser_error = true;
                }
            }
        }
        let request_changed = self.poll_review_request()
            || self.poll_resolution()
            || self.poll_merge()
            || self.poll_draft();
        let data_changed = self.data.poll();
        let refreshed = self.poll_refresh(Instant::now());
        let (edit, finished) = match (
            &mut self.overlay,
            self.prs.get(self.selected),
            &mut self.data.details,
        ) {
            (Overlay::Edit(panel), Some(pr), Load::Ready(info)) => panel.poll(pr, info),
            _ => (false, false),
        };
        if finished {
            self.close_edit(true);
        }
        let diagrams = self.diagrams.poll();
        if data_changed || finished || diagrams {
            self.page.width = 0;
        }
        data_changed
            || refreshed
            || edit
            || finished
            || diagrams
            || browser_error
            || request_changed
    }

    fn draw(&mut self, frame: &mut Frame) {
        self.draw_content(frame);
        let area = frame.area();
        let warning = self
            .stale
            .then_some("Refresh failed · showing cached data · r retry");
        if let Some(msg) = self
            .notice
            .as_deref()
            .or(warning.filter(|_| matches!(self.overlay, Overlay::None)))
            && area.height >= 5
        {
            let bar = Rect::new(0, area.height - 1, area.width, 1);
            self.targets.cover(bar);
            frame.render_widget(Clear, bar);
            frame.render_widget(
                Line::from(format!(" {}", crate::page::clean(msg)).fg(BLUE)).bg(PANEL),
                bar,
            );
        }
    }

    fn reflow(&mut self, width: u16) {
        if self.page.width != width {
            // File indices and row numbers belong to one layout of one PR.
            self.cancel_comment_click();
            // A file jump should still land at the header if a resize changes
            // how many lines the description or earlier patches occupy.
            let file = self.page.files.iter().position(|f| f.row == self.top);
            let Some(pr) = self.prs.get(self.selected) else {
                return;
            };
            if !matches!(self.data.bodies, Load::Loading(_))
                && let Some(id) = self.pending_review.take()
            {
                if let Some(i) = self
                    .data
                    .bodies
                    .items()
                    .iter()
                    .position(|b| b.full_database_id == id)
                {
                    self.expanded = Some(ReviewTarget::Body(i));
                    self.review_focus = self.expanded;
                } else {
                    self.notice = Some(
                        match self.data.bodies {
                            Load::Error(_) => "PR reviews unavailable · r retry",
                            _ => "No review text at this link · c reviews",
                        }
                        .into(),
                    );
                }
            }
            self.page = Page::build(
                width,
                pr,
                &self.data.details,
                &self.data.patch,
                Reviews {
                    threads: self.data.reviews.items(),
                    bodies: self.data.bodies.items(),
                    expanded: self.expanded,
                },
                &mut self.diagrams,
            );
            if let Some(top) = self
                .review_focus
                .and_then(|target| self.page.review_top(target))
            {
                self.top = top;
            } else if let Some(file) = file.and_then(|i| self.page.files.get(i)) {
                self.top = file.row;
            }
            if self.jump_to_diff {
                self.top = self.page.changes;
            }
        }
    }

    fn draw_content(&mut self, frame: &mut Frame) {
        self.targets.clear();
        let area = frame.area();
        frame.render_widget(Block::default().bg(BG).fg(INK), area);
        if area.width < 16 || area.height < 5 {
            frame.render_widget("Resize pane", area);
            return;
        }
        let margin = if area.width >= 54 { 2 } else { 1 };
        let width = area.width - margin * 2;
        self.height = usize::from(area.height - 3);
        self.reflow(width);
        let row = |y| Rect::new(margin, y, width, 1);
        frame.render_widget(&self.page.header, row(0));
        if matches!(&self.overlay, Overlay::Draft(panel) if panel.submitting()) {
            self.draw_draft(frame, width, margin, None);
            return;
        }
        if matches!(self.overlay, Overlay::Merge(_)) {
            self.draw_merge(frame, width, margin);
            return;
        }
        if matches!(self.overlay, Overlay::Resolve(_)) {
            self.draw_resolution(frame, width, margin);
            return;
        }
        if !self.overlay.editing()
            && let Some(chip) = self.page.header.spans.first()
        {
            self.targets
                .key(row(0), 0, chip.width(), KeyCode::Char('o'));
        }
        if matches!(self.overlay, Overlay::None)
            && let Some((start, len)) = self.page.repo
        {
            self.targets.key(row(0), start, len, KeyCode::Char('B'));
        }
        if self.diagrams.draw(frame, width, margin, &mut self.targets) {
            return;
        }
        if matches!(self.overlay, Overlay::None)
            && matches!(&self.data.details, Load::Ready(info) if info.state == "open" && !info.merged)
            && self.page.header.spans.len() > 1
            && let Some(badge) = self.page.header.spans.last()
            && self.page.header.width() == usize::from(width)
        {
            self.targets.key(
                row(0),
                usize::from(width) - badge.width(),
                badge.width(),
                KeyCode::Char('D'),
            );
        }
        if matches!(
            self.overlay,
            Overlay::Checks(_) | Overlay::Reviews(_) | Overlay::Edit(_)
        ) {
            self.draw_status(frame, row(1));
        }
        match &mut self.overlay {
            Overlay::Timeline(view) => {
                view.draw(
                    frame,
                    row(1),
                    &self.data,
                    self.stale,
                    self.refreshing.is_some(),
                    &mut self.targets,
                );
                return;
            }
            Overlay::Files(selected) => {
                let index = *selected;
                self.draw_files(frame, index, width, margin);
                return;
            }
            Overlay::Reviews(selected) | Overlay::Checks(selected) => {
                let index = *selected;
                self.draw_status_panel(frame, width, margin, index);
                return;
            }
            Overlay::Edit(panel) => {
                if let Load::Ready(info) = &self.data.details {
                    panel.draw(frame, width, margin, info, self.demo, &mut self.targets);
                }
                return;
            }
            _ => {}
        }
        // A merged PR already has a permanent badge in the identity row.
        let show_merge = !matches!(&self.data.details, Load::Ready(info) if info.merged);
        let controls = if show_merge { 2 } else { 1 };
        self.height = usize::from(area.height - 2 - controls);
        let mut max = self.page.rows.len().saturating_sub(self.height);
        self.top = self.top.min(max + 1);
        let mut y = 1 + controls;
        if self.top < self.page.detached.unwrap_or(usize::MAX)
            && let Some(file) = self.page.files.iter().rev().find(|f| f.row <= self.top)
            && file.row < self.top
            && area.height > 6
            && let Some(header) = self.page.rows.get(file.row)
        {
            frame.render_widget(header, row(y));
            self.targets.bind(row(y), Click::Key(KeyCode::Char('f')));
            y += 1;
            self.height -= 1;
            max += 1;
        }
        self.top = self.top.min(max);
        // Scroll the title, branches and labels away first. Keep both action
        // rows in view even with a long title or a sticky file heading.
        let summary = self
            .page
            .summary_end
            .saturating_sub(self.top)
            .min(self.height);
        let merge_y = 1 + u16::try_from(summary).unwrap_or_default();
        if show_merge {
            frame.render_widget(self.merge_line(width), row(merge_y));
            self.targets
                .bind(row(merge_y), Click::Key(KeyCode::Char('M')));
        }
        self.draw_status(frame, row(merge_y + controls - 1));
        let focus = self
            .review_focus
            .and_then(|target| self.page.review_row(target));
        let mut comment_area: Option<Rect> = None;
        for (y, (pos, line)) in
            (y..area.height - 1).zip(self.page.rows.iter().enumerate().skip(self.top))
        {
            let y = if pos < self.page.summary_end {
                y - controls
            } else {
                y
            };
            frame.render_widget(line, row(y));
            if let Some(action) = self.page.actions.get(&pos) {
                let mut area = row(y);
                if matches!(
                    action,
                    Click::Resolution(_) | Click::Key(KeyCode::Char('l'))
                ) {
                    area.width = u16::try_from(line.width()).unwrap_or(width).min(width);
                }
                self.targets.bind(area, *action);
                if let Click::Comment {
                    file,
                    line,
                    side,
                    row: anchor,
                } = *action
                    && let Some(file) = self.page.files.get(file)
                {
                    if matches!(&self.overlay, Overlay::Draft(panel) if panel.on_line(&file.name, line, side))
                    {
                        comment_area = Some(comment_area.map_or(area, |rect| rect.union(area)));
                    } else if anchor == pos
                        && let Load::Ready(draft) = &self.data.draft
                        && draft
                            .notes()
                            .iter()
                            .any(|note| note.matches(&file.name, line, side))
                    {
                        frame.render_widget(
                            "◆".fg(crate::page::GOLD),
                            Rect::new(margin - 1, y, 1, 1),
                        );
                    }
                }
            }
            if focus == Some(pos) {
                frame.render_widget(
                    "›".fg(crate::page::GOLD).bold(),
                    Rect::new(margin - 1, y, 1, 1),
                );
            }
        }
        let bar = row(area.height - 1);
        let mut footer = Line::default();
        if self.prs.len() > 1 {
            footer.push_span(
                format!("‹ {}/{} ›  ", self.selected + 1, self.prs.len())
                    .fg(BLUE)
                    .bold(),
            );
            self.targets.key(bar, 0, 2, KeyCode::Left);
            self.targets.key(bar, footer.width() - 4, 2, KeyCode::Right);
        }
        if self.from_board {
            footer = self.targets.shortcuts(bar, "q back");
            footer.push_span("  ");
        }
        let remaining = usize::from(width).saturating_sub(footer.width());
        let keys = [
            "o browser  d diff  f files  c reviews  t timeline  a approve  u next  i CI  l labels  e edit  ?  q",
            "o browser  d diff  f files  c reviews  t timeline  a approve  u next  l  e  ?",
            "o browser  d diff  f files  c reviews  t timeline  a approve  u next  ?",
            "o browser  d diff  c reviews  t timeline  a approve  i CI  ?",
            "o browser  c reviews  t timeline  a approve  ?",
            "o browser  c  t timeline  a approve  ?",
            "o  c  t timeline  a approve  ?",
            "o  c  t time  a  ?",
            "o browser  ?",
        ]
        .into_iter()
        .find(|line| line.len() <= remaining)
        .unwrap_or("o  ?");
        let w = u16::try_from(remaining).unwrap_or_default();
        let shortcuts = Rect::new(bar.right() - w, bar.y, w, 1);
        footer
            .spans
            .extend(self.targets.shortcuts(shortcuts, keys).spans);
        if let Some(percent) = (self.top * 100).checked_div(max) {
            let pos = format!("{percent}%");
            let gap = usize::from(width).saturating_sub(footer.width() + pos.len());
            if gap > 0 {
                footer.push_span(" ".repeat(gap));
                footer.push_span(pos.fg(BLUE));
            }
        }
        frame.render_widget(
            Block::default().bg(PANEL),
            Rect::new(0, area.height - 1, area.width, 1),
        );
        frame.render_widget(footer, row(area.height - 1));
        if matches!(self.overlay, Overlay::Draft(_)) {
            self.targets.clear();
            self.draw_draft(frame, width, margin, comment_area);
            return;
        }
        if matches!(self.overlay, Overlay::Help) {
            self.targets.clear();
            self.targets.bind(area, Click::Key(KeyCode::Esc));
            let popup = area.centered(
                ratatui::layout::Constraint::Max(47),
                ratatui::layout::Constraint::Max(27),
            );
            frame.render_widget(Clear, popup);
            frame.render_widget(Paragraph::new(
                "  j k  ↑ ↓    Scroll\n  Space b     Page down / up\n  g G         Start / end\n  o           Open PR in browser\n  B           Repository PRs, deploys, tags\n  d           Diff / description\n  m           Expand Mermaid diagram\n  f           Choose file\n  n p         Next / previous file\n  c           Reviews and inline threads\n  t           Timeline and review requests\n  a           Approve PR (also in reviews)\n  D           Draft / ready for review\n  M           Merge or see blockers\n  u U         Next / previous unresolved\n  x           Resolve / reopen thread\n  Double-click a diff line to comment\n  R           Submit pending review\n  i           CI checks\n  l           Add a label\n  e           Edit description\n  ] [         Next / previous PR\n  r           Refresh\n  ? Esc       Close help\n  q           Quit")
                .wrap(Wrap{trim:false}).style(Style::new().fg(INK).bg(PANEL))
                .block(Block::bordered().title(" Begira · Shortcuts ").border_style(Style::new().fg(BLUE))),popup);
        }
    }

    fn draw_files(&mut self, frame: &mut Frame, selected: usize, width: u16, margin: u16) {
        let row = |y| Rect::new(margin, y, width, 1);
        let count = self.page.files.len();
        frame.render_widget(format!("Files changed  ·  {count}").fg(BLUE).bold(), row(1));
        let offset = (selected + 1).saturating_sub(self.height);
        for (i, file) in self
            .page
            .files
            .iter()
            .enumerate()
            .skip(offset)
            .take(self.height)
        {
            let Ok(y) = u16::try_from(i - offset + 2) else {
                break;
            };
            let open = if file.unresolved == 0 {
                String::new()
            } else {
                format!(" ●{}", file.unresolved)
            };
            let add = format!(" +{}", file.added);
            let del = format!(" −{}", file.removed);
            let mut line = Line::from(if i == selected { "› " } else { "  " });
            let room =
                usize::from(width).saturating_sub(3 + open.width() + add.len() + del.width());
            if file.name.width() > room {
                let mut chars = file.name.chars();
                let mut size = file.name.width();
                while size >= room {
                    let Some(c) = chars.next() else {
                        break;
                    };
                    size = size.saturating_sub(
                        unicode_width::UnicodeWidthChar::width(c).unwrap_or_default(),
                    );
                }
                line.push_span(format!("…{}", chars.as_str()));
            } else {
                line.push_span(file.name.as_str());
            }
            line.push_span(" ".repeat((room + 3).saturating_sub(line.width())));
            line.push_span(open.fg(crate::page::GOLD));
            line.push_span(add.fg(GREEN));
            line.push_span(del.fg(RED));
            if i == selected {
                line = line.bg(PANEL).bold();
            }
            frame.render_widget(line, row(y));
            self.targets.bind(row(y), Click::Select(i));
        }
        let bar = row(frame.area().height - 1);
        let hint = if width >= 32 {
            "↑↓ select  Enter jump  Esc back"
        } else {
            "Esc back  Enter jump"
        };
        frame.render_widget(self.targets.shortcuts(bar, hint), bar);
    }

    fn cancel_comment_click(&mut self) {
        if let Some((_, target, _)) = &mut self.last_click {
            *target = None;
        }
    }

    fn accept_click(
        &mut self,
        mouse: event::MouseEvent,
        action: Option<Click>,
        now: Instant,
    ) -> bool {
        let last = self.last_click.replace((mouse, action, now));
        let recent = last.filter(|(prev, _, at)| {
            prev.column.abs_diff(mouse.column) <= 1
                && prev.row.abs_diff(mouse.row) <= 1
                && now.duration_since(*at) < Duration::from_millis(500)
        });
        match action {
            Some(Click::Comment { .. }) => {
                let double = recent
                    .is_some_and(|(prev, target, _)| prev.row == mouse.row && target == action);
                if double {
                    self.cancel_comment_click();
                }
                double
            }
            // A second click can land on a confirmation drawn under the first.
            Some(Click::Key(KeyCode::Char('y'))) => recent.is_none(),
            _ => true,
        }
    }

    fn handle(&mut self, event: Event) -> Result<bool> {
        if !matches!(event, Event::Mouse(_)) {
            self.cancel_comment_click();
        }
        let key = match event {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
                    return Ok(false);
                }
                k.code
            }
            Event::Paste(text) => {
                if let Overlay::Draft(panel) = &mut self.overlay {
                    panel.insert(&text);
                }
                return Ok(true);
            }
            Event::Mouse(m) => {
                let action = self.targets.hit(m);
                if m.kind == event::MouseEventKind::Down(event::MouseButton::Left) {
                    if !self.accept_click(m, action, Instant::now()) {
                        return Ok(true);
                    }
                    self.notice = None;
                } else if !matches!(
                    m.kind,
                    event::MouseEventKind::Moved | event::MouseEventKind::Up(_)
                ) {
                    self.cancel_comment_click();
                }
                return match action {
                    Some(action) => self.click(action),
                    None => Ok(true),
                };
            }
            _ => return Ok(true),
        };
        self.key(key)
    }

    fn click(&mut self, click: Click) -> Result<bool> {
        match click {
            Click::Key(key) => return self.key(key),
            Click::Select(i) => match &mut self.overlay {
                Overlay::Files(cursor) | Overlay::Reviews(cursor) => {
                    *cursor = i;
                    return self.key(KeyCode::Enter);
                }
                Overlay::Checks(cursor) => *cursor = i,
                Overlay::Timeline(_) => self.timeline_click(i),
                Overlay::Edit(panel) => {
                    panel.select_label(i);
                    self.edit_key(KeyCode::Enter);
                }
                _ => {}
            },
            Click::Comment {
                file,
                side,
                line,
                row,
            } => self.start_comment(file, side, line, row),
            Click::Review(target) => self.jump_review(target),
            Click::Resolution(i) => self.ask_resolution(Some(i)),
            Click::Diagram(top) => {
                self.diagrams.key(KeyCode::Char('m'), top);
            }
            Click::Merge(_) | Click::Environment(_) | Click::Tag(_) => {}
        }
        Ok(true)
    }

    fn key(&mut self, key: KeyCode) -> Result<bool> {
        self.notice = None;
        if matches!(self.overlay, Overlay::Draft(_)) {
            self.draft_key(key)?;
            return Ok(true);
        }
        if matches!(self.overlay, Overlay::Merge(_)) {
            self.merge_key(key)?;
            return Ok(true);
        }
        if matches!(self.overlay, Overlay::Resolve(_)) {
            self.resolution_key(key);
            return Ok(true);
        }
        if matches!(self.overlay, Overlay::Edit(_)) {
            self.edit_key(key);
            return Ok(true);
        }
        if key == KeyCode::Char('o') {
            self.open_pr();
            return Ok(true);
        }
        if matches!(self.overlay, Overlay::Help) {
            self.overlay = Overlay::None;
            return Ok(true);
        }
        if key == KeyCode::Char('x')
            && !self.overlay.editing()
            && matches!(self.overlay, Overlay::Reviews(_) | Overlay::Timeline(_))
        {
            self.ask_resolution(self.selected_thread());
            return Ok(true);
        }
        if matches!(self.overlay, Overlay::Timeline(_)) {
            self.timeline_key(key);
            return Ok(true);
        }
        match (&self.overlay, key) {
            (Overlay::Reviews(_), KeyCode::Char('i'))
            | (Overlay::Checks(_), KeyCode::Char('c')) => {
                self.overlay = Overlay::None;
            }
            _ => {}
        }
        if key == KeyCode::Char('t') && matches!(self.overlay, Overlay::None | Overlay::Reviews(_))
        {
            self.show_timeline();
            return Ok(true);
        }
        if key == KeyCode::Char('R') && matches!(self.overlay, Overlay::Reviews(_)) {
            self.finish_review();
            return Ok(true);
        }
        if key == KeyCode::Char('a')
            && let Overlay::Reviews(i) = self.overlay
        {
            self.request_approval(Some(i));
            return Ok(true);
        }
        let step = self.height.saturating_sub(2).max(1);
        if !matches!(self.overlay, Overlay::None) {
            let (cursor, last, close) = match &mut self.overlay {
                Overlay::Files(i) => (i, self.page.files.len().saturating_sub(1), 'f'),
                Overlay::Reviews(i) => (
                    i,
                    (self.data.reviews.items().len() + self.data.bodies.items().len())
                        .saturating_sub(1),
                    'c',
                ),
                Overlay::Checks(i) => (i, self.data.checks.items().len().saturating_sub(1), 'i'),
                _ => return Ok(true),
            };
            let pos = *cursor;
            match key {
                KeyCode::Char('q') | KeyCode::Esc => self.overlay = Overlay::None,
                KeyCode::Char('r') if close == 'c' => self.load(self.selected)?,
                KeyCode::Char(c) if c == close => self.overlay = Overlay::None,
                KeyCode::Enter => {
                    if matches!(self.overlay, Overlay::Reviews(_)) {
                        if let Some(target) = self.review_order().get(pos) {
                            self.jump_review(*target);
                        }
                    } else if matches!(self.overlay, Overlay::Files(_))
                        && let Some(file) = self.page.files.get(pos)
                    {
                        self.top = file.row;
                        self.pending_review = None;
                        self.review_focus = None;
                        self.jump_to_diff = false;
                    }
                    self.overlay = Overlay::None;
                }
                KeyCode::Down | KeyCode::Char('j') => *cursor = (pos + 1).min(last),
                KeyCode::Up | KeyCode::Char('k') => *cursor = pos.saturating_sub(1),
                KeyCode::PageUp => *cursor = pos.saturating_sub(step),
                KeyCode::PageDown => *cursor = (pos + step).min(last),
                KeyCode::Home | KeyCode::Char('g') => *cursor = 0,
                KeyCode::End | KeyCode::Char('G') => *cursor = last,
                _ => {}
            }
            return Ok(true);
        }
        if self.diagrams.key(key, self.top) {
            return Ok(true);
        }
        if key == KeyCode::Char('R') {
            self.finish_review();
            return Ok(true);
        }
        if key == KeyCode::Char('D') {
            self.change_readiness();
            return Ok(true);
        }
        if key == KeyCode::Char('M') {
            self.open_merge();
            return Ok(true);
        }
        if key == KeyCode::Char('x') {
            self.ask_resolution(self.selected_thread());
            return Ok(true);
        }
        if key == KeyCode::Char('a') {
            self.request_approval(None);
            return Ok(true);
        }
        self.jump_to_diff = false;
        if !matches!(key, KeyCode::Char('u' | 'U' | 'c' | 'i' | 'f' | '?')) {
            self.pending_review = None;
            self.review_focus = None;
        }
        match key {
            KeyCode::Char('f') if !self.page.files.is_empty() => {
                self.overlay = Overlay::Files(
                    self.page
                        .files
                        .iter()
                        .rposition(|file| file.row <= self.top)
                        .unwrap_or_default(),
                );
            }
            KeyCode::Char('q') | KeyCode::Esc => return Ok(false),
            KeyCode::Char('?') => self.overlay = Overlay::Help,
            KeyCode::Char('c') => {
                let selected = self
                    .review_focus
                    .and_then(|target| self.review_order().iter().position(|t| *t == target));
                self.overlay = Overlay::Reviews(selected.unwrap_or_default());
            }
            KeyCode::Char('i') => self.overlay = Overlay::Checks(0),
            KeyCode::Char('u' | 'U') => self.next_unresolved(key == KeyCode::Char('U')),
            KeyCode::Char('l' | 'e') if !matches!(self.data.details, Load::Ready(_)) => {
                self.notice = Some("PR details required. Press r to retry.".to_owned());
            }
            KeyCode::Char('l') => {
                if let Some(pr) = self.prs.get(self.selected) {
                    self.overlay = Overlay::Edit(Box::new(Edit::labels(pr, self.demo)));
                }
            }
            KeyCode::Char('e') => self.wants_editor = true,
            // The board that opened this reader is already that repository.
            KeyCode::Char('B') if self.from_board => return Ok(false),
            KeyCode::Char('B') if self.demo => {
                self.notice = Some("Demo · The repository view reads GitHub".to_owned());
            }
            KeyCode::Char('B') => self.wants_board = true,
            KeyCode::Down | KeyCode::Char('j') => self.top = self.top.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.top = self.top.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => self.top = self.top.saturating_add(step),
            KeyCode::PageUp | KeyCode::Char('b') => self.top = self.top.saturating_sub(step),
            KeyCode::Home | KeyCode::Char('g') => self.top = 0,
            KeyCode::End | KeyCode::Char('G') => self.top = usize::MAX,
            KeyCode::Char('d') => {
                if self.top >= self.page.changes
                    || (self.top > 0 && self.top + self.height >= self.page.rows.len())
                {
                    self.top = 0;
                } else {
                    self.top = self.page.changes;
                    self.jump_to_diff = true;
                }
            }
            KeyCode::Char('n') => {
                if let Some(file) = self.page.files.iter().find(|f| f.row > self.top) {
                    self.top = file.row;
                }
            }
            KeyCode::Char('p') => {
                self.top = self
                    .page
                    .files
                    .iter()
                    .rev()
                    .find(|f| f.row < self.top)
                    .map(|f| f.row)
                    .unwrap_or(0)
            }
            KeyCode::Char('r') => self.load(self.selected)?,
            KeyCode::Char(']') | KeyCode::Right if self.prs.len() > 1 => {
                self.load((self.selected + 1) % self.prs.len())?
            }
            KeyCode::Char('[') | KeyCode::Left if self.prs.len() > 1 => {
                self.load((self.selected + self.prs.len() - 1) % self.prs.len())?
            }
            _ => {}
        }
        Ok(true)
    }

    fn title(&self) -> String {
        if let Load::Ready(info) = &self.data.details {
            let text = crate::page::clean(&info.title);
            if !text.trim().is_empty() {
                return text.trim().chars().take(128).collect();
            }
        }
        self.prs
            .get(self.selected)
            .map_or_else(|| "Begira".into(), ToString::to_string)
    }

    fn run(
        &mut self,
        terminal: &mut DefaultTerminal,
        inbox: Option<Inbox>,
        pushes: Option<&Listener>,
    ) -> Result<()> {
        let mut dirty = true;
        let mut previous = String::new();
        let mut pasting = false;
        loop {
            if self.wants_editor {
                self.editor(terminal)?;
                previous.clear();
                dirty = true;
            }
            if std::mem::take(&mut self.wants_board)
                && let Some(repo) = self.prs.get(self.selected).map(|pr| pr.repo.clone())
            {
                // Mentions that arrive while the board is open come back here.
                let mentioned = crate::board::nested(terminal, &repo, pushes, inbox.as_ref())?;
                self.receive(mentioned)?;
                self.next_refresh = Instant::now();
                previous.clear();
                dirty = true;
            }
            if !self.overlay.editing()
                && let Some(socket) = &inbox
            {
                dirty |= self.receive(socket.receive()?)?;
            }
            if let Some(listener) = pushes
                && let Some(pr) = self.prs.get(self.selected)
                && listener.pending(pr, &self.data.details)
            {
                self.next_refresh = Instant::now();
            }
            dirty |= self.update();
            if dirty {
                let typing = matches!(&self.overlay, Overlay::Draft(p) if p.typing());
                if typing != pasting {
                    if typing {
                        execute!(io::stdout(), event::EnableBracketedPaste)?;
                    } else {
                        execute!(io::stdout(), event::DisableBracketedPaste)?;
                    }
                    pasting = typing;
                }
                let title = self.title();
                if title != previous {
                    execute!(io::stdout(), SetTitle(&title))?;
                    previous = title;
                }
                terminal.draw(|frame| self.draw(frame))?;
                dirty = false;
            }
            let loading = self.browser.is_some()
                || self.diagrams.pending()
                || self.data.loading()
                || matches!(&self.overlay, Overlay::Timeline(view) if view.sending())
                || self.refreshing.is_some()
                || matches!(&self.overlay, Overlay::Merge(p) if p.busy())
                || matches!(&self.overlay, Overlay::Draft(p) if p.busy())
                || matches!(&self.overlay, Overlay::Resolve(p) if p.request.is_some())
                || matches!(&self.overlay,Overlay::Edit(p) if p.pending());
            if !loading && inbox.is_none() && self.demo
                || event::poll(Duration::from_millis(if loading { 15 } else { 200 }))?
            {
                let event = event::read()?;
                dirty = !matches!(&event, Event::Mouse(mouse) if matches!(
                    mouse.kind,
                    event::MouseEventKind::Moved
                        | event::MouseEventKind::Drag(_)
                        | event::MouseEventKind::Up(_)
                ));
                if !self.handle(event)? {
                    break;
                }
            }
        }
        if pasting {
            execute!(io::stdout(), event::DisableBracketedPaste)?;
        }
        Ok(())
    }
}

/// Command runners often capture both streams without a terminal. The
/// fixture can still use the real layout without reading keys or changing
/// terminal state. Diagram subprocesses have their own bounded deadline.
pub(crate) fn demo_preview(prs: Vec<Pr>) -> Result<()> {
    let mut app = App::new(prs, true)?;
    let width = 80;
    app.reflow(width);
    while app.diagrams.pending() {
        std::thread::sleep(Duration::from_millis(10));
        app.update();
    }
    app.reflow(width);
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "Offline preview · Run begira demo in a terminal to interact.\n"
    )?;
    writeln!(out, "{}", app.page.header)?;
    let (summary, content) = app.page.rows.split_at(app.page.summary_end);
    for row in summary {
        writeln!(out, "{row}")?;
    }
    writeln!(out, "{}", app.merge_line(width))?;
    writeln!(out, "{}", app.status(width))?;
    for row in content {
        writeln!(out, "{row}")?;
    }
    Ok(())
}

pub(crate) struct Mouse;

impl Mouse {
    pub(crate) fn capture() -> Result<Self> {
        execute!(io::stdout(), EnableMouseCapture)?;
        Ok(Self)
    }
}
impl Drop for Mouse {
    fn drop(&mut self) {
        drop(execute!(
            io::stdout(),
            DisableMouseCapture,
            event::DisableBracketedPaste,
            SetTitle("")
        ));
    }
}

#[derive(Debug)]
pub(crate) enum Start {
    Reader,
    Reviews,
    Timeline,
}

pub(crate) fn inspect(
    terminal: &mut DefaultTerminal,
    pr: Pr,
    start: Start,
    pushes: Option<&Listener>,
) -> Result<()> {
    let mut app = App::new(vec![pr], false)?;
    app.from_board = true;
    app.start_at(start);
    // The board owns mouse capture for the entire terminal session.
    let result = app.run(terminal, None, pushes);
    execute!(io::stdout(), SetTitle(""))?;
    result
}

pub(crate) fn run(prs: Vec<Pr>, inbox: Option<Inbox>, demo: bool, start: Start) -> Result<()> {
    let mut app = App::new(prs, demo)?;
    app.start_at(start);
    ratatui::run(|terminal| {
        let _mouse = Mouse::capture()?;
        let pushes = if demo { None } else { Listener::bind().ok() };
        app.run(terminal, inbox, pushes.as_ref())
    })
}

#[cfg(test)]
mod tests;
