//! Exercise the real CLI against private, on-disk wikis. No network or sleeps.
use os::watch::store::{self, DATABASE};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Wiki(PathBuf);
impl Wiki {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("os-events-{}-{name}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_zaindu"))
            .args(args)
            .arg("--root")
            .arg(&self.0)
            .env("ZAINDU_LOGIN", "enekos")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
    fn poll(&self, fixture: &str) -> Value {
        serde_json::from_str(&self.ok(&[
            "poll",
            "--json",
            "--fixture",
            fixture,
            "--since-days",
            "36500",
        ]))
        .unwrap()
    }
    fn db(&self) -> Connection {
        let path = self.0.join(DATABASE);
        assert!(path.exists());
        Connection::open(path).unwrap()
    }
}
impl Drop for Wiki {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
const BEFORE: &str = "tests/fixtures/1-before.json";
const AFTER: &str = "tests/fixtures/2-after.json";

#[test]
fn no_read_side_effects_or_legacy_fallback() {
    let wiki = Wiki::new("dry");
    assert_eq!(wiki.ok(&["events"]), "");
    assert!(wiki.ok(&["status"]).contains("no state"));
    wiki.ok(&["poll", "--dry-run", "--fixture", BEFORE]);
    assert!(!wiki.0.join("graph").exists());
    fs::create_dir_all(wiki.0.join("graph/events")).unwrap();
    let old = wiki.0.join("graph/events/2026-09.tsv");
    fs::write(&old, "ts\tkind\tsubject\n2026-09-10\tpr.merged\told\n").unwrap();
    assert_eq!(wiki.poll(BEFORE)["seeded"], true);
    let bytes = fs::read(wiki.0.join(DATABASE)).unwrap();
    let preview = wiki.ok(&["poll", "--dry-run", "--fixture", AFTER]);
    assert!(preview.contains("pr.merged"));
    assert_eq!(fs::read(wiki.0.join(DATABASE)).unwrap(), bytes);
    assert_eq!(wiki.ok(&["events"]), "");
    assert!(!wiki.0.join("inbox").exists());
    assert!(fs::read_to_string(old).unwrap().ends_with("old\n"));
    assert!(
        !wiki
            .run(&["poll", "--state", "stale.json", "--fixture", AFTER])
            .status
            .success()
    );
    wiki.db().pragma_update(None, "user_version", 999).unwrap();
    assert!(!wiki.run(&["events"]).status.success());
    assert!(!wiki.run(&["poll", "--fixture", AFTER]).status.success());
    fs::write(wiki.0.join(DATABASE), "bad database").unwrap();
    assert!(!wiki.run(&["status"]).status.success());
    assert!(!wiki.run(&["poll", "--fixture", AFTER]).status.success());
    assert_eq!(fs::read(wiki.0.join(DATABASE)).unwrap(), b"bad database");
}

#[test]
fn failed_commit_preserves_checkpoint_and_writer_lock_excludes_other_polls() {
    let wiki = Wiki::new("rollback");
    wiki.poll(BEFORE);
    let db = wiki.db();
    let lock = fs::File::open(wiki.0.join(format!("{DATABASE}.lock"))).unwrap();
    lock.try_lock().unwrap();
    assert!(!wiki.run(&["poll", "--fixture", AFTER]).status.success());
    assert!(wiki.ok(&["status"]).contains("enekos"));
    drop(lock);
    db.execute_batch(
        "CREATE TRIGGER stop BEFORE UPDATE ON watch_state BEGIN SELECT RAISE(ABORT,'stop'); END;",
    )
    .unwrap();
    let failure = wiki.run(&["poll", "--fixture", AFTER]);
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("commit poll"));
    assert_eq!(wiki.ok(&["events"]), "");
    assert_eq!(
        db.query_row("SELECT count(*) FROM pending_proposals", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    db.execute_batch("DROP TRIGGER stop").unwrap();
    assert_eq!(wiki.poll(AFTER)["events"].as_array().unwrap().len(), 6);
    assert_eq!(wiki.poll(AFTER)["events"], json!([]));
}

#[test]
fn delivery_survives_write_and_acknowledgement_failures_and_preserves_edits() {
    let wiki = Wiki::new("recover");
    wiki.poll(BEFORE);
    let db = wiki.db();
    let inbox = wiki.0.join("inbox");
    fs::write(&inbox, "blocked").unwrap();
    let failed = wiki.run(&["poll", "--fixture", AFTER, "--since-days", "36500"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("history committed"));
    assert_eq!(wiki.ok(&["events"]).lines().count(), 6);
    fs::remove_file(inbox).unwrap();
    db.execute_batch("CREATE TRIGGER stop BEFORE DELETE ON pending_proposals BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
    assert!(!wiki.run(&["poll", "--fixture", AFTER]).status.success());
    let file = fs::read_dir(wiki.0.join("inbox/events"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(text.matches("<!-- zaindu:").count(), 6);
    let edited = format!("{}\nowner note\n", text.replacen("[ ]", "[x]", 1));
    fs::write(&file, &edited).unwrap();
    db.execute_batch("DROP TRIGGER stop").unwrap();
    // Pending writes run even if a subsequent fetch fails.
    assert!(
        !wiki
            .run(&["poll", "--fixture", "missing.json"])
            .status
            .success()
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM pending_proposals", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(wiki.poll(AFTER)["events"], json!([]));
    assert_eq!(fs::read_to_string(file).unwrap(), edited);
    let open = wiki.ok(&["proposals"]);
    assert_eq!(open.lines().count(), 5);
    assert!(!open.contains("<!--"));
    let briefing = os::sare::today::collect(&os::kg::Paths {
        root: wiki.0.clone(),
    });
    assert_eq!(briefing["proposals"].as_array().unwrap().len(), 5);
    assert!(!briefing["proposals"].to_string().contains("<!--"));
}

#[test]
fn filter_then_limit_with_exact_ids_repeated_events_and_equal_timestamps() {
    let wiki = Wiki::new("recent");
    wiki.poll(BEFORE);
    let db = wiki.db();
    for (stamp, kind, subject, detail) in [
        ("2026-11-30T23:59:59Z", "pr.checks_red", "gh:a/b#1", "one"),
        ("2026-12-01T00:00:00Z", "pr.checks_green", "gh:a/b#1", "two"),
        ("2026-12-01T00:00:00Z", "pr.checks_red", "gh:a/b#1", "three"),
        ("2026-12-01T00:00:00Z", "pr.checks_red", "gh:a/b#10", "four"),
    ] {
        db.execute("INSERT INTO events(observed_at,source,kind,subject_id,title,url,detail) VALUES (?,'github_pr',?,?,'t','',?)",params![stamp,kind,subject,detail]).unwrap();
    }
    let entries = store::recent(&wiki.0, None, None, Some("gh:a/b#1"), 2).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|e| e.detail.as_str())
            .collect::<Vec<_>>(),
        ["two", "three"]
    );
    let hits = wiki.ok(&[
        "events",
        "--kind",
        "checks_red",
        "--since",
        "2026-12-01",
        "--subject",
        "gh:a/b#1",
    ]);
    assert_eq!(hits.lines().count(), 1);
    assert!(hits.contains("three"));
    assert_eq!(
        wiki.ok(&["events", "--kind", "pr.checks_red", "--limit", "1"])
            .lines()
            .count(),
        1
    );
    assert_eq!(wiki.ok(&["events", "--limit", "0"]), "");
    for (flag, value) in [
        ("--kind", "oops"),
        ("--limit", "-1"),
        ("--since", "2026-02-29"),
    ] {
        assert!(!wiki.run(&["events", flag, value]).status.success());
    }
    db.execute_batch("BEGIN IMMEDIATE; DELETE FROM events;")
        .unwrap();
    assert_eq!(wiki.ok(&["events"]).lines().count(), 4);
    db.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn incomplete_pr_read_keeps_empty_seed_and_raw_projection() {
    let wiki = Wiki::new("partial");
    let file = wiki.0.join("pr.json");
    let fixture = file.to_str().unwrap();
    fs::write(
        &file,
        r#"{"data":{"open":{"nodes":[]},"merged":{"nodes":[]},"review":{"nodes":[]}}}"#,
    )
    .unwrap();
    wiki.poll(fixture);
    let before = os::kg::load_raw(
        &os::kg::Paths {
            root: wiki.0.clone(),
        },
        "watch",
    )
    .unwrap();
    fs::write(
        &file,
        r#"{"data":{"open":{"nodes":[]},"linear":{"nodes":[]}}}"#,
    )
    .unwrap();
    assert!(
        !wiki.poll(fixture)["warnings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        os::kg::load_raw(
            &os::kg::Paths {
                root: wiki.0.clone()
            },
            "watch"
        )
        .unwrap(),
        before
    );
    assert_eq!(wiki.poll(AFTER)["seeded"], false);
    assert!(!wiki.ok(&["events"]).is_empty());
}
