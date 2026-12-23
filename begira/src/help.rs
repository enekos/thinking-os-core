//! Shared keyboard reference for the reader and repository board.
use crate::mouse::{Click, Targets};
use crate::page::{BG, BLUE, INK, MUTED, PANEL, Page, RAIL, VIOLET};
use ratatui::{
    Frame,
    crossterm::event::KeyCode,
    layout::{Constraint, Rect},
    style::{Style, Stylize},
    text::Line,
    widgets::{Block, BorderType},
};

type Column = &'static [(&'static str, &'static str)];

pub(crate) const READER: [Column; 2] = [
    &[
        ("", "Read"),
        ("j k  ↓↑", "Scroll"),
        ("Space b", "Page down or up"),
        ("g G", "Start or end"),
        ("d", "Diff or description"),
        ("f", "Choose a file"),
        ("n p", "Next or previous file"),
        ("m", "Expand a diagram"),
        ("", "Navigate"),
        ("[ ]", "Previous or next PR"),
        ("B", "Repository dashboard"),
        ("o", "Open PR in browser"),
        ("r", "Refresh"),
        ("q", "Back or quit"),
    ],
    &[
        ("", "Review"),
        ("c", "Reviews and threads"),
        ("u U", "Next or previous unresolved"),
        ("x", "Resolve or reopen thread"),
        ("2× click", "Comment on a diff line"),
        ("R", "Submit pending review"),
        ("a", "Approve PR"),
        ("t", "Timeline and requests"),
        ("", "Manage"),
        ("i", "CI checks"),
        ("M", "Merge or see blockers"),
        ("D", "Draft or ready for review"),
        ("l", "Add a label"),
        ("e", "Edit description"),
    ],
];

pub(crate) const BOARD: [Column; 2] = [
    &[
        ("", "Navigate"),
        ("j k  ↓↑", "Select a row"),
        ("h l  ←→", "Change tab"),
        ("1 – 6", "Jump to a tab"),
        ("m v", "Mine or requested"),
        ("t Tab", "Open or recently merged"),
        ("d", "Deployment history"),
        ("e", "Filter by environment"),
        ("R", "Tags and releases"),
        ("/", "Switch repository"),
        ("r", "Refresh"),
        ("q", "Back or close pane"),
    ],
    &[
        ("", "Inspect"),
        ("Enter", "Read PR or open release"),
        ("c", "Comments and reviews"),
        ("T", "Timeline and requests"),
        ("a", "Approve in the PR reader"),
        ("o", "Open on GitHub"),
        ("", "Status"),
        ("◷ age", "Time since opening"),
        ("● ✓ +", "Open, resolved, partial"),
        ("✓ ✕", "Passed or failed"),
        ("◷ ◉", "Queued or running"),
        ("○ –", "Inactive or unknown"),
        ("◆ ◇", "Release or tag"),
    ],
];

#[derive(Debug, Default)]
pub(crate) struct Help {
    top: usize,
    height: usize,
    end: usize,
}

impl Help {
    /// Return false to dismiss the reference.
    pub(crate) fn key(&mut self, key: KeyCode) -> bool {
        self.top = match key {
            KeyCode::Down | KeyCode::Char('j') => (self.top + 1).min(self.end),
            KeyCode::Up | KeyCode::Char('k') => self.top.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => (self.top + self.height).min(self.end),
            KeyCode::PageUp | KeyCode::Char('b') => self.top.saturating_sub(self.height),
            KeyCode::Home | KeyCode::Char('g') => 0,
            KeyCode::End | KeyCode::Char('G') => self.end,
            _ => return false,
        };
        true
    }

    pub(crate) fn draw(&mut self, frame: &mut Frame, targets: &mut Targets, entries: [Column; 2]) {
        let area = frame.area();
        frame.render_widget(Block::default().bg(BG).fg(INK), area);
        if area.width < 16 || area.height < 5 {
            frame.render_widget("Resize pane", area);
            return;
        }
        let wide = area.width >= 80;
        let width = area.width.min(if wide { 88 } else { 46 });
        let columns = if wide { 2 } else { 1 };
        let stride = (width - 2) / columns;
        let mut pages = Vec::new();
        for group in entries {
            if wide || pages.is_empty() {
                pages.push(Page {
                    width: stride - 2,
                    ..Page::default()
                });
            }
            let Some(page) = pages.last_mut() else { return };
            for &(keys, label) in group {
                if keys.is_empty() {
                    page.rows
                        .push(Line::from(label.fg(VIOLET).bold()).bg(PANEL));
                } else {
                    let mut line = Line::from(keys.fg(BLUE).bold());
                    let indent = match page.width {
                        26.. => 10,
                        18.. => 6,
                        _ => 2,
                    };
                    line.push_span(" ".repeat(usize::saturating_sub(indent, line.width()).max(1)));
                    line.push_span(label.fg(INK));
                    page.wrap_indented(line, " ".repeat(indent));
                }
            }
        }
        let rows = pages
            .iter()
            .map(|page| page.rows.len())
            .max()
            .unwrap_or_default();
        let popup = area.centered(
            Constraint::Max(width),
            Constraint::Max(u16::try_from(rows + 3).unwrap_or(area.height)),
        );
        self.height = usize::from(popup.height - 3);
        self.end = rows.saturating_sub(self.height);
        self.top = self.top.min(self.end);
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .style(Style::new().bg(BG).fg(INK))
            .border_style(Style::new().fg(RAIL))
            .title(" Shortcuts ".fg(INK).bold());
        if self.end > 0 && width >= 26 {
            block = block.title(
                Line::from(
                    format!(" {}–{} / {rows} ", self.top + 1, self.top + self.height).fg(MUTED),
                )
                .right_aligned(),
            );
        }
        targets.bind(area, Click::Key(KeyCode::Esc));
        frame.render_widget(block, popup);
        for (i, page) in (0..columns).zip(pages) {
            let x = popup.x + 2 + i * stride;
            for (y, line) in (popup.y + 1..popup.bottom() - 2).zip(page.rows.iter().skip(self.top))
            {
                frame.render_widget(line, Rect::new(x, y, page.width, 1));
            }
        }
        let bar = Rect::new(popup.x + 2, popup.bottom() - 2, width - 4, 1);
        let hint = match (self.end > 0, bar.width) {
            (true, 31..) => "C theme  ↑ up  ↓ down  Esc back",
            (true, 18..) => "C theme  ↑  ↓  Esc",
            (true, _) => "C  ↑  ↓  Esc",
            (_, 17..) => "C theme  Esc back",
            _ => "C theme  Esc",
        };
        frame.render_widget(targets.shortcuts(bar, hint), bar);
    }
}
