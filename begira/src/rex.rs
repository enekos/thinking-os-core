//! The server process hosting Codex can be shared across panes. Route by the
//! Rex event's session and block, never by the watcher's process environment.
mod context;
mod screen;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use crate::github::{Pr, mentions};
use crate::process;
use screen::Role;

pub(crate) fn cache() -> Result<PathBuf> {
    let dir =
        PathBuf::from(std::env::var_os("HOME").context("Missing HOME")?).join(".cache/begira");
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

fn socket_path(block: &str) -> Result<PathBuf> {
    let id = block
        .strip_prefix("block:")
        .context("Expected full Rex block ID")?;
    ensure!(
        id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'),
        "Invalid Rex block ID"
    );
    Ok(cache()?.join(id))
}

#[derive(Debug)]
pub(crate) struct Inbox {
    socket: UnixDatagram,
    path: PathBuf,
}
impl Inbox {
    pub(crate) fn bind(block: &str) -> Result<Self> {
        let path = socket_path(block)?;
        let socket = match UnixDatagram::bind(&path) {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                // Only remove a stale socket after confirming no live reader.
                if UnixDatagram::unbound()?.connect(&path).is_ok() {
                    bail!("Already open");
                }
                fs::remove_file(&path)?;
                UnixDatagram::bind(&path)?
            }
            other => other?,
        };
        socket.set_nonblocking(true)?;
        Ok(Self { socket, path })
    }

    pub(crate) fn receive(&self) -> Result<Vec<Pr>> {
        let mut buf = [0; 4096];
        match self.socket.recv(&mut buf) {
            Ok(n) => std::str::from_utf8(buf.get(..n).context("Invalid socket length")?)?
                .lines()
                .take(16)
                .map(Pr::parse)
                .collect(),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(vec![]),
            Err(e) => Err(e.into()),
        }
    }
}
impl Drop for Inbox {
    fn drop(&mut self) {
        // A killed reader can leave a stale socket. bind handles this too.
        drop(fs::remove_file(&self.path));
    }
}

#[derive(Debug, Deserialize)]
struct Screen {
    session: String,
    block: String,
    cwd: PathBuf,
    content: String,
    first: bool,
    baseline: bool,
    #[serde(rename = "final")]
    ended: bool,
}

#[derive(Debug, Default)]
struct Turn {
    seen: HashSet<(Role, Pr)>,
    context: context::Context,
}

impl Turn {
    fn fresh(&mut self, text: &str, cwd: &Path, baseline: bool) -> Vec<Pr> {
        self.detect(text, cwd, baseline, Pr::exists)
    }

    fn detect(
        &mut self,
        text: &str,
        cwd: &Path,
        baseline: bool,
        exists: impl Fn(&Pr) -> bool,
    ) -> Vec<Pr> {
        let mut incoming = Vec::<Pr>::new();
        let submitted = screen::submitted(text);
        self.context.observe(&submitted, cwd);
        for (role, msg) in screen::messages(&submitted) {
            for mention in mentions(&msg, |number| self.context.resolve(number)) {
                if self.seen.len() >= 128 || incoming.len() >= 16 {
                    return incoming;
                }
                if self.seen.insert((role, mention.pr.clone())) && !baseline {
                    if let Some(old) = incoming.iter_mut().find(|p| p.same_pull(&mention.pr)) {
                        old.review_id = old.review_id.or(mention.pr.review_id);
                    } else if !mention.ambiguous || exists(&mention.pr) {
                        incoming.push(mention.pr);
                    }
                }
            }
        }
        incoming
    }
}

