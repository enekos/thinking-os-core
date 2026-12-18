use super::{BUDGET, Case, Result};
use os::kg::run_capture;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
struct Packet {
    revision: String,
    #[serde(default)]
    body_scan_limited: bool,
    truncated: bool,
    items: Vec<Value>,
    commit: Option<String>,
    verified: Option<bool>,
}

struct Runner<'a> {
    binary: &'a Path,
    root: &'a Path,
    revision: &'a str,
}

impl Runner<'_> {
    fn invoke(&self, args: &[&str]) -> Result<(Packet, f64, usize)> {
        let start = Instant::now();
        let data = run_capture(
            Command::new(self.binary)
                .args(args)
                .arg("--budget")
                .arg(BUDGET.to_string())
                .arg("--root")
                .arg(self.root),
            Duration::from_secs(30),
        )?;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        Ok((packet(&data, self.revision)?, ms, data.len()))
    }
}

fn packet(data: &str, revision: &str) -> Result<Packet> {
    if data.len() > BUDGET {
        return Err("Response exceeds the byte budget".into());
    }
    let result: Packet = serde_json::from_str(data)?;
    if result.revision != revision || result.body_scan_limited {
        return Err("Incomplete scan or changed publication".into());
    }
    Ok(result)
}

#[test]
fn rejects_stale_partial_and_oversized_packets() {
    let mut row = json!({"revision":"r1","items":[],"truncated":false});
    let raw = row.to_string();
    assert!(packet(&raw, "r1").is_ok());
    assert!(packet(&raw, "r2").is_err());
    assert!(packet(&(raw + &" ".repeat(BUDGET)), "r1").is_err());
    row["body_scan_limited"] = json!(true);
    assert!(packet(&row.to_string(), "r1").is_err());
}

#[derive(Default)]
struct Hits {
    first: usize,
    three: usize,
}

impl Hits {
    fn add(&mut self, case: &Case, packet: &Packet) {
        if let Some(rank) = packet.items.iter().position(|item| item["id"] == case.task) {
            self.first += usize::from(rank == 0);
            self.three += usize::from(rank < 3);
        }
    }
}

fn sources(packet: &Packet, matches: impl Fn(&Value) -> bool) -> Result<Vec<&str>> {
    let mut ids = packet
        .items
        .iter()
        .filter(|item| matches(item))
        .map(|item| item["src"].as_str().ok_or("missing source ID"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    ids.sort_unstable();
    Ok(ids)
}

fn median(sorted: &[f64]) -> f64 {
    let mid = sorted.len() / 2;
    (sorted[(sorted.len() - 1) / 2] + sorted[mid]) / 2.0
}

fn rounded(ms: f64) -> f64 {
    (ms * 100.0).round() / 100.0
}

pub(super) fn run(
    binary: &Path,
    baseline: Option<&Path>,
    root: &Path,
    revision: &str,
    data: &[Case],
) -> Result<Value> {
    if data.is_empty() {
        return Err("empty task sample".into());
    }
    let current = Runner {
        binary,
        root,
        revision,
    };
    let previous = baseline.map(|binary| Runner {
        binary,
        root,
        revision,
    });
    let (mut old, mut hits) = (Hits::default(), Hits::default());
    let (mut latency, mut sizes) = (Vec::new(), Vec::new());
    let (mut covered, mut truncated, mut verified) = (0usize, 0usize, 0usize);
    for (index, case) in data.iter().enumerate() {
        // Alternate the order of the two lookups to reduce cache bias.
        let mut compare = || -> Result<()> {
            if let Some(runner) = &previous {
                let (packet, _, _) = runner.invoke(&["context", &case.title])?;
                old.add(case, &packet);
            }
            Ok(())
        };
        if index % 2 == 0 {
            compare()?;
        }
        let (search, t1, b1) =
            current.invoke(&["context", &case.title, "--intent", "implementation"])?;
        if index % 2 == 1 {
            compare()?;
        }
        hits.add(case, &search);
        let (brief, t2, b2) = current.invoke(&["brief", &case.task])?;
        let attempts = sources(&brief, |i| i["rel"] == "ATTEMPTS")?;
        covered += usize::from(attempts == case.attempts);
        truncated += usize::from(brief.truncated);
        let (check, t3, b3) = current.invoke(&["verify", &case.commit])?;
        let evidence = sources(&check, |i| i["passing"] == true)?;
        if check.commit.as_ref() != Some(&case.commit)
            || check.truncated
            || check.verified != Some(!case.evidence.is_empty())
            || evidence != case.evidence
        {
            return Err(format!("Incorrect or incomplete verification at case {index}").into());
        }
        verified += usize::from(!evidence.is_empty());
        latency.push(t1 + t2 + t3);
        sizes.push((b1 + b2 + b3) as f64);
    }
    latency.sort_by(f64::total_cmp);
    sizes.sort_by(f64::total_cmp);
    let mut metrics = json!({
        "calls":3*data.len(),
        "retrieved_at_1":hits.first,"retrieved_at_3":hits.three,
        "attempts_on_first_page":covered,
        "tasks_with_attempts":data.iter().filter(|case|!case.attempts.is_empty()).count(),
        "brief_truncated":truncated,
        "verified":verified,"abstained":data.len()-verified,
        "median_ms":rounded(median(&latency)),
        "p95_ms":rounded(latency[(latency.len()*95).div_ceil(100)-1]),
        "median_bytes":median(&sizes),
    });
    if previous.is_some() {
        metrics["baseline_retrieved_at_1"] = json!(old.first);
        metrics["baseline_retrieved_at_3"] = json!(old.three);
    }
    Ok(metrics)
}
