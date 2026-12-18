//! Deterministic, bounded briefing inputs. Collection never writes wiki pages.
use crate::kg::{self, Paths};
use crate::watch::store::inbox;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_BYTES: u64 = 32 * 1024;
const MAX_PROJECTS: usize = 100;

fn excerpt(path: &Path) -> Value {
    let result = fs::File::open(path).and_then(|file| {
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        let truncated = bytes.len() > MAX_BYTES as usize;
        bytes.truncate(MAX_BYTES as usize);
        Ok(json!({"text": String::from_utf8_lossy(&bytes), "truncated": truncated}))
    });
    match result {
        Ok(value) => value,
        Err(error) => json!({"error": error.to_string()}),
    }
}

fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    files.sort();
    files
}

// Keep work bounded, and collect in input order even if probes finish out of order.
fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    std::thread::scope(|scope| {
        let f = &f;
        let workers = items
            .chunks(items.len().div_ceil(4).max(1))
            .map(|batch| scope.spawn(move || batch.iter().map(f).collect::<Vec<_>>()))
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("Git probe panicked"))
            .collect()
    })
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    kg::run_capture(
        std::process::Command::new("git")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args(args)
            .current_dir(dir),
        Duration::from_secs(10),
    )
    .ok()
}

fn resolve(dir: &Path) -> Option<(String, String)> {
    if let Some(result) = git(dir, &["rev-parse", "--show-toplevel", "--verify", "HEAD"])
        && let Some((root, sha)) = result.trim_end().rsplit_once('\n')
    {
        return Some((root.to_owned(), sha.to_owned()));
    }
    // Unborn branches still have a worktree and a status.
    git(dir, &["rev-parse", "--show-toplevel"]).map(|s| (s.trim_end().to_owned(), String::new()))
}

#[derive(Default)]
pub(super) struct History(BTreeMap<String, (String, Instant, String)>);

pub fn collect(paths: &Paths) -> Value {
    collect_with(paths, &mut History::default())
}

