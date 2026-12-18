//! Fuse three ranked lists by node ID. Page bodies never enter a durable index.
use super::agent::{Intent, Request};
use crate::ikusi::store::{NodeRec, Store};
use crate::kg::{
    Ontology, Paths, page,
    store::{Result, Snapshot},
    version,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::Path;

/// General search retained for callers using the original library API.
pub fn search(paths: &Paths, ont: &Ontology, query: &str, budget: usize) -> Result<String> {
    super::agent::search(paths, ont, query, budget)
}

const WIDTH: usize = 64;
const BODY_BYTES: usize = 64 * 1024;
const TOTAL_BYTES: usize = 32 * 1024 * 1024;
mod semantic;

#[derive(Default)]
struct Hit {
    score: f64,
    signals: Vec<&'static str>,
    snippet: String,
    from_body: bool,
    via: Option<usize>,
}

impl Hit {
    fn add(&mut self, signal: &'static str, rank: usize, weight: f64) {
        self.score += weight / (60.0 + rank as f64 + 1.0);
        self.signals.push(signal);
    }
}

fn clipped(s: &str, limit: usize) -> &str {
    &s[..s.floor_char_boundary(limit.min(s.len()))]
}

// Only open direct wiki children. Repository paths, symlinks, and special files
// supplied by graph rows are not searchable documents.
fn body(root: &Path, node: &NodeRec, remaining: &mut usize, limited: &mut bool) -> Vec<u8> {
    let Some((dir, name)) = node.path.split_once('/') else {
        return Vec::new();
    };
    if !page::WIKI_DIRS.contains(&(dir, node.kind.as_str()))
        || name.contains(['/', '\\'])
        || !name.ends_with(".md")
        || name.starts_with('_')
    {
        return Vec::new();
    }
    let path = root.join(&node.path);
    if !root.join(dir).symlink_metadata().is_ok_and(|m| m.is_dir())
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        *limited = true;
        return Vec::new();
    }
    let limit = BODY_BYTES.min(*remaining);
    let mut bytes = Vec::new();
    if limit == 0
        || std::fs::File::open(path)
            .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
            .is_err()
    {
        *limited = true;
        return Vec::new();
    }
    *limited |= bytes.len() > limit;
    bytes.truncate(limit);
    *remaining -= bytes.len();
    bytes
}

pub(super) struct Index {
    pub key: String,
    store: Store,
    db: Connection,
    fingerprints: Vec<String>,
}

impl Index {
    pub(super) fn new(
        paths: &Paths,
        ont: &Ontology,
        snapshot: Snapshot,
        key: String,
    ) -> Result<Self> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA temp_store=MEMORY; CREATE VIRTUAL TABLE docs USING fts5(title,summary,state,body);")?;
        Ok(Self {
            key,
            store: Store::from_snapshot(paths, ont, snapshot)?,
            db,
            fingerprints: Vec::new(),
        })
    }

    // Only the current session retains an index. Check the bounded bytes
    // themselves so edits, removals and changed scan coverage cannot be stale.
    fn refresh(&mut self) -> Result<bool> {
        let mut remaining = TOTAL_BYTES;
        let mut limited = false;
        let tx = self.db.transaction()?;
        let mut next = Vec::with_capacity(self.store.nodes.len());
        {
            let mut upsert = tx.prepare(
                "INSERT OR REPLACE INTO docs(rowid,title,summary,state,body) VALUES(?,?,?,?,?)",
            )?;
            for (i, n) in self.store.nodes.iter().enumerate() {
                let bytes = body(&self.store.root, n, &mut remaining, &mut limited);
                let hash = if bytes.is_empty() {
                    String::new()
                } else {
                    version::digest(&bytes)
                };
                if self.fingerprints.get(i) != Some(&hash) {
                    let text = if bytes.is_empty() {
                        String::new()
                    } else {
                        page::parse(String::from_utf8_lossy(&bytes).into_owned()).body
                    };
                    upsert.execute((
                        i64::try_from(i)?,
                        clipped(&n.title, 512),
                        clipped(&n.summary, 1024),
                        clipped(&n.state, 512),
                        text,
                    ))?;
                }
                next.push(hash);
            }
        }
        tx.commit()?;
        self.fingerprints = next;
        Ok(limited)
    }
}

fn lexical(db: &Connection, query: &str, hits: &mut BTreeMap<usize, Hit>) -> Result<()> {
    let terms: Vec<_> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .take(24)
        .map(|s| format!("\"{s}\""))
        .collect();
    if terms.is_empty() {
        return Err("query needs a letter or number".into());
    }
    let mut stmt = db.prepare(
        "SELECT rowid, snippet(docs,-1,'','',' … ',24), snippet(docs,3,'','',' … ',24)
        FROM docs WHERE docs MATCH ? ORDER BY bm25(docs,5,3,2,1),rowid LIMIT ?",
    )?;
    let mut rows = stmt.query((terms.join(" OR "), i64::try_from(WIDTH)?))?;
    let mut rank = 0;
    while let Some(row) = rows.next()? {
        let hit = hits
            .entry(usize::try_from(row.get::<_, i64>(0)?)?)
            .or_default();
        hit.add("fts", rank, 1.0);
        hit.snippet = row.get(1)?;
        hit.from_body = hit.snippet == row.get::<_, String>(2)?;
        rank += 1;
    }
    Ok(())
}

