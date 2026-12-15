//! PostToolUse is a local invalidation signal. Never run the reported command,
//! persist tool input/output, or use a hook to change the selected PR.
use crate::github::{Details, Pr};
use crate::rex::cache;
use crate::ui::Load;
use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};

const PREFIX: &str = "refresh-";

#[derive(Debug, Default, Deserialize, Serialize, PartialEq)]
struct Update {
    repo: Option<String>,
    branch: Option<String>,
    number: Option<u64>,
}

impl Update {
    fn matches(&self, pr: &Pr, details: &Load<Details>) -> bool {
        if self.number.is_some_and(|number| pr.number.get() != number) {
            return false;
        }
        let Load::Ready(info) = details else {
            // The head repository of a fork isn't known until metadata arrives.
            return self.number.is_none()
                || self
                    .repo
                    .as_ref()
                    .is_none_or(|r| r.eq_ignore_ascii_case(&pr.repo));
        };
        let repo = if self.number.is_none() {
            info.head
                .repo
                .as_ref()
                .map_or(pr.repo.as_str(), |r| &r.full_name)
        } else {
            &pr.repo
        };
        self.repo
            .as_ref()
            .is_none_or(|r| r.eq_ignore_ascii_case(repo))
            && self.branch.as_ref().is_none_or(|b| b == &info.head.name)
    }
}

