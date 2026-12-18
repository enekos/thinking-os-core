//! Indexed point and adjacency reads over one publication transaction.
use super::Request;
use crate::kg::store::Result;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

fn clip(text: &str) -> &str {
    &text[..text.floor_char_boundary(text.len().min(280))]
}

fn node(stmt: &mut rusqlite::Statement<'_>, id: &str) -> Result<Option<Value>> {
    Ok(stmt
        .query_row([id], |row| {
            let mut n = json!({"id":id});
            for (i, key) in [
                "kind", "title", "status", "state", "updated", "summary", "path", "url",
            ]
            .iter()
            .enumerate()
            {
                let s: String = row.get(i)?;
                if !s.is_empty() {
                    n[*key] = json!(clip(&s));
                }
            }
            Ok(n)
        })
        .optional()?)
}

fn section(rel: &str) -> (u8, &'static str) {
    match rel {
        "ATTEMPTS" => (0, "rejections"),
        "SUPERSEDES" | "DECIDES" | "AFFECTS" => (1, "decisions"),
        "VERIFIES" | "TESTS" => (2, "tests"),
        "EXEMPLIFIES" | "APPLIES_TO" | "EVIDENCED_BY" => (3, "guidance"),
        "BLOCKS" | "DEPENDS_ON" => (4, "dependencies"),
        "IMPLEMENTS" | "TOUCHES" => (5, "implementation"),
        "CONTAINS" => (7, "files"),
        _ => (6, "context"),
    }
}

// A shared path must not pull in every other commit that touched it.
// Walk toward evidence, never back out into unrelated tasks.
fn include_in_brief(rel: &str, depth: usize, outbound: bool) -> bool {
    if depth == 1 {
        return !matches!(rel, "MENTIONS" | "CONTAINS");
    }
    match rel {
        "TOUCHES" | "EVIDENCED_BY" | "DEPENDS_ON" => outbound,
        "SUPERSEDES" | "DECIDES" | "AFFECTS" | "APPLIES_TO" | "EXEMPLIFIES" | "BLOCKS" => !outbound,
        "TESTS" | "VERIFIES" => !outbound && depth == 2,
        _ => false,
    }
}

