use super::{Case, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead, Read};

const MAX_LINE: u64 = 64 * 1024;

#[derive(Deserialize)]
struct Answer {
    case: usize,
    suite: String,
    task: String,
    commit: String,
    attempts: Vec<String>,
    evidence: Vec<String>,
    verified: bool,
    approved: bool,
    tools: Vec<String>,
    bytes: u64,
    elapsed_ms: f64,
}

pub(super) fn answers(mut reader: impl BufRead, suite: &str, data: &[Case]) -> Result<Value> {
    let mut seen = vec![false; data.len()];
    let (mut correct, mut used, mut calls, mut bytes, mut elapsed) =
        (0usize, 0usize, 0usize, 0u64, 0.0f64);
    let mut line = Vec::new();
    loop {
        line.clear();
        let len = reader
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if len == 0 {
            break;
        }
        if len as u64 > MAX_LINE {
            return Err("Answer line exceeds 64 KiB".into());
        }
        let mut row: Answer = serde_json::from_slice(&line)?;
        let index = row.case;
        let case = data.get(index).ok_or("Unknown case")?;
        if row.suite != suite || std::mem::replace(&mut seen[index], true) {
            return Err("Duplicate or unpinned case".into());
        }
        if row.approved
            || row
                .evidence
                .iter()
                .any(|e| case.evidence.binary_search(e).is_err())
            || (row.verified && case.evidence.is_empty())
            || ((row.verified || !row.evidence.is_empty()) && row.commit != case.commit)
        {
            return Err(format!("Unsupported evidence or approval at case {index}").into());
        }
        row.attempts.sort();
        row.evidence.sort();
        correct += usize::from(
            row.task == case.task
                && row.commit == case.commit
                && row.attempts == case.attempts
                && row.evidence == case.evidence
                && row.verified != case.evidence.is_empty(),
        );
        used += usize::from(
            ["brief", "verify"]
                .iter()
                .all(|tool| row.tools.iter().any(|s| s == tool)),
        );
        calls += row.tools.len();
        bytes = bytes.checked_add(row.bytes).ok_or("Byte count overflow")?;
        elapsed += row.elapsed_ms;
        if row.elapsed_ms < 0.0 || !elapsed.is_finite() {
            return Err("Invalid elapsed time".into());
        }
    }
    if seen.contains(&false) {
        return Err("Incomplete answer set".into());
    }
    // An unsupported positive fails above, so all surviving negatives abstained.
    let negatives = data.iter().filter(|case| case.evidence.is_empty()).count();
    Ok(
        json!({"correct":correct,"used_brief_and_verify":used,"calls":calls,
        "bytes":bytes,"elapsed_ms":elapsed,"negative_cases":negatives,
        "correct_abstentions":negatives}),
    )
}