fn display(event: &Screen, prs: &[Pr]) -> Result<()> {
    let path = socket_path(&event.block)?;
    let socket = UnixDatagram::unbound()?;
    socket.set_write_timeout(Some(Duration::from_millis(100)))?;
    let refs = prs.iter().map(Pr::url).collect::<Vec<_>>();
    if socket.connect(&path).is_ok() {
        socket.send(refs.join("\n").as_bytes())?;
        return Ok(());
    }

    let mut rex = Command::new("rex");
    rex.args([
        "--autostart=false",
        "split",
        "-s",
        &event.session,
        "-b",
        &event.block,
        "--split=right",
        "--ratio",
        "42",
        "--focus=false",
        "--label",
        "Begira",
        "--json",
        "--",
    ])
    .arg(std::env::current_exe()?)
    .args(["pane", &event.block])
    .args(&refs);
    process::run(&mut rex)?;
    // Serialize the short gap between a successful split and the viewer binding
    // its socket. A second mention must not create another background split.
    for _ in 0..50 {
        if socket.connect(&path).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    bail!("Viewer did not start in the Rex split")
}

fn follow(reader: impl BufRead) -> Result<()> {
    let mut turns = HashMap::<String, Turn>::new();
    let mut reader = reader;
    let mut line = String::new();
    loop {
        line.clear();
        let size = (&mut reader).take(1024 * 1024).read_line(&mut line)?;
        if size == 0 {
            break;
        }
        ensure!(size < 1024 * 1024, "Oversized Rex response");
        let Ok(frame) = serde_json::from_str::<Screen>(&line) else {
            continue;
        };
        if turns.len() >= 128 && !turns.contains_key(&frame.block) {
            // Bound context retained for closed panes.
            turns.clear();
        }
        let turn = turns.entry(frame.block.clone()).or_default();
        if frame.first {
            turn.seen.clear();
        }
        let prs = turn.fresh(&frame.content, &frame.cwd, frame.baseline);
        if frame.ended {
            // Keep numbered links for follow-ups after the URL scrolls away.
            turn.context.finish();
            turn.seen.clear();
        }
        if !prs.is_empty()
            && let Err(e) = display(&frame, &prs)
        {
            eprintln!("begira: {e:#}");
        }
    }
    Ok(())
}

pub(crate) fn watch() -> Result<()> {
    let lock = File::create(cache()?.join("watch.lock"))?;
    lock.try_lock()
        .context("Another begira watcher is running")?;
    let mut child = Command::new("rex")
        .args([
            "--autostart=false",
            "do",
            "--all",
            "-e",
            include_str!("rex/watch.lua"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .context("Starting Rex event listener")?;
    let result = match child.stdout.take() {
        Some(out) => follow(BufReader::new(out)),
        None => Err(anyhow::anyhow!("No Rex event stream")),
    };
    if result.is_err() {
        drop(child.kill());
    }
    let status = child.wait()?;
    result?;
    ensure!(status.success(), "Rex event listener exited with {status}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_redraw_is_not_a_new_mention_but_a_reply_is() {
        let mut turn = Turn::default();
        let cwd = Path::new("/");
        let prompt = "› review github.com/o/r/pull/42\n› draft";
        assert_eq!(turn.fresh(prompt, cwd, false).len(), 1);
        assert!(turn.fresh(prompt, cwd, false).is_empty());
        assert_eq!(
            turn.fresh("• done github.com/o/r/pull/42\n› draft", cwd, false)
                .len(),
            1
        );
    }
    #[test]
    fn reconnect_does_not_open_history() {
        let cwd = Path::new("/");
        let mut turn = Turn::default();
        let initial = "› check github.com/o/r/pull/42\n› draft";
        assert!(turn.fresh(initial, cwd, true).is_empty());
        assert!(turn.fresh(initial, cwd, false).is_empty());
        let refs = turn.fresh(
            "› check github.com/o/r/pull/42\n• see github.com/o/r/pull/43\n› draft",
            cwd,
            false,
        );
        assert_eq!(
            refs.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["o/r#43"]
        );
    }
    #[test]
    fn verify_inferred_pr_and_retry_with_more_specific_evidence() -> Result<()> {
        let cwd = tempfile::tempdir()?;
        for args in [
            vec!["init", "-q"],
            vec![
                "remote",
                "add",
                "origin",
                "https://github.com/acme/notes.git",
            ],
        ] {
            assert!(
                Command::new("git")
                    .current_dir(cwd.path())
                    .args(args)
                    .status()?
                    .success()
            );
        }
        let mut turn = Turn::default();
        let initial = "› Investigate PR #42\n› draft";
        let missing = turn.detect(initial, cwd.path(), false, |pr| {
            assert_eq!(pr.repo, "acme/notes");
            false
        });
        assert!(missing.is_empty());
        let reply =
            "› Investigate PR #42\n• Ran gh pr view 42 --repo Acme/Service\n  └ PR #98\n› draft";
        let found = turn.detect(reply, cwd.path(), false, |pr| pr.repo == "acme/service");
        assert_eq!(found, [Pr::parse("acme/service#42")?]);
        Ok(())
    }

    #[test]
    fn repository_hints_stay_in_their_pane_and_out_of_drafts() -> Result<()> {
        let mut turn = Turn::default();
        let cwd = Path::new("/");
        let tool = "❯ Check the build\n⏺ Bash(gh pr view 36 -R acme/service)\n   ⎿ PR #36\n❯ draft";
        assert!(turn.detect(tool, cwd, false, |_| true).is_empty());
        let next = "⏺ Follow up on PR 36\n❯ draft gh pr view 36 -R other/repo";
        assert_eq!(
            turn.detect(next, cwd, false, |_| true),
            [Pr::parse("acme/service#36")?]
        );
        assert!(
            Turn::default()
                .detect(next, cwd, false, |_| true)
                .is_empty()
        );
        let earlier = "› other\n• Ran gh pr create\n  └ https://github.com/o/api/pull/42\n› check PR 42\n› draft";
        assert_eq!(
            turn.detect(earlier, cwd, false, |_| true),
            [Pr::parse("o/api#42")?]
        );
        Ok(())
    }

    #[test]
    fn follow_up_after_a_link_scrolls_away_uses_same_pane_only() -> Result<()> {
        let mut turn = Turn::default();
        let cwd = Path::new("/");
        let _initial = turn.detect(
            "› review https://github.com/acme/service/pull/42\n› draft",
            cwd,
            false,
            |_| true,
        );
        turn.context.finish();
        turn.seen.clear();
        let text = "› please check PR 42 again\n› draft";
        assert_eq!(
            turn.detect(text, cwd, false, |_| true),
            [Pr::parse("acme/service#42")?]
        );
        let changed = tempfile::tempdir()?;
        assert!(
            turn.detect(text, changed.path(), false, |_| true)
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn git_working_directory_can_differ_from_agent_cwd() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let checkout = folder.path().join("another checkout");
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .arg(&checkout)
                .status()?
                .success()
        );
        assert!(
            Command::new("git")
                .current_dir(&checkout)
                .args(["remote", "add", "origin", "git@github.com:acme/service.git"])
                .status()?
                .success()
        );
        let text =
            "› Check the build\n• Ran git -C 'another checkout' status\n• Updated PR #77\n› draft";
        let found = Turn::default().detect(text, folder.path(), false, |_| true);
        assert_eq!(found, [Pr::parse("acme/service#77")?]);
        Ok(())
    }

    #[test]
    fn rejects_path_components_and_ambiguous_pane_ids() {
        for s in ["block:../../tmp", "block:1234", "", "focused"] {
            assert!(socket_path(s).is_err());
        }
    }

    #[test]
    fn wrapped_review_links_keep_the_full_id() -> Result<()> {
        let link = "https://github.com/acme/widget/pull/42#pullrequestreview-6000000123";
        for split in [link.find('#').context("fragment")?, link.len() - 3] {
            let (left, right) = link.split_at(split);
            let msg = format!("› Read {left}\n  {right} please\n› draft");
            let refs = Turn::default().fresh(&msg, Path::new("/"), false);
            assert_eq!(refs.first().context("missing link")?.url(), link);
        }
        Ok(())
    }

    #[test]
    fn a_review_link_survives_prompt_parsing_and_relay() -> Result<()> {
        let link = "https://github.com/acme/widget/pull/42#pullrequestreview-6000000123";
        let mut turn = Turn::default();
        let hits = turn.fresh(
            &format!("› Review github.com/acme/widget/pull/42\n• [PR #42]({link})\n› draft"),
            Path::new("/"),
            false,
        );
        assert_eq!(hits.len(), 1);
        let pr = hits.first().context("missing PR")?;
        assert_eq!(pr.url(), link);
        assert_eq!(Pr::parse(&pr.url())?, *pr);
        Ok(())
    }
}
