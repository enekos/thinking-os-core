use super::syntax::{Syntax, wrap_code};
use super::{BLUE, Diagrams, GOLD, GREEN, MUTED, Markdown, PANEL, Page, RAIL, clean, fit};
use ratatui::{
    style::{Modifier, Stylize},
    text::Line,
};
use tui_markdown::pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use unicode_width::UnicodeWidthStr;

// The input has already passed through clean(), so it cannot contain this
// control character. Leave one placeholder per fence in the Markdown stream
// to preserve list numbering, reference links and surrounding block quotes.
const MARKER: &str = "\u{1f}begira";
const MAX_DIAGRAMS: usize = 8;

/// One line for review lists and timeline entries.
pub(crate) fn preview(text: &str) -> String {
    let mut result = String::new();
    for event in Parser::new_ext(
        text,
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    ) {
        match event {
            Event::Text(s) | Event::Code(s) => result.push_str(&s),
            Event::SoftBreak | Event::HardBreak => break,
            Event::TaskListMarker(true) => result.push_str("✓ "),
            Event::TaskListMarker(false) => result.push_str("□ "),
            _ => {}
        }
    }
    if result.trim().is_empty() {
        clean(text)
    } else {
        clean(&result)
    }
}

impl Page {
    pub(crate) fn description(&mut self, body: &str, diagrams: &mut Diagrams) {
        self.markdown_blocks(body, Some(diagrams));
    }

    pub(crate) fn markdown(&mut self, body: &str) {
        self.markdown_blocks(body, None);
    }

    fn markdown_blocks(&mut self, body: &str, mut diagrams: Option<&mut Diagrams>) {
        let text = Self::markdown_text(body);
        let mut sources = Vec::new();
        let mut fenced = false;
        // Match the GitHub extensions used by tui_markdown::from_str_with_options.
        let flags = Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_HEADING_ATTRIBUTES
            | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
            | Options::ENABLE_SUPERSCRIPT
            | Options::ENABLE_SUBSCRIPT
            | Options::ENABLE_MATH
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_DEFINITION_LIST
            | Options::ENABLE_GFM
            | Options::ENABLE_TABLES;
        let events = Parser::new_ext(&text, flags).filter_map(|event| {
            match &event {
                Event::Start(Tag::CodeBlock(kind)) => {
                    fenced = true;
                    let language = match kind {
                        CodeBlockKind::Fenced(info) => {
                            info.split_whitespace().next().unwrap_or_default()
                        }
                        CodeBlockKind::Indented => "",
                    };
                    sources.push((language.to_string(), String::new()));
                }
                Event::Text(content) if fenced => {
                    let (_, source) = sources.last_mut()?;
                    let first = source.is_empty();
                    source.push_str(content);
                    return first.then(|| Event::Text(MARKER.into()));
                }
                Event::End(TagEnd::CodeBlock) if fenced => {
                    fenced = false;
                    if sources.last().is_some_and(|(_, source)| source.is_empty()) {
                        sources.pop();
                    }
                }
                Event::SoftBreak => return Some(Event::HardBreak),
                Event::InlineHtml(tag) if matches!(tag.as_ref(), "<br>" | "<br />" | "<br/>") => {
                    return Some(Event::HardBreak);
                }
                _ => {}
            }
            Some(event)
        });
        let lines = tui_markdown::Options::new(Markdown)
            .table_width(self.width)
            .table_row_dividers(false)
            .render_events(events)
            .lines;
        let mut sources = sources.into_iter();
        let mut count = 0;
        let mut after_heading = false;
        for line in lines {
            if after_heading && line.width() == 0 {
                continue;
            }
            after_heading = line.style.add_modifier.contains(Modifier::BOLD);
            if let Some(marker) = line.spans.iter().position(|s| s.content == MARKER)
                && let Some((language, source)) = sources.next()
            {
                if language.eq_ignore_ascii_case("mermaid")
                    && count < MAX_DIAGRAMS
                    && let Some(view) = &mut diagrams
                {
                    view.insert(self, count, source);
                    count += 1;
                } else {
                    let prefix = line
                        .spans
                        .iter()
                        .take(marker)
                        .map(|s| s.content.as_ref())
                        .collect();
                    self.code_block(&language, &source, prefix);
                }
            } else {
                self.markdown_line(line, after_heading);
            }
        }
        if let Some(view) = diagrams {
            view.truncate(count);
        }
    }

