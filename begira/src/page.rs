use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::github::{Details, Label, Pr};
use crate::ui::Load;

mod diagrams;
pub(crate) use diagrams::Diagrams;
mod diff;
mod markdown;
use crate::mouse::Click;
pub(crate) use markdown::preview;
use ratatui::crossterm::event::KeyCode;
mod reviews;
mod syntax;
use crate::github::reviews::{ReviewBody, Standing, Thread};
use reviews::ReviewIndex;

pub(crate) const BG: Color = Color::Rgb(17, 22, 32);
pub(crate) const PANEL: Color = Color::Rgb(29, 37, 52);
pub(crate) const INK: Color = Color::Rgb(224, 231, 244);
pub(crate) const MUTED: Color = Color::Rgb(146, 162, 188);
pub(crate) const BLUE: Color = Color::Rgb(126, 187, 255);
pub(crate) const GOLD: Color = Color::Rgb(252, 201, 126);
pub(crate) const GREEN: Color = Color::Rgb(106, 224, 167);
pub(crate) const RED: Color = Color::Rgb(255, 143, 156);
pub(crate) const VIOLET: Color = Color::Rgb(190, 166, 255);
/// Lines and separators that should sit behind the text.
pub(crate) const RAIL: Color = Color::Rgb(66, 80, 105);
/// Text that can wait, such as the preview of a resolved thread.
pub(crate) const FAINT: Color = Color::Rgb(108, 123, 149);

pub(crate) fn accent(standing: Standing) -> Color {
    match standing {
        Standing::Open => GOLD,
        Standing::Outdated => VIOLET,
        Standing::Resolved => GREEN,
    }
}

#[derive(Clone, Debug)]
struct Markdown;
impl tui_markdown::StyleSheet for Markdown {
    fn heading(&self, level: u8) -> Style {
        Style::new()
            .fg(match level {
                1 | 2 => BLUE,
                3 => VIOLET,
                _ => INK,
            })
            .bold()
    }
    fn heading_marker(&self, _: u8) -> &str {
        ""
    }
    fn list_marker(&self) -> Style {
        Style::new().fg(BLUE).bold()
    }
    fn table_border(&self) -> Style {
        Style::new().fg(MUTED)
    }
    fn table_header(&self) -> Style {
        Style::new().fg(BLUE).bold()
    }
    fn code(&self) -> Style {
        Style::new().fg(GOLD).bg(PANEL)
    }
    fn link(&self) -> Style {
        Style::new().fg(BLUE).underlined()
    }
    fn blockquote(&self) -> Style {
        Style::new().fg(MUTED)
    }
    fn code_block_fence(&self) -> &str {
        ""
    }
}

/// Never pass terminal escapes or bidi overrides from GitHub through to the TTY.
pub(crate) fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .collect()
}

pub(crate) fn fit(value: &str, room: usize) -> String {
    let value = clean(value);
    if value.width() <= room {
        return value;
    }
    if room == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in value.graphemes(true) {
        used += c.width();
        if used > room {
            break;
        }
        out.push_str(c);
    }
    out.push('…');
    out
}

pub(crate) fn label_color(label: &Label) -> Color {
    let Some(rgb) = u32::from_str_radix(&label.color, 16)
        .ok()
        .filter(|_| label.color.len() == 6)
    else {
        return BLUE;
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    // Lift dark label colors enough to read against the slate background.
    let lift = 110_u8.saturating_sub(g / 2 + r / 4 + b / 8);
    Color::Rgb(
        r.saturating_add(lift),
        g.saturating_add(lift),
        b.saturating_add(lift),
    )
}

type Row = Line<'static>;

#[derive(Debug, Default)]
pub(crate) struct FileChange {
    pub(crate) row: usize,
    pub(crate) name: String,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) unresolved: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReviewTarget {
    Thread(usize),
    Body(usize),
}

pub(crate) struct Reviews<'a> {
    pub(crate) threads: &'a [Thread],
    pub(crate) bodies: &'a [ReviewBody],
    pub(crate) expanded: Option<ReviewTarget>,
}

