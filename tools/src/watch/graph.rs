use crate::kg::{Paths, store};
use crate::watch::model::{Lifecycle, Pr, Review};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default)]
pub struct Index {
    pub project_of_repo: BTreeMap<String, Vec<String>>,
    pub project_title: BTreeMap<String, String>,
}

pub fn index(root: &Path) -> store::Result<Index> {
    let mut idx = Index::default();
    if !root.join(store::DATABASE).try_exists()? {
        return Ok(idx);
    }
    let mut db = store::reader(root)?;
    let tx = db.transaction()?;
    idx.project_title = tx
        .prepare("SELECT id,title FROM nodes WHERE type='project'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut stmt = tx.prepare(
        "SELECT DISTINCT dst,src FROM edges WHERE rel IN ('LIVES_IN','TRACKS') ORDER BY dst,src",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        idx.project_of_repo
            .entry(row.get(0)?)
            .or_default()
            .push(row.get(1)?);
    }
    Ok(idx)
}

impl Index {
    pub fn projects_for(&self, repo_id: &str) -> &[String] {
        self.project_of_repo
            .get(repo_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

fn node(id: &str, kind: &str) -> Map<String, Value> {
    let mut m = Map::new();
    for key in [
        "id", "type", "title", "summary", "status", "state", "updated", "path", "url",
    ] {
        m.insert(key.to_string(), json!(""));
    }
    m.insert("id".into(), json!(id));
    m.insert("type".into(), json!(kind));
    m
}

fn edge(
    src: &str,
    rel: &str,
    dst: &str,
    since: &str,
    prov: &str,
    conf: f64,
    evidence: &str,
) -> Value {
    json!({
        "src": src, "rel": rel, "dst": dst, "since": since,
        "prov": prov, "conf": conf, "evidence": evidence
    })
}

fn raw_payload(prs: &[Pr], login: &str, stamp: &str) -> Value {
    let mut nodes: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let mut edges: Vec<Value> = Vec::new();

    for pr in prs {
        let mut n = node(&pr.id, "pr");
        n.insert("title".into(), json!(pr.title));
        n.insert("status".into(), json!(pr.lifecycle.label()));
        n.insert("state".into(), json!(pr.state_label()));
        n.insert("updated".into(), json!(pr.updated));
        n.insert("url".into(), json!(pr.url));
        n.insert("summary".into(), json!(pr.failing.join(", ")));
        nodes.insert(pr.id.clone(), n);

        let mut repo = node(&pr.repo, "repo");
        repo.insert("title".into(), json!(pr.nwo()));
        nodes.entry(pr.repo.clone()).or_insert(repo);

        edges.push(edge(
            &pr.id,
            "OPENED_IN",
            &pr.repo,
            &pr.updated,
            "github",
            1.0,
            "zaindu",
        ));

        if !pr.author.is_empty() {
            let who = pr.author.to_ascii_lowercase();
            let mut person = node(&who, "person");
            person.insert("title".into(), json!(pr.author));
            nodes.entry(who.clone()).or_insert(person);
            edges.push(edge(
                &pr.id,
                "AUTHORED_BY",
                &who,
                &pr.updated,
                "github",
                1.0,
                "zaindu",
            ));
        }

        let mut reviewers: Vec<String> = pr
            .review_by
            .iter()
            .map(|r| r.to_ascii_lowercase())
            .collect();
        if pr.review_requested_of_me {
            reviewers.push(login.to_ascii_lowercase());
        }
        reviewers.sort();
        reviewers.dedup();
        for who in reviewers {
            if who.is_empty() {
                continue;
            }
            let mut person = node(&who, "person");
            person.insert("title".into(), json!(who));
            nodes.entry(who.clone()).or_insert(person);
            edges.push(edge(
                &who,
                "REVIEWS",
                &pr.id,
                &pr.updated,
                "github",
                1.0,
                "zaindu",
            ));
        }
    }

    json!({
        "extracted_at": stamp,
        "nodes": nodes.into_values().map(Value::Object).collect::<Vec<_>>(),
        "edges": edges,
    })
}

pub fn write_raw(root: &Path, prs: &[Pr], login: &str, stamp: &str) -> store::Result<usize> {
    let raw: crate::kg::Raw = serde_json::from_value(raw_payload(prs, login, stamp))?;
    store::replace_source(
        &Paths {
            root: root.to_owned(),
        },
        "watch",
        stamp,
        &raw.nodes,
        &raw.edges,
        &[],
    )?;
    Ok(raw.nodes.len())
}

pub fn headline(pr: &Pr) -> String {
    match (pr.lifecycle, pr.review) {
        (Lifecycle::Merged, _) => "merged".into(),
        (Lifecycle::Closed, _) => "closed".into(),
        (_, Review::ChangesRequested) => "changes requested".into(),
        (_, Review::Approved) => "approved".into(),
        _ => pr.state_label(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::fixtures::pr;
    use crate::watch::model::{Checks, Review};
    use std::fs;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zaindu-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("graph")).unwrap();
        dir
    }

    #[test]
    fn the_index_reads_a_repo_back_to_its_project_page() {
        let root = scratch("index");
        let paths = Paths { root: root.clone() };
        let db = store::writer(&paths).unwrap();
        for id in [
            "meta-data-service",
            "meta-join",
            "bai",
            "importer",
            "gh:join-com/data",
            "lin:project:76ed37275476",
        ] {
            db.execute(
                "INSERT INTO nodes VALUES (?,'project',?,'','','','','','')",
                (id, id),
            )
            .unwrap();
        }
        for (src, rel, dst) in [
            ("meta-data-service", "LIVES_IN", "gh:join-com/data"),
            ("meta-join", "LIVES_IN", "gh:join-com/data"),
            ("bai", "MENTIONS", "gh:join-com/data"),
            ("importer", "TRACKS", "lin:project:76ed37275476"),
        ] {
            db.execute(
                "INSERT INTO edges VALUES (?,?,?,'','page',1,'')",
                (src, rel, dst),
            )
            .unwrap();
        }
        let idx = index(&root).unwrap();
        assert_eq!(
            idx.projects_for("gh:join-com/data"),
            ["meta-data-service", "meta-join"]
        );
        assert!(idx.projects_for("gh:join-com/frontend").is_empty());
        assert_eq!(idx.projects_for("lin:project:76ed37275476"), ["importer"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_absent_graph_yields_an_empty_index_not_a_crash() {
        let idx = index(Path::new("/nonexistent")).unwrap();
        assert!(idx.projects_for("gh:join-com/data").is_empty());
    }

    #[test]
    fn a_merged_pr_reaches_the_graph_with_its_title_and_edges() {
        let mut merged = pr("join-com/data", 7276, "fix: THU-3461 anchor");
        merged.lifecycle = Lifecycle::Merged;
        merged.review = Review::Approved;
        merged.review_by = vec!["Mohammed-Ali-1".into()];

        let payload = raw_payload(&[merged], "enekos", "2026-09-16T10:00:00Z");
        let nodes = payload["nodes"].as_array().unwrap();
        let edges = payload["edges"].as_array().unwrap();

        let pr_node = nodes
            .iter()
            .find(|n| n["id"] == "gh:join-com/data#7276")
            .unwrap();
        assert_eq!(pr_node["type"], "pr");
        assert_eq!(pr_node["status"], "merged");
        assert_eq!(pr_node["state"], "approved");
        assert_eq!(pr_node["title"], "fix: THU-3461 anchor");
        assert!(
            nodes
                .iter()
                .any(|n| n["id"] == "gh:join-com/data" && n["type"] == "repo")
        );
        assert!(
            nodes
                .iter()
                .any(|n| n["id"] == "enekos" && n["type"] == "person")
        );
        assert!(nodes.iter().any(|n| n["id"] == "mohammed-ali-1"));

        let has = |src: &str, rel: &str, dst: &str| {
            edges
                .iter()
                .any(|e| e["src"] == src && e["rel"] == rel && e["dst"] == dst)
        };
        assert!(has(
            "gh:join-com/data#7276",
            "OPENED_IN",
            "gh:join-com/data"
        ));
        assert!(has("gh:join-com/data#7276", "AUTHORED_BY", "enekos"));
        assert!(has("mohammed-ali-1", "REVIEWS", "gh:join-com/data#7276"));
    }

    #[test]
    fn every_node_carries_the_full_column_set_fusion_expects() {
        let payload = raw_payload(
            &[pr("join-com/data", 1, "x")],
            "enekos",
            "2026-09-16T10:00:00Z",
        );
        for node in payload["nodes"].as_array().unwrap() {
            for col in [
                "id", "type", "title", "summary", "status", "state", "updated", "path", "url",
            ] {
                assert!(node.get(col).is_some(), "node {node} has no {col}");
            }
        }
    }

    #[test]
    fn a_red_pr_carries_its_failing_checks_as_the_summary() {
        let mut red = pr("join-com/data", 7280, "feat: prompts");
        red.checks = Checks::Red;
        red.failing = vec!["ci/circleci: test".into()];
        let payload = raw_payload(&[red], "enekos", "2026-09-16T10:00:00Z");
        let node = payload["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "gh:join-com/data#7280")
            .unwrap();
        assert_eq!(node["summary"], "ci/circleci: test");
        assert_eq!(node["state"], "red");
    }

    #[test]
    fn writing_raw_lands_where_fusion_looks_for_it() {
        let root = scratch("raw");
        let count = write_raw(
            &root,
            &[pr("join-com/data", 7276, "fix: anchor")],
            "enekos",
            "2026-09-16T10:00:00Z",
        )
        .unwrap();
        assert!(count >= 3);
        let back = crate::kg::load_raw(&Paths { root: root.clone() }, "watch").unwrap();
        assert_eq!(back.extracted_at, "2026-09-16T10:00:00Z");
        assert_eq!(back.nodes.len(), count);
        assert!(!root.join("graph/raw").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
