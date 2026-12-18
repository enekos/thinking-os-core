use super::{Case, Mode, cases, options, score};
use rusqlite::Connection;
use serde_json::{Value, json};

fn case() -> Case {
    Case {
        task: "work".into(),
        title: "Fix".into(),
        commit: "c".into(),
        attempts: vec!["old".into()],
        evidence: vec![],
    }
}
fn answer() -> Value {
    json!({"case":0,"suite":"fixture","task":"work","commit":"c","attempts":["old"],
           "evidence":[],"verified":false,"approved":false,"tools":["brief","verify"],
           "bytes":200,"elapsed_ms":30.5})
}
fn score_one(row: Value) -> super::Result<Value> {
    score::answers(row.to_string().as_bytes(), "fixture", &[case()])
}

#[test]
fn exact_outcome_and_abstention() {
    let result = score_one(answer()).unwrap();
    assert_eq!(result["correct"], 1);
    assert_eq!(result["correct_abstentions"], 1);
    assert_eq!(result["used_brief_and_verify"], 1);
    assert_eq!(result["elapsed_ms"], 30.5);
    let mut row = answer();
    row["attempts"] = json!([]);
    assert_eq!(score_one(row).unwrap()["correct"], 0);
}

#[test]
fn reject_unsupported_claims_and_bad_corpora() {
    for (key, value) in [
        ("approved", json!(true)),
        ("verified", json!(true)),
        ("evidence", json!(["unknown"])),
        ("case", json!(-1)),
        ("case", json!(1)),
        ("case", json!(false)),
        ("suite", json!("another")),
        ("tools", json!([false])),
        ("bytes", json!(-1)),
        ("elapsed_ms", json!(-1)),
    ] {
        let mut row = answer();
        row[key] = value;
        assert!(score_one(row).is_err(), "{key}");
    }
    for bad in [
        String::new(),
        format!("{}\n{}", answer(), answer()),
        "invalid".into(),
        " ".repeat(65537),
    ] {
        assert!(score::answers(bad.as_bytes(), "fixture", &[case()]).is_err());
    }
}

#[test]
fn evidence_must_match_the_commit() {
    let mut expected = case();
    expected.evidence = vec!["a".into(), "b".into()];
    let data = [expected];
    let mut row = answer();
    row["evidence"] = json!(["b", "a"]);
    row["verified"] = json!(true);
    let check = |row: &Value| score::answers(row.to_string().as_bytes(), "fixture", &data);
    assert_eq!(check(&row).unwrap()["correct"], 1);
    row["commit"] = json!("another");
    assert!(check(&row).is_err());
}

#[test]
fn ignore_failed_and_task_only_evidence() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "
        CREATE TABLE nodes(id,type,title,state,status);
        CREATE TABLE edges(src,rel,dst);
        INSERT INTO nodes VALUES
            ('work','task','Fix','',''),('c','commit','','',''),
            ('a','test','','exit 0 · test','passed'),('b','test','','exit 1 · test','failed');
        INSERT INTO edges VALUES ('c','IMPLEMENTS','work'),('old','ATTEMPTS','work'),
            ('a','VERIFIES','work'),('a','TESTS','c'),('b','VERIFIES','c');
    ",
    )
    .unwrap();
    let data = cases(&db, 1).unwrap();
    assert_eq!(data[0].attempts, ["old"]);
    assert!(data[0].evidence.is_empty());
    db.execute("INSERT INTO edges VALUES ('a','VERIFIES','c')", [])
        .unwrap();
    assert_eq!(cases(&db, 1).unwrap()[0].evidence, ["a"]);
    assert!(cases(&db, 2).is_err());
}

#[test]
fn modes_are_exclusive_and_count_is_positive() {
    let parse = |s: &str| options(s.split_whitespace().map(str::to_owned));
    assert!(matches!(
        parse("--root wiki --prompts").unwrap().mode,
        Mode::Prompts
    ));
    assert!(matches!(
        parse("--root wiki --answers data --model name")
            .unwrap()
            .mode,
        Mode::Answers { .. }
    ));
    assert_eq!(parse("--root wiki").unwrap().count, 100);
    for args in [
        "--prompts",
        "--root wiki --count 0",
        "--root wiki --count -1",
        "--root wiki --answers data",
        "--root wiki --prompts --answers data --model name",
        "--root wiki --prompts --binary sare",
        "--root wiki --root another",
    ] {
        assert!(parse(args).is_err(), "{args}");
    }
}
