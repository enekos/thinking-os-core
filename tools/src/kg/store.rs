//! Per-wiki source snapshots and the last successfully published graph.
//! A writer replaces one source or the entire publication in one transaction.
use super::{Edge, Node, Paths, Raw, Row};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::fs::{self, File};
use std::path::Path;
use std::time::Duration;

pub const DATABASE: &str = "graph/graph.sqlite3";
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn connect(path: &Path, flags: OpenFlags) -> Result<Connection> {
    let db = Connection::open_with_flags(path, flags)?;
    db.busy_timeout(Duration::from_secs(8))?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

fn check(db: &Connection) -> Result<()> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version != 1 {
        return Err(format!("unsupported graph database version {version}").into());
    }
    db.prepare("SELECT revision FROM publication")?;
    Ok(())
}

pub(crate) fn reader(root: &Path) -> Result<Connection> {
    let path = root.join(DATABASE);
    if !path.try_exists()? {
        return Err("graph missing, run sare build first".into());
    }
    let db = connect(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    check(&db)?;
    Ok(db)
}

pub(crate) fn writer(paths: &Paths) -> Result<Connection> {
    fs::create_dir_all(paths.graph())?;
    let path = paths.root.join(DATABASE);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
    if !path.try_exists()? {
        // Publish the initialized file without replacing a concurrent first write.
        let tmp = path.with_extension(format!("sqlite3-init-{}", std::process::id()));
        let mut options = File::options();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&tmp)?;
        let result = (|| -> Result<()> {
            let db = connect(&tmp, flags)?;
            db.execute_batch(include_str!("schema.sql"))?;
            drop(db);
            match fs::hard_link(&tmp, &path) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
            Ok(())
        })();
        fs::remove_file(tmp)?;
        result?;
    }
    let db = connect(&path, flags)?;
    check(&db)?;
    super::version::ensure(&db)?;
    Ok(db)
}

pub fn dump_raw(paths: &Paths, name: &str, nodes: &[Node], edges: &[Edge]) -> Result<()> {
    replace_source(paths, name, &crate::clock::stamp(), nodes, edges, &[])
}

pub(crate) fn replace_source(
    paths: &Paths,
    name: &str,
    stamp: &str,
    nodes: &[Node],
    edges: &[Edge],
    held: &[(String, String, String)],
) -> Result<()> {
    let mut db = writer(paths)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    write_source(&tx, name, stamp, nodes, edges, held)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn write_source(
    tx: &rusqlite::Transaction<'_>,
    name: &str,
    stamp: &str,
    nodes: &[Node],
    edges: &[Edge],
    held: &[(String, String, String)],
) -> Result<()> {
    let digest = super::version::fingerprint((nodes, edges, held))?;
    if tx.execute(
        "UPDATE sources SET extracted_at=? WHERE name=? AND EXISTS(
          SELECT 1 FROM source_versions WHERE name=? AND digest=?)",
        (stamp, name, name, &digest),
    )? == 1
    {
        return Ok(());
    }
    tx.execute("DELETE FROM sources WHERE name=?", [name])?;
    tx.execute("INSERT INTO sources VALUES (?,?)", (name, stamp))?;
    tx.execute("INSERT INTO source_versions VALUES (?,?)", (name, digest))?;
    {
        let mut insert = tx.prepare("INSERT INTO raw_nodes VALUES (?,?,?,?,?,?,?,?,?,?)")?;
        for n in nodes {
            insert.execute(params![
                name, n.id, n.kind, n.title, n.summary, n.status, n.state, n.updated, n.path, n.url
            ])?;
        }
        let mut insert = tx.prepare("INSERT INTO raw_edges VALUES (?,?,?,?,?,?,?,?)")?;
        for e in edges {
            insert.execute(params![
                name, e.src, e.rel, e.dst, e.since, e.prov, e.conf, e.evidence
            ])?;
        }
        if name == "git" {
            tx.execute("DELETE FROM exemplars_held", [])?;
            let mut insert = tx.prepare("INSERT INTO exemplars_held VALUES (?,?,?)")?;
            for (id, project, reason) in held {
                insert.execute((id, project, reason))?;
            }
        }
    }
    Ok(())
}

pub fn load_raw(paths: &Paths, name: &str) -> Result<Raw> {
    if !paths.root.join(DATABASE).try_exists()? {
        return Ok(Raw::default());
    }
    let mut db = reader(&paths.root)?;
    let tx = db.transaction()?;
    source(&tx, name)
}

