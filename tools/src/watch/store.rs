//! SQLite owns the event history, the diff baseline and undelivered output.
//! Only a PollWriter may advance the baseline. Its process lock is held across
//! the fetch, but SQLite transactions never span remote or filesystem calls.
use super::events::{Event, Kind};
use super::model::Snapshot;
use super::{github_issues, graph, proposals};
use crate::kg::{self, Paths};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params, params_from_iter};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::Path;
use std::time::Duration;

pub const DATABASE: &str = "graph/events.sqlite3";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn configure(db: &Connection) -> Result<()> {
    db.busy_timeout(Duration::from_secs(3))?;
    db.pragma_update(None, "foreign_keys", true)?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version != 1 {
        return Err(format!("unsupported event database version {version}").into());
    }
    Ok(())
}

fn reader(root: &Path) -> Result<Option<Connection>> {
    let path = root.join(DATABASE);
    if !path.try_exists()? {
        return Ok(None);
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    configure(&db)?;
    Ok(Some(db))
}

fn checkpoint(db: &Connection) -> Result<Option<Snapshot>> {
    let json: Option<String> = db
        .query_row(
            "SELECT snapshot_json FROM watch_state WHERE slot=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    match json {
        Some(text) => Ok(Some(serde_json::from_str(&text)?)),
        None if db.query_row("SELECT EXISTS(SELECT 1 FROM events)", [], |r| {
            r.get::<_, bool>(0)
        })? =>
        {
            Err("event history has no checkpoint".into())
        }
        None => Ok(None),
    }
}

pub fn snapshot(root: &Path) -> Result<Option<Snapshot>> {
    match reader(root)? {
        Some(db) => checkpoint(&db),
        None => Ok(None),
    }
}

pub struct Entry {
    pub ts: String,
    pub kind: String,
    pub subject: String,
    pub detail: String,
}

/// Query newest first for the limit, then display that window chronologically.
pub fn recent(
    root: &Path,
    kind: Option<Kind>,
    since: Option<&str>,
    subject: Option<&str>,
    limit: u32,
) -> Result<Vec<Entry>> {
    let Some(db) = reader(root)? else {
        return Ok(Vec::new());
    };
    let mut sql = String::from("SELECT observed_at,kind,subject_id,detail FROM events WHERE 1");
    let mut values: Vec<&dyn rusqlite::ToSql> = Vec::new();
    let tag = kind.map(Kind::tag);
    if tag.is_some() {
        sql.push_str(" AND kind=?");
        values.push(&tag);
    }
    if since.is_some() {
        sql.push_str(" AND observed_at>=?");
        values.push(&since);
    }
    if subject.is_some() {
        sql.push_str(" AND subject_id=?");
        values.push(&subject);
    }
    sql.push_str(" ORDER BY observed_at DESC,id DESC LIMIT ?");
    values.push(&limit);
    let mut statement = db.prepare(&sql)?;
    let mut entries = statement
        .query_map(params_from_iter(values), |row| {
            Ok(Entry {
                ts: row.get(0)?,
                kind: row.get(1)?,
                subject: row.get(2)?,
                detail: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    entries.reverse();
    Ok(entries)
}

pub(super) struct PollWriter {
    db: Connection,
    _lock: File,
}

impl PollWriter {
    pub fn acquire(root: &Path) -> Result<Self> {
        fs::create_dir_all(root.join("graph"))?;
        let lock = File::options()
            .create(true)
            .append(true)
            .open(root.join(format!("{DATABASE}.lock")))?;
        lock.try_lock()
            .map_err(|e| format!("cannot acquire poll lock (another poll may be running): {e}"))?;
        let path = root.join(DATABASE);
        if !path.try_exists()? {
            // Publish a fully initialized file. A failed initialization cannot
            // strand an empty database or expose version zero to a reader.
            let tmp = root.join(format!("{DATABASE}-init"));
            let mut opts = File::options();
            opts.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            if tmp.try_exists()? {
                fs::remove_file(&tmp)?;
            }
            opts.open(&tmp)?;
            {
                let mut initial = Connection::open(&tmp)?;
                let tx = initial.transaction()?;
                tx.execute_batch(include_str!("schema.sql"))?;
                tx.commit()?;
            }
            fs::rename(tmp, &path)?;
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        configure(&db)?;
        Ok(Self { db, _lock: lock })
    }

    pub fn baseline(&self) -> Result<Snapshot> {
        Ok(checkpoint(&self.db)?.unwrap_or_default())
    }

    pub fn commit(
        &mut self,
        snap: &Snapshot,
        events: &[Event],
        index: &graph::Index,
        fresh_prs: bool,
        fresh_issues: bool,
    ) -> Result<()> {
        let json = serde_json::to_string(snap)?;
        let tx = self.db.transaction()?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO events(observed_at,source,kind,subject_id,scope_id,title,url,detail)
                 VALUES (?,?,?,?,NULLIF(?,''),?,?,?)",
            )?;
            let mut link = tx.prepare(
                "INSERT INTO event_issues(event_id,issue_id,evidence,state) VALUES (?,?,?,?)",
            )?;
            let mut queue =
                tx.prepare("INSERT INTO pending_proposals(event_id,body) VALUES (?,?)")?;
            for e in events {
                let id = insert.insert(params![
                    e.ts,
                    e.source.tag(),
                    e.kind.tag(),
                    e.subject,
                    e.scope,
                    e.title,
                    e.url,
                    e.summary()
                ])?;
                for issue in &e.issues {
                    link.execute(params![id, issue.id, issue.evidence.tag(), issue.state])?;
                }
                if let Some(line) = proposals::proposal(e, index) {
                    queue.execute(params![id, line])?;
                }
            }
        }
        tx.execute(
            "INSERT INTO watch_state(slot,snapshot_json,watch_pending,issues_pending)
             VALUES (1,?,?,?) ON CONFLICT(slot) DO UPDATE SET
             snapshot_json=excluded.snapshot_json,
             watch_pending=watch_pending OR excluded.watch_pending,
             issues_pending=issues_pending OR excluded.issues_pending",
            params![json, fresh_prs, fresh_issues],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The file carries the same key as the committed event. Delivery and
    /// acknowledgement can be retried independently of transition detection.
    fn deliver_inbox(&mut self, root: &Path, wrote: &mut Vec<String>) -> Result<()> {
        let mut days = BTreeMap::<String, Vec<(String, String)>>::new();
        {
            let mut stmt = self.db.prepare(
                "SELECT substr(e.observed_at,1,10), e.event_key, p.body
                 FROM pending_proposals p JOIN events e ON e.id=p.event_id ORDER BY p.event_id",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                days.entry(row.get(0)?)
                    .or_default()
                    .push((row.get(1)?, row.get(2)?));
            }
        }
        for (day, actions) in days {
            let count = proposals::deliver(root, &day, &actions)?;
            let tx = self.db.transaction()?;
            for (key, _) in &actions {
                tx.execute("DELETE FROM pending_proposals WHERE event_id=(SELECT id FROM events WHERE event_key=?)",[key])?;
            }
            tx.commit()?;
            wrote.push(format!("inbox/events/{day}.md (+{count})"));
        }
        Ok(())
    }

    fn deliver_watch(&self, root: &Path, snap: &Snapshot, wrote: &mut Vec<String>) -> Result<()> {
        let prs = snap.prs.values().cloned().collect::<Vec<_>>();
        let count = graph::write_raw(root, &prs, &snap.login, &snap.prs_at)?;
        self.db
            .execute("UPDATE watch_state SET watch_pending=0", [])?;
        wrote.push(format!("graph/raw/watch.json ({count} nodes)"));
        Ok(())
    }

    fn deliver_issues(&self, root: &Path, snap: &Snapshot, wrote: &mut Vec<String>) -> Result<()> {
        let paths = Paths {
            root: root.to_owned(),
        };
        let ontology = kg::Ontology::load(&paths.ontology())?;
        let (nodes, edges) = github_issues::graph(&snap.github_issues, &snap.login, &ontology);
        let raw = kg::Raw {
            extracted_at: snap.github_issues_at.clone(),
            nodes,
            edges,
        };
        kg::write_atomic(
            &paths.raw().join("github-issues.json"),
            &serde_json::to_vec_pretty(&raw)?,
        )?;
        self.db
            .execute("UPDATE watch_state SET issues_pending=0", [])?;
        wrote.push("graph/raw/github-issues.json".into());
        Ok(())
    }

    pub fn publish(&mut self, root: &Path, snap: &Snapshot, wrote: &mut Vec<String>) -> Result<()> {
        let pending = self
            .db
            .query_row(
                "SELECT watch_pending,issues_pending FROM watch_state WHERE slot=1",
                [],
                |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?;
        let Some((watch, issues)) = pending else {
            return Ok(());
        };
        // Try all three outputs even when one destination is unavailable.
        let mut errors = Vec::new();
        if watch && let Err(e) = self.deliver_watch(root, snap, wrote) {
            errors.push(format!("watch: {e}"));
        }
        if issues && let Err(e) = self.deliver_issues(root, snap, wrote) {
            errors.push(format!("github-issues: {e}"));
        }
        if let Err(e) = self.deliver_inbox(root, wrote) {
            errors.push(format!("inbox: {e}"));
        }
        if !errors.is_empty() {
            return Err(format!("history committed, output pending: {}", errors.join(", ")).into());
        }
        Ok(())
    }
}