fn changes(event: &Value) -> Option<Update> {
    if event["hook_event_name"] != "PostToolUse" || event["tool_name"] != "Bash" {
        return None;
    }
    let cmd = event["tool_input"]["command"].as_str()?;
    if !cmd.contains("push") && !cmd.contains("pr ") {
        return None;
    }
    let response = &event["tool_response"];
    if response["interrupted"] == true
        || event["is_error"] == true
        || [
            response.get("exit_code"),
            response.get("exitCode"),
            response.pointer("/metadata/exit_code"),
        ]
        .into_iter()
        .flatten()
        .any(|v| v.as_i64().is_some_and(|n| n != 0))
    {
        return None;
    }
    // Match command positions, including compound commands and git -C/-c.
    let action = Regex::new(r#"(?m)(?:^|[;&|(])\s*(?:\w+=\S+\s+)*(?:\S*/)?(?:git\s+(?:(?:-[Cc]|--git-dir|--work-tree)\s+(?:"[^"]*"|'[^']*'|\S+)\s+|--\S+\s+)*(push)|gh\s+pr\s+(?:create|edit|review|comment|merge|close|reopen|ready))(?:\s|$|[;&|])"#).ok()?;
    let matched = action.captures(cmd)?;
    if cmd
        .split_whitespace()
        .any(|arg| matches!(arg, "--dry-run" | "-n"))
    {
        return None;
    }
    let output = [
        response.as_str(),
        response["output"].as_str(),
        response["stdout"].as_str(),
        response["stderr"].as_str(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");
    if output.lines().any(|line| {
        ["Exit code: ", "Process exited with code "]
            .iter()
            .any(|prefix| {
                line.strip_prefix(prefix)
                    .and_then(|code| code.trim().parse::<i32>().ok())
                    .is_some_and(|code| code != 0)
            })
    }) {
        return None;
    }
    if matched.get(1).is_none() {
        let url = Regex::new(r"https://github\.com/([\w.-]+/[\w.-]+)/pull/([0-9]+)").ok()?;
        let link = url.captures(&output).or_else(|| url.captures(cmd))?;
        return Some(Update {
            repo: Some(link.get(1)?.as_str().to_owned()),
            number: Some(link.get(2)?.as_str().parse().ok()?),
            branch: None,
        });
    }
    if output.contains("[rejected]")
        || output.contains("fatal:")
        || output.contains("Everything up-to-date")
    {
        return None;
    }
    let to = Regex::new(
        r"(?m)^To (?:https?://|ssh://(?:git@)?|git@)?github\.com[:/]([\w.-]+/[\w.-]+)\s*$",
    )
    .ok()?;
    let destinations = to.captures_iter(&output).collect::<Vec<_>>();
    let [destination] = destinations.as_slice() else {
        // Quiet pushes and some agent versions omit Git's destination. A
        // refresh is read-only and never opens a new reader.
        return Some(Update::default());
    };
    let repo = destination.get(1)?.as_str();
    let mut branches = output
        .lines()
        .filter_map(|line| line.split_once(" -> ")?.1.split_whitespace().next());
    let branch = branches
        .next()
        .filter(|_| branches.next().is_none())
        .map(str::to_owned);
    Some(Update {
        repo: Some(repo.trim_end_matches(".git").to_owned()),
        branch,
        number: None,
    })
}

// A separate socket per process supports standalone readers as well as Rex
// panes and keeps refresh messages out of the PR navigation protocol.
#[derive(Debug)]
pub(crate) struct Listener {
    socket: UnixDatagram,
    path: PathBuf,
}

impl Listener {
    pub(crate) fn bind() -> Result<Self> {
        Self::at(cache()?.join(format!("{PREFIX}{}", std::process::id())))
    }

    fn at(path: PathBuf) -> Result<Self> {
        if path.exists() {
            // Each process owns only the path for its own PID.
            fs::remove_file(&path)?;
        }
        let socket = UnixDatagram::bind(&path)?;
        socket.set_nonblocking(true)?;
        Ok(Self { socket, path })
    }

    pub(crate) fn pending(&self, pr: &Pr, details: &Load<Details>) -> bool {
        self.receive_matching(|update| update.matches(pr, details))
    }

    pub(crate) fn pending_repo(&self, repo: &str) -> bool {
        self.receive_matching(|update| {
            update
                .repo
                .as_ref()
                .is_none_or(|name| name.eq_ignore_ascii_case(repo))
        })
    }

    fn receive_matching(&self, matches: impl Fn(&Update) -> bool) -> bool {
        let mut buf = [0; 4096];
        let mut notify = false;
        for _ in 0..32 {
            let Ok(size) = self.socket.recv(&mut buf) else {
                break;
            };
            if let Some(data) = buf.get(..size)
                && let Ok(update) = serde_json::from_slice::<Update>(data)
            {
                notify |= matches(&update);
            }
        }
        notify
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        drop(fs::remove_file(&self.path));
    }
}

fn notify(dir: &Path, update: &Update) -> Result<()> {
    let packet = serde_json::to_vec(update)?;
    let socket = UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    for item in dir.read_dir()?.flatten() {
        if item.file_name().to_string_lossy().starts_with(PREFIX)
            && item.file_type().is_ok_and(|t| t.is_socket())
        {
            drop(socket.send_to(&packet, item.path()));
        }
    }
    Ok(())
}

pub(crate) fn run() -> Result<()> {
    let mut input = Vec::new();
    io::stdin().take(4 * 1024 * 1024).read_to_end(&mut input)?;
    let event: Value = serde_json::from_slice(&input)?;
    if let Some(update) = changes(&event) {
        notify(&cache()?, &update)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bash(cmd: &str, response: Value) -> Value {
        json!({"hook_event_name":"PostToolUse", "tool_name":"Bash", "tool_input":{"command":cmd}, "tool_response":response})
    }

    #[test]
    fn only_mutating_successful_commands_notify() {
        for cmd in [
            "git status",
            "echo git push",
            "gh pr view 12",
            "git push --dry-run",
            "git push -n",
            "git pushy",
        ] {
            assert_eq!(changes(&bash(cmd, json!({}))), None, "{cmd}");
        }
        for response in [
            json!({"exit_code":1}),
            json!({"metadata":{"exit_code":1}}),
            json!({"interrupted":true}),
            json!("Exit code: 1\nWall time: 0.1 seconds"),
            json!({"stderr":" ! [rejected] main -> main"}),
        ] {
            assert_eq!(changes(&bash("git push", response)), None);
        }
        let mut event = bash("git push", json!({}));
        event["hook_event_name"] = json!("PreToolUse");
        assert_eq!(changes(&event), None);
    }

    #[test]
    fn hook_understands_both_agents_and_fork_destinations() -> Result<()> {
        let git = bash(
            "cd repo && git -C 'main repo' push -u origin HEAD",
            json!({
                "stderr":"To git@github.com:mira/harbor.git\n  eab110a..aeef300  HEAD -> fix/cache-cleanup\n"
            }),
        );
        let push = changes(&git).ok_or_else(|| anyhow::anyhow!("no push"))?;
        let expected = Update {
            repo: Some("mira/harbor".into()),
            branch: Some("fix/cache-cleanup".into()),
            number: None,
        };
        assert_eq!(push, expected);
        assert_eq!(
            changes(&bash(
                "git push",
                json!({"output":"To https://github.com/mira/harbor\n * [new branch]  HEAD -> fix/cache-cleanup\n","exit_code":0})
            )),
            Some(expected)
        );
        let mut details: Details = serde_json::from_str(include_str!("demo.json"))?;
        details.head.repo = Some(crate::github::Repository {
            full_name: "Mira/harbor".into(),
        });
        let pr = Pr::parse("acme/harbor#182")?;
        let details = Load::Ready(details);
        assert!(push.matches(&pr, &details));
        let other = Update {
            branch: Some("different".into()),
            ..push
        };
        assert!(!other.matches(&pr, &details));
        let edited = changes(&bash(
            "gh pr edit 182 --title update",
            json!({"stdout":"https://github.com/acme/harbor/pull/182"}),
        ))
        .ok_or_else(|| anyhow::anyhow!("no PR"))?;
        assert!(edited.matches(&pr, &details));
        assert!(!edited.matches(&Pr::parse("acme/harbor#181")?, &details));
        Ok(())
    }

    #[test]
    fn notify_all_matching_readers_and_coalesce_bursts() -> Result<()> {
        let dir = tempfile::tempdir_in("/tmp")?;
        let readers = [
            Listener::at(dir.path().join("refresh-1"))?,
            Listener::at(dir.path().join("refresh-2"))?,
        ];
        let details = Load::Ready(serde_json::from_str(include_str!("demo.json"))?);
        let pr = Pr::parse("acme/harbor#182")?;
        let mut update = Update {
            repo: Some("other/project".into()),
            ..Update::default()
        };
        notify(dir.path(), &update)?;
        for reader in &readers {
            assert!(!reader.pending(&pr, &details));
        }
        update.repo = Some("acme/harbor".into());
        for _ in 0..3 {
            notify(dir.path(), &update)?;
        }
        for reader in &readers {
            assert!(reader.pending(&pr, &details));
            assert!(!reader.pending(&pr, &details));
        }
        drop(readers);
        assert_eq!(dir.path().read_dir()?.count(), 0);
        Ok(())
    }
}
