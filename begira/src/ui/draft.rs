use super::{App, KeyCode, Load, Overlay, Page, Pr, Request, Snapshot};
use crate::github::{
    draft::{Action, Event},
    reviews::Side,
};
use crate::page::{BLUE, GOLD, GREEN, INK, MUTED, PANEL, RED, clean, fit};
use anyhow::{Result, ensure};
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{Block, BorderType, Clear, Padding},
};
use std::time::Instant;

#[derive(Debug)]
enum Stage {
    Compose,
    Preview,
    Checking(Request),
    Saving(Request),
    Failed(String),
}

#[derive(Debug)]
pub(super) struct Panel {
    action: Action,
    stage: Stage,
    excerpt: String,
    body: String,
    cursor: usize,
    top: usize,
}

impl Panel {
    pub(super) fn submitting(&self) -> bool {
        matches!(self.action, Action::Submit(_))
    }

    pub(super) fn on_line(&self, file: &str, number: u64, diff_side: Side) -> bool {
        matches!(&self.action, Action::Add { path, line, side }
            if path == file && *line == number && *side == diff_side)
    }

    pub(super) fn typing(&self) -> bool {
        matches!(self.stage, Stage::Compose)
    }

    pub(super) fn busy(&self) -> bool {
        matches!(self.stage, Stage::Checking(_) | Stage::Saving(_))
    }

    pub(super) fn insert(&mut self, text: &str) {
        if !self.typing() || self.body.len().saturating_add(text.len()) > 65536 {
            return;
        }
        let input = text.replace("\r\n", "\n").replace('\r', "\n");
        self.body.insert_str(self.cursor, &input);
        self.cursor += input.len();
    }

