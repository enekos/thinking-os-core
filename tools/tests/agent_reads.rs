//! Exercise the real read CLI against an isolated, already-published database.
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fixture(PathBuf, Connection);
impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sare-agent-{}-{}", std::process::id(), name));
        fs::create_dir(&root).unwrap();
        for dir in ["graph", "concepts", "projects"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        fs::write(
            root.join("graph/ontology.yaml"),
            include_str!("../../template/graph/ontology.yaml"),
        )
        .unwrap();
        let db = Connection::open(root.join("graph/graph.sqlite3")).unwrap();
        db.execute_batch(include_str!("../src/kg/schema.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO publication VALUES(1,'first')")
            .unwrap();
        Self(root, db)
    }
    fn node(&self, id: &str, kind: &str) {
        self.1
            .execute(
                "INSERT INTO nodes VALUES(?1,?2,?1,'','','','','','')",
                params![id, kind],
            )
            .unwrap();
    }
    fn edge(&self, src: &str, rel: &str, dst: &str) {
        self.1
            .execute(
                "INSERT INTO edges VALUES(?,?,?,'2026-03-01','page',1,'café')",
                params![src, rel, dst],
            )
            .unwrap();
    }
    fn page(&self, id: &str, text: &str) {
        self.node(id, "concept");
        let p = format!("concepts/{id}.md");
        fs::write(self.0.join(&p), text).unwrap();
        self.1
            .execute("UPDATE nodes SET path=? WHERE id=?", params![p, id])
            .unwrap();
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sare"));
        cmd.args(args).arg("--root").arg(&self.0);
        cmd
    }
    fn read(&self, args: &[&str]) -> Value {
        let out = self.cmd(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        if let Some(window) = args.windows(2).find(|a| a[0] == "--budget") {
            assert!(out.stdout.len() <= window[1].parse().unwrap());
        }
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn rejects(&self, args: &[&str]) {
        assert!(
            !self.cmd(args).output().unwrap().status.success(),
            "{args:?}"
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn evaluator_replays_and_scores_the_same_published_case() {
    let w = Fixture::new("evaluator");
    let commit = format!("commit:gh:a/b@{}", "a".repeat(40));
    w.node("import-timeouts", "task");
    w.node(&commit, "commit");
    w.edge(&commit, "IMPLEMENTS", "import-timeouts");
    let eval = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_sare-eval"))
            .arg("--root")
            .arg(&w.0)
            .args(["--count", "1"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let sare = env!("CARGO_BIN_EXE_sare");
    let replay = eval(&["--binary", sare, "--baseline", sare]);
    assert_eq!(replay["metrics"]["calls"], 3);
    assert_eq!(replay["metrics"]["baseline_retrieved_at_1"], 1);
    assert_eq!(replay["metrics"]["abstained"], 1);
    let prompt = eval(&["--prompts"]);
    assert_eq!(prompt["suite"], replay["suite"]);
    let path = w.0.join("answers.jsonl");
    let row = json!({
        "case": prompt["case"], "suite": prompt["suite"], "task":"import-timeouts",
        "commit":commit, "attempts":[], "evidence":[], "verified":false, "approved":false,
        "tools":["brief","verify"], "bytes":200, "elapsed_ms":30
    });
    fs::write(&path, row.to_string()).unwrap();
    let report = eval(&["--answers", path.to_str().unwrap(), "--model", "fixture"]);
    assert_eq!(report["metrics"]["correct"], 1);
    assert_eq!(report["model"], "fixture");
}

#[test]
fn intent_filters_before_ranking_and_preserves_directed_provenance() {
    let w = Fixture::new("scope");
    w.page("library", "Choosing a fast transport | [[delivery]]");
    w.page("delivery", "Marmalade protocol");
    w.node("old", "decision");
    w.node("new", "decision");
    w.edge("new", "SUPERSEDES", "old");
    w.node("transport", "path");
    w.node("work", "task");
    w.node("bad", "attempt");
    w.node("failed", "test");
    w.node("plan", "project");
    w.edge("bad", "ATTEMPTS", "work");
    w.edge("failed", "TESTS", "work");
    w.edge("work", "PART_OF", "plan");
    let guided = w.read(&[
        "context",
        "fast transport",
        "--intent",
        "guidance",
        "--semantic",
    ]);
    let items = guided["items"].as_array().unwrap();
    assert!(items.iter().all(|i| i["kind"] == "concept"));
    assert!(
        items.iter().any(|i| i["id"] == "delivery"
            && i["signals"].as_array().unwrap().contains(&json!("concept")))
    );
    assert!(guided["pending_fusion"].is_null());
    let decisions = w.read(&["context", "old", "--intent", "decision"]);
    assert_eq!(decisions["items"][0]["id"], "new");
    assert_eq!(decisions["items"][1]["via"]["src"], "new");
    assert_eq!(decisions["items"][1]["via"]["dst"], "old");
    for (mode, term, expected) in [
        ("general", "transport", "transport"),
        ("implementation", "transport", "transport"),
        ("debugging", "work", "bad"),
        ("planning", "plan", "plan"),
        ("verification", "work", "failed"),
    ] {
        let hit = w.read(&["context", term, "--intent", mode]);
        assert!(
            hit["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == expected),
            "{mode} {hit}"
        );
    }
    w.rejects(&["context", "foo", "--intent", "typo"]);
    w.rejects(&["context", "foo", "--budegt", "4000"]);
}

#[test]
fn cursor_pages_are_complete_unique_and_bound_to_query_and_revision() {
    let w = Fixture::new("pager");
    w.node("root", "project");
    for i in 0..25 {
        let id = format!("café-{i}");
        w.node(&id, "project");
        w.edge("root", "DEPENDS_ON", &id);
    }
    w.edge("café-1", "DEPENDS_ON", "root");
    let args = ["hop", "root", "-d", "2", "--budget", "850"];
    let mut page = w.read(&args);
    let first = page["next_cursor"].as_str().unwrap().to_owned();
    let mut keys = BTreeSet::new();
    loop {
        for e in page["items"].as_array().unwrap() {
            assert_eq!(e["depth"], 1);
            assert!(keys.insert((e["src"].clone().to_string(), e["dst"].clone().to_string())));
        }
        assert_eq!(page["omitted"].as_u64().unwrap() as usize, 26 - keys.len());
        let Some(token) = page["next_cursor"].as_str() else {
            break;
        };
        page = w.read(&[&args[..], &["--cursor", token]].concat());
    }
    assert_eq!(keys.len(), 26);
    assert_eq!(
        w.read(&["why", "root", "--json"])["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    w.rejects(&["why", "root", "--cursor", &first]);
    w.rejects(&["hop", "root", "--cursor", "bad"]);
    w.1.execute("UPDATE publication SET revision='next'", [])
        .unwrap();
    w.rejects(&["hop", "root", "--cursor", &first]);
}

#[test]
fn verifies_only_a_passing_test_against_that_repository_and_commit() {
    let w = Fixture::new("verify");
    let sha = "abcdef00123456789abcdef00123456789abcdef";
    let cid = format!("commit:gh:a/b@{sha}");
    let other = format!("commit:gh:c/d@{sha}");
    for id in [&cid, &other] {
        w.node(id, "commit");
    }
    w.node("work", "task");
    w.node("pass", "test");
    w.node("fail", "test");
    w.1.execute_batch(
        "UPDATE nodes SET status='passed',state='exit 0 · cargo test' WHERE id='pass';
         UPDATE nodes SET status='failed',state='exit 1 · cargo test' WHERE id='fail';",
    )
    .unwrap();
    w.edge("pass", "VERIFIES", "work");
    for test in ["pass", "fail"] {
        w.edge(test, "TESTS", &cid);
    }
    w.edge("fail", "VERIFIES", &cid);
    assert_eq!(w.read(&["verify", &cid])["verified"], false);
    w.edge("pass", "VERIFIES", &cid);
    let ok = w.read(&["verify", "abcdef0", "--repo", "gh:a/b"]);
    assert_eq!(ok["commit"], cid);
    assert_eq!(ok["verified"], true);
    assert_eq!(ok["mixed_results"], true);
    assert_eq!(ok["passing"], 1);
    assert_eq!(ok["other_executions"], 1);
    assert_eq!(w.read(&["verify", &other])["verified"], false);
    w.node(
        &format!("commit:gh:a/b@abcdef0{}", "a".repeat(33)),
        "commit",
    );
    assert_eq!(
        w.read(&["verify", "abcdef0", "--repo", "gh:a/b"])["reason"],
        "ambiguous_commit"
    );
    assert_eq!(w.read(&["verify", &cid])["verified"], true);
    assert_eq!(
        w.read(&["verify", "aaaaaaa", "--repo", "gh:a/b"])["reason"],
        "unknown_commit"
    );
    w.rejects(&["verify", sha]);
}

#[test]
fn brief_keeps_rejections_and_decision_replacements_without_crossing_a_shared_file() {
    let w = Fixture::new("brief");
    for (id, kind) in [
        ("work", "task"),
        ("bad", "attempt"),
        ("p", "project"),
        ("old", "decision"),
        ("new", "decision"),
        ("c", "commit"),
        ("file", "path"),
        ("unrelated", "commit"),
    ] {
        w.node(id, kind);
    }
    for (s, r, d) in [
        ("bad", "ATTEMPTS", "work"),
        ("work", "PART_OF", "p"),
        ("old", "DECIDES", "p"),
        ("new", "SUPERSEDES", "old"),
        ("c", "IMPLEMENTS", "work"),
        ("c", "TOUCHES", "file"),
        ("unrelated", "TOUCHES", "file"),
    ] {
        w.edge(s, r, d);
    }
    let brief = w.read(&["brief", "work", "--budget", "4000"]);
    assert_eq!(brief["coverage"]["attempts"], true);
    assert_eq!(brief["coverage"]["commit_evidence"], false);
    let items = brief["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|i| i["node"]["superseded_by"] == json!(["new"]))
    );
    assert!(items.iter().any(|i| i["rel"] == "TOUCHES"));
    assert!(!brief.to_string().contains("unrelated"));
    w.rejects(&["brief", "p"]);
    let claimed = w.read(&["verify", "old", "--relation", "DECIDES", "--target", "p"]);
    assert_eq!(claimed["recorded"], true);
    assert_eq!(claimed["superseded"], true);
    assert_eq!(
        w.read(&["verify", "p", "--relation", "DECIDES", "--target", "old"])["recorded"],
        false
    );
    w.rejects(&[
        "verify",
        "bad",
        "--relation",
        "VERIFIES",
        "--target",
        "work",
    ]);
}

#[test]
fn session_observes_edits_deletes_republication_and_invalid_requests() {
    let w = Fixture::new("session");
    w.page("guide", "onewordneedle");
    let mut child = w
        .cmd(&["session"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut call = |args: &[&str]| {
        writeln!(stdin, "{}", json!(args)).unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };
    for bad in [
        &["today", "--refresh"][..],
        &["build", "pages"],
        &["run", "list"],
        &["context", "x", "--root", "/"],
    ] {
        assert!(call(bad)["error"].is_string());
    }
    assert_eq!(
        call(&["context", "onewordneedle"])["items"][0]["id"],
        "guide"
    );
    fs::write(w.0.join("concepts/guide.md"), "twowordneedle").unwrap();
    assert_eq!(call(&["context", "onewordneedle"])["items"], json!([]));
    assert_eq!(
        call(&["context", "twowordneedle"])["items"][0]["id"],
        "guide"
    );
    fs::remove_file(w.0.join("concepts/guide.md")).unwrap();
    let empty = call(&["context", "twowordneedle"]);
    assert_eq!(empty["body_scan_limited"], true);
    assert_eq!(empty["items"], json!([]));
    w.node("another", "concept");
    w.1.execute("UPDATE publication SET revision='second'", [])
        .unwrap();
    assert_eq!(call(&["context", "another"])["items"][0]["id"], "another");
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn today_deduplicates_roots_and_invalidates_history_without_caching_status() {
    let w = Fixture::new("git");
    let repo = w.0.join("repo");
    fs::create_dir_all(repo.join("nested")).unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args([
                    "-c",
                    "user.name=Tester",
                    "-c",
                    "user.email=test@example.org",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null"
                ])
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    };
    git(&["init", "-q"]);
    for (name, path) in [
        ("a", "absent"),
        ("b", "repo"),
        ("c", "repo/nested"),
        ("d", "missing"),
        ("e", "repo"),
    ] {
        fs::write(
            w.0.join(format!("projects/{name}.md")),
            format!("---\nstatus: active\npath: {path}\n---\n"),
        )
        .unwrap();
    }
    let full = w.read(&["today"]);
    assert_eq!(full["git"].as_array().unwrap().len(), 1);
    assert!(full["git"][0]["recent"].is_null());
    assert!(
        full["warnings"][0]
            .as_str()
            .unwrap()
            .contains("projects/a.md")
    );
    assert!(
        full["warnings"][1]
            .as_str()
            .unwrap()
            .contains("projects/d.md")
    );

    let mut child = w
        .cmd(&["session"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut probe = || {
        writeln!(stdin, "[\"today\"]").unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let packet: Value = serde_json::from_str(&line).unwrap();
        packet["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["section"] == "git")
            .unwrap()["value"]
            .clone()
    };
    fs::write(repo.join("file"), "one").unwrap();
    git(&["add", "file"]);
    git(&["commit", "-qm", "first"]);
    assert!(probe()["recent"].as_str().unwrap().contains("first"));
    fs::write(repo.join("file"), "a second value").unwrap();
    assert!(probe()["status"].as_str().unwrap().contains("file"));
    git(&["commit", "-qam", "second"]);
    assert!(probe()["recent"].as_str().unwrap().contains("second"));
    drop(stdin);
    assert!(child.wait().unwrap().success());
}
