//! The only reader of retired graph files. Commit declarations first so a
//! crash while stripping old metadata is safe to retry.
use super::{Claim, FIELDS, open};
use crate::kg::{
    self, Front, Paths, Raw,
    store::{self, Result},
};
use rusqlite::TransactionBehavior;
use serde_yaml::Value;
use std::fs;

fn declarations(fm: &Front) -> Result<Vec<Claim>> {
    let mut claims = Vec::new();
    for field in FIELDS {
        let Some(value) = fm.get(field) else {
            continue;
        };
        match *field {
            "edges" | "sources" | "links" | "commits" => {
                let Some(values) = value.as_sequence() else {
                    return Err(format!("invalid {field} list").into());
                };
                for v in values {
                    if v.is_mapping() || v.is_sequence() {
                        return Err(format!("invalid {field} value").into());
                    }
                    let raw = kg::page::scalar(v);
                    if *field == "edges" {
                        let Some((rel, target)) = raw.trim().split_once(char::is_whitespace) else {
                            return Err(format!("invalid edge {raw}").into());
                        };
                        claims.push(Claim::new(field, rel, target.trim()));
                    } else {
                        claims.push(Claim::new(field, "", &raw));
                    }
                }
            }
            "exemplar" => {
                let map = value.as_mapping().ok_or("invalid exemplar")?;
                if map
                    .keys()
                    .any(|k| !matches!(k.as_str(), Some("concepts" | "why")))
                {
                    return Err("unsupported exemplar field".into());
                }
                let concepts = value["concepts"]
                    .as_sequence()
                    .ok_or("missing exemplar concepts")?;
                for v in concepts {
                    claims.push(Claim::new(
                        "concepts",
                        "",
                        v.as_str().ok_or("invalid concept")?,
                    ));
                }
                claims.push(Claim::new(
                    "why",
                    "",
                    value["why"].as_str().ok_or("invalid exemplar reason")?,
                ));
            }
            _ if value.is_mapping() || value.is_sequence() => {
                return Err(format!("invalid {field}").into());
            }
            _ => claims.push(Claim::new(field, "", &kg::page::scalar(value))),
        }
    }
    Ok(claims)
}

// Preserve non-graph YAML, comments, formatting and the body verbatim. Check
// the result semantically before changing any page.
fn without_claims(fm: &Front) -> Result<String> {
    let mut skipping = false;
    let mut lines = Vec::new();
    for line in fm.block.split('\n') {
        if !line.starts_with(char::is_whitespace)
            && !line.starts_with(['#', '-'])
            && !line.is_empty()
        {
            skipping = line
                .split_once(':')
                .is_some_and(|(key, _)| FIELDS.contains(&key.trim()));
        }
        if !skipping || line.trim().is_empty() || line.trim_start().starts_with('#') {
            lines.push(line);
        }
    }
    let mut expected = fm.map.clone();
    for key in FIELDS {
        expected.remove(Value::String(key.to_string()));
    }
    let mut block = lines.join("\n");
    if expected.is_empty() {
        block.push_str("\n{}");
    }
    if serde_yaml::from_str::<Value>(&block)? != Value::Mapping(expected) {
        return Err("cannot safely remove relationship fields".into());
    }
    Ok(format!("---\n{block}\n---\n{}", fm.body))
}

pub fn migrate(paths: &Paths) -> Result<()> {
    let mut edits = Vec::new();
    for (_, _, path) in kg::wiki_pages(&paths.root) {
        let text = fs::read_to_string(&path)?;
        let fm = kg::frontmatter(&path);
        if !FIELDS.iter().any(|field| fm.get(field).is_some()) {
            if fm.map.is_empty()
                && fm.block.lines().any(|line| {
                    line.split_once(':')
                        .is_some_and(|(key, _)| FIELDS.contains(&key))
                })
            {
                return Err(format!("invalid frontmatter in {}", path.display()).into());
            }
            continue;
        }
        if path.is_symlink() || text != format!("---\n{}\n---\n{}", fm.block, fm.body) {
            return Err(format!("cannot safely edit {}", path.display()).into());
        }
        let claims = declarations(&fm).map_err(|e| format!("{}: {e}", path.display()))?;
        let id = paths.rel(&path);
        edits.push((path, text, without_claims(&fm)?, id, claims));
    }
    if edits.is_empty()
        && !paths.root.join(super::DATABASE).try_exists()?
        && !kg::load_raw(paths, "pages")?.edges.is_empty()
    {
        return Err("missing graph/claims.sqlite3, restore it before migrating".into());
    }
    let services = paths.graph().join("services.tsv");
    let mut db = open(paths, true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (_, _, _, id, claims) in &edits {
        for c in claims {
            c.insert(&tx, id)?;
        }
    }
    if services.try_exists()? {
        let text = fs::read_to_string(&services)?;
        let mut lines = text.lines();
        if lines.next() != Some("id\ttype\ttitle\tsummary") {
            return Err("invalid services header".into());
        }
        for line in lines {
            let parts: Vec<_> = line.split('\t').collect();
            let [id, "service", title, summary] = parts.as_slice() else {
                return Err("invalid service".into());
            };
            tx.execute(
                "INSERT INTO services VALUES (?,?,?) ON CONFLICT(id) DO NOTHING",
                (id, title, summary),
            )?;
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM services WHERE id=? AND title=? AND summary=?)",
                (id, title, summary),
                |r| r.get::<_, bool>(0),
            )? {
                return Err(format!("conflicting service {id}").into());
            }
        }
    }
    import_sources(paths)?;
    tx.commit()?;
    for (path, before, after, _, _) in &edits {
        if *before != fs::read_to_string(path)? {
            return Err(format!("{} changed during migration", path.display()).into());
        }
        kg::write_atomic(path, after.as_bytes())?;
    }
    println!("Migrated declarations from {} pages", edits.len());
    Ok(())
}

fn import_sources(paths: &Paths) -> Result<()> {
    let dir = paths.graph().join("raw");
    for name in crate::sare::fuse::SOURCES {
        let file = dir.join(format!("{name}.json"));
        if !file.try_exists()? {
            continue;
        }
        let raw: Raw = serde_json::from_slice(&fs::read(&file)?)?;
        if store::freshness(paths)?.contains_key(name) {
            if kg::load_raw(paths, name)? != raw {
                println!("Keeping existing SQLite snapshot for {name}");
            }
            continue;
        }
        let mut held = Vec::new();
        let old = dir.join("exemplars.tsv");
        if name == "git" && old.try_exists()? {
            let text = fs::read_to_string(old)?;
            for line in text.lines().skip(1) {
                let parts: Vec<_> = line.split('\t').collect();
                let [id, project, reason] = parts.as_slice() else {
                    return Err("invalid exemplar row".into());
                };
                held.push((id.to_string(), project.to_string(), reason.to_string()));
            }
        }
        store::replace_source(
            paths,
            name,
            &raw.extracted_at,
            &raw.nodes,
            &raw.edges,
            &held,
        )?;
        if kg::load_raw(paths, name)? != raw {
            return Err(format!("import verification failed for {name}").into());
        }
        println!(
            "Imported {name} ({} nodes, {} edges)",
            raw.nodes.len(),
            raw.edges.len()
        );
    }
    Ok(())
}
