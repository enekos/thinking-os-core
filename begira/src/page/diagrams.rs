//! Keep Mermaid in the surrounding Markdown flow and preserve the original
//! source for inspection. Diagram rows are cell grids and must never wrap.
use super::syntax::Syntax;
use super::{BLUE, GOLD, GREEN, INK, MUTED, PANEL, Page, Row, VIOLET};
use crate::mermaid::{self, Layout, width};
use crate::ui::Load;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::{Frame, layout::Rect};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug)]
struct Diagram {
    end: usize,
    source: String,
    layout: Load<Layout>,
}

#[derive(Debug, Default)]
struct Focus {
    index: usize,
    source: bool,
    left: usize,
    top: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Diagrams {
    items: Vec<Diagram>,
    focus: Option<Focus>,
}

impl Diagrams {
    pub(super) fn insert(&mut self, page: &mut Page, index: usize, source: String) {
        if self.items.get(index).is_none_or(|d| d.source != source) {
            self.items.truncate(index);
            self.items.push(Diagram {
                end: 0,
                layout: mermaid::start(&source),
                source,
            });
        }
        if let Some(item) = self.items.get_mut(index) {
            page.diagram(item);
            item.end = page.rows.len();
        }
    }

    pub(super) fn truncate(&mut self, count: usize) {
        self.items.truncate(count);
    }
}

impl Page {
    fn diagram(&mut self, diagram: &Diagram) {
        let columns = usize::from(self.width);
        match &diagram.layout {
            Load::Loading(_) => self.rows.push("  ◇  Drawing diagram…".fg(MUTED).into()),
            Load::Error(_) => {
                self.rows.push("Mermaid · source".fg(MUTED).bold().into());
                self.code_block("mermaid", &diagram.source, String::new());
            }
            Load::Ready(layout) => {
                let art = layout.fit(columns);
                let size = width(art);
                let wide = size > columns;
                let hint = if wide { "↔  m pan" } else { "m expand" };
                let mut title =
                    Line::from(format!(" ◇  {}", layout.name).fg(VIOLET).bold()).bg(PANEL);
                let room = columns.saturating_sub(title.width() + hint.width() + 1);
                if room > 0 {
                    title.push_span(" ".repeat(room));
                    title.push_span(hint.fg(MUTED));
                }
                let start = self.rows.len();
                self.rows.push(title);
                let pad = columns.saturating_sub(size) / 2;
                for line in art.lines() {
                    self.rows.push(paint(line, pad, 0, columns).bg(PANEL));
                }
                self.rows.push(Line::from(" ").bg(PANEL));
                for row in start..self.rows.len() {
                    self.actions.insert(row, super::Click::Diagram(start));
                }
            }
        }
    }
}

// Clip by terminal cells. A partial double-width glyph at the left edge
// leaves an empty cell so vertical connectors stay aligned.
fn paint(text: &str, pad: usize, left: usize, columns: usize) -> Row {
    let mut row = Line::from(" ".repeat(pad));
    let mut style = Style::default();
    let mut run = String::new();
    let mut x = pad;
    for glyph in text.graphemes(true) {
        let start = x;
        x += glyph.width();
        if x <= left {
            continue;
        }
        if x > left + columns {
            break;
        }
        if start < left {
            row.push_span(" ".repeat(x - left));
            continue;
        }
        let next = match glyph.chars().next() {
            Some('►' | '◄' | '▼' | '▲' | '▸' | '◂' | '▾' | '▴' | '>' | '<') => {
                Style::new().fg(GREEN).bold()
            }
            Some('─'..='╿') => Style::new().fg(BLUE),
            Some('░') => Style::new().fg(MUTED),
            Some('▀'..='▟') => Style::new().fg(VIOLET),
            Some(' ') => style,
            _ => Style::new().fg(INK).bold(),
        };
        if next != style && !run.is_empty() {
            row.push_span(Span::styled(std::mem::take(&mut run), style));
        }
        style = next;
        run.push_str(glyph);
    }
    row.push_span(Span::styled(run, style));
    row
}

impl Diagrams {
    pub(crate) fn pending(&self) -> bool {
        self.items
            .iter()
            .any(|d| matches!(d.layout, Load::Loading(_)))
    }

    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = false;
        for item in &mut self.items {
            changed |= item.layout.poll(|s| Ok(serde_json::from_str(&s)?));
        }
        changed
    }

