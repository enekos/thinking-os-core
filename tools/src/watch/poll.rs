//! Keep fetch, transition detection and post-commit delivery separate.
use super::events::{Event, Window};
use super::model::{Snapshot, WINDOW};
use super::{events, gh, graph, linear, store};
use crate::clock;
use serde_json::Value;
use std::fs;
use std::path::Path;

pub struct Report {
    pub curr: Snapshot,
    pub found: Vec<Event>,
    pub wrote: Vec<String>,
    pub warnings: Vec<String>,
    pub seeding: bool,
    pub widened: bool,
    pub seeding_issues: bool,
    pub seeding_github: bool,
}

pub fn run(
    root: &Path,
    fixture: Option<&str>,
    since_days: i64,
    seed: bool,
    dry_run: bool,
) -> Result<Report, String> {
    let mut wrote = Vec::new();
    let mut writer = if dry_run {
        None
    } else {
        Some(store::PollWriter::acquire(root).map_err(|e| format!("{}: {e}", store::DATABASE))?)
    };
    let prev = match writer.as_mut() {
        Some(db) => {
            let prev = db.baseline().map_err(|e| format!("checkpoint: {e}"))?;
            // A broken output must not prevent recording new transitions.
            if let Err(e) = db.publish(root, &prev, &mut wrote) {
                eprintln!("zaindu: {e}");
            }
            prev
        }
        None => store::snapshot(root)
            .map_err(|e| format!("checkpoint: {e}"))?
            .unwrap_or_default(),
    };
    let login = match fixture {
        Some(_) if !prev.login.is_empty() => prev.login.clone(),
        Some(_) => std::env::var("ZAINDU_LOGIN")
            .map_err(|_| "a fixture run needs $ZAINDU_LOGIN".to_string())?,
        None => gh::login()?,
    };

    let (payload, mut warnings): (Value, Vec<String>) = match fixture {
        Some(f) => (
            serde_json::from_str(&fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?)
                .map_err(|e| format!("{f}: {e}"))?,
            Vec::new(),
        ),
        None => gh::fetch(&login, since_days)
            .unwrap_or_else(|e| (Value::Null, vec![format!("PR fetch failed: {e}")])),
    };
    let (prs, missing) = gh::parse_partial(&payload, &login)?;
    warnings.extend(
        missing
            .iter()
            .map(|b| format!("{b}: absent from the response")),
    );

    // Linear is a second, independent source: its failure never marks the
    // GitHub half incomplete, and a list it could not read in full is not
    // diffed at all — the last full one stays in the checkpoint instead.
    let config = crate::kg::linear_config(root);
    let mut linear_warnings: Vec<String> = Vec::new();
    let fixture_issues = payload
        .pointer("/data/linear/nodes")
        .and_then(Value::as_array)
        .cloned();
    let pulled = match (fixture, fixture_issues) {
        (Some(_), Some(nodes)) => Some(linear::Pull {
            nodes,
            complete: true,
        }),
        (Some(_), None) => None,
        (None, _) if config.is_some() => match linear::fetch(&clock::days_ago(since_days)) {
            Ok(pull) => Some(pull),
            Err(e) => {
                linear_warnings.push(format!("linear: {e}"));
                None
            }
        },
        (None, _) => None,
    };
    let linear_on = config.is_some() || fixture.is_some();
    let teams = config.map(|c| c.teams).unwrap_or_default();

    let mut curr = Snapshot {
        taken_at: clock::stamp(),
        login: login.clone(),
        window: WINDOW,
        ..Snapshot::default()
    };
    let fresh_prs = missing.is_empty();
    if fresh_prs {
        curr.prs = prs.into_iter().map(|p| (p.id.clone(), p)).collect();
        curr.prs_at = curr.taken_at.clone();
    } else {
        curr.window = prev.window;
        curr.prs = prev.prs.clone();
        curr.prs_at = prev.prs_at.clone();
    }
    let fresh_issues = match pulled {
        Some(pull) if pull.complete => {
            curr.issues = linear::parse(&pull.nodes)
                .into_iter()
                .map(|i| (i.id.clone(), i))
                .collect();
            curr.issues_at = curr.taken_at.clone();
            true
        }
        other => {
            if other.is_some() {
                linear_warnings.push(
                    "linear: more issues than one poll reads — keeping the last full list".into(),
                );
            }
            if linear_on {
                curr.issues = prev.issues.clone();
                curr.issues_at = prev.issues_at.clone();
            }
            false
        }
    };

    // A third independent source. Never turn a failed read into issue closures
    // or discard its last complete state. Fixture runs never access the network.
    let github_on = (crate::kg::Paths {
        root: root.to_path_buf(),
    })
    .github_issues();
    let github_pull = match fixture {
        Some(_) => payload
            .pointer("/data/githubIssues/nodes")
            .and_then(Value::as_array)
            .cloned()
            .map(Ok),
        None if github_on => Some(crate::watch::github_issues::fetch(
            &login,
            &clock::days_ago(since_days),
        )),
        None => None,
    };
    let mut fresh_github = false;
    match github_pull {
        Some(Ok(nodes)) => match crate::watch::github_issues::validate(&nodes) {
            Ok(()) => {
                curr.github_issues = crate::watch::github_issues::parse(&nodes, &login);
                curr.github_issues_at = curr.taken_at.clone();
                fresh_github = true;
            }
            Err(error) => warnings.push(format!("github-issues: {error}")),
        },
        Some(Err(error)) => warnings.push(format!("github-issues: {error}")),
        None => {}
    }
    if !fresh_github && github_on {
        curr.github_issues = prev.github_issues.clone();
        curr.github_issues_at = prev.github_issues_at.clone();
    }
    let seeding_github = fresh_github && (prev.github_issues_at.is_empty() || seed);

    if !fresh_prs && !fresh_github && !fresh_issues {
        warnings.extend(linear_warnings);
        return Err(format!(
            "no complete source, keeping last checkpoint: {}",
            warnings.join(", ")
        ));
    }
    let widened = !prev.prs_at.is_empty() && prev.window < WINDOW;
    let seeding = fresh_prs && (prev.prs_at.is_empty() || widened || seed);
    let seeding_issues = fresh_issues && (prev.issues_at.is_empty() || seed);
    let window = Window {
        ts: curr.taken_at.clone(),
        merged_from: clock::days_ago(since_days),
        complete: missing.is_empty(),
    };
    let mut found = if !fresh_prs || seeding {
        Vec::new()
    } else {
        events::diff(&prev, &curr, &window)
    };
    linear::annotate_merges(&mut found, &curr, &teams);
    if fresh_issues && !seeding_issues {
        found.extend(linear::diff(&prev, &curr, &curr.taken_at));
    }
    if fresh_github && !seeding_github {
        found.extend(crate::watch::github_issues::diff(&prev, &curr));
    }
    super::github_issues::annotate_merges(&mut found, &curr);
    warnings.extend(linear_warnings);
    if let Some(mut db) = writer {
        let index = if found.iter().any(|e| e.kind.actionable()) {
            graph::index(root).map_err(|e| format!("read project index: {e}"))?
        } else {
            graph::Index::default()
        };
        db.commit(&curr, &found, &index, fresh_prs, fresh_github)
            .map_err(|e| format!("commit poll: {e}"))?;
        wrote.push(format!("{} (+{})", store::DATABASE, found.len()));
        db.publish(root, &curr, &mut wrote)
            .map_err(|e| e.to_string())?;
    }
    Ok(Report {
        curr,
        found,
        wrote,
        warnings,
        seeding,
        widened,
        seeding_issues,
        seeding_github,
    })
}