#[derive(Debug, Default)]
pub(crate) struct Page {
    pub(crate) header: Row,
    /// Columns of the number, repository and status that the header drew.
    pub(crate) controls: Vec<(usize, usize, KeyCode)>,
    /// The gates and to-do rows sit between the PR summary and the description.
    pub(crate) summary_end: usize,
    pub(crate) rows: Vec<Row>,
    pub(crate) actions: std::collections::HashMap<usize, Click>,
    pub(crate) files: Vec<FileChange>,
    pub(crate) changes: usize,
    /// Row per GitHub review thread, including those outside the current diff.
    pub(crate) thread_rows: Vec<usize>,
    pub(crate) body_rows: Vec<usize>,
    pub(crate) detached: Option<usize>,
    pub(crate) width: u16,
}

impl Page {
    pub(crate) fn review_row(&self, target: ReviewTarget) -> Option<usize> {
        match target {
            ReviewTarget::Body(i) => self.body_rows.get(i),
            ReviewTarget::Thread(i) => self.thread_rows.get(i),
        }
        .copied()
    }

    pub(crate) fn review_top(&self, target: ReviewTarget) -> Option<usize> {
        // Only inline comments need the preceding line of code.
        self.review_row(target).map(|row| match target {
            ReviewTarget::Body(_) => row,
            ReviewTarget::Thread(_) => row.saturating_sub(1),
        })
    }

    pub(crate) fn build(
        width: u16,
        pr: &Pr,
        details: &Load<Details>,
        patch: &Load<String>,
        feedback: Reviews<'_>,
        diagrams: &mut Diagrams,
    ) -> Self {
        let mut page = Self {
            width,
            ..Self::default()
        };
        page.identity(usize::from(width), pr, details);
        if let Load::Ready(info) = details {
            page.summary(info, diagrams);
        } else {
            page.message(details, "Loading pull request…");
        }
        page.review_bodies(&feedback);
        page.changes = page.rows.len();
        let mut section = Line::from("Changes".fg(INK).bold());
        if let Load::Ready(info) = details {
            section.push_span(
                format!(
                    "   {} file{}  ",
                    info.changed_files,
                    if info.changed_files == 1 { "" } else { "s" }
                )
                .fg(MUTED),
            );
            section.push_span(format!("+{}", info.additions).fg(GREEN));
            section.push_span(format!("  −{}", info.deletions).fg(RED));
        }
        let hint = "Double-click a line to comment";
        if matches!(details,Load::Ready(info) if info.state=="open" && !info.merged)
            && section.width() + hint.len() + 2 <= usize::from(width)
        {
            section.push_span(" ".repeat(usize::from(width) - section.width() - hint.len()));
            section.push_span(hint.fg(MUTED));
        }
        page.actions
            .insert(page.changes, Click::Key(KeyCode::Char('f')));
        page.rows.push(section);
        let expanded = match feedback.expanded {
            Some(ReviewTarget::Thread(i)) => Some(i),
            _ => None,
        };
        let mut reviews = ReviewIndex::new(feedback.threads, expanded);
        page.thread_rows.resize(feedback.threads.len(), 0);
        if let Load::Ready(data) = patch {
            page.diff(data, &mut reviews);
        } else {
            page.message(patch, "Loading diff…");
        }
        page.detached_threads(&reviews);
        page
    }

    fn message<T>(&mut self, data: &Load<T>, loading: &'static str) {
        match data {
            Load::Loading(_) => self.rows.push(Line::from(loading.fg(MUTED))),
            Load::Error(msg) => {
                self.wrap(Line::from(clean(msg).fg(RED)));
                self.rows
                    .push(Line::from("Check gh auth status · r to retry".fg(MUTED)));
            }
            Load::Ready(_) => {}
        }
        self.rows.push(Line::default());
    }

