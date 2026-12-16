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
    assert!(wiki.ok(&["proposals"]).contains("no open"));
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
        db.query_row("SELECT count(*) FROM proposals", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    db.execute_batch("DROP TRIGGER stop").unwrap();
    assert_eq!(wiki.poll(AFTER)["events"].as_array().unwrap().len(), 6);
    assert_eq!(wiki.poll(AFTER)["events"], json!([]));
}

#[test]
fn poll_commits_proposals_without_files_and_retries_preserve_local_edits() {
    let wiki = Wiki::new("recover");
    wiki.poll(BEFORE);
    fs::write(wiki.0.join("inbox"), "blocked").unwrap();
    let db = wiki.db();
    db.execute_batch(
        "CREATE TRIGGER stop BEFORE INSERT ON proposals BEGIN SELECT RAISE(ABORT,'stop'); END;",
    )
    .unwrap();
    assert!(!wiki.run(&["poll", "--fixture", AFTER]).status.success());
    assert_eq!(wiki.ok(&["events"]), "");
    db.execute_batch("DROP TRIGGER stop").unwrap();
    let report = wiki.poll(AFTER);
    assert!(!report["wrote"].to_string().contains("inbox"));
    assert_eq!(wiki.ok(&["events"]).lines().count(), 6);
    let open = wiki.ok(&["proposals"]);
    assert_eq!(open.lines().count(), 6);
    assert!(open.starts_with("1  - [ ] "));
    assert!(!open.contains("<!--"));
    wiki.ok(&["proposals", "--done", "1"]);
    wiki.ok(&["proposals", "--edit", "2", "--text", "owner note"]);
    assert_eq!(wiki.poll(AFTER)["events"], json!([]));
    let open = wiki.ok(&["proposals"]);
    assert_eq!(open.lines().count(), 5);
    assert!(open.starts_with("2  - [ ] owner note"));
    assert!(wiki.ok(&["proposals", "--all"]).contains("1  - [x]"));
    let briefing = os::sare::today::collect(&os::kg::Paths {
        root: wiki.0.clone(),
    });
    assert_eq!(briefing["proposals"].as_array().unwrap().len(), 5);
    assert_eq!(
        briefing["proposals"][0],
        json!({
            "id": 2, "date": os::clock::today(), "text": "- [ ] owner note"
        })
    );
    assert_eq!(
        db.query_row("SELECT count(DISTINCT event_id) FROM proposals", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        6
    );
}

#[test]
fn captures_can_be_archived_and_reopened_without_a_poll() {
    let wiki = Wiki::new("capture");
    assert_eq!(wiki.ok(&["proposals", "--add", "an idea"]), "proposal 1\n");
    wiki.ok(&["proposals", "--archive", "1"]);
    assert!(wiki.ok(&["proposals"]).contains("no open"));
    assert!(
        wiki.ok(&["proposals", "--all"])
            .contains("an idea (archived)")
    );
    wiki.ok(&["proposals", "--reopen", "1"]);
    for flags in [
        vec!["--done", "0"],
        vec!["--archive", "2"],
        vec!["--edit", "1"],
        vec!["--edit", "1", "--text", "  "],
        vec!["--done", "1", "--reopen", "1"],
        vec!["--date", "2026-02-29"],
    ] {
        let mut args = vec!["proposals"];
        args.extend(flags);
        assert!(!wiki.run(&args).status.success());
    }
    assert_eq!(wiki.ok(&["proposals"]), "1  - [ ] an idea\n");
    assert!(!wiki.0.join("inbox").exists());
    assert_eq!(wiki.ok(&["events"]), "");
}

fn version_one_database(wiki: &Wiki) -> Connection {
    fs::create_dir(wiki.0.join("graph")).unwrap();
    let db = Connection::open(wiki.0.join(DATABASE)).unwrap();
    db.execute_batch(include_str!("../src/watch/schema.sql"))
        .unwrap();
    db.execute_batch(include_str!("fixtures/pending-v1.sql"))
        .unwrap();
    db
}

#[test]
fn upgrade_preserves_pending_events_checked_edits_unmarked_duplicates_and_archives() {
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;
    let wiki = Wiki::new("upgrade");
    let inbox = wiki.0.join("inbox/events");
    fs::create_dir_all(inbox.join("archive")).unwrap();
    let daily = inbox.join("2026-01-03.md");
    let content = "# events\n- [x] owner edit <!-- zaindu:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa -->\nowner note\n- [ ] same\n- [ ] same\n- 12:00Z green\n";
    fs::write(&daily, content).unwrap();
    let archive = inbox.join("archive/2026-01-01.md.123.gz");
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    gzip.write_all(b"- [ ] retired\n- [X] archived check\n")
        .unwrap();
    let compressed = gzip.finish().unwrap();
    fs::write(&archive, &compressed).unwrap();
    let note = wiki.0.join("inbox/note.txt");
    fs::write(&note, "captured\n").unwrap();
    let other = inbox.join("keep.md");
    fs::write(&other, "personal notes").unwrap();

    let db = version_one_database(&wiki);
    db.execute_batch(
        "INSERT INTO watch_state VALUES (1,'{}',0,0);
         INSERT INTO events(event_key,observed_at,source,kind,subject_id,title,url,detail)
          VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','2026-01-03T10:00:00Z','github_pr','pr.merged','p1','','',''),
                 ('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','2026-01-03T10:01:00Z','github_pr','pr.closed','p2','','','');
         INSERT INTO pending_proposals VALUES (1,'- [ ] original'),(2,'- [ ] awaiting delivery');",
    ).unwrap();
    assert_eq!(wiki.ok(&["events"]).lines().count(), 2);
    let before = fs::read(wiki.0.join(DATABASE)).unwrap();
    let read = wiki.run(&["proposals"]);
    assert!(!read.status.success());
    assert!(String::from_utf8_lossy(&read.stderr).contains("migrate-inbox"));
    assert_eq!(fs::read(wiki.0.join(DATABASE)).unwrap(), before);

    wiki.ok(&["migrate-inbox"]);
    assert_eq!(fs::read_to_string(&daily).unwrap(), content);
    assert!(wiki.ok(&["proposals"]).contains("captured"));
    let day = ["proposals", "--date", "2026-01-03"];
    let open = wiki.ok(&day);
    assert_eq!(open.lines().count(), 3);
    assert_eq!(open.matches("- [ ] same").count(), 2);
    assert!(open.contains("- [ ] awaiting delivery"));
    let all = wiki.ok(&["proposals", "--date", "2026-01-03", "--all"]);
    assert!(all.contains("- [x] owner edit"));
    assert!(!all.contains("<!--") && !all.contains("original"));
    assert!(
        wiki.ok(&["proposals", "--date", "2026-01-01"])
            .contains("no open")
    );
    let archived = wiki.ok(&["proposals", "--date", "2026-01-01", "--all"]);
    assert!(archived.contains("retired (archived)"));
    assert!(archived.contains("- [x] archived check (archived)"));
    let first = open.split_whitespace().next().unwrap();
    wiki.ok(&["proposals", "--done", first]);
    wiki.ok(&["migrate-inbox"]);
    assert_eq!(wiki.ok(&day).lines().count(), 2);

    fs::write(&daily, "later edit").unwrap();
    assert!(
        !wiki
            .run(&["migrate-inbox", "--remove-files"])
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(&daily).unwrap(), "later edit");
    assert!(note.exists() && archive.exists());
    fs::write(&daily, content).unwrap();
    wiki.ok(&["migrate-inbox", "--remove-files"]);
    wiki.ok(&["migrate-inbox", "--remove-files"]);
    assert!(!daily.exists() && !archive.exists() && !note.exists());
    assert!(other.exists());
    assert_eq!(wiki.ok(&day).lines().count(), 2);
    let saved = |name| {
        db.query_row(
            "SELECT contents FROM inbox_imports WHERE path=?",
            [name],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .unwrap()
    };
    assert_eq!(saved("inbox/events/2026-01-03.md"), content.as_bytes());
    assert_eq!(
        saved("inbox/events/archive/2026-01-01.md.123.gz"),
        compressed
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.query_row("SELECT snapshot_json FROM watch_state", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "{}"
    );
}

#[test]
fn failed_import_rolls_back_the_schema_and_never_removes_inputs() {
    let wiki = Wiki::new("broken-archive");
    let db = version_one_database(&wiki);
    let dir = wiki.0.join("inbox/events/archive");
    fs::create_dir_all(&dir).unwrap();
    let daily = wiki.0.join("inbox/events/2026-01-01.md");
    fs::write(&daily, "- [ ] first\n").unwrap();
    let bad = dir.join("2026-01-01.md.broken.gz");
    fs::write(&bad, "not gzip").unwrap();
    assert!(
        !wiki
            .run(&["migrate-inbox", "--remove-files"])
            .status
            .success()
    );

    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(daily.exists() && bad.exists());
    fs::remove_file(bad).unwrap();
    wiki.poll(BEFORE);
    assert!(
        wiki.ok(&["proposals", "--date", "2026-01-01"])
            .contains("first")
    );
    assert!(daily.exists());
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

#[test]
fn briefing_bounds_days_rows_and_long_notes_without_changing_the_inbox() {
    let wiki = Wiki::new("bounded");
    wiki.poll(BEFORE);
    let paths = os::kg::Paths {
        root: wiki.0.clone(),
    };
    let db = wiki.db();
    for day in 1..=31 {
        db.execute(
            "INSERT INTO proposals(day,body) VALUES (?,?)",
            params![format!("2026-01-{day:02}"), format!("item {day}")],
        )
        .unwrap();
    }
    let packet = os::sare::today::collect(&paths);
    let items = packet["proposals"].as_array().unwrap();
    assert_eq!(items.len(), 30);
    assert_eq!(items.first().unwrap()["date"], "2026-01-31");
    assert_eq!(items.last().unwrap()["date"], "2026-01-02");
    assert_eq!(packet["proposals_truncated"], false);
    let note = "é".repeat(8193);
    db.execute("UPDATE proposals SET body=? WHERE id=31", [&note])
        .unwrap();
    let packet = os::sare::today::collect(&paths);
    assert_eq!(packet["proposals_truncated"], true);
    assert_eq!(
        packet["proposals"][0]["text"],
        format!("- [ ] {}", "é".repeat(8192))
    );
    assert!(
        wiki.ok(&["proposals", "--date", "2026-01-31"])
            .contains(&note)
    );
    db.execute_batch(
        "UPDATE proposals SET body='first' WHERE id=31;
         WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<101)
         INSERT INTO proposals(day,body) SELECT '2026-01-31', 'extra '||i FROM n;",
    )
    .unwrap();
    let packet = os::sare::today::collect(&paths);
    assert_eq!(packet["proposals"].as_array().unwrap().len(), 100);
    assert_eq!(packet["proposals"][99]["text"], "- [ ] extra 99");
    assert_eq!(packet["proposals_truncated"], true);
    db.pragma_update(None, "user_version", 999).unwrap();
    let packet = os::sare::today::collect(&paths);
    assert!(
        packet["warnings"]
            .to_string()
            .contains("cannot read proposals")
    );
    assert!(!wiki.run(&["proposals"]).status.success());
}
