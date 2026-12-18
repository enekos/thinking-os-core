//! One Orri pane per calling Rex pane. The pane's Neovim listens on a socket
//! named after the caller's block, so a later `orri open` reuses it.
use std::fs::{self, File};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Error, Result, bail, ensure};

use crate::doc::Doc;
use crate::nvim;

const ANSWER: Duration = Duration::from_secs(3);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Split,
    Reused,
}

pub(crate) fn block(explicit: Option<String>) -> Result<String> {
    let id = match explicit {
        Some(id) => id,
        None => std::env::var("REX_BLOCK")
            .ok()
            .context("Not inside Rex. Run `orri FILE` in a terminal instead")?,
    };
    socket_name(&id)?;
    Ok(id)
}

fn socket_name(block: &str) -> Result<String> {
    let id = block
        .strip_prefix("block:")
        .context("Expected a full Rex block ID")?;
    ensure!(
        id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'),
        "Invalid Rex block ID"
    );
    Ok(format!("{id}.sock"))
}

fn socket_path(block: &str) -> Result<PathBuf> {
    Ok(nvim::cache()?.join(socket_name(block)?))
}

fn listening(socket: &Path) -> bool {
    UnixStream::connect(socket).is_ok()
}

fn split(block: &str, doc: &Doc) -> Result<()> {
    let mut rex = Command::new("rex");
    rex.args([
        "--autostart=false",
        "split",
        "-b",
        block,
        "--split=right",
        "--ratio",
        "45",
        "--focus=false",
        "--label",
        "Orri",
        "--json",
    ]);
    if std::env::var_os("ORRI_VIEW").is_some_and(|v| v == "edit") {
        rex.args(["--env", "ORRI_VIEW=edit"]);
    }
    if std::env::var_os("ORRI_CONFIG").is_some_and(|v| v == "user") {
        rex.args(["--env", "ORRI_CONFIG=user"]);
    }
    rex.arg("--")
        .arg(std::env::current_exe()?)
        .args(["pane", "--block", block]);
    if let Some(line) = doc.line() {
        rex.args(["--line", &line.to_string()]);
    }
    let output = rex
        .arg(doc.path())
        .stdin(Stdio::null())
        .output()
        .context("Could not start rex. Is it on PATH?")?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        bail!("{}", detail.lines().next().unwrap_or("rex split failed"));
    }
    Ok(())
}

pub(crate) fn open(block: &str, doc: &Doc) -> Result<Shown> {
    let socket = socket_path(block)?;
    // Two agents sharing a pane must not both split it.
    let lock = File::create(nvim::cache()?.join("open.lock"))?;
    lock.lock()?;
    if listening(&socket) {
        nvim::show(&socket, doc, ANSWER)?;
        return Ok(Shown::Reused);
    }
    split(block, doc)?;
    let deadline = Instant::now() + ANSWER;
    while !listening(&socket) {
        ensure!(
            Instant::now() < deadline,
            "Neovim did not start in the Rex pane"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(Shown::Split)
}

/// Runs inside the split: become the listening Neovim.
pub(crate) fn pane(block: &str, doc: &Doc) -> Error {
    let socket = match socket_path(block) {
        Ok(socket) => socket,
        Err(e) => return e,
    };
    if listening(&socket) {
        return Error::msg("An Orri pane is already open for this block");
    }
    // A killed pane leaves its socket behind and Neovim will not bind over it.
    drop(fs::remove_file(&socket));
    nvim::replace(doc, Some(&socket))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_components_and_short_ids() {
        for id in ["block:../../tmp", "block:1234", "", "focused"] {
            assert!(socket_name(id).is_err(), "{id}");
            assert!(block(Some(id.to_owned())).is_err(), "{id}");
        }
    }

    #[test]
    fn a_block_id_names_one_socket() -> Result<()> {
        let id = "block:01a2848e-3c3b-77e7-8f66-24c1b32531fa";
        assert_eq!(
            socket_name(id)?,
            "01a2848e-3c3b-77e7-8f66-24c1b32531fa.sock"
        );
        assert_eq!(block(Some(id.to_owned()))?, id);
        Ok(())
    }
}