pub(super) fn neighborhood(db: &Connection, r: &Request, meta: &mut Value) -> Result<Vec<Value>> {
    let brief = r.command == "brief";
    let inbound = r.command == "why";
    let mut lookup = db
        .prepare("SELECT type,title,status,state,updated,summary,path,url FROM nodes WHERE id=?")?;
    let mut inbound_edges =
        db.prepare("SELECT rowid,src,rel,dst,since,prov,conf,evidence FROM edges WHERE dst=?")?;
    let mut outbound_edges =
        db.prepare("SELECT rowid,src,rel,dst,since,prov,conf,evidence FROM edges WHERE src=?")?;
    let root =
        node(&mut lookup, &r.query)?.ok_or("unknown node ID, use sare context to find it")?;
    if brief && root["kind"] != "task" {
        return Err("expected a task ID for brief".into());
    }
    meta["node"] = root;
    let depth = if inbound {
        1
    } else if brief {
        3
    } else {
        r.depth
    };
    let mut queue = BTreeSet::from([r.query.clone()]);
    let mut reached = HashSet::from([r.query.clone()]);
    let mut visited = HashSet::new();
    let mut superseded =
        db.prepare("SELECT src FROM edges WHERE dst=? AND rel='SUPERSEDES' ORDER BY src")?;
    let mut records = Vec::new();
    let mut described = HashSet::new();
    let mut also_verified =
        db.prepare("SELECT 1 FROM edges WHERE src=? AND rel='VERIFIES' AND dst=?")?;
    // Row IDs are unique within this read transaction. Visit both directions
    // but keep each directed edge exactly once, at its minimum distance.
    for d in 1..=depth {
        if queue.is_empty() {
            break;
        }
        let mut next = BTreeSet::new();
        for id in queue {
            for stmt in [&mut inbound_edges, &mut outbound_edges]
                .into_iter()
                .take(if inbound { 1 } else { 2 })
            {
                let mut rows = stmt.query([&id])?;
                while let Some(row) = rows.next()? {
                    let rel: String = row.get(2)?;
                    let src: String = row.get(1)?;
                    let dst: String = row.get(3)?;
                    if brief && !include_in_brief(&rel, d, id == src) {
                        continue;
                    }
                    if brief && rel == "TESTS" && also_verified.exists((&src, &dst))? {
                        continue;
                    }
                    if !visited.insert(row.get::<_, i64>(0)?) {
                        continue;
                    }
                    let other = if src == id { &dst } else { &src };
                    if reached.insert(other.clone()) && d < depth {
                        next.insert(other.clone());
                    }
                    let (priority, group) = section(&rel);
                    let mut edge = json!({"src":src,"rel":rel,"dst":dst,"depth":d,"section":group,
                        "since":row.get::<_,String>(4)?,"provenance":row.get::<_,String>(5)?,
                        "confidence":row.get::<_,f64>(6)?,"evidence":clip(&row.get::<_,String>(7)?)});
                    // A path ID already names its repository and file. Shared nodes
                    // need their full metadata only once in the task packet.
                    if brief && rel != "TOUCHES" && described.insert(other.clone()) {
                        edge["node"] = node(&mut lookup, other)?.ok_or("dangling edge")?;
                        if edge["node"]["kind"] == "decision" {
                            let replacements = superseded
                                .query_map([other], |row| row.get::<_, String>(0))?
                                .collect::<rusqlite::Result<Vec<_>>>()?;
                            if !replacements.is_empty() {
                                edge["node"]["superseded_by"] = json!(replacements);
                            }
                        }
                        if rel == "SUPERSEDES" {
                            edge["superseded"] = json!(dst);
                        }
                    }
                    let order = if brief {
                        (priority, d)
                    } else {
                        (d as u8, priority as usize)
                    };
                    records.push(((order, rel, src, dst), edge));
                }
            }
        }
        queue = next;
    }
    meta["reached"] = json!(reached.len());
    if brief {
        meta["coverage"] = json!({"attempts":records.iter().any(|(_,v)|v["rel"]=="ATTEMPTS"),
            "commit_evidence":records.iter().any(|(_,v)|v["rel"]=="VERIFIES" && v["dst"].as_str().is_some_and(|s|s.starts_with("commit:")))});
    }
    records.sort_by(|a, b| a.0.cmp(&b.0));
    if brief {
        // Give each section a turn before filling the page with more paths.
        let mut counts = [0usize; 8];
        for ((order, ..), _) in &mut records {
            let count = &mut counts[usize::from(order.0)];
            order.1 = *count;
            *count += 1;
        }
        records.sort_by_key(|((order, ..), _)| (order.1, order.0));
    }
    Ok(records.into_iter().map(|(_, v)| v).collect())
}

/// Check a specific published relationship. This result never authorizes
/// an action. Test success is reserved for the commit verifier below.
pub(super) fn claim(db: &Connection, r: &Request, meta: &mut Value) -> Result<Vec<Value>> {
    let (Some(rel), Some(target), None) = (&r.relation, &r.target, &r.repo) else {
        return Err("supply both --relation and --target, without --repo".into());
    };
    if !matches!(
        rel.as_str(),
        "DECIDES"
            | "SUPERSEDES"
            | "ATTEMPTS"
            | "EXEMPLIFIES"
            | "EVIDENCED_BY"
            | "IMPLEMENTS"
            | "TOUCHES"
            | "BLOCKS"
            | "DEPENDS_ON"
            | "APPLIES_TO"
    ) {
        return Err(
            "unsupported relationship, use verify commit:REPO@SHA for test evidence".into(),
        );
    }
    let evidence = db
        .query_row(
            "SELECT since,prov,conf,evidence FROM edges WHERE src=? AND rel=? AND dst=?",
            (&r.query, rel, target),
            |row| {
                Ok(json!({
                    "src":r.query,"rel":rel,"dst":target,"since":row.get::<_,String>(0)?,
                    "provenance": row.get::<_,String>(1)?,"confidence":row.get::<_,f64>(2)?,
                    "evidence":clip(&row.get::<_,String>(3)?)
                }))
            },
        )
        .optional()?;
    meta["recorded"] = json!(evidence.is_some());
    if rel == "DECIDES" {
        let superseded = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM edges WHERE rel='SUPERSEDES' AND dst=?)",
            [&r.query],
            |row| row.get::<_, bool>(0),
        )?;
        meta["superseded"] = json!(superseded);
    }
    Ok(evidence.into_iter().collect())
}

