mod board;
mod github;
mod help;
mod hook;
mod mermaid;
mod mouse;
mod page;
mod process;
mod rex;
mod theme;
mod time;
mod ui;

use anyhow::{Result, ensure};
use github::Pr;
use std::io::{self, IsTerminal};

const HELP: &str = "begira · GitHub PR reader

  begira <PR> ...          Read one or more pull requests
  begira timeline <PR>     Browse commits, discussion and review requests
  begira board owner/repo  Open the dashboard, then / to switch repositories
  begira demo              Try an offline PR or print a preview when redirected
  begira watch             Follow Claude Code and Codex in local Rex sessions
  begira hook              Read an agent PostToolUse event from stdin

A PR can be a URL, owner/repo#number or a number in the current repository.

  d diff         f files       m diagrams    o browser      B dashboard
  c reviews      u/U threads   x resolve     a approve      R submit review
  t timeline     i CI          M merge       D draft or ready
  l labels       e edit        [/] PRs       r refresh

Double-click a diff line to comment. Press ? for shortcuts or q to quit.
Press C to switch themes. BEGIRA_THEME accepts auto (default), light or dark.";

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).take(34).collect();
    let mut args = args.iter().map(String::as_str);
    let Some(first) = args.next() else {
        println!("{HELP}");
        return Ok(());
    };
    let mut inbox = None;
    let mut demo = false;
    let mut start = ui::Start::Reader;
    let prs = match first {
        "-h" | "--help" => {
            println!("{HELP}");
            return Ok(());
        }
        "-V" | "--version" => {
            println!("begira {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        mermaid::WORKER => return mermaid::worker(),
        "timeline" => {
            ensure!(args.len() == 1, "Usage: begira timeline <PR>");
            start = ui::Start::Timeline;
            vec![Pr::parse(args.next().unwrap_or_default())?]
        }
        "board" => {
            ensure!(args.len() == 1, "Usage: begira board <owner/repo>");
            return board::run(args.next().unwrap_or_default());
        }
        "watch" => return rex::watch(),
        "hook" => {
            // Background notifications must never block the agent's tool.
            drop(hook::run());
            return Ok(());
        }
        "demo" => {
            demo = true;
            vec![Pr::parse("acme/harbor#182")?]
        }
        "pane" => {
            inbox = Some(rex::Inbox::bind(args.next().unwrap_or_default())?);
            args.map(Pr::parse).collect::<Result<Vec<_>>>()?
        }
        _ => std::iter::once(first)
            .chain(args)
            .map(Pr::parse)
            .collect::<Result<Vec<_>>>()?,
    };
    ensure!(!prs.is_empty(), "Missing PR");
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    if demo && !interactive {
        return ui::demo_preview(prs);
    }
    ensure!(interactive, "Open begira in an interactive terminal");
    ui::run(prs, inbox, demo, start)
}
