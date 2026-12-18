//! Orri shows a Markdown document in Neovim: rendered for reading and one key
//! away from editing. `orri open` puts it in a Rex pane beside the caller.
mod doc;
mod nvim;
mod paper;
mod rex;

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail, ensure};

use doc::Doc;

const HELP: &str = "\
Read and edit Markdown in Neovim.

Usage:
  orri FILE [--line N]        Read and edit FILE in this terminal
  orri open FILE [--line N]   Show FILE in a Rex pane beside this one
  orri pdf FILE [OUT.pdf]     Export typeset pages, default FILE.pdf
  orri demo                   Open the bundled sample
  orri --help | --version

`orri open` is for agents. It splits the calling Rex pane once, keeps focus
where it was and reuses the same pane for later documents. Pass --block ID
to anchor another pane. The view follows changes on disk.

Inside Rex, install Typst 0.15+ and Poppler for typeset pages, Mermaid
diagrams and math. Click links or select with ]l / [l and press Enter.
Alt-Left and Alt-Right go back and forward. Press e to edit, Esc to save
and read, p to save a PDF or q to close. --line N opens the editor.

Set ORRI_VIEW=edit for the original editor or ORRI_CONFIG=user for your
own Neovim configuration. Press g? for the keys.";

#[derive(Debug, PartialEq, Eq)]
enum Cmd {
    Help,
    Version,
    Demo,
    Pdf(String, Option<PathBuf>),
    Preview(String, PathBuf),
    Here(Target),
    Open(Target),
    Pane(Target),
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Target {
    file: String,
    line: Option<u32>,
    block: Option<String>,
}

fn target(args: &[String]) -> Result<Target> {
    let mut out = Target::default();
    let mut files = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--line" => {
                let value = rest.next().context("--line needs a number")?;
                out.line = Some(value.parse().context("--line needs a number")?);
            }
            "--block" => out.block = Some(rest.next().context("--block needs an ID")?.clone()),
            flag if flag.starts_with("--") => bail!("Unknown option {flag}"),
            file => files.push(file),
        }
    }
    ensure!(files.len() == 1, "Expected one Markdown file");
    out.file = files.concat();
    Ok(out)
}

fn parse(args: &[String]) -> Result<Cmd> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(Cmd::Help);
    };
    Ok(match first.as_str() {
        "-h" | "--help" | "help" => Cmd::Help,
        "-V" | "--version" => Cmd::Version,
        "demo" => Cmd::Demo,
        "preview" => match rest {
            [file, dest] => Cmd::Preview(file.clone(), dest.into()),
            _ => bail!("Expected Markdown and preview paths"),
        },
        "pdf" => match rest {
            [file] => Cmd::Pdf(file.clone(), None),
            [file, dest] => Cmd::Pdf(file.clone(), Some(dest.into())),
            _ => bail!("Usage: orri pdf FILE [OUT.pdf]"),
        },
        "open" => Cmd::Open(target(rest)?),
        "pane" => Cmd::Pane(target(rest)?),
        _ => Cmd::Here(target(args)?),
    })
}

fn in_pane(block: Option<String>, doc: &Doc) -> Result<()> {
    let how = match rex::open(&rex::block(block)?, doc)? {
        rex::Shown::Split => "a new pane",
        rex::Shown::Reused => "the open pane",
    };
    println!("Showing {} in {how}", doc.path().display());
    Ok(())
}

/// Read here when this is a terminal. A captured shell inside Rex, such as
/// an agent's, gets the side pane instead.
fn here(doc: &Doc) -> Result<()> {
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        return Err(nvim::replace(doc, None));
    }
    ensure!(
        std::env::var_os("REX_BLOCK").is_some(),
        "Not a terminal. Use `orri open FILE` to show it in a Rex pane"
    );
    in_pane(None, doc)
}

fn run(args: &[String]) -> Result<()> {
    match parse(args)? {
        Cmd::Help => println!("{HELP}"),
        Cmd::Version => println!("orri {}", env!("CARGO_PKG_VERSION")),
        Cmd::Preview(file, dest) => {
            let navigation = paper::preview(&Doc::new(&file, None)?, &dest)?;
            std::io::stdout().write_all(&navigation)?;
        }
        Cmd::Pdf(file, dest) => {
            let path = paper::export(&Doc::new(&file, None)?, dest)?;
            println!("{}", path.display());
        }
        Cmd::Demo => here(&nvim::demo()?)?,
        Cmd::Here(target) => here(&Doc::new(&target.file, target.line)?)?,
        Cmd::Open(target) => in_pane(target.block, &Doc::new(&target.file, target.line)?)?,
        Cmd::Pane(target) => {
            let doc = Doc::new(&target.file, target.line)?;
            return Err(rex::pane(&rex::block(target.block)?, &doc));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("orri: {e:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn a_bare_file_opens_here_and_open_targets_a_pane() -> Result<()> {
        assert_eq!(parse(&[])?, Cmd::Help);
        let here = Target {
            file: "rfc.md".into(),
            line: Some(12),
            block: None,
        };
        assert_eq!(parse(&words("rfc.md --line 12"))?, Cmd::Here(here));
        let pane = Target {
            file: "rfc.md".into(),
            line: None,
            block: Some("block:x".into()),
        };
        assert_eq!(
            parse(&words("open --block block:x rfc.md"))?,
            Cmd::Open(pane)
        );
        Ok(())
    }

    #[test]
    fn rejects_unknown_options_and_several_files() {
        for line in [
            "open",
            "open a.md b.md",
            "a.md --lines 3",
            "open a.md --line x",
        ] {
            assert!(parse(&words(line)).is_err(), "{line}");
        }
    }
}
