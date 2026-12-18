//! Rebuildable metadata in graph.sqlite3. Hash inputs separately from observation
//! clocks. Refreshing a source advances its freshness even on a content hit.
use super::{
    Node, Ontology, Paths, Row,
    store::{self, Result},
};
use rusqlite::{Connection, OptionalExtension};
use sutegi::crypto::{hex, sha256};

pub(crate) fn digest(bytes: &[u8]) -> String {
    hex(&sha256(bytes))
}

pub(crate) fn fingerprint(value: impl serde::Serialize) -> Result<String> {
    Ok(digest(&serde_json::to_vec(&value)?))
}

pub(crate) fn ensure(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS source_versions(
        name TEXT PRIMARY KEY REFERENCES sources(name) ON DELETE CASCADE,
        digest TEXT NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS build_versions(
        stage TEXT PRIMARY KEY, inputs TEXT NOT NULL, output TEXT NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS page_cache(
        path TEXT PRIMARY KEY, inputs TEXT NOT NULL, projection TEXT NOT NULL
    ) STRICT;",
    )?;
    Ok(())
}

pub(crate) fn output(db: &Connection, stage: &str, inputs: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT output FROM build_versions WHERE stage=? AND inputs=?",
            (stage, inputs),
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn record(db: &Connection, stage: &str, inputs: &str, output: &str) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO build_versions VALUES(?,?,?)",
        (stage, inputs, output),
    )?;
    Ok(())
}

fn versions(db: &Connection) -> Result<Row> {
    Ok(db.prepare("SELECT name,coalesce(digest,'legacy') FROM sources LEFT JOIN source_versions USING(name) ORDER BY name")?
        .query_map([], |r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn fusion_inputs(db: &Connection, ont: &Ontology, services: &[Node]) -> Result<String> {
    // On equal PR timestamps, only the order of the two observations matters.
    let watcher_wins: bool = db.query_row(
        "SELECT COALESCE(
        (SELECT extracted_at FROM sources WHERE name='watch') >=
        (SELECT extracted_at FROM sources WHERE name='github'),0)",
        [],
        |r| r.get(0),
    )?;
    let newer: Vec<String> = if db.table_exists(None, "github_scopes")? {
        db.prepare(
            "SELECT repo FROM github_scopes WHERE last_success >
            (SELECT extracted_at FROM sources WHERE name='watch') ORDER BY repo",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?
    } else {
        Vec::new()
    };
    fingerprint((
        "fusion-v1",
        versions(db)?,
        ont,
        services,
        watcher_wins,
        newer,
    ))
}

pub(crate) fn pending(db: &Connection, paths: &Paths, ont: &Ontology) -> Result<Option<bool>> {
    if !db.table_exists(None, "build_versions")? {
        return Ok(None);
    }
    let inputs = fusion_inputs(db, ont, &super::claims::Claims::load(paths)?.services)?;
    Ok(Some(
        output(db, "fusion", &inputs)?.as_ref() != Some(&store::revision(db)?),
    ))
}

pub(crate) fn status(paths: &Paths) -> Result<serde_json::Value> {
    let mut db = store::reader(&paths.root)?;
    let tx = db.transaction()?;
    if !tx.table_exists(None, "build_versions")? {
        return Ok(serde_json::Value::Null);
    }
    let ont = Ontology::load(&paths.ontology())?;
    let pending_fusion = pending(&tx, paths, &ont)?;
    let revision = store::revision(&tx)?;
    let mut stale = Vec::new();
    for name in ["work", "projects", "health"] {
        let key = view_inputs(
            name,
            &revision,
            paths.me().as_deref(),
            crate::clock::today_days(),
            &ont,
        )?;
        if !matches_file(&tx, name, &key, &paths.views().join(format!("{name}.md")))? {
            stale.push(name);
        }
    }
    Ok(
        serde_json::json!({"stale_views":stale,"revision":revision,"sources":versions(&tx)?,
        "pending_fusion": pending_fusion}),
    )
}

pub(crate) fn view_inputs(
    name: &str,
    revision: &str,
    me: Option<&str>,
    today: i64,
    ont: &Ontology,
) -> Result<String> {
    let dated = matches!(name, "health" | "projects");
    fingerprint((
        "view-v1",
        name,
        revision,
        (name == "work").then_some(me),
        dated.then_some((today, ont)),
    ))
}

pub(crate) fn matches_file(
    db: &Connection,
    name: &str,
    key: &str,
    path: &std::path::Path,
) -> Result<bool> {
    let Some(expected) = output(db, name, key)? else {
        return Ok(false);
    };
    let Ok(file) = std::fs::File::open(path) else {
        return Ok(false);
    };
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    Ok(digest(&bytes) == expected)
}