pub(crate) fn source(db: &Connection, name: &str) -> Result<Raw> {
    let Some(extracted_at) = db
        .query_row(
            "SELECT extracted_at FROM sources WHERE name=?",
            [name],
            |r| r.get(0),
        )
        .optional()?
    else {
        return Ok(Raw::default());
    };
    let mut nodes_stmt = db.prepare(
        "SELECT id,type,title,summary,status,state,updated,path,url
         FROM raw_nodes WHERE source=? ORDER BY rowid",
    )?;
    let nodes = nodes_stmt
        .query_map([name], |r| {
            Ok(Node {
                id: r.get(0)?,
                kind: r.get(1)?,
                title: r.get(2)?,
                summary: r.get(3)?,
                status: r.get(4)?,
                state: r.get(5)?,
                updated: r.get(6)?,
                path: r.get(7)?,
                url: r.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut edges_stmt = db.prepare(
        "SELECT src,rel,dst,since,prov,conf,evidence
         FROM raw_edges WHERE source=? ORDER BY rowid",
    )?;
    let edges = edges_stmt
        .query_map([name], |r| {
            Ok(Edge {
                src: r.get(0)?,
                rel: r.get(1)?,
                dst: r.get(2)?,
                since: r.get(3)?,
                prov: r.get(4)?,
                conf: r.get(5)?,
                evidence: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Raw {
        extracted_at,
        nodes,
        edges,
    })
}

pub(crate) fn freshness(paths: &Paths) -> Result<Row> {
    if !paths.root.join(DATABASE).try_exists()? {
        return Ok(Row::new());
    }
    let db = reader(&paths.root)?;
    Ok(db
        .prepare("SELECT name,extracted_at FROM sources")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn publish<'a>(
    tx: &rusqlite::Transaction<'_>,
    nodes: impl Iterator<Item = &'a Node>,
    edges: impl Iterator<Item = &'a Edge>,
    rejected: &[(Edge, String)],
) -> Result<()> {
    tx.execute_batch("DELETE FROM edges; DELETE FROM nodes; DELETE FROM rejected;")?;
    let mut node = tx.prepare("INSERT INTO nodes VALUES (?,?,?,?,?,?,?,?,?)")?;
    for n in nodes {
        node.execute(params![
            n.id,
            n.kind,
            n.title,
            n.summary,
            n.status,
            n.state.trim_end(),
            n.updated,
            n.path,
            n.url
        ])?;
    }
    let mut edge = tx.prepare("INSERT INTO edges VALUES (?,?,?,?,?,?,?)")?;
    for e in edges {
        edge.execute(params![
            e.src, e.rel, e.dst, e.since, e.prov, e.conf, e.evidence
        ])?;
    }
    let mut reject = tx.prepare("INSERT INTO rejected VALUES (?,?,?,?,?,?,?,?)")?;
    for (e, reason) in rejected {
        reject.execute(params![
            e.src, e.rel, e.dst, e.since, e.prov, e.conf, e.evidence, reason
        ])?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO publication VALUES (1,lower(hex(randomblob(16))))",
        [],
    )?;
    Ok(())
}

pub struct Snapshot {
    pub revision: String,
    pub nodes: Vec<Row>,
    pub edges: Vec<Row>,
    pub rejected: Vec<Row>,
    pub held: Vec<Row>,
}

pub(crate) fn search_snapshot(
    db: &Connection,
    kinds: &[&str],
    relations: &[&str],
) -> Result<Snapshot> {
    let select = |sql: &str, column: &str, values: &[&str], order: &str| {
        let filter = if values.is_empty() {
            String::new()
        } else {
            format!(" WHERE {column} IN (SELECT value FROM json_each(?1))")
        };
        let mut stmt = db.prepare(&format!("{sql}{filter} ORDER BY {order}"))?;
        if !values.is_empty() {
            stmt.raw_bind_parameter(1, serde_json::to_string(values)?)?;
        }
        collect_rows(&mut stmt)
    };
    Ok(Snapshot {
        revision: revision(db)?,
        nodes: select("SELECT * FROM nodes", "type", kinds, "type,id")?,
        edges: select(
            "SELECT src,rel,dst,since,prov,printf('%.2f',conf) AS conf,evidence FROM edges",
            "rel",
            relations,
            "rel,src,dst",
        )?,
        rejected: Vec::new(),
        held: Vec::new(),
    })
}

fn rows(db: &Connection, sql: &str) -> Result<Vec<Row>> {
    let mut stmt = db.prepare(sql)?;
    collect_rows(&mut stmt)
}

fn collect_rows(stmt: &mut rusqlite::Statement<'_>) -> Result<Vec<Row>> {
    let cols: Vec<_> = stmt.column_names().map(str::to_owned).collect();
    let mut cursor = stmt.raw_query();
    let mut rows = Vec::new();
    while let Some(row) = cursor.next()? {
        rows.push(
            cols.iter()
                .enumerate()
                .map(|(i, k)| Ok((k.clone(), row.get(i)?)))
                .collect::<rusqlite::Result<_>>()?,
        );
    }
    Ok(rows)
}

pub(crate) fn revision(db: &Connection) -> Result<String> {
    db.query_row("SELECT revision FROM publication WHERE slot=1", [], |r| {
        r.get(0)
    })
    .optional()?
    .ok_or_else(|| "no published graph yet, run `sare build`".into())
}

pub(crate) fn current_revision(paths: &Paths) -> Result<String> {
    revision(&reader(&paths.root)?)
}

pub fn snapshot(paths: &Paths) -> Result<Snapshot> {
    let mut db = reader(&paths.root)?;
    let tx = db.transaction()?;
    Ok(Snapshot {
        revision: revision(&tx)?,
        nodes: rows(&tx, "SELECT * FROM nodes ORDER BY type,id")?,
        edges: rows(
            &tx,
            "SELECT src,rel,dst,since,prov,printf('%.2f',conf) AS conf,evidence FROM edges ORDER BY rel,src,dst",
        )?,
        rejected: rows(
            &tx,
            "SELECT src,rel,dst,since,prov,printf('%.2f',conf) AS conf,evidence,reason FROM rejected ORDER BY rowid",
        )?,
        held: rows(&tx, "SELECT * FROM exemplars_held ORDER BY id")?,
    })
}
