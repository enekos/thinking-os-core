//! Highlight the original line before wrapping it. Old and new hunk lines
//! must never share multiline comment or string state.
use super::{BLUE, GOLD, GREEN, INK, MUTED, RED, VIOLET};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use std::sync::LazyLock;
use synoptic::{Highlighter, TokOpt};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default, Clone)]
pub(super) struct Syntax(Option<Highlighter>);

impl Syntax {
    pub(super) fn file(path: &str) -> Self {
        let name = path.rsplit('/').next().unwrap_or_default();
        let ext = name.rsplit('.').next().unwrap_or_default();
        Self::new(ext)
    }

    pub(super) fn new(language: &str) -> Self {
        let tag = language.to_ascii_lowercase();
        let ext = match tag.as_str() {
            "rust" => "rs",
            "typescript" => "ts",
            "javascript" => "js",
            "python" => "py",
            "shell" | "shellscript" => "sh",
            "kotlin" => "kt",
            "csharp" | "c#" => "cs",
            "golang" => "go",
            "mermaid" | "mmd" => return Self(Some(MERMAID.clone())),
            other => other,
        };
        Self(synoptic::from_extension(ext, 4).filter(|s| !s.atom_def.is_empty()))
    }

    pub(super) fn advance(&mut self, code: &str) {
        if let Some(syntax) = &mut self.0 {
            // Bound retained token state and skip minified lines.
            if code.len() > 2048 || syntax.atoms.len() >= 2048 || syntax.tokens.len() > 32_768 {
                syntax.run(&[]);
                if code.len() > 2048 {
                    return;
                }
            }
            syntax.append(code);
        }
    }

    pub(super) fn line(&mut self, code: &str, fallback: Color) -> Vec<Span<'static>> {
        self.advance(code);
        let Some(syntax) = &self.0 else {
            return vec![code.to_string().fg(fallback)];
        };
        let Some(y) = syntax.atoms.len().checked_sub(1) else {
            return vec![code.to_string().fg(fallback)];
        };
        syntax
            .line(y, code)
            .into_iter()
            .map(|token| match token {
                TokOpt::None(text) => text.fg(INK),
                TokOpt::Some(text, kind) => match kind.as_str() {
                    "keyword" | "tag" | "macro" => text.fg(VIOLET).bold(),
                    "function" | "key" | "header" | "heading" | "link" => text.fg(BLUE),
                    "struct" | "namespace" | "reference" => text.fg(Color::Rgb(112, 218, 228)),
                    "string" | "character" | "insertion" => text.fg(GREEN),
                    "digit" | "boolean" | "attribute" => text.fg(GOLD),
                    "comment" => text.fg(MUTED).italic(),
                    "deletion" => text.fg(RED),
                    "operator" => text.fg(Color::Rgb(244, 162, 193)),
                    _ => text.fg(INK),
                },
            })
            .collect()
    }
}

static MERMAID: LazyLock<Highlighter> = LazyLock::new(|| {
    let mut syntax = Highlighter::new(4);
    syntax.keyword("comment", "%%.*");
    syntax.bounded("string", "\"", "\"", true);
    syntax.keyword("keyword", r"\b(graph|flowchart|subgraph|end|sequenceDiagram|participant|actor|as|loop|alt|else|opt|par|and|note|classDiagram|stateDiagram|erDiagram|pie|direction|style|classDef|class|title|LR|TD|TB|BT|RL)\b");
    syntax.keyword("operator", r"<?[-=.]+[>ox]*|[|:]");
    syntax.keyword("attribute", r"\|([^|]+)\|");
    syntax.keyword("function", r"([a-zA-Z_]\w*)[\[({]");
    syntax
});

/// Code uses fixed columns. Keep indentation and the diff gutter on
/// continuation rows, even when a token itself straddles the boundary.
pub(super) fn wrap_code(
    prefix: Span<'static>,
    tokens: Vec<Span<'static>>,
    width: u16,
    background: Color,
    limit: usize,
) -> Vec<Line<'static>> {
    let pad = prefix.width();
    let room = usize::from(width).saturating_sub(pad).max(2);
    let mut line = Line::from(prefix).bg(background);
    let mut rows = Vec::new();
    let mut used = 0;
    for token in tokens {
        let mut run = String::new();
        for glyph in token.content.graphemes(true) {
            if used + glyph.width() > room {
                append(&mut line, std::mem::take(&mut run), token.style);
                rows.push(line);
                if rows.len() >= limit {
                    return rows;
                }
                line = Line::from(" ".repeat(pad)).bg(background);
                used = 0;
            }
            run.push_str(glyph);
            used += glyph.width();
        }
        append(&mut line, run, token.style);
    }
    rows.push(line);
    rows
}

fn append(line: &mut Line<'static>, text: String, style: Style) {
    if !text.is_empty() {
        line.push_span(Span::styled(text, style));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::{PANEL, Page};

    #[test]
    fn highlighting_preserves_source_and_does_not_bleed_across_fences() {
        for (tag, code) in [
            ("typescript", "const value: number = 42; // result"),
            ("python", "def greet(name): return 'héllo'"),
            ("rs", "let x = foo(42, \"東京\"); // test"),
            ("mermaid", "flowchart LR; A[Hello] --> B[World]"),
            ("yaml", "name: dev # comment"),
            ("sql", "SELECT id FROM people WHERE id = 1"),
        ] {
            let tokens = Syntax::new(tag).line(code, INK);
            let line = Line::from(tokens);
            assert_eq!(line.to_string(), code);
            assert!(
                line.spans.iter().any(|s| s.style.fg != Some(INK)),
                "{tag}: {line:?}"
            );
        }
        let mut page = Page {
            width: 48,
            ..Page::default()
        };
        page.markdown("```rust\n/* old\n```\n\n```rust\nlet name = \"Cache\";\n```");
        let line = page
            .rows
            .iter()
            .find(|r| r.to_string().contains("Cache"))
            .expect("code");
        assert_eq!(line.style.bg, Some(PANEL));
        assert!(
            line.spans
                .iter()
                .any(|s| s.content == "let" && s.style.fg == Some(VIOLET))
        );
        assert!(
            line.spans
                .iter()
                .any(|s| s.content.contains("Cache") && s.style.fg == Some(GREEN))
        );
    }

    #[test]
    fn minified_lines_are_plain_and_reset_multiline_state() {
        let mut syntax = Syntax::new("rust");
        syntax.advance("/*");
        let huge = "x".repeat(4096);
        assert_eq!(syntax.line(&huge, RED), vec![huge.fg(RED)]);
        assert!(
            syntax
                .line("let a = 1;", INK)
                .iter()
                .any(|s| s.style.fg == Some(VIOLET))
        );
    }
}
