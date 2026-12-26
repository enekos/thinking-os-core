use os::kg::{self, Edge, Node, Ontology, Paths};
use os::sare::fuse;
use rusqlite::Connection;
use std::fs;
use std::process::Command;

struct Wiki(Paths);
impl Wiki {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("graph-sqlite-{name}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for dir in ["projects", "concepts", "tasks", "tests", "graph"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../template/graph/ontology.yaml"
            ),
            root.join("graph/ontology.yaml"),
        )
        .unwrap();
        Self(Paths { root })
    }
    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_sare"))
            .args(args)
            .arg("--root")
            .arg(&self.0.root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}
impl Drop for Wiki {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0.root).unwrap();
    }
}

#[test]
fn migrate_edit_retype_and_rebuild_from_only_the_tracked_inputs() {
    let wiki = Wiki::new("migration");
    let paths = &wiki.0;
    let page = paths.root.join("projects/app.md");
    let note = paths.root.join("concepts/style.md");
    fs::write(&page,"---\ntitle: App\nedges: [DEPENDS_ON lib]\n# keep this\nstatus: active\n---\n\nBody [[lib]]\n").unwrap();
    fs::write(&note, "---\ntitle: Note\nlinks:\n  - '[[app]]'\n---\n").unwrap();
    fs::write(
        paths.root.join("projects/lib.md"),
        "---\ntitle: Library\n---\n",
    )
    .unwrap();
    fs::write(
        paths.graph().join("services.tsv"),
        "id\ttype\ttitle\tsummary\nsvc:host\tservice\tHost\tA service\n",
    )
    .unwrap();
    fs::create_dir(paths.graph().join("raw")).unwrap();
    fs::write(
        paths.graph().join("raw/github.json"),
        r#"{"extracted_at":"2026-01-01","nodes":[{"id":"gh:a/b","type":"repo"}],"edges":[]}"#,
    )
    .unwrap();
    assert!(os::sare::extract::pages(paths, &Ontology::load(&paths.ontology()).unwrap()).is_err());
    wiki.run(&["migrate"]);
    wiki.run(&["migrate"]);
    assert_eq!(
        fs::read_to_string(&page).unwrap(),
        "---\ntitle: App\n# keep this\nstatus: active\n---\n\nBody [[lib]]\n"
    );
    assert_eq!(wiki.run(&["edge", "list", "app"]), "app DEPENDS_ON lib\n");
    fs::remove_file(paths.graph().join("services.tsv")).unwrap();
    fs::remove_dir_all(paths.graph().join("raw")).unwrap();
    wiki.run(&["build", "pages"]);
    assert_eq!(
        kg::load_raw(paths, "github").unwrap().extracted_at,
        "2026-01-01"
    );
    assert!(wiki.run(&["why", "lib"]).contains("DEPENDS_ON"));
    let before = fs::read(&note).unwrap();
    wiki.run(&["retype", "--apply"]);
    assert_eq!(before, fs::read(&note).unwrap());
    assert_eq!(
        wiki.run(&["edge", "list", "style"]),
        "style APPLIES_TO app\n"
    );
    wiki.run(&["edge", "remove", "app", "DEPENDS_ON", "lib"]);
    wiki.run(&["edge", "add", "app", "TRACKS", "gh:a/b/issues/42"]);
    fs::remove_file(paths.root.join(kg::store::DATABASE)).unwrap();
    wiki.run(&["build", "pages"]);
    let graph = kg::store::snapshot(paths).unwrap();
    assert!(graph.nodes.iter().any(|r| r["id"] == "svc:host"));
    assert!(graph.edges.iter().any(|r| r["dst"] == "gh:a/b/issues/42"));
    assert_eq!(graph.edges.len(), 2);
    fs::remove_file(paths.root.join(kg::claims::DATABASE)).unwrap();
    let ont = Ontology::load(&paths.ontology()).unwrap();
    assert!(os::sare::extract::pages(paths, &ont).is_err());
    assert!(kg::claims::migrate(paths).is_err());
    assert_eq!(kg::store::snapshot(paths).unwrap().edges, graph.edges);
    assert!(wiki.run(&["hop", "app"]).contains("APPLIES_TO"));
    for retired in [
        "raw",
        "nodes.tsv",
        "edges.tsv",
        "wiki-edges.tsv",
        "wiki-nodes.tsv",
        "services.tsv",
    ] {
        assert!(!paths.graph().join(retired).exists(), "{retired}");
    }
}

