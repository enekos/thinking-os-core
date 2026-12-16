//! The watcher and manual captures share one local inbox.
use super::{PollWriter, Result, legacy, reader};
use crate::clock;
use rusqlite::params;
use std::path::Path;

pub struct Item {
    pub id: i64,
    pub day: String,
    pub text: String,
    pub archived: bool,
    pub truncated: bool,
}

pub enum Window<'a> {
    Day { date: &'a str, all: bool },
    Briefing,
}

pub const BRIEFING_LIMIT: usize = 100;

pub fn list(root: &Path, window: Window<'_>) -> Result<Vec<Item>> {
    let Some(db) = reader(root)? else {
        return Ok(Vec::new());
    };
    if db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 1 {
        return Err("run zaindu migrate-inbox to import existing proposals".into());
    }
    let item = |row: &rusqlite::Row<'_>| {
        let mark = if row.get::<_, bool>(3)? { 'x' } else { ' ' };
        let body: String = row.get(2)?;
        Ok(Item {
            id: row.get(0)?,
            day: row.get(1)?,
            text: format!("- [{mark}] {body}"),
            archived: row.get(4)?,
            truncated: row.get(5)?,
        })
    };
    let items = match window {
        Window::Day { date, all } => db
            .prepare(
                "SELECT id,day,body,done,archived,0 FROM proposals
                 WHERE day=? AND (? OR (done=0 AND archived=0)) ORDER BY id",
            )?
            .query_map(params![date, all], item)?
            .collect::<rusqlite::Result<_>>()?,
        // Count days even if every item was handled. Fetch one extra row
        // to signal overflow and bound long imported notes before decoding.
        Window::Briefing => db
            .prepare(
                "SELECT id,day,substr(body,1,8192),done,archived,length(body)>8192
                 FROM proposals WHERE done=0 AND archived=0 AND day IN (
                     SELECT DISTINCT day FROM proposals ORDER BY day DESC LIMIT 30
                 ) ORDER BY day DESC,id LIMIT ?",
            )?
            .query_map([i64::try_from(BRIEFING_LIMIT + 1)?], item)?
            .collect::<rusqlite::Result<_>>()?,
    };
    Ok(items)
}

pub enum Change<'a> {
    Add(&'a str),
    Edit(i64, &'a str),
    Done(i64),
    Reopen(i64),
    Archive(i64),
}

pub fn change(root: &Path, change: Change<'_>) -> Result<i64> {
    if let Change::Add(text) | Change::Edit(_, text) = change
        && (text.trim().is_empty() || text.contains(['\r', '\n']) || text.len() > 32768)
    {
        return Err("expected one non-empty line up to 32 KiB".into());
    }
    let writer = PollWriter::acquire(root)?;
    let db = &writer.db;
    let (id, changed) = match change {
        Change::Add(text) => {
            db.execute(
                "INSERT INTO proposals(day,body) VALUES (?,?)",
                params![clock::today(), text],
            )?;
            return Ok(db.last_insert_rowid());
        }
        Change::Edit(id, text) => (
            id,
            db.execute("UPDATE proposals SET body=? WHERE id=?", params![text, id])?,
        ),
        Change::Done(id) => (
            id,
            db.execute("UPDATE proposals SET done=1 WHERE id=?", [id])?,
        ),
        Change::Reopen(id) => (
            id,
            db.execute("UPDATE proposals SET done=0,archived=0 WHERE id=?", [id])?,
        ),
        Change::Archive(id) => (
            id,
            db.execute("UPDATE proposals SET archived=1 WHERE id=?", [id])?,
        ),
    };
    if changed == 0 {
        return Err(format!("unknown proposal {id}").into());
    }
    Ok(id)
}

pub fn migrate(root: &Path, remove_files: bool) -> Result<usize> {
    let (mut writer, version) = PollWriter::open(root)?;
    legacy::import(root, &mut writer.db, version, remove_files)
}
