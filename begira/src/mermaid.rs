//! Terminal-only layout. Run in a child so a bad graph cannot take down
//! the terminal, and let the existing request loop enforce the deadline.
use std::io::{self, Read, Seek, Write};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use mmdflux::{OutputFormat, RenderConfig, render_diagram};
use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthStr;

use crate::process::Request;
use crate::ui::Load;

const LIMIT: usize = 8192;
pub(crate) const WORKER: &str = "__mermaid";

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Layout {
    pub(crate) name: String,
    original: String,
    vertical: Option<String>,
}

pub(crate) fn width(text: &str) -> usize {
    text.lines().map(UnicodeWidthStr::width).max().unwrap_or(0)
}

impl Layout {
    pub(crate) fn fit(&self, columns: usize) -> &str {
        if width(&self.original) > columns
            && let Some(narrow) = &self.vertical
            && width(narrow) <= columns
        {
            return narrow;
        }
        &self.original
    }
}

fn graph(source: &str) -> Result<String> {
    let output = render_diagram(source, OutputFormat::Text, &RenderConfig::default())?;
    // The graph layout reserves several rows of empty edge runs for
    // potential labels. Collapse only repeated, straight connector rows.
    let mut rows = Vec::new();
    for row in output.lines() {
        if rows.last() == Some(&row) && row.chars().all(|c| matches!(c, ' ' | '│')) {
            continue;
        }
        rows.push(row);
    }
    Ok(rows.join("\n"))
}

fn layout(source: &str) -> Result<Layout> {
    ensure!(
        source.len() <= LIMIT && source.lines().count() <= 160,
        "Large diagram"
    );
    let source = source.trim();
    let body = if let Some(yaml) = source.strip_prefix("---\n") {
        yaml.split_once("\n---\n")
            .context("Unclosed front matter")?
            .1
    } else {
        source
    };
    let header = body
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with("%%"))
        .context("Empty diagram")?;
    let keyword = header
        .split_whitespace()
        .next()
        .context("Missing diagram type")?;
    let kind = keyword.to_ascii_lowercase();
    let name = match kind.as_str() {
        "graph" | "flowchart" => "Flowchart",
        "sequencediagram" => "Sequence",
        "classdiagram" => "Classes",
        "statediagram" | "statediagram-v2" => "States",
        "erdiagram" => "Relationships",
        "pie" => "Distribution",
        _ => bail!("Unsupported diagram"),
    };
    let original = match kind.as_str() {
        "erdiagram" | "pie" => mermaid_text::render_with_width(body, Some(40))?,
        "sequencediagram" => graph(body)?.replace(">│", "►│").replace("│<", "│◄"),
        _ => graph(body)?,
    };
    ensure!(
        !original.trim().is_empty() && original.len() <= 128 * 1024,
        "Invalid layout"
    );
    // A narrow split can often show a horizontal flow in full by turning
    // it downwards. Substitute only the direction in the graph declaration.
    let mut vertical = None;
    if matches!(kind.as_str(), "graph" | "flowchart") {
        let rest = header
            .strip_prefix(keyword)
            .unwrap_or_default()
            .trim_start();
        let direction = rest.split([' ', ';', '\t']).next().unwrap_or_default();
        if matches!(direction, "LR" | "RL") {
            let turned = header.replacen(direction, "TD", 1);
            if let Ok(art) = graph(&body.replacen(header, &turned, 1))
                && !art.trim().is_empty()
                && art.len() <= 128 * 1024
                && width(&art) < width(&original)
            {
                vertical = Some(art);
            }
        }
    }
    Ok(Layout {
        name: name.into(),
        original,
        vertical,
    })
}

pub(crate) fn worker() -> Result<()> {
    let mut source = String::new();
    io::stdin()
        .take(u64::try_from(LIMIT)? + 1)
        .read_to_string(&mut source)?;
    serde_json::to_writer(io::stdout().lock(), &layout(&source)?)?;
    Ok(())
}

fn request(source: &str) -> Result<Request> {
    ensure!(source.len() <= LIMIT, "Large diagram");
    let mut input = tempfile::tempfile()?;
    input.write_all(source.as_bytes())?;
    input.rewind()?;
    Request::with_input(
        Command::new(std::env::current_exe()?).arg(WORKER),
        512 * 1024,
        Duration::from_secs(2),
        input.into(),
    )
}

pub(crate) fn start(source: &str) -> Load<Layout> {
    // The unit-test executable is the Rust test harness, not Begira's CLI.
    if cfg!(test) {
        return match layout(source) {
            Ok(art) => Load::Ready(art),
            Err(err) => Load::Error(err.to_string()),
        };
    }
    match request(source) {
        Ok(req) => Load::Loading(req),
        Err(err) => Load::Error(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_six_diagram_families_locally() -> Result<()> {
        for (input, content) in [
            (
                "---\ntitle: Build\n---\n%% graph\ngraph LR; A[Start] --> B[Finish]",
                "Finish",
            ),
            (
                "stateDiagram-v2\n  [*] --> Open\n Open --> Closed",
                "Closed",
            ),
            ("classDiagram\n  Animal <|-- Duck", "Duck"),
            ("sequenceDiagram\nAlice->>Bob: hello", "hello"),
            ("erDiagram\n CUSTOMER ||--o{ ORDER : places", "places"),
            ("pie title Traffic\n \"API\" : 70\n \"Web\" : 30", "70.0%"),
        ] {
            let art = layout(input)?;
            assert!(art.fit(60).contains(content));
        }
        assert!(layout(&"a".repeat(LIMIT + 1)).is_err());
        Ok(())
    }
}
