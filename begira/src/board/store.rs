//! The last GitHub responses for each repository, so a board paints before
//! the network answers. Best effort: a missing or unreadable file means a
//! normal cold start.
use anyhow::{Context, Result, ensure};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub(super) enum Part {
    Pulls,
    Catalog,
    Details,
    /// Every repository the viewer can open, for the `/` picker.
    Repositories,
}

fn path(repo: Option<&str>, part: Part) -> Result<PathBuf> {
    let dir = crate::rex::cache()?.join("boards");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let suffix = match part {
        Part::Pulls => "pulls",
        Part::Catalog => "catalog",
        Part::Details => "details",
        Part::Repositories => return Ok(dir.join("repositories.json")),
    };
    let (owner, name) = repo
        .and_then(|r| r.split_once('/'))
        .context("Expected owner/repo")?;
    // Validated names never hold `@` or a path separator.
    ensure!(
        !format!("{owner}{name}").contains(['@', '/', '\0']) && !name.starts_with('.'),
        "Unexpected repository name"
    );
    Ok(dir.join(format!(
        "{}@{}.{suffix}.json",
        owner.to_ascii_lowercase(),
        name.to_ascii_lowercase()
    )))
}

/// The cached text and how long ago it was written.
pub(super) fn load(repo: Option<&str>, part: Part) -> Option<(String, Duration)> {
    let file = File::open(path(repo, part).ok()?).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let age = meta
        .modified()
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .unwrap_or_default();
    let mut text = String::new();
    file.take(MAX_BYTES).read_to_string(&mut text).ok()?;
    Some((text, age))
}

pub(super) fn save(repo: Option<&str>, part: Part, text: &str) {
    drop(write(repo, part, text));
}

fn write(repo: Option<&str>, part: Part, text: &str) -> Result<()> {
    ensure!(
        u64::try_from(text.len()).is_ok_and(|n| n <= MAX_BYTES),
        "Response too large to cache"
    );
    let target = path(repo, part)?;
    // Write beside the target and rename, so a reader never sees half a file.
    let partial = target.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create(&partial)?;
    let written = file.write_all(text.as_bytes());
    drop(file);
    if let Err(err) = written.and_then(|()| fs::rename(&partial, &target)) {
        drop(fs::remove_file(&partial));
        return Err(err.into());
    }
    Ok(())
}
