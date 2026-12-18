//! Neovim is the reader and the editor. Orri ships Lua for the look
//! and talks to a running pane through Neovim's own server socket.
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Error, Result, bail, ensure};

use crate::doc::Doc;

const RUNTIME: &str = include_str!("orri.lua");
const DEMO: &str = include_str!("../examples/echoes.md");
const REPLY_LIMIT: u64 = 4096;

pub(crate) fn cache() -> Result<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("HOME").context("Missing HOME")?).join(".cache/orri");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let meta = dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "Expected private directory {}",
        dir.display()
    );
    Ok(dir)
}

/// Write `text` unless the file already holds it. The rename keeps a reader
/// that starts at the same moment from loading half a file.
fn publish(name: &str, text: &str) -> Result<PathBuf> {
    let dir = cache()?;
    let path = dir.join(name);
    if fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return Ok(path);
    }
    let draft = dir.join(format!(".{name}.{}", std::process::id()));
    fs::write(&draft, text)?;
    fs::rename(&draft, &path)?;
    Ok(path)
}

pub(crate) fn demo() -> Result<Doc> {
    let path = publish("echoes.md", DEMO)?;
    Doc::new(path.to_str().context("The cache path is not UTF-8")?, None)
}

fn program() -> std::ffi::OsString {
    std::env::var_os("ORRI_NVIM").unwrap_or_else(|| "nvim".into())
}

fn own_config() -> bool {
    std::env::var_os("ORRI_CONFIG").is_some_and(|v| v == "user")
}

fn command(doc: &Doc, listen: Option<&Path>, own: bool) -> Result<Command> {
    let runtime = publish("orri.lua", RUNTIME)?;
    let mut nvim = Command::new(program());
    if own {
        nvim.args(["--cmd", "let g:orri_user_config = 1", "-S"])
            .arg(&runtime);
    } else {
        nvim.args(["--clean", "-u"]).arg(&runtime);
    }
    if !own && (listen.is_some() || std::env::var_os("REX_BLOCK").is_some()) {
        nvim.env("ORRI_READER", std::env::current_exe()?).env(
            "ORRI_PAPER_LUA",
            publish("paper.lua", include_str!("paper.lua"))?,
        );
        if doc.line().is_some() {
            nvim.env("ORRI_START_EDIT", "1");
        }
    }
    if let Some(socket) = listen {
        nvim.arg("--listen").arg(socket);
    }
    if let Some(line) = doc.line() {
        nvim.arg(format!("+{line}"));
    }
    nvim.arg("--").arg(doc.path());
    Ok(nvim)
}

/// Become Neovim. Returns only when it could not start.
pub(crate) fn replace(doc: &Doc, listen: Option<&Path>) -> Error {
    match command(doc, listen, own_config()) {
        Ok(mut nvim) => Error::new(nvim.exec()).context("Could not start Neovim. Is nvim on PATH?"),
        Err(e) => e,
    }
}

/// A Vim string literal. Single quotes take everything literally but `'`.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn expression(doc: &Doc) -> Result<String> {
    let path = doc.path().to_str().context("The path is not valid UTF-8")?;
    Ok(format!(
        "v:lua.Orri.open({}, {})",
        literal(path),
        doc.line().unwrap_or(0)
    ))
}

/// Ask the Neovim listening on `socket` to show `doc`.
pub(crate) fn show(socket: &Path, doc: &Doc, timeout: Duration) -> Result<()> {
    let mut child = Command::new(program())
        .arg("--server")
        .arg(socket)
        .arg("--remote-expr")
        .arg(expression(doc)?)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not start Neovim. Is nvim on PATH?")?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            // A pane waiting at a prompt never answers. Reap the client.
            drop(child.kill());
            child.wait()?;
            bail!("The Orri pane did not answer. Is it waiting for input?");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut reply = String::new();
    if let Some(out) = child.stdout.take() {
        out.take(REPLY_LIMIT).read_to_string(&mut reply)?;
    }
    ensure!(
        status.success() && reply.trim() == "ok",
        "The Orri pane refused the document: {}",
        reply.trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(name: &str, line: Option<u32>) -> Result<(tempfile::TempDir, Doc)> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(name);
        fs::write(&file, "# Title\n")?;
        let doc = Doc::new(file.to_str().context("path")?, line)?;
        Ok((dir, doc))
    }

    #[test]
    fn a_quote_in_a_file_name_cannot_end_the_expression() -> Result<()> {
        let (_dir, doc) = doc("it's') | call system('x.md", Some(7))?;
        let expr = expression(&doc)?;
        assert!(expr.starts_with("v:lua.Orri.open('/"));
        assert!(expr.ends_with("it''s'') | call system(''x.md', 7)"));
        Ok(())
    }

    #[test]
    fn the_bundled_look_skips_user_configuration_and_own_config_keeps_it() -> Result<()> {
        let (_dir, doc) = doc("plan.md", Some(4))?;
        let args = |own| -> Result<Vec<String>> {
            Ok(command(&doc, Some(Path::new("/tmp/s")), own)?
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect())
        };
        let clean = args(false)?;
        assert_eq!(clean.first().map(String::as_str), Some("--clean"));
        assert!(clean.ends_with(&[
            "--listen".into(),
            "/tmp/s".into(),
            "+4".into(),
            "--".into(),
            doc.path().to_string_lossy().into_owned()
        ]));
        let own = args(true)?;
        assert!(!own.contains(&"--clean".to_owned()) && own.contains(&"-S".to_owned()));
        Ok(())
    }
}