    fn markdown_line(&mut self, mut line: Line<'_>, heading: bool) {
        let mut indent = String::new();
        // tui-markdown emits separate prefix spans for quotes, list markers
        // and nesting. Align wrapped text with the start of the item.
        for span in &mut line.spans {
            let marker = span.content.trim();
            let padding = span.content.len() - span.content.trim_start().len();
            match marker {
                "" => indent.push_str(&span.content),
                ">" => {
                    *span = "│".fg(MUTED);
                    indent.push('│');
                }
                "-" | "- [ ]" | "- [x]" if span.content.ends_with(' ') => {
                    let (glyph, color) = match marker {
                        "- [x]" => ("[x]", GREEN),
                        "- [ ]" => ("[ ]", GOLD),
                        _ => ("•", BLUE),
                    };
                    *span = format!("{}{glyph} ", " ".repeat(padding)).fg(color).bold();
                    indent.push_str(&" ".repeat(span.width()));
                }
                _ if span.content.ends_with(". ")
                    && marker.trim_end_matches('.').parse::<u64>().is_ok() =>
                {
                    indent.push_str(&" ".repeat(span.width()));
                }
                _ => break,
            }
        }
        let width = usize::from(self.width);
        if heading && line.style.fg == Some(BLUE) && line.width() + 5 <= width {
            line.push_span(format!("  {}", "─".repeat(width - line.width() - 2)).fg(RAIL));
        }
        self.wrap_indented(line, indent);
    }

    pub(super) fn code_block(&mut self, tag: &str, source: &str, prefix: String) {
        let room = usize::from(self.width);
        let mut prefix = prefix;
        if prefix.width() + 2 > room {
            prefix.clear();
        }
        if !tag.is_empty() && room >= 8 {
            let label = if tag.starts_with("suggestion") {
                "Suggested change"
            } else {
                tag
            };
            self.rows.push(
                Line::from(
                    format!("{prefix}{}", fit(label, room - prefix.width()))
                        .fg(BLUE)
                        .bold(),
                )
                .bg(PANEL),
            );
        }
        let mut syntax = Syntax::new(tag);
        for line in source.lines() {
            let tokens = syntax.line(line, GOLD);
            self.rows.extend(wrap_code(
                prefix.clone().fg(MUTED),
                tokens,
                self.width,
                PANEL,
                usize::MAX,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_quotes_and_checklists_wrap_in_terminal_cells() {
        let mut page = Page {
            width: 23,
            ..Default::default()
        };
        page.markdown("## Results\nLine one\nLine two<br>Line three\n\n- [x] Cache 東京 remains available after downtime\n- Unchecked **detail** stays aligned\n\n> Review before merging this change\n\n```suggestion\n  keep();\n```");
        let text = page
            .rows
            .iter()
            .map(|line| line.to_string().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(page.rows.iter().all(|l| l.width() <= 23), "{text}");
        assert!(
            text.contains("Results  ─") && text.contains("─\nLine one\nLine two\nLine three"),
            "{text}"
        );
        assert!(
            text.contains("[x] Cache 東京 remains\n    available"),
            "{text}"
        );
        assert!(
            text.contains("• Unchecked detail\n  stays aligned"),
            "{text}"
        );
        assert!(
            text.contains("│ Review before merging\n│ this change"),
            "{text}"
        );
        assert!(text.contains("Suggested change\n  keep();"), "{text}");
    }

    #[test]
    fn preview_shows_link_labels_code_and_unicode_without_markdown() {
        assert_eq!(
            preview("### **Fix** [cache](https://example.test) for `東京`"),
            "Fix cache for 東京"
        );
    }
}
