//! Batch Git reads without changing commit selection or the order of graph edges.
use crate::kg;
use std::collections::{BTreeSet, HashMap, HashSet};

// Keep both argument lists and the number of diffs Git walks at once bounded.
const BATCH: usize = 64;

pub(super) struct Commit {
    pub epoch: i64,
    pub subject: String,
    pub paths: Vec<String>,
}

fn full_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn resolve<'a>(
    abs: &str,
    revisions: impl Iterator<Item = &'a str>,
) -> HashMap<&'a str, String> {
    let unique: BTreeSet<_> = revisions.filter(|r| super::valid_revision(r)).collect();
    let mut resolved = HashMap::new();
    for batch in unique.into_iter().collect::<Vec<_>>().chunks(BATCH) {
        resolve_batch(abs, batch, &mut resolved);
    }
    resolved
}

// Preserve Git's ambiguity and object-type checks for abbreviated claims.
// If one reference disappeared, isolate it without losing its valid neighbors.
fn resolve_batch<'a>(abs: &str, batch: &[&'a str], resolved: &mut HashMap<&'a str, String>) {
    let specs: Vec<_> = batch.iter().map(|r| format!("{r}^{{commit}}")).collect();
    let mut args = vec!["git", "-C", abs, "rev-parse"];
    args.extend(specs.iter().map(String::as_str));
    if let Some(output) = kg::run(&args, None, 120) {
        let ids: Vec<_> = output.lines().collect();
        if ids.len() == batch.len() && ids.iter().all(|s| full_sha(s)) {
            resolved.extend(
                batch
                    .iter()
                    .copied()
                    .zip(ids.into_iter().map(str::to_owned)),
            );
            return;
        }
    }
    if batch.len() > 1 {
        let (left, right) = batch.split_at(batch.len() / 2);
        resolve_batch(abs, left, resolved);
        resolve_batch(abs, right, resolved);
    }
}

pub(super) fn read<'a>(
    abs: &str,
    ids: impl Iterator<Item = &'a str>,
) -> kg::store::Result<HashMap<String, Commit>> {
    let mut seen = HashSet::new();
    let ids: Vec<_> = ids.filter(|sha| seen.insert(*sha)).collect();
    let mut commits = HashMap::with_capacity(ids.len());
    for batch in ids.chunks(BATCH) {
        if !batch.iter().all(|sha| full_sha(sha)) {
            return Err(format!("invalid Git history id in {abs}").into());
        }
        let mut args = vec![
            "git",
            "-C",
            abs,
            "log",
            "--no-walk=unsorted",
            "--root",
            "--no-diff-merges",
            "--name-only",
            "--no-renames",
            "-z",
            "--no-color",
            "--no-notes",
            "--no-show-signature",
            "--format=%x00%H%x00%ct%x00%s",
        ];
        args.extend_from_slice(batch);
        args.push("--");
        let log =
            kg::run(&args, None, 120).ok_or_else(|| format!("cannot read Git history in {abs}"))?;
        parse(&log, &mut commits)?;
        if !batch.iter().all(|sha| commits.contains_key(*sha)) {
            return Err(format!("incomplete Git history in {abs}").into());
        }
    }
    Ok(commits)
}

// Each record starts with an empty field. Git separates the header from the
// first path with one newline. All other whitespace belongs to the filename.
fn parse(log: &str, commits: &mut HashMap<String, Commit>) -> kg::store::Result<()> {
    let mut fields = log.split_terminator('\0').peekable();
    while let Some(marker) = fields.next() {
        let sha = fields
            .next()
            .filter(|s| full_sha(s))
            .ok_or("missing commit SHA")?;
        let epoch = fields.next().ok_or("missing commit time")?.parse()?;
        let subject = fields
            .next()
            .ok_or("missing commit subject")?
            .trim()
            .to_owned();
        if !marker.is_empty() || commits.contains_key(sha) {
            return Err("unexpected Git record boundary".into());
        }
        let mut paths = Vec::new();
        while let Some(name) = fields.next_if(|s| !s.is_empty()) {
            let name = if paths.is_empty() {
                name.strip_prefix('\n')
                    .ok_or("missing Git path separator")?
            } else {
                name
            };
            paths.push(name.to_owned());
        }
        commits.insert(
            sha.to_owned(),
            Commit {
                epoch,
                subject,
                paths,
            },
        );
    }
    Ok(())
}
