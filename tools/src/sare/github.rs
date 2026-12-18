//! A failed repository retains only its own previous contribution.
use super::extract::{PR_FIELDS, Pull, first10, head, re_of};
use crate::kg::{self, Edge, Node, Ontology, Paths, Raw, store};
use rusqlite::TransactionBehavior;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

fn repos_of_interest(known: &[String], problems: &mut Vec<String>) -> Vec<String> {
    let mut repos: HashSet<String> = known
        .iter()
        .filter(|r| r.starts_with("gh:"))
        .cloned()
        .collect();
    let rows = kg::run(
        &[
            "gh",
            "search",
            "prs",
            "--author=@me",
            "--state=open",
            "--limit=100",
            "--json",
            "repository",
        ],
        None,
        90,
    )
    .and_then(|out| serde_json::from_str::<Value>(&out).ok());
    if let Some(Value::Array(rows)) = rows {
        if rows.len() >= 100
            || rows.iter().any(|row| {
                row.pointer("/repository/nameWithOwner")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
            })
        {
            problems.push("github: incomplete repository discovery".into());
        }
        for row in rows {
            let name = row
                .pointer("/repository/nameWithOwner")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !name.is_empty() {
                repos.insert(format!("gh:{name}"));
            }
        }
    } else {
        problems.push("github: cannot list repositories".into());
    }
    let mut out: Vec<String> = repos.into_iter().collect();
    out.sort();
    out
}