    fn type_key(&mut self, key: KeyCode) {
        let (before, after) = self.body.split_at(self.cursor);
        let prev = before.char_indices().next_back().map_or(0, |(i, _)| i);
        let next = self.cursor + after.chars().next().map_or(0, char::len_utf8);
        match key {
            KeyCode::Char(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Enter => self.insert("\n"),
            KeyCode::Left => self.cursor = prev,
            KeyCode::Right => self.cursor = next,
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.body.len(),
            KeyCode::Backspace => {
                self.body.replace_range(prev..self.cursor, "");
                self.cursor = prev;
            }
            KeyCode::Delete => self.body.replace_range(self.cursor..next, ""),
            KeyCode::Tab
                if !self.body.trim().is_empty() || matches!(self.action, Action::Submit(_)) =>
            {
                self.stage = Stage::Preview;
                self.top = 0;
            }
            _ => {}
        }
    }

    fn key(&mut self, key: KeyCode, pr: &Pr, snapshot: &mut Snapshot, demo: bool) -> Result<bool> {
        if self.typing() {
            self.type_key(key);
            return Ok(false);
        }
        match key {
            KeyCode::Down | KeyCode::Char('j') => self.top = self.top.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.top = self.top.saturating_sub(1),
            KeyCode::Char('e') if matches!(self.stage, Stage::Preview) => {
                self.stage = Stage::Compose
            }
            KeyCode::Tab if !snapshot.viewer_did_author && matches!(self.stage, Stage::Preview) => {
                if let Action::Submit(event) = &mut self.action {
                    *event = match event {
                        Event::Comment => Event::Approve,
                        Event::Approve => Event::RequestChanges,
                        Event::RequestChanges => Event::Comment,
                    };
                }
            }
            KeyCode::Char('y') if matches!(self.stage, Stage::Preview) => {
                ensure!(
                    !matches!(self.action, Action::Submit(Event::RequestChanges))
                        || !self.body.trim().is_empty(),
                    "Press e to add a summary first"
                );
                if demo {
                    snapshot.simulate(&self.action, &self.body, &self.excerpt)?;
                    return Ok(true);
                }
                self.stage = Stage::Checking(pr.draft()?);
            }
            _ => {}
        }
        Ok(false)
    }

    fn poll(&mut self, snapshot: &mut Snapshot) -> Result<bool> {
        match &mut self.stage {
            Stage::Checking(req) => {
                if let Some(raw) = req.poll()? {
                    self.stage = Stage::Saving(snapshot.write(&raw, &self.action, &self.body)?);
                }
            }
            Stage::Saving(req) => {
                if let Some(raw) = req.poll()? {
                    snapshot.apply(&self.action, &self.body, &raw)?;
                    return Ok(true);
                }
            }
            _ => {}
        }
        Ok(false)
    }
}

/// Leave the whole source line exposed, including its wrapped rows. A resize
/// can move it off screen or leave too little room on either side.
fn comment_box(frame: &mut Frame, target: Option<Rect>, title: String, excerpt: &str) -> Rect {
    let screen = frame.area();
    let width = if screen.width >= 44 {
        screen.width - 4
    } else {
        screen.width
    };
    let mut popup = screen.centered(Constraint::Max(width.min(88)), Constraint::Max(9));
    let mut show_excerpt = true;
    if let Some(target) = target {
        frame
            .buffer_mut()
            .set_style(target, Style::new().bg(Color::Rgb(60, 49, 33)).bold());
        for y in target.top()..target.bottom() {
            frame.render_widget("▌".fg(GOLD), Rect::new(target.x - 1, y, 1, 1));
        }
        let above = target.top();
        let below = screen.bottom() - target.bottom();
        let room = above.max(below);
        // Two borders, at least one body row and the shortcut bar.
        if room >= 4 {
            let gap = room.saturating_sub(6).min(2);
            popup.height = popup.height.min(room - gap);
            popup.y = if below >= above {
                target.bottom() + gap
            } else {
                target.top() - gap - popup.height
            };
            show_excerpt = false;
        }
    }
    let border = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BLUE))
        .padding(Padding::horizontal(u16::from(width >= 40)))
        .bg(PANEL)
        .title(format!(" {title} ").fg(BLUE).bold());
    let mut inner = border.inner(popup);
    frame.render_widget(Clear, popup);
    frame.render_widget(border, popup);
    if show_excerpt {
        frame.render_widget(
            fit(excerpt, usize::from(inner.width)).fg(GOLD),
            Rect { height: 1, ..inner },
        );
        inner.y += 1;
        inner.height -= 1;
    }
    inner
}

impl App {
    fn review_snapshot(&self) -> Result<&Snapshot> {
        ensure!(!self.stale, "Cached data · r refresh before reviewing");
        let Load::Ready(info) = &self.data.details else {
            anyhow::bail!("Waiting for PR details")
        };
        let snapshot = match &self.data.draft {
            Load::Ready(snapshot) => snapshot,
            Load::Loading(_) => anyhow::bail!("Loading pending review…"),
            Load::Error(e) => anyhow::bail!("Review unavailable · r retry · {e}"),
        };
        snapshot.check(info)?;
        Ok(snapshot)
    }

    pub(super) fn start_comment(&mut self, file: usize, side: Side, line: u64, row: usize) {
        if let Err(e) = self.review_snapshot() {
            self.notice = Some(e.to_string());
            return;
        }
        let Some(file) = self.page.files.get(file) else {
            return;
        };
        let rendered = self
            .page
            .rows
            .get(row)
            .map(ToString::to_string)
            .unwrap_or_default();
        let gutter = if self.page.width >= 35 {
            format!("{line:>4} ")
        } else {
            String::new()
        };
        let excerpt = rendered
            .strip_prefix(&gutter)
            .unwrap_or(&rendered)
            .to_owned();
        self.overlay = Overlay::Draft(Box::new(Panel {
            action: Action::Add {
                path: file.name.clone(),
                side,
                line,
            },
            stage: Stage::Compose,
            excerpt,
            body: String::new(),
            cursor: 0,
            top: 0,
        }));
    }

