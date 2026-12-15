use super::syntax::{Syntax, wrap_code};
use super::{Diagrams, GOLD, MUTED, Markdown, PANEL, Page};
use ratatui::style::Stylize;
use tui_markdown::pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

// The input has already passed through clean(), so it cannot contain this
// control character. Leave one placeholder per fence in the Markdown stream
// to preserve list numbering, reference links and surrounding block quotes.
const MARKER: &str = "\u{1f}begira";
const MAX_DIAGRAMS: usize = 8;

impl Page {
    pub(crate) fn description(&mut self, body: &str, diagrams: &mut Diagrams) {
        self.markdown_blocks(body, Some(diagrams));
    }

    pub(super) fn markdown(&mut self, body: &str) {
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
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))
                    if !info.trim().is_empty() =>
                {
                    fenced = true;
                    let language = info.split_whitespace().next().unwrap_or_default();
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
        for line in lines {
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
                self.wrap(line);
            }
        }
        if let Some(view) = diagrams {
            view.truncate(count);
        }
    }

    pub(super) fn code_block(&mut self, tag: &str, source: &str, prefix: String) {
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