fn ranked(store: &Store, hits: &BTreeMap<usize, Hit>) -> Vec<usize> {
    let mut ids: Vec<_> = hits.keys().copied().collect();
    ids.sort_by(|a, b| {
        hits[b]
            .score
            .total_cmp(&hits[a].score)
            .then_with(|| store.nodes[*a].id.cmp(&store.nodes[*b].id))
    });
    ids
}

fn expand(store: &Store, hits: &mut BTreeMap<usize, Hit>) {
    let mut seen = HashSet::new();
    for seed in ranked(store, hits).into_iter().take(6) {
        if store.degree[seed] > 80 {
            continue;
        }
        for &idx in store.out[seed].iter().chain(&store.inb[seed]) {
            let e = &store.edges[idx];
            if store.deprecated.contains(&e.rel) {
                continue;
            }
            let other = if e.src == seed { e.dst } else { e.src };
            if !seen.insert(other) {
                continue;
            }
            let hit = hits.entry(other).or_default();
            let weight = match store.nodes[other].kind.as_str() {
                "decision" | "attempt" | "test" | "task" | "concept" => 0.98,
                _ => 0.55,
            };
            hit.add("graph", seen.len() - 1, weight);
            hit.via = Some(idx);
            if seen.len() >= WIDTH {
                return;
            }
        }
    }
}

impl Index {
    pub(super) fn search(&mut self, r: &Request) -> Result<(Vec<Value>, bool)> {
        let query = &r.query;
        let limited = self.refresh()?;
        let normalized = query.to_lowercase();
        let store = &self.store;
        let mut hits = BTreeMap::new();
        lexical(&self.db, query, &mut hits)?;
        if r.semantic {
            semantic::rerank(&self.db, store, query, &mut hits)?;
        }
        for (rank, (idx, _)) in store.search(query, &[], WIDTH).into_iter().enumerate() {
            // Long file paths can match every word as a scattered subsequence.
            // Keep typo recovery, but rank literal hits and their evidence first.
            let n = &store.nodes[idx];
            let fields = format!("{} {} {}", n.id, n.title, n.summary).to_lowercase();
            let literal = normalized.split_whitespace().all(|t| fields.contains(t));
            hits.entry(idx)
                .or_default()
                .add("ikusi", rank, if literal { 1.0 } else { 0.25 });
        }
        if let Some(idx) = store.idx(query.trim()) {
            hits.entry(idx).or_default().add("exact", 0, 3.0);
        }
        expand(store, &mut hits);
        hits.retain(|i, _| {
            let kind = store.nodes[*i].kind.as_str();
            match r.intent {
                Intent::Guidance => kind == "concept",
                Intent::Decision => kind == "decision",
                Intent::Verification => matches!(kind, "test" | "commit"),
                _ => true,
            }
        });
        for (&i, h) in &mut hits {
            let n = &store.nodes[i];
            if n.kind == "decision" {
                if let Some(&edge) = store.inb[i]
                    .iter()
                    .find(|&&j| store.edges[j].rel == "SUPERSEDES")
                {
                    h.score *= 0.1;
                    h.via = Some(edge);
                    h.signals.push("superseded");
                } else if n.status == "superseded" || n.status == "rejected" {
                    h.score *= 0.1;
                }
            }
            if (r.intent == Intent::Debugging && n.kind == "attempt")
                || (r.intent == Intent::Planning && n.status == "blocked")
                || (r.intent == Intent::Implementation
                    && store.out[i]
                        .iter()
                        .any(|&j| store.edges[j].rel == "EXEMPLIFIES"))
            {
                h.add("intent", 0, 0.65);
            }
        }
        let mut items = Vec::new();
        for i in ranked(store, &hits) {
            let n = &store.nodes[i];
            let h = &hits[&i];
            let mut item =
                json!({"id":n.id,"kind":n.kind,"title":clipped(&n.title,180),"signals":h.signals});
            for (key, value) in [
                ("path", &n.path),
                ("url", &n.url),
                ("summary", &n.summary),
                ("state", &n.state),
                ("status", &n.status),
                ("updated", &n.updated),
                ("snippet", &h.snippet),
            ] {
                if !value.is_empty()
                    && (key != "snippet" || (value != &n.title && value != &n.summary))
                {
                    item[key] = json!(clipped(value, 320));
                }
            }
            if item.get("snippet").is_some() {
                item["snippet_source"] = json!(if h.from_body {
                    "local_markdown"
                } else {
                    "publication"
                });
            }
            if let Some(idx) = h.via {
                let e = &store.edges[idx];
                item["via"] = json!({"src":store.nodes[e.src].id,"rel":e.rel,"dst":store.nodes[e.dst].id,
                 "provenance":e.prov,"evidence":clipped(&e.evidence,180),"since":e.since,"confidence":e.conf});
            }
            items.push(item);
        }
        Ok((items, limited))
    }
}
