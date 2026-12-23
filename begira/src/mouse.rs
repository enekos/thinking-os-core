//! Hit targets belong to the last frame. Only register controls that were drawn.
use crate::page::{BLUE, MUTED, ReviewTarget};
use ratatui::{
    crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
    style::Stylize,
    text::Line,
};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Click {
    Key(KeyCode),
    Select(usize),
    Review(ReviewTarget),
    Comment {
        file: usize,
        side: crate::github::reviews::Side,
        line: u64,
        row: usize,
    },
    Resolution(usize),
    Diagram(usize),
    Merge(usize),
    Environment(usize),
    Tag(usize),
}

#[derive(Debug, Default)]
pub(crate) struct Targets(Vec<(Rect, Click)>);

impl Targets {
    pub(crate) fn bind(&mut self, area: Rect, action: Click) {
        self.0.push((area, action));
    }

    pub(crate) fn key(&mut self, area: Rect, start: usize, len: usize, key: KeyCode) {
        if start + len <= usize::from(area.width) {
            let mut region = area;
            region.x += u16::try_from(start).unwrap_or_default();
            region.width = u16::try_from(len).unwrap_or_default();
            self.bind(region, Click::Key(key));
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    pub(crate) fn cover(&mut self, area: Rect) {
        self.0.retain(|(rect, _)| !area.intersects(*rect));
    }

    pub(crate) fn hit(&self, mouse: MouseEvent) -> Option<Click> {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self
                .0
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains((mouse.column, mouse.row).into()))
                .map(|(_, action)| *action),
            MouseEventKind::ScrollDown => Some(Click::Key(KeyCode::Down)),
            MouseEventKind::ScrollUp => Some(Click::Key(KeyCode::Up)),
            _ => None,
        }
    }

    /// Shortcut groups in Begira's own toolbars are separated by two spaces.
    /// Keep the clickable cells and the displayed labels in the same pass.
    pub(crate) fn shortcuts(&mut self, area: Rect, labels: &'static str) -> Line<'static> {
        let mut line = Line::default();
        for group in labels.split("  ") {
            let label = group.trim();
            if label.is_empty() {
                continue;
            }
            let gap = if line.width() > 0 { 2 } else { 0 };
            if line.width() + gap + label.width() > usize::from(area.width) {
                continue;
            }
            if gap > 0 {
                line.push_span("  ");
            }
            let (name, rest) = label.split_at(label.find(' ').unwrap_or(label.len()));
            let key = match name {
                "Esc" => Some(KeyCode::Esc),
                "Enter" | "↵" => Some(KeyCode::Enter),
                "Space" => Some(KeyCode::Char(' ')),
                "Tab" => Some(KeyCode::Tab),
                "↑" => Some(KeyCode::Up),
                "↓" => Some(KeyCode::Down),
                "u/U" => Some(KeyCode::Char('u')),
                _ if name.len() == 1 => name.chars().next().map(KeyCode::Char),
                _ => None,
            };
            if let Some(key) = key {
                self.key(area, line.width(), label.width(), key);
                line.push_span(name.fg(BLUE).bold());
                line.push_span(rest.fg(MUTED));
            } else {
                line.push_span(label.fg(MUTED));
            }
        }
        line
    }
}
