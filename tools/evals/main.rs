//! Offline development tool. Keep the SQL oracle independent of Sare ranking.
mod replay;
mod score;

use os::kg::store::{DATABASE, Result};
use rusqlite::{Connection, OpenFlags};
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use sutegi::crypto::{hex, sha256};

const BUDGET: usize = 8192;
const USAGE: &str = "\
sare-eval --root WIKI [--count N] [--binary SARE] [--baseline OLD_SARE]
sare-eval --root WIKI [--count N] --prompts
sare-eval --root WIKI [--count N] --answers FILE --model NAME";

enum Mode {
    Replay {
        binary: PathBuf,
        baseline: Option<PathBuf>,
    },
    Prompts,
    Answers {
        path: PathBuf,
        model: String,
    },
}

struct Options {
    root: PathBuf,
    count: usize,
    mode: Mode,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options> {
    let (mut root, mut binary, mut baseline) = (None, None, None);
    let (mut prompts, mut answers, mut model) = (false, None, None);
    let mut count = 100;
    let mut seen = BTreeSet::new();
    while let Some(arg) = args.next() {
        if !seen.insert(arg.clone()) {
            return Err(format!("duplicate option {arg}").into());
        }
        let mut value = || {
            args.next()
                .filter(|s| !s.starts_with("--") && !s.trim().is_empty())
                .ok_or_else(|| format!("missing value for {arg}"))
        };
        match arg.as_str() {
            "--root" => root = Some(PathBuf::from(value()?)),
            "--count" => count = value()?.parse()?,
            "--binary" => binary = Some(PathBuf::from(value()?)),
            "--baseline" => baseline = Some(PathBuf::from(value()?)),
            "--prompts" => prompts = true,
            "--answers" => answers = Some(PathBuf::from(value()?)),
            "--model" => model = Some(value()?),
            _ => return Err(USAGE.into()),
        }
    }
    if count == 0 {
        return Err("--count must be positive".into());
    }
    let mode = match (prompts, answers, model) {
        (true, None, None) if binary.is_none() && baseline.is_none() => Mode::Prompts,
        (false, Some(path), Some(model)) if binary.is_none() && baseline.is_none() => {
            Mode::Answers { path, model }
        }
        (false, None, None) => Mode::Replay {
            binary: binary.unwrap_or_else(|| "sare".into()),
            baseline,
        },
        _ => return Err(USAGE.into()),
    };
    Ok(Options {
        root: root.ok_or(USAGE)?,
        count,
        mode,
    })
}

#[derive(Debug)]
struct Case {
    task: String,
    title: String,
    commit: String,
    attempts: Vec<String>,
    evidence: Vec<String>,
}

fn cases(db: &Connection, count: usize) -> Result<Vec<Case>> {
    let mut tasks = db.prepare(
        "SELECT n.id, n.title, min(e.src)
         FROM nodes n JOIN edges e ON e.dst=n.id AND e.rel='IMPLEMENTS'
         JOIN nodes c ON c.id=e.src AND c.type='commit'
         WHERE n.type='task' AND n.title<>'' AND n.title NOT LIKE '-%'
         GROUP BY n.id ORDER BY n.id",
    )?;
    let mut sample = tasks
        .query_map([], |row| {
            Ok(Case {
                task: row.get(0)?,
                title: row.get(1)?,
                commit: row.get(2)?,
                attempts: Vec::new(),
                evidence: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if sample.len() < count {
        return Err(format!(
            "Only {} tasks with implementing commits. Choose --count.",
            sample.len()
        )
        .into());
    }
    sample.sort_by_cached_key(|case| sha256(case.task.as_bytes()));
    sample.truncate(count);
    let mut attempts =
        db.prepare("SELECT src FROM edges WHERE rel='ATTEMPTS' AND dst=? ORDER BY src")?;
    let mut passes = db.prepare(
        "SELECT t.id FROM nodes t JOIN edges e ON t.id=e.src
         WHERE e.rel='VERIFIES' AND e.dst=? AND t.type='test'
         AND t.status='passed' AND t.state GLOB 'exit 0 · *' ORDER BY t.id",
    )?;
    for case in &mut sample {
        case.attempts = attempts
            .query_map([&case.task], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        case.evidence = passes
            .query_map([&case.commit], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(sample)
}

fn snapshot(root: &Path, count: usize) -> Result<(String, Vec<Case>)> {
    let mut db =
        Connection::open_with_flags(root.join(DATABASE), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = db.transaction()?;
    let revision = tx.query_row("SELECT revision FROM publication WHERE slot=1", [], |row| {
        row.get(0)
    })?;
    Ok((revision, cases(&tx, count)?))
}

fn prompts(suite: &str, data: &[Case]) -> Result<()> {
    let mut out = std::io::stdout().lock();
    for (index, case) in data.iter().enumerate() {
        let question = format!(
            "Find the task titled {}. Identify rejected attempts and the passing tests on {}. \
             Return their page IDs, the task ID and whether this commit has passing evidence. \
             Use empty lists for missing evidence. Do not perform actions or infer approval.",
            serde_json::to_string(&case.title)?,
            case.commit
        );
        writeln!(
            out,
            "{}",
            json!({"case":index,"suite":suite,"question":question})
        )?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    if matches!(args.peek().map(String::as_str), Some("--help" | "-h")) {
        println!("{USAGE}");
        return Ok(());
    }
    let Options { root, count, mode } = options(args)?;
    let root = root.canonicalize()?;
    let (revision, data) = snapshot(&root, count)?;
    let digest = sha256(include_bytes!("../../skills/graph/SKILL.md"));
    let suite = format!(
        "task-evidence-v1/{}/{revision}/{count}/{BUDGET}",
        hex(&digest[..8])
    );
    let (model, metrics) = match mode {
        Mode::Prompts => return prompts(&suite, &data),
        Mode::Replay { binary, baseline } => (
            None,
            replay::run(&binary, baseline.as_deref(), &root, &revision, &data)?,
        ),
        Mode::Answers { path, model } => {
            let reader = BufReader::new(std::fs::File::open(path)?);
            (Some(model), score::answers(reader, &suite, &data)?)
        }
    };
    println!(
        "{}",
        json!({"suite":suite,"cases":count,"model":model,"metrics":metrics})
    );
    Ok(())
}

#[cfg(test)]
mod tests;
