//! Explicit concept vectors from the wiki's own vocabulary. A line linking
//! to a concept supplies alternate descriptions of it. Links are retrieval
//! hints only and can never supply a typed edge or a verification.
use super::{Connection, Hit, Result, Store};
use std::collections::{BTreeMap, BTreeSet};

fn terms(s: &str) -> BTreeSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|s| {
            s.len() > 1
                && !matches!(
                    s.as_str(),
                    "the"
                        | "and"
                        | "or"
                        | "to"
                        | "with"
                        | "how"
                        | "should"
                        | "we"
                        | "for"
                        | "of"
                        | "in"
                        | "on"
                        | "do"
                        | "is"
                        | "an"
                        | "can"
                        | "what"
                )
        })
        .take(64)
        .collect()
}

pub(super) fn rerank(
    db: &Connection,
    store: &Store,
    query: &str,
    hits: &mut BTreeMap<usize, Hit>,
) -> Result<()> {
    let q = terms(query);
    if q.is_empty() {
        return Ok(());
    }
    let mut scores = BTreeMap::<usize, f64>::new();
    let mut stmt = db.prepare("SELECT rowid,body FROM docs WHERE instr(body,'[[')>0")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let i = usize::try_from(row.get::<_, i64>(0)?)?;
        if store.nodes[i].kind != "concept" {
            continue;
        }
        let text: String = row.get(1)?;
        for line in text.lines().filter(|l| l.contains("[[")) {
            let words = terms(line);
            let overlap = q.intersection(&words).count();
            if overlap == 0 || (overlap == 1 && q.len() > 1) {
                continue;
            }
            let similarity = overlap as f64 / ((q.len() * words.len()) as f64).sqrt();
            for label in line.split("[[").skip(1).take(8) {
                let Some((id, _)) = label.split_once("]]") else {
                    continue;
                };
                if let Some(target) = store.idx(id)
                    && store.nodes[target].kind == "concept"
                {
                    let score = scores.entry(target).or_default();
                    *score = score.max(similarity);
                }
            }
        }
    }
    let mut ranked: Vec<_> = scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    for (rank, (i, score)) in ranked.into_iter().take(6).enumerate() {
        hits.entry(i)
            .or_default()
            .add("concept", rank, score * 1.25);
    }
    Ok(())
}