    fn identity(&mut self, width: usize, pr: &Pr, details: &Load<Details>) {
        let mut line = Line::from(format!("#{}", pr.number).fg(BLUE).bold());
        self.controls
            .push((0, line.width().min(width), KeyCode::Char('o')));
        let mut badge = Span::default();
        let mut stats = vec![];
        if let Load::Ready(info) = details {
            let (state, color) = if info.merged {
                ("Merged", VIOLET)
            } else if info.state == "closed" {
                ("Closed", RED)
            } else if info.draft {
                ("Draft", GOLD)
            } else {
                ("Open", GREEN)
            };
            badge = format!(" {state} ").fg(BG).bg(color).bold();
            stats = vec![
                format!("+{}", info.additions).fg(GREEN),
                format!(" −{}  ", info.deletions).fg(RED),
            ];
        }
        let room = width.saturating_sub(line.width() + badge.width() + 3);
        if room > 1 {
            let name = fit(&pr.repo, room);
            line.push_span("  ");
            self.controls
                .push((line.width(), name.width(), KeyCode::Char('B')));
            line.push_span(name.fg(MUTED));
        }
        let size = stats.iter().map(Span::width).sum::<usize>();
        let gap = width.saturating_sub(line.width() + badge.width());
        if gap >= size + 2 {
            line.push_span(" ".repeat(gap - size));
            line.spans.append(&mut stats);
        } else {
            line.push_span(" ".repeat(gap));
        }
        if badge.width() > 0 && line.width() + badge.width() <= width {
            if matches!(details, Load::Ready(info) if info.state == "open" && !info.merged) {
                self.controls
                    .push((line.width(), badge.width(), KeyCode::Char('D')));
            }
            line.push_span(badge);
        }
        self.header = line;
    }