    pub(super) fn finish_review(&mut self) {
        let snapshot = match self.review_snapshot() {
            Ok(s) if s.count().is_some() => s,
            Ok(_) => {
                self.notice = Some("Double-click a diff line to start a review".into());
                return;
            }
            Err(e) => {
                self.notice = Some(e.to_string());
                return;
            }
        };
        let body = snapshot.summary().to_owned();
        self.overlay = Overlay::Draft(Box::new(Panel {
            action: Action::Submit(Event::Comment),
            stage: Stage::Preview,
            excerpt: String::new(),
            cursor: body.len(),
            body,
            top: 0,
        }));
    }

    pub(super) fn draft_key(&mut self, key: KeyCode) -> Result<()> {
        let (Overlay::Draft(panel), Some(pr), Load::Ready(snapshot)) = (
            &mut self.overlay,
            self.prs.get(self.selected),
            &mut self.data.draft,
        ) else {
            return Ok(());
        };
        if panel.busy() {
            return Ok(());
        }
        if key == KeyCode::Esc || (!panel.typing() && key == KeyCode::Char('q')) {
            self.overlay = Overlay::None;
        } else if matches!(panel.stage, Stage::Failed(_)) && key == KeyCode::Char('r') {
            self.load(self.selected)?;
        } else {
            match panel.key(key, pr, snapshot, self.demo) {
                Ok(true) => self.draft_saved(),
                Ok(false) => {}
                Err(e) => self.notice = Some(format!("{e:#}")),
            }
        }
        Ok(())
    }

    pub(super) fn poll_draft(&mut self) -> bool {
        let (Overlay::Draft(panel), Load::Ready(snapshot)) =
            (&mut self.overlay, &mut self.data.draft)
        else {
            return false;
        };
        let checking = matches!(panel.stage, Stage::Checking(_));
        match panel.poll(snapshot) {
            Ok(false) => return checking && matches!(panel.stage, Stage::Saving(_)),
            Ok(true) => self.draft_saved(),
            Err(err) => {
                panel.stage = Stage::Failed(format!(
                    "{} · {err:#}",
                    if checking {
                        "Review stopped"
                    } else {
                        "Save unconfirmed · check GitHub before retrying"
                    }
                ));
                panel.top = 0;
                self.stale = true;
                self.next_refresh = Instant::now();
            }
        }
        true
    }

    fn draft_saved(&mut self) {
        let prefix = if self.demo { "Demo · " } else { "" };
        self.notice = Some(
            if matches!(&self.overlay,Overlay::Draft(p) if matches!(p.action,Action::Submit(_))) {
                self.next_refresh = Instant::now();
                format!("{prefix}Review submitted")
            } else {
                format!("{prefix}Saved to pending review · R submit")
            },
        );
        self.overlay = Overlay::None;
    }