/// Only tests recorded at the resolved commit can prove a passing execution.
/// A task-level result, TESTS alone and a prefix collision are never proof.
pub(super) fn verify(db: &Connection, r: &Request, meta: &mut Value) -> Result<Vec<Value>> {
    let (repo, sha) = match (
        &r.repo,
        r.query
            .strip_prefix("commit:")
            .and_then(|id| id.rsplit_once('@')),
    ) {
        (Some(repo), None) => (repo.as_str(), r.query.as_str()),
        (None, Some(pair)) => pair,
        _ => return Err("use verify commit:REPO@SHA or verify SHA --repo REPO".into()),
    };
    if repo.is_empty()
        || !(7..=64).contains(&sha.len())
        || !sha.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("expected a repository and 7..64 hexadecimal characters".into());
    }
    let prefix = format!("commit:{repo}@{}", sha.to_ascii_lowercase());
    let mut stmt = db.prepare(
        "SELECT id FROM nodes WHERE type='commit' AND id>=? AND id<? ORDER BY id LIMIT 2",
    )?;
    let ids = stmt
        .query_map((&prefix, format!("{prefix}g")), |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    meta["verified"] = json!(false);
    let id = match ids.as_slice() {
        [] => {
            meta["reason"] = json!("unknown_commit");
            return Ok(vec![]);
        }
        [id] => id,
        _ => {
            meta["reason"] = json!("ambiguous_commit");
            return Ok(vec![]);
        }
    };
    let (owner, full) = id.rsplit_once('@').ok_or("invalid commit ID")?;
    if owner != format!("commit:{repo}") {
        return Err("invalid commit scope".into());
    }
    if !matches!(full.len(), 40 | 64) || !full.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("commit has no full SHA".into());
    }
    meta["commit"] = json!(id);
    let mut stmt = db.prepare(
        "SELECT t.id,t.status,t.state,t.updated,e.rel,e.prov,e.evidence
        FROM edges e JOIN nodes t ON t.id=e.src AND t.type='test'
        WHERE e.dst=? AND e.rel IN ('VERIFIES','TESTS')
        AND (e.rel='VERIFIES' OR NOT EXISTS (
            SELECT 1 FROM edges v WHERE v.src=e.src AND v.dst=e.dst AND v.rel='VERIFIES'
        ))
        ORDER BY t.updated DESC,t.id",
    )?;
    let mut rows = stmt.query([id])?;
    let mut tests = Vec::new();
    let mut passed = 0;
    while let Some(row) = rows.next()? {
        let status: String = row.get(1)?;
        let state: String = row.get(2)?;
        let rel: String = row.get(4)?;
        let pass = rel == "VERIFIES" && status == "passed" && state.starts_with("exit 0 · ");
        if pass {
            passed += 1;
        }
        tests.push(json!({"src":row.get::<_,String>(0)?,"rel":rel,"dst":id,"status":status,"state":clip(&state),
            "updated":row.get::<_,String>(3)?,"provenance":row.get::<_,String>(5)?,"evidence":clip(&row.get::<_,String>(6)?),"passing":pass}));
    }
    meta["passing"] = json!(passed);
    meta["other_executions"] = json!(tests.len() - passed);
    meta["verified"] = json!(passed > 0);
    meta["mixed_results"] = json!(passed > 0 && passed < tests.len());
    if passed == 0 {
        meta["reason"] = json!("no_passing_evidence");
    }
    Ok(tests)
}