    /// Longest to shortest. A stale branch is the first thing a reviewer asks
    /// about, so its age survives in every pane that has room for it.
    fn ages(info: &Details) -> Vec<Vec<Span<'static>>> {
        let Some(created) = info.created_at.as_deref() else {
            return vec![];
        };
        let Some(age) = crate::time::since(created) else {
            return vec![];
        };
        let old =
            crate::time::parse(created).is_some_and(|at| crate::time::now() - at > 14 * 86_400);
        let color = if old { GOLD } else { MUTED };
        let (label, at, tint) = if info.merged_at.is_some() {
            ("merged", info.merged_at.as_deref(), VIOLET)
        } else if info.state == "closed" {
            ("closed", info.closed_at.as_deref(), RED)
        } else {
            ("updated", info.updated_at.as_deref(), MUTED)
        };
        let mut ages = vec![vec![format!("opened {age}").fg(color)], vec![age.fg(color)]];
        if let Some(when) = at.and_then(crate::time::since) {
            let mut full = ages[0].clone();
            full.push(" · ".fg(RAIL));
            full.push(format!("{label} {when}").fg(tint));
            ages.insert(0, full);
        }
        ages
    }

    /// Author, branches and age share one row. The head branch gives way first.
    fn byline(&mut self, info: &Details) {
        const SHORTEST_BRANCH: usize = 12;
        let width = usize::from(self.width);
        let author = info.user.as_ref().map_or("ghost", |u| u.login.as_str());
        let author = format!("@{}", clean(author));
        let head = clean(&info.head.name);
        let base = clean(&info.base.name);
        let fixed = author.width() + base.width() + 5;
        let ages = Self::ages(info);
        let size = |age: &[Span]| age.iter().map(Span::width).sum::<usize>() + 2;
        let age = ages
            .iter()
            .find(|age| fixed + head.width() + size(age) <= width)
            .or(ages
                .last()
                .filter(|age| fixed + SHORTEST_BRANCH + size(age) <= width))
            .cloned()
            .unwrap_or_default();
        let taken = fixed + if age.is_empty() { 0 } else { size(&age) };
        let head = fit(&head, width.saturating_sub(taken).max(SHORTEST_BRANCH));
        let mut line = Line::from(vec![
            author.fg(BLUE),
            "  ".into(),
            head.fg(INK),
            " → ".fg(MUTED),
            base.fg(MUTED),
        ]);
        if !age.is_empty() {
            line.push_span(" ".repeat(width.saturating_sub(line.width() + size(&age) - 2)));
            line.spans.extend(age);
        }
        self.wrap(line);
    }

    fn summary(&mut self, info: &Details, diagrams: &mut Diagrams) {
        self.wrap(Line::from(clean(&info.title).fg(INK).bold()));
        self.byline(info);
        let first_label = self.rows.len();
        let mut labels = Line::default();
        for label in &info.labels {
            let text = clean(&label.name);
            let gap = if labels.width() > 0 { 2 } else { 0 };
            if gap > 0 && labels.width() + gap + 2 + text.width() > usize::from(self.width) {
                self.wrap(std::mem::take(&mut labels));
            } else {
                labels.push_span(" ".repeat(gap));
            }
            labels.push_span("● ".fg(label_color(label)));
            labels.push_span(text.fg(MUTED));
        }
        if labels.width() > 0 {
            self.wrap(labels);
        }
        for row in first_label..self.rows.len() {
            self.actions.insert(row, Click::Key(KeyCode::Char('l')));
        }
        // Set the dock apart from the facts above it.
        self.rows.push(Line::default());
        self.summary_end = self.rows.len();
        self.rows.push(Line::default());
        let body = info.body.as_deref().unwrap_or("").trim();
        if body.is_empty() {
            *diagrams = Diagrams::default();
            self.rows
                .push(Line::from("No description provided.".fg(MUTED)));
        } else {
            self.description(body, diagrams);
        }
        self.rows.push(Line::default());
    }

    fn markdown_text(body: &str) -> String {
        // GitHub templates often leave lengthy instructions in hidden comments.
        static COMMENTS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"(?s)<!--.*?-->").expect("literal regex")
        });
        let body = COMMENTS.replace_all(body, "");
        body.trim()
            .lines()
            .map(|s| clean(&s.replace('\t', "    ")))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Keep word boundaries and inline Markdown styles, including wide glyphs.
    pub(crate) fn wrap(&mut self, line: Line<'_>) {
        self.wrap_indented(line, String::new());
    }

    fn wrap_indented(&mut self, line: Line<'_>, indent: String) {
        let width = usize::from(self.width).max(1);
        let indent = if indent.width() + 2 <= width {
            indent
        } else {
            String::new()
        };
        let padding = indent.width();
        let next = || {
            let mut row = Line::default().style(line.style);
            if !indent.is_empty() {
                row.push_span(indent.clone().fg(MUTED));
            }
            row
        };
        let mut row = Line::default().style(line.style);
        let mut used = 0;
        for span in line.spans {
            let style = line.style.patch(span.style);
            let mut chunk = String::new();
            for word in span.content.split_inclusive(char::is_whitespace) {
                if used > padding && used + word.trim_end().width() > width {
                    row.push_span(Span::styled(std::mem::take(&mut chunk), style));
                    self.rows.push(std::mem::replace(&mut row, next()));
                    used = padding;
                }
                for g in word.graphemes(true) {
                    if used + g.width() > width {
                        if g.trim().is_empty() {
                            continue;
                        }
                        row.push_span(Span::styled(std::mem::take(&mut chunk), style));
                        self.rows.push(std::mem::replace(&mut row, next()));
                        used = padding;
                    }
                    chunk.push_str(g);
                    used += g.width();
                }
            }
            if !chunk.is_empty() {
                row.push_span(Span::styled(chunk, style));
            }
        }
        self.rows.push(row);
    }
}