pub(super) fn collect_with(paths: &Paths, history: &mut History) -> Value {
    let mut warnings = Vec::new();
    let mut projects = Vec::new();
    let mut pending = Vec::new();
    for file in markdown_files(&paths.root.join("projects")) {
        if fs::metadata(&file).is_ok_and(|m| m.len() > MAX_BYTES) {
            warnings.push(format!(
                "{} exceeds the project input limit; skipped",
                paths.rel(&file)
            ));
            continue;
        }
        let fm = kg::frontmatter(&file);
        if fm.text("status") != "active" {
            continue;
        }
        if projects.len() == MAX_PROJECTS {
            warnings.push("active projects truncated at 100".to_string());
            break;
        }
        let raw = fm.text("path");
        let expanded = raw
            .strip_prefix("~/")
            .map(|tail| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(tail))
            .unwrap_or_else(|| PathBuf::from(&raw));
        if !raw.is_empty() {
            let repo = if expanded.is_absolute() {
                expanded
            } else {
                paths.root.join(expanded)
            };
            pending.push((repo, paths.rel(&file), warnings.len()));
        }
        projects.push(json!({"page": paths.rel(&file), "title": fm.text("title"),
            "summary": fm.text("summary"), "updated": fm.text("updated"), "path": raw}));
    }
    let mut repos = BTreeMap::new();
    let mut dirs: Vec<_> = pending.iter().map(|(dir, ..)| dir).collect();
    dirs.sort();
    dirs.dedup();
    let results = parallel(&dirs, |dir| resolve(dir));
    let roots: BTreeMap<_, _> = dirs.into_iter().zip(results).collect();
    let home = std::env::var("HOME").ok();
    for (dir, page, index) in pending.iter().rev() {
        if let Some(Some((root, head))) = roots.get(dir) {
            if !root.is_empty() && Some(root) != home.as_ref() {
                repos.insert(root.clone(), head.clone());
            }
        } else {
            warnings.insert(*index, format!("cannot resolve repository for {page}"));
        }
    }
    let repos: Vec<_> = repos.into_iter().collect();
    let results = parallel(&repos, |(repo, head)| {
        let dir = Path::new(repo);
        let status = git(dir, &["status", "--short", "--untracked-files=no"]);
        let recent = history
            .0
            .get(repo)
            .filter(|(sha, time, _)| sha == head && time.elapsed() < Duration::from_secs(15))
            .cloned()
            .or_else(|| {
                if head.is_empty() {
                    return None;
                }
                let log = git(dir, &["log", "--oneline", "-5", "--since=7 days ago", head])?;
                Some((head.clone(), Instant::now(), log))
            });
        let value = json!({"repo":repo,"status":status.map(|s|s.lines().take(15).collect::<Vec<_>>().join("\n")),
            "recent":recent.as_ref().map(|(_,_,s)|s), "note":"status limited to 15 lines; untracked files excluded"});
        (value, recent)
    });
    history.0.clear();
    let mut git = Vec::new();
    for ((repo, _), (value, recent)) in repos.into_iter().zip(results) {
        if let Some(entry) = recent {
            history.0.insert(repo, entry);
        }
        git.push(value);
    }
    let mut items = inbox::list(&paths.root, inbox::Window::Briefing).unwrap_or_else(|e| {
        warnings.push(format!("cannot read proposals: {e}"));
        Vec::new()
    });
    let proposals_truncated =
        items.len() > inbox::BRIEFING_LIMIT || items.iter().any(|i| i.truncated);
    if proposals_truncated {
        warnings.push(
            "proposal output truncated, use zaindu proposals --date YYYY-MM-DD for a full day"
                .into(),
        );
        items.truncate(inbox::BRIEFING_LIMIT);
    }
    let proposals: Vec<_> = items
        .into_iter()
        .map(|item| json!({"id": item.id, "date": item.day, "text": item.text}))
        .collect();
    let briefings = markdown_files(&paths.root.join("briefings"));
    let latest = briefings
        .last()
        .map(|file| json!({"file": paths.rel(file), "content": excerpt(file)}));
    let log = excerpt(&paths.root.join("log.md"));
    // Read the tail independently so old log entries cannot hide the latest five.
    let log_tail = fs::File::open(paths.root.join("log.md")).and_then(|mut file| {
        use std::io::{Seek, SeekFrom};
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(MAX_BYTES)))?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    });
    let entries: Vec<_> = log_tail
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with("## ["))
        .map(str::to_string)
        .rev()
        .take(5)
        .collect();
    let views: serde_json::Map<String, Value> = ["work", "projects", "health"]
        .into_iter()
        .map(|name| {
            (
                name.to_string(),
                excerpt(&paths.views().join(format!("{name}.md"))),
            )
        })
        .collect();
    let stamps = kg::store::freshness(paths).unwrap_or_else(|e| {
        warnings.push(format!("cannot read graph freshness: {e}"));
        Default::default()
    });
    let publication = kg::version::status(paths).unwrap_or_else(|e| {
        warnings.push(format!("cannot verify publication: {e}"));
        Value::Null
    });
    if publication["pending_fusion"] == true {
        warnings.push("sources changed since publication, run sare fuse and sare serve".into());
    }
    if let Some(stale) = publication["stale_views"]
        .as_array()
        .filter(|v| !v.is_empty())
    {
        warnings.push(format!(
            "missing or outdated views {stale:?}, run sare serve"
        ));
    }
    let scopes = super::github::scopes(paths).unwrap_or_else(|e| {
        warnings.push(format!("cannot read GitHub scopes: {e}"));
        Default::default()
    });
    for scope in scopes.values() {
        if let Some(reason) = &scope.warning {
            warnings.push(format!("{reason} (stale or unavailable)"));
        }
    }
    let mut approvals =
        crate::watch::store::runs::approval::pending(&paths.root).unwrap_or_else(|e| {
            warnings.push(format!("cannot read approval requests: {e}"));
            Vec::new()
        });
    if approvals.len() > 20 {
        warnings.push("approval requests truncated, see zaindu approvals".into());
        approvals.truncate(20);
    }
    let freshness: serde_json::Map<String, Value> = super::fuse::SOURCES
        .into_iter()
        .map(|name| (name.to_string(), json!(stamps.get(name))))
        .collect();
    json!({"collected_at": crate::clock::stamp(), "root": paths.root,
        "approvals": approvals, "publication": publication, "source_freshness": freshness, "github_scopes": scopes, "views": views, "active_projects": projects,
        "git": git, "proposals": proposals, "proposals_truncated": proposals_truncated, "proposal_window": "latest 30 proposal dates, at most 100 open items",
        "last_log_entries_newest_first": entries, "log_error": log.get("error"),
        "latest_briefing": latest, "warnings": warnings,
        "next": "Read shortlisted project pages for Next up; rank priorities and write the briefing. Collection makes no remote requests."})
}
