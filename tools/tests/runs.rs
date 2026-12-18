use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct Wiki(PathBuf);
impl Wiki {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sare-runs-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn put(&self, file: &str, body: &str) {
        fs::write(self.0.join(file), body).unwrap();
    }
    fn cli(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_sare"))
            .arg("run")
            .args(args)
            .arg("--root")
            .arg(&self.0)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }
    fn run(&self, args: &[&str]) -> Value {
        let out = self.cli(args);
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn refused(&self, args: &[&str]) {
        assert!(!self.cli(args).status.success(), "{args:?}");
    }
}
impl Drop for Wiki {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn recover_a_diamond_reject_late_results_and_invalidate_descendants() {
    let wiki = Wiki::new("recover");
    assert_eq!(wiki.run(&["list"]), json!([]));
    assert!(!wiki.0.join("graph").exists());
    wiki.put(
        "plan",
        r#"{"tasks":[
        {"id":"verify","needs":["a","b"],"role":"verify","artifact":"checks"},
        {"id":"a","inputs":["source"],"artifact":"a.txt"},
        {"id":"b","artifact":"b.txt"}]}"#,
    );
    wiki.put("source", "original");
    assert_eq!(wiki.run(&["start", "plan"])["ready"], json!(["a", "b"]));
    wiki.refused(&["claim", "1", "verify"]);
    wiki.run(&["claim", "1", "a"]);
    wiki.refused(&["claim", "1", "a"]);
    wiki.run(&["claim", "1", "b"]);
    wiki.refused(&["complete", "1", "a", "1"]);
    wiki.put("a.txt", "result A");
    wiki.run(&["complete", "1", "a", "1"]);
    wiki.run(&["fail", "1", "b", "1"]);
    assert_eq!(wiki.run(&["resume", "1"])["ready"], json!(["b"]));
    wiki.run(&["claim", "1", "b"]);
    wiki.put("b.txt", "result B");
    wiki.refused(&["complete", "1", "b", "1"]);
    assert_eq!(
        wiki.run(&["complete", "1", "b", "2"])["ready"],
        json!(["verify"])
    );
    wiki.run(&["claim", "1", "verify"]);
    wiki.put("checks", "verified");
    assert_eq!(
        wiki.run(&["complete", "1", "verify", "1"])["complete"],
        true
    );
    assert_eq!(wiki.run(&["list"])[0]["completed"], 3);
    wiki.put("source", "changed");
    assert_eq!(wiki.run(&["inspect", "1"])["stale"], json!(["a", "verify"]));
    assert_eq!(wiki.run(&["resume", "1"])["ready"], json!(["a"]));
    wiki.refused(&["claim", "1", "verify"]);
    wiki.run(&["claim", "1", "a"]);
    wiki.put("source", "changed again");
    wiki.refused(&["complete", "1", "a", "2"]);
    assert_eq!(wiki.run(&["resume", "1"])["ready"], json!([]));
}

#[test]
fn reject_invalid_plans_and_bound_retries() {
    let wiki = Wiki::new("invalid");
    for plan in [
        json!([{"id":"a","artifact":"x","needs":["a"]}]),
        json!([{"id":"a","artifact":"x","needs":["missing"]}]),
        json!([{"id":"a","artifact":"x"},{"id":"b","artifact":"x"}]),
        json!([{"id":"a","artifact":"../x"}]),
        json!([{"id":"a","artifact":"x","state":"complete"}]),
    ] {
        wiki.put("plan", &json!({"tasks":plan}).to_string());
        wiki.refused(&["start", "plan"]);
    }
    wiki.put("plan", r#"{"tasks":[{"id":"a","artifact":"x"}]}"#);
    wiki.run(&["start", "plan"]);
    for attempt in ["1", "2", "3"] {
        wiki.run(&["claim", "1", "a"]);
        wiki.run(&["fail", "1", "a", attempt]);
        wiki.run(&["resume", "1"]);
    }
    wiki.refused(&["claim", "1", "a"]);
}