    pub(crate) fn key(&mut self, key: KeyCode, top: usize) -> bool {
        let Some(view) = &mut self.focus else {
            if key != KeyCode::Char('m') || self.items.is_empty() {
                return false;
            }
            let index = self
                .items
                .iter()
                .position(|d| d.end > top)
                .unwrap_or(self.items.len() - 1);
            self.focus = Some(Focus {
                index,
                ..Focus::default()
            });
            return true;
        };
        let count = self.items.len();
        match key {
            KeyCode::Esc | KeyCode::Char('m' | 'q') => self.focus = None,
            KeyCode::Left | KeyCode::Char('h') => view.left = view.left.saturating_sub(4),
            KeyCode::Right | KeyCode::Char('l') => view.left = view.left.saturating_add(4),
            KeyCode::Up | KeyCode::Char('k') => view.top = view.top.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => view.top = view.top.saturating_add(1),
            KeyCode::PageUp => view.top = view.top.saturating_sub(10),
            KeyCode::PageDown => view.top = view.top.saturating_add(10),
            KeyCode::Char('s')
                if self
                    .items
                    .get(view.index)
                    .is_some_and(|item| matches!(item.layout, Load::Ready(_))) =>
            {
                *view = Focus {
                    index: view.index,
                    source: !view.source,
                    ..Focus::default()
                }
            }
            KeyCode::Char(c @ ('n' | 'p')) if count > 0 => {
                let delta = if c == 'n' { 1 } else { count - 1 };
                *view = Focus {
                    index: (view.index + delta) % count,
                    ..Focus::default()
                };
            }
            _ => {}
        }
        true
    }

    pub(crate) fn draw(
        &mut self,
        frame: &mut Frame,
        columns: u16,
        margin: u16,
        targets: &mut crate::mouse::Targets,
    ) -> bool {
        let Some(view) = &mut self.focus else {
            return false;
        };
        let Some(item) = self.items.get(view.index) else {
            self.focus = None;
            return false;
        };
        let row = |y| Rect::new(margin, y, columns, 1);
        let (name, text, source) = match &item.layout {
            Load::Ready(layout) if !view.source => (
                layout.name.as_str(),
                layout.fit(usize::from(columns)),
                false,
            ),
            _ => ("Mermaid source", item.source.as_str(), true),
        };
        let height = frame.area().height;
        let h = usize::from(height - 4);
        let w = usize::from(columns);
        let total = text.lines().count();
        let size = width(text);
        let max_x = size.saturating_sub(w);
        view.left = view.left.min(max_x);
        view.top = view.top.min(total.saturating_sub(h));
        let pad = w.saturating_sub(size) / 2;
        let y_pad = h.saturating_sub(total) / 2;
        let mut title = format!("◇ {name}   {}/{}", view.index + 1, self.items.len());
        if max_x > 0 {
            title.push_str(&format!("    ↔ {}/{}", view.left, max_x));
        }
        frame.render_widget(title.fg(VIOLET).bold(), row(2));
        let mut syntax = source.then(|| Syntax::new("mermaid"));
        for (y, line) in (3..height - 1).skip(y_pad).zip(text.lines().skip(view.top)) {
            if let Some(syntax) = &mut syntax {
                let mut code = Line::from(" ".repeat(pad));
                code.spans.extend(syntax.line(line, GOLD));
                let offset = u16::try_from(view.left).unwrap_or(u16::MAX);
                frame.render_widget(
                    ratatui::widgets::Paragraph::new(code).scroll((0, offset)),
                    row(y),
                );
            } else {
                frame.render_widget(paint(line, pad, view.left, w), row(y));
            }
        }
        let bar = row(height - 1);
        let mut keys = match &item.layout {
            Load::Ready(_) if source => "Esc back  s diagram",
            Load::Ready(_) => "Esc back  s source",
            _ => "Esc back",
        };
        if w < keys.len() {
            keys = if source {
                "Esc  s diagram"
            } else {
                "Esc  s source"
            };
        }
        let mut line = targets.shortcuts(bar, keys);
        if self.items.len() > 1 {
            let at = bar.x + u16::try_from(line.width() + 2).unwrap_or_default();
            if at < bar.right() {
                line.push_span("  ");
                line.spans.extend(
                    targets
                        .shortcuts(Rect::new(at, bar.y, bar.right() - at, 1), "p prev  n next")
                        .spans,
                );
            }
        }
        if line.width() + 10 <= w {
            line.push_span("  ↑↓←→ pan".fg(MUTED));
        }
        frame.render_widget(line, bar);
        true
    }
}