    pub(super) fn draw_draft(
        &mut self,
        frame: &mut Frame,
        width: u16,
        margin: u16,
        target: Option<Rect>,
    ) {
        let (Overlay::Draft(panel), Load::Ready(snapshot)) = (&mut self.overlay, &self.data.draft)
        else {
            return;
        };
        let mut heading = match &panel.action {
            Action::Add { path, line, side } => {
                let side = if *side == Side::Left { "old" } else { "new" };
                let prefix = if width >= 32 { "Comment · " } else { "" };
                format!("{prefix}{side} L{line} · {}", clean(path))
            }
            Action::Submit(_) if panel.typing() => "Review summary".to_owned(),
            Action::Submit(event) => format!(
                "{} · {} pending · {}",
                event.label(),
                snapshot.notes().len(),
                match &self.data.details {
                    Load::Ready(d) => d
                        .head
                        .sha
                        .as_deref()
                        .and_then(|sha| sha.get(..8))
                        .unwrap_or_default(),
                    _ => "",
                }
            ),
        };
        if self.demo {
            heading.push_str(" · Demo only");
        }
        let inner = if panel.submitting() {
            frame.render_widget(
                heading.fg(BLUE).bold().bg(PANEL),
                Rect::new(margin, 1, width, 1),
            );
            Rect::new(margin, 2, width, frame.area().height - 2)
        } else {
            comment_box(frame, target, heading, &panel.excerpt)
        };
        let width = inner.width;
        let row = |y| Rect::new(inner.x, y, width, 1);
        let start = inner.top();
        let bottom = inner.bottom() - 1;
        let mut content = Page {
            width,
            ..Page::default()
        };
        if let Stage::Failed(err) = &panel.stage {
            content.wrap(clean(err).fg(RED).into());
        }
        let mut cursor_row = None;
        if panel.typing() {
            let (left, right) = panel.body.split_at(panel.cursor);
            let mut lines = left.split('\n').peekable();
            while let Some(line) = lines.next() {
                if lines.peek().is_none() {
                    let mut current = Line::from(clean(line).fg(INK));
                    current.push_span("▏".fg(GREEN).bold());
                    current.push_span(clean(right.split('\n').next().unwrap_or_default()).fg(INK));
                    let first = content.rows.len();
                    content.wrap(current);
                    cursor_row = content
                        .rows
                        .iter()
                        .enumerate()
                        .skip(first)
                        .find(|(_, l)| l.spans.iter().any(|s| s.content == "▏"))
                        .map(|(i, _)| i);
                } else {
                    content.wrap(clean(line).fg(INK).into());
                }
            }
            for line in right.split('\n').skip(1) {
                content.wrap(clean(line).fg(INK).into());
            }
        } else {
            for line in panel.body.lines() {
                content.wrap(clean(line).fg(INK).into());
            }
            if matches!(panel.action, Action::Submit(_)) {
                for note in snapshot.notes() {
                    let line = note
                        .line
                        .or(note.original_line)
                        .map(|n| format!(":{n}"))
                        .unwrap_or_default();
                    content.wrap(
                        format!("{}{}", clean(&note.path), line)
                            .fg(GOLD)
                            .bold()
                            .into(),
                    );
                    if let Some(code) = note.excerpt() {
                        content
                            .rows
                            .push(Line::from(fit(code, usize::from(width)).fg(MUTED)));
                    }
                    for line in note.body.lines() {
                        content.wrap(clean(line).fg(INK).into());
                    }
                    content.rows.push(Line::default());
                }
            }
        }
        let visible = usize::from(bottom - start);
        if let Some(cursor) = cursor_row {
            panel.top = panel
                .top
                .min(cursor)
                .max((cursor + 1).saturating_sub(visible));
        }
        panel.top = panel.top.min(content.rows.len().saturating_sub(visible));
        for (y, l) in (start..bottom).zip(content.rows.iter().skip(panel.top)) {
            frame.render_widget(l, row(y));
        }
        let hint = match &panel.stage {
            Stage::Compose if width >= 39 => "Tab preview  Enter new line  Esc cancel",
            Stage::Compose if width >= 16 => "Tab preview  Esc",
            Stage::Compose => "Tab  Esc",
            Stage::Preview if matches!(panel.action, Action::Add { .. }) => {
                if width < 32 {
                    "y add  e  Esc"
                } else if snapshot.count().is_none() {
                    "y Start review  e edit  Esc back"
                } else {
                    "y Add to review  e edit  Esc back"
                }
            }
            Stage::Preview if snapshot.viewer_did_author => "y Submit  e summary  Esc back",
            Stage::Preview if width >= 45 => "y Submit  Tab verdict  e summary  Esc back",
            Stage::Preview => "y Submit  Tab  e  Esc",
            Stage::Failed(_) => "r refresh  Esc back",
            Stage::Checking(_) | Stage::Saving(_) => {
                frame.render_widget(
                    if matches!(panel.stage, Stage::Checking(_)) {
                        "Rechecking review…"
                    } else {
                        "Saving on GitHub…"
                    }
                    .fg(GOLD),
                    row(bottom),
                );
                return;
            }
        };
        frame.render_widget(self.targets.shortcuts(row(bottom), hint), row(bottom));
    }
}