fn fetch(rid: &str, ont: &Ontology) -> Result<Raw, String> {
    let nwo = rid.trim_start_matches("gh:").to_owned();
    let out = kg::run(
        &[
            "gh", "pr", "list", "--repo", &nwo, "--state", "open", "--limit", "501", "--json",
            PR_FIELDS,
        ],
        None,
        120,
    )
    .ok_or_else(|| format!("github: cannot list PRs for {nwo}"))?;
    let prs: Vec<Value> =
        serde_json::from_str(&out).map_err(|_| format!("github: unparseable PR list for {nwo}"))?;
    if prs.len() > 500
        || prs.iter().any(|pr| {
            pr["number"].as_u64().is_none_or(|id| id == 0)
                || pr["updatedAt"].as_str().is_none_or(str::is_empty)
        })
    {
        return Err(format!("github: incomplete PR list for {nwo}"));
    }
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut seen = HashSet::new();
    let non_alnum = re_of(r"[^a-z0-9]+");
    let mut heads: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for p in &prs {
        heads.insert(
            head(p, "headRefName"),
            p.get("number").and_then(Value::as_i64).unwrap_or(0),
        );
    }
    if seen.insert(rid.to_owned()) {
        let mut n = Node::new(rid, "repo");
        n.title = nwo.clone();
        nodes.push(n);
    }

    for p in &prs {
        let number = p.get("number").and_then(Value::as_i64).unwrap_or(0);
        let pid = format!("{rid}#{number}");
        let failing: Vec<String> = p
            .get("statusCheckRollup")
            .and_then(Value::as_array)
            .map(|checks| {
                checks
                    .iter()
                    .filter(|c| {
                        let verdict = c
                            .get("conclusion")
                            .and_then(Value::as_str)
                            .or_else(|| c.get("state").and_then(Value::as_str))
                            .unwrap_or("");
                        matches!(
                            verdict,
                            "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "FAILING"
                        )
                    })
                    .map(|c| {
                        c.get("name")
                            .and_then(Value::as_str)
                            .or_else(|| c.get("context").and_then(Value::as_str))
                            .unwrap_or("")
                            .to_string()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut status = if p.get("isDraft").and_then(Value::as_bool).unwrap_or(false) {
            "draft".to_string()
        } else {
            "open".to_string()
        };
        if !failing.is_empty() {
            status.push_str("+red");
        }
        let since = first10(&head(p, "updatedAt"));
        if seen.insert(pid.clone()) {
            let mut n = Node::new(&pid, "pr");
            n.title = kg::clean(&head(p, "title"));
            n.status = status;
            n.updated = head(p, "updatedAt");
            n.url = head(p, "url");
            n.summary = kg::clean(
                &failing
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            nodes.push(n);
        }
        edges.push(Edge::new(
            &pid,
            "OPENED_IN",
            rid,
            &since,
            "github",
            1.0,
            &pid,
        ));

        // `gh pr list` names a GitHub App `app/<name>`; search and the
        // watcher say `<name>` — one person node, not two.
        let author = p
            .pointer("/author/login")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        let author = author.strip_prefix("app/").unwrap_or(&author).to_string();
        if !author.is_empty() {
            let aid = ont.canon(&non_alnum.replace_all(&author, "-"));
            if seen.insert(aid.clone()) {
                let mut n = Node::new(&aid, "person");
                n.title = author.clone();
                nodes.push(n);
            }
            edges.push(Edge::new(
                &pid,
                "AUTHORED_BY",
                &aid,
                &since,
                "github",
                1.0,
                &pid,
            ));
        }

        if let Some(reqs) = p.get("reviewRequests").and_then(Value::as_array) {
            for rr in reqs {
                let login = rr
                    .get("login")
                    .and_then(Value::as_str)
                    .or_else(|| rr.get("name").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_lowercase();
                if login.is_empty() {
                    continue;
                }
                let rpid = ont.canon(&non_alnum.replace_all(&login, "-"));
                if seen.insert(rpid.clone()) {
                    let mut n = Node::new(&rpid, "person");
                    n.title = login.clone();
                    nodes.push(n);
                }
                edges.push(Edge::new(
                    &rpid, "REVIEWS", &pid, &since, "github", 1.0, &pid,
                ));
            }
        }

        let base = head(p, "baseRefName");
        if let Some(other) = heads.get(&base).filter(|n| **n != number) {
            edges.push(Edge::new(
                &pid,
                "DEPENDS_ON",
                &format!("{rid}#{other}"),
                &since,
                "github",
                1.0,
                &format!("base={base}"),
            ));
        }
    }

    Ok(Raw {
        nodes,
        edges,
        extracted_at: crate::clock::stamp(),
    })
}

// Recover scopes from the flat projection, including pre-upgrade databases.
// A person may be shared by multiple repositories.
fn cached(raw: &Raw, repo: &str) -> Raw {
    let prefix = format!("{repo}#");
    let mut ids = HashSet::from([repo]);
    let edges = raw
        .edges
        .iter()
        .filter(|e| e.src.starts_with(&prefix) || e.dst.starts_with(&prefix))
        .inspect(|e| {
            ids.insert(&e.src);
            ids.insert(&e.dst);
        })
        .cloned()
        .collect();
    let nodes = raw
        .nodes
        .iter()
        .filter(|n| n.id.starts_with(&prefix) || ids.contains(n.id.as_str()))
        .cloned()
        .collect();
    Raw {
        nodes,
        edges,
        extracted_at: raw.extracted_at.clone(),
    }
}

#[derive(serde::Serialize)]
pub(super) struct Scope {
    pub last_success: Option<String>,
    pub warning: Option<String>,
}

pub(super) fn read_scopes(db: &rusqlite::Connection) -> store::Result<BTreeMap<String, Scope>> {
    if !db.table_exists(None, "github_scopes")? {
        return Ok(BTreeMap::new());
    }
    Ok(db
        .prepare("SELECT repo,last_success,warning FROM github_scopes ORDER BY repo")?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                Scope {
                    last_success: r.get(1)?,
                    warning: r.get(2)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub(super) fn scopes(paths: &Paths) -> store::Result<BTreeMap<String, Scope>> {
    if !paths.root.join(store::DATABASE).try_exists()? {
        return Ok(BTreeMap::new());
    }
    read_scopes(&store::reader(&paths.root)?)
}

pub fn github(paths: &Paths, ont: &Ontology, known: &[String]) -> store::Result<Pull> {
    collect(paths, ont, known, false)
}

pub fn retry_github(paths: &Paths, ont: &Ontology, known: &[String]) -> store::Result<Pull> {
    collect(paths, ont, known, true)
}

const DISCOVERY: &str = "@discovery";

fn collect(paths: &Paths, ont: &Ontology, known: &[String], retry: bool) -> store::Result<Pull> {
    let mut problems = Vec::new();
    let repos = repos_of_interest(known, &mut problems);
    let before = scopes(paths)?;
    let mut results = BTreeMap::new();
    for repo in repos {
        let skip = retry
            && before
                .get(&repo)
                .is_some_and(|s| s.warning.is_none() && s.last_success.is_some());
        let result = (!skip).then(|| fetch(&repo, ont));
        results.insert(repo, result);
    }
    // No remote calls inside the transaction. Re-read cached rows under the writer lock.
    let mut db = store::writer(paths)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS github_scopes(
        repo TEXT PRIMARY KEY, last_success TEXT, warning TEXT
    ) STRICT;",
    )?;
    let old = store::source(&tx, "github")?;
    let previous = read_scopes(&tx)?;
    tx.execute("DELETE FROM github_scopes", [])?;
    if let Some(reason) = problems.first() {
        tx.execute(
            "INSERT INTO github_scopes VALUES (?,NULL,?)",
            (DISCOVERY, reason),
        )?;
        for n in old.nodes.iter().filter(|n| n.kind == "repo") {
            results.entry(n.id.clone()).or_insert_with(|| {
                Some(Err(format!(
                    "github: retained {} after incomplete discovery",
                    n.id
                )))
            });
        }
    }
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut seen = HashSet::new();
    for (repo, result) in results {
        let (raw, warning) = match result {
            Some(Ok(raw)) => (raw, None),
            other => {
                let mut raw = cached(&old, &repo);
                let mut warning = other.and_then(Result::err);
                if let Some(scope) = previous.get(&repo) {
                    raw.extracted_at = scope.last_success.clone().unwrap_or_default();
                    warning = warning.or_else(|| scope.warning.clone());
                } else if raw.nodes.is_empty() {
                    raw.extracted_at.clear();
                }
                (raw, warning)
            }
        };
        if let Some(reason) = &warning {
            problems.push(format!("{reason} (stale or unavailable)"));
        }
        tx.execute(
            "INSERT INTO github_scopes VALUES (?,?,?)",
            (
                &repo,
                (!raw.extracted_at.is_empty()).then_some(&raw.extracted_at),
                &warning,
            ),
        )?;
        nodes.extend(raw.nodes.into_iter().filter(|n| seen.insert(n.id.clone())));
        edges.extend(raw.edges);
    }
    // The global timestamp only vouches for a complete sweep.
    let stamp = if problems.is_empty() && !retry {
        crate::clock::stamp()
    } else {
        old.extracted_at
    };
    store::write_source(&tx, "github", &stamp, &nodes, &edges, &[])?;
    tx.commit()?;
    Ok(Pull {
        nodes,
        edges,
        problems,
    })
}