#[test]
fn failed_source_and_publication_writes_preserve_the_snapshot_and_viewer_revision() {
    let wiki = Wiki::new("rollback");
    let paths = &wiki.0;
    let ont = Ontology::load(&paths.ontology()).unwrap();
    let nodes = vec![Node::new("a", "project"), Node::new("b", "project")];
    let edge = Edge::new("a", "DEPENDS_ON", "b", "", "page", 1.0, "evidence");
    kg::dump_raw(paths, "pages", &nodes, &[]).unwrap();
    fuse::fuse(paths, &ont).unwrap();
    let viewer = os::ikusi::api::Live::new(paths.clone(), ont.clone()).unwrap();
    let first = kg::store::snapshot(paths).unwrap();
    let db = Connection::open(paths.root.join(kg::store::DATABASE)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER stop BEFORE INSERT ON raw_edges BEGIN SELECT RAISE(ABORT,'stop'); END;",
    )
    .unwrap();
    assert!(kg::dump_raw(paths, "pages", &nodes, std::slice::from_ref(&edge)).is_err());
    assert_eq!(kg::load_raw(paths, "pages").unwrap().nodes, nodes);
    db.execute_batch("DROP TRIGGER stop; CREATE TRIGGER stop BEFORE INSERT ON edges BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
    kg::dump_raw(paths, "pages", &nodes, &[edge]).unwrap();
    assert!(fuse::fuse(paths, &ont).is_err());
    let after = kg::store::snapshot(paths).unwrap();
    assert_eq!(after.revision, first.revision);
    assert_eq!(after.nodes, first.nodes);
    assert_eq!(after.edges, first.edges);
    assert!(viewer.current().store.edges.is_empty());
    db.execute_batch("DROP TRIGGER stop").unwrap();
    fuse::fuse(paths, &ont).unwrap();
    assert_eq!(viewer.current().store.edges.len(), 1);
    assert_ne!(kg::store::snapshot(paths).unwrap().revision, first.revision);
    db.pragma_update(None, "user_version", 999).unwrap();
    assert!(kg::store::snapshot(paths).is_err());
    assert!(fuse::fuse(paths, &ont).is_err());
    assert_eq!(viewer.current().store.edges.len(), 1);
}

#[test]
fn matching_stems_in_different_directories_do_not_merge_claims() {
    let wiki = Wiki::new("paths");
    let path = wiki.0.root.join("tasks/a.md");
    fs::write(
        &path,
        "---\ntitle: A\nproject: app\ncommits: [abcdef1]\n---\n",
    )
    .unwrap();
    let test = wiki.0.root.join("tests/a.md");
    fs::write(&test, "---\ntitle: A\ncommit: abcdef1\ntask: a\n---\n").unwrap();
    wiki.run(&["migrate"]);
    assert_eq!(wiki.run(&["edge", "list", "tasks/a.md"]).lines().count(), 2);
    assert_eq!(wiki.run(&["edge", "list", "tests/a.md"]).lines().count(), 2);
    let claims = kg::claims::Claims::load(&wiki.0).unwrap();
    assert!(claims.page(&wiki.0, &path).unwrap().text("task").is_empty());
    assert!(
        claims
            .page(&wiki.0, &test)
            .unwrap()
            .text("project")
            .is_empty()
    );
}

#[test]
fn pr_snapshots_replace_lifecycle_and_clear_old_checks_together() {
    let wiki = Wiki::new("pr-state");
    let paths = &wiki.0;
    let ont = Ontology::load(&paths.ontology()).unwrap();
    let mut pr = Node::new("gh:demo/app#42", "pr");
    pr.status = "open+red".into();
    pr.summary = "ci".into();
    pr.updated = "2026-01-01T10:00:00Z".into();
    kg::dump_raw(paths, "github", &[pr.clone()], &[]).unwrap();
    let mut watch = Node::new(&pr.id, "pr");
    watch.status = "open".into();
    watch.updated = "2026-01-01T09:00:00Z".into();
    kg::dump_raw(paths, "watch", &[watch.clone()], &[]).unwrap();
    assert_eq!(
        fuse::fuse(paths, &ont).unwrap().nodes.get(&pr.id),
        Some(&pr)
    );
    watch.updated = "2026-01-01T11:00:00Z".into();
    kg::dump_raw(paths, "watch", &[watch.clone()], &[]).unwrap();
    assert_eq!(
        fuse::fuse(paths, &ont).unwrap().nodes.get(&pr.id),
        Some(&watch)
    );
    watch.status = "merged".into();
    watch.updated = "2026-01-01".into(); // old watcher checkpoint
    kg::dump_raw(paths, "watch", &[watch.clone()], &[]).unwrap();
    assert_eq!(
        fuse::fuse(paths, &ont).unwrap().nodes.get(&pr.id),
        Some(&watch)
    );
}

#[cfg(unix)]
#[test]
fn refresh_one_repository_retain_another_and_retry_only_failures() {
    use std::os::unix::fs::PermissionsExt;
    let wiki = Wiki::new("scopes");
    let root = &wiki.0.root;
    fs::write(root.join("os.yaml"), "github_issues: false\n").unwrap();
    let gh = root.join("gh");
    fs::write(&gh, r#"#!/bin/sh
if [ "$1" = search ]; then
  echo '[{"repository":{"nameWithOwner":"org/a"}},{"repository":{"nameWithOwner":"org/b"}}]'
  exit 0
fi
echo "$4" >> "$TEST_ROOT/calls"
case "$PHASE/$4" in
  partial/org/b) exit 1 ;;
  partial/org/a) number=43 ;;
  retry/*) echo '[]'; exit 0 ;;
  *) number=42 ;;
esac
echo "[{\"number\":$number,\"title\":\"Change\",\"updatedAt\":\"2026-04-04T11:00:00Z\",\"author\":{\"login\":\"sam\"}}]"
"#).unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |phase: &str, args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_sare"))
            .args(args)
            .arg("--root")
            .arg(root)
            .env("PATH", root)
            .env("TEST_ROOT", root)
            .env("PHASE", phase)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    run("initial", &["extract", "github"]);
    let today: serde_json::Value =
        serde_json::from_str(&run("partial", &["today", "--refresh"])).unwrap();
    assert!(today["warnings"].to_string().contains("org/b"));
    assert!(today["github_scopes"]["gh:org/b"]["last_success"].is_string());
    let has = |id: &str| {
        kg::load_raw(&wiki.0, "github")
            .unwrap()
            .nodes
            .iter()
            .any(|n| n.id == id)
    };
    assert!(has("gh:org/a#43") && has("gh:org/b#42") && !has("gh:org/a#42"));
    fs::write(root.join("calls"), "").unwrap();
    run("retry", &["extract", "github", "--retry"]);
    assert_eq!(fs::read_to_string(root.join("calls")).unwrap(), "org/b\n");
    assert!(!has("gh:org/b#42") && has("gh:org/a#43") && has("sam"));
    assert!(!wiki.run(&["today"]).contains("cannot list PRs"));
}

#[test]
fn unchanged_build_keeps_revision_and_repairs_only_damaged_outputs() {
    let wiki = Wiki::new("versions");
    let paths = &wiki.0;
    let page = paths.root.join("projects/app.md");
    fs::write(&page, "---\ntitle: Application\n---\n").unwrap();
    fs::write(
        paths.root.join("projects/lib.md"),
        "---\ntitle: Library\n---\n",
    )
    .unwrap();
    wiki.run(&["build", "pages"]);
    let first = kg::store::snapshot(paths).unwrap().revision;
    let next = wiki.run(&["build", "pages"]);
    assert!(!next.contains("wrote "), "{next}");
    assert_eq!(kg::store::snapshot(paths).unwrap().revision, first);
    fs::write(paths.views().join("work.md"), "broken").unwrap();
    let status = || {
        serde_json::from_str::<serde_json::Value>(&wiki.run(&["today"])).unwrap()["publication"]
            .clone()
    };
    assert_eq!(status()["stale_views"], serde_json::json!(["work"]));
    let repaired = wiki.run(&["build", "pages"]);
    assert!(repaired.contains("work.md") && !repaired.contains("health.md"));
    wiki.run(&["edge", "add", "app", "DEPENDS_ON", "lib"]);
    wiki.run(&["extract", "pages"]);
    assert_eq!(status()["pending_fusion"], true);
    wiki.run(&["build", "pages"]);
    assert_ne!(kg::store::snapshot(paths).unwrap().revision, first);
    assert_eq!(status()["pending_fusion"], false);
    assert!(wiki.run(&["why", "lib"]).contains("DEPENDS_ON"));
    fs::remove_file(page).unwrap();
    wiki.run(&["build", "pages"]);
    assert!(kg::store::snapshot(paths).unwrap().edges.is_empty());
    let db = Connection::open(paths.root.join(kg::store::DATABASE)).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM page_cache", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn context_finds_body_only_terms_and_retains_directed_evidence_within_budget() {
    let wiki = Wiki::new("context");
    fs::write(
        wiki.0.root.join("projects/app.md"),
        "---\ntitle: Application\n---\nA unique caféneedle in the body",
    )
    .unwrap();
    fs::write(
        wiki.0.root.join("projects/lib.md"),
        "---\ntitle: Support\n---\n",
    )
    .unwrap();
    wiki.run(&["edge", "add", "app", "DEPENDS_ON", "lib"]);
    wiki.run(&["build", "pages"]);
    let query = ["context", "caféneedle", "--budget", "2000"];
    let result = wiki.run(&query);
    assert_eq!(result, wiki.run(&query));
    let json: serde_json::Value = serde_json::from_str(&result).unwrap();
    assert_eq!(json["items"][0]["id"], "app");
    assert_eq!(json["items"][1]["id"], "lib");
    assert_eq!(json["items"][1]["via"]["src"], "app");
    assert_eq!(json["items"][1]["via"]["rel"], "DEPENDS_ON");
    assert_eq!(json["items"][1]["via"]["provenance"], "page");
    let small = wiki.run(&["context", "caféneedle", "--budget", "256"]);
    assert!(small.len() <= 256);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&small).unwrap()["truncated"],
        true
    );
    let literal = wiki.run(&["context", "\"app\" OR *"]);
    assert!(serde_json::from_str::<serde_json::Value>(&literal).is_ok());
    let bad = Command::new(env!("CARGO_BIN_EXE_sare"))
        .args(["context", "app", "--budget", "1", "--root"])
        .arg(&wiki.0.root)
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

#[test]
fn build_policy_stops_refreshes_before_any_extraction() {
    let wiki = Wiki::new("manual");
    let paths = &wiki.0;
    fs::write(paths.config(), "build_policy: disabled\n").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_sare"))
            .args(args)
            .arg("--root")
            .arg(&paths.root)
            .env("PATH", &paths.root)
            .output()
            .unwrap()
    };
    for args in [
        &["build", "pages"][..],
        &["build", "local"],
        &["build"],
        &["extract", "git"],
        &["extract", "local"],
        &["extract", "all"],
        &["extract"],
        &["today", "--refresh"],
    ] {
        let out = run(args);
        assert!(!out.status.success(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("disabled"),
            "{args:?} {out:?}"
        );
        assert!(!paths.root.join(kg::store::DATABASE).exists());
    }
    assert!(run(&["today"]).status.success());
    fs::write(paths.config(), "build_policy: typo\n").unwrap();
    assert!(!run(&["build", "pages"]).status.success());
    assert!(!paths.root.join(kg::store::DATABASE).exists());
    fs::write(paths.config(), "me: {}\n").unwrap();
    for args in [
        &["build", "locla"],
        &["build", "--invalid"],
        &["build", "--help"],
    ] {
        let out = run(args);
        assert_eq!(out.status.success(), args[1] == "--help");
        assert!(!paths.root.join(kg::store::DATABASE).exists());
    }
}

#[test]
fn a_busy_wiki_rejects_another_build_and_releases_on_exit() {
    let wiki = Wiki::new("build-lock");
    let lock = fs::File::create(wiki.0.graph().join("graph.sqlite3.lock")).unwrap();
    lock.try_lock().unwrap();
    for args in [
        ["build", "pages"],
        ["extract", "pages"],
        ["today", "--refresh"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_sare"))
            .args(args)
            .arg("--root")
            .arg(&wiki.0.root)
            .env("PATH", &wiki.0.root)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("already running"),
            "{out:?}"
        );
        assert!(!wiki.0.root.join(kg::store::DATABASE).exists());
    }
    drop(lock);
    wiki.run(&["build", "pages"]);
    wiki.run(&["build", "pages"]);
}

#[test]
fn git_history_uses_bounded_batches_and_preserves_unusual_paths() {
    let wiki = Wiki::new("batch-history");
    let repo = wiki.0.root.join("repo");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&repo)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=t@example.org",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    let name = "\nline\nbreak\tname";
    fs::write(repo.join(name), "first").unwrap();
    git(&["add", "--", name]);
    git(&["commit", "-qm", "root"]);
    git(&[
        "commit",
        "-q",
        "--allow-empty",
        "--allow-empty-message",
        "-m",
        "",
    ]);
    for i in 0..10 {
        fs::write(repo.join("a"), i.to_string()).unwrap();
        git(&["add", "--", "a"]);
        git(&["commit", "-qm", "next"]);
    }
    fs::write(
        wiki.0.root.join("projects/app.md"),
        format!(
            "---\ntitle: App\nstatus: active\npath: {}\n---\n",
            repo.display()
        ),
    )
    .unwrap();
    let trace = wiki.0.root.join("git.trace");
    let out = Command::new(env!("CARGO_BIN_EXE_sare"))
        .args(["extract", "git", "--root"])
        .arg(&wiki.0.root)
        .env("GIT_TRACE", &trace)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let raw = kg::load_raw(&wiki.0, "git").unwrap();
    assert_eq!(raw.nodes.iter().filter(|n| n.kind == "commit").count(), 12);
    assert_eq!(raw.edges.iter().filter(|e| e.rel == "TOUCHES").count(), 11);
    assert!(
        raw.nodes
            .iter()
            .any(|n| n.kind == "path" && n.title == name)
    );
    let calls = fs::read_to_string(trace)
        .unwrap()
        .lines()
        .filter(|s| s.contains("built-in: git "))
        .count();
    assert!(
        (1..=8).contains(&calls),
        "12 commits took {calls} Git commands"
    );

    // Only the two valid claims should survive. Missing IDs must not shift
    // batch positions or give a merge the paths from the following commit.
    let first = git(&["rev-list", "--max-parents=0", "HEAD"]);
    git(&["checkout", "-qb", "side", "HEAD~2"]);
    fs::write(repo.join("side"), "other").unwrap();
    git(&["add", "--", "side"]);
    git(&["commit", "-qm", "side"]);
    git(&["checkout", "-q", "main"]);
    git(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    let merge = git(&["rev-parse", "HEAD"]);
    fs::write(
        wiki.0.root.join("projects/app.md"),
        format!(
            "---\ntitle: App\npath: {}\nhistory: 0\n---\n",
            repo.display()
        ),
    )
    .unwrap();
    let missing = "f".repeat(40);
    fs::write(
        wiki.0.root.join("tasks/repair.md"),
        format!(
            "---\ntitle: Repair\nproject: app\ncommits: ['{merge}', '{missing}', '{}']\n---\n",
            &first[..10]
        ),
    )
    .unwrap();
    wiki.run(&["migrate"]);
    let report = wiki.run(&["extract", "git"]);
    assert!(
        report.contains(&format!("cannot resolve commit {missing}")),
        "{report}"
    );
    let raw = kg::load_raw(&wiki.0, "git").unwrap();
    assert_eq!(raw.nodes.iter().filter(|n| n.kind == "commit").count(), 2);
    for id in [&first, &merge] {
        assert!(
            raw.edges
                .iter()
                .any(|e| e.rel == "IMPLEMENTS" && e.src.ends_with(id))
        );
    }
    let touched: Vec<_> = raw.edges.iter().filter(|e| e.rel == "TOUCHES").collect();
    assert_eq!(touched.len(), 1);
    assert!(touched[0].src.ends_with(&first));
}
