//! One-time import. Only this module knows the old inbox layout.
use super::Result;
use crate::clock;
use flate2::read::MultiGzDecoder;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const MAX_BYTES: u64 = 32 * 1024 * 1024;

struct Source {
    path: String,
    day: String,
    archived: bool,
    capture: bool,
    bytes: Vec<u8>,
}

fn read_limited(input: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("legacy inbox input exceeds 32 MiB".into());
    }
    Ok(bytes)
}

fn sources(root: &Path) -> Result<Vec<Source>> {
    let mut files = Vec::new();
    let mut total = 0;
    for dir in ["inbox", "inbox/events", "inbox/events/archive"] {
        let path = root.join(dir);
        if !path.try_exists()? {
            break;
        }
        if !path.symlink_metadata()?.is_dir() {
            return Err(format!("expected a directory at {dir}").into());
        }
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let capture = dir == "inbox";
            let archived = dir == "inbox/events/archive";
            let day = if capture
                && !name.starts_with('.')
                && (name.ends_with(".md") || name.ends_with(".txt"))
            {
                clock::today()
            } else if !capture
                && let Some((date, suffix)) = name.split_once(".md")
                && (suffix.is_empty()
                    || (archived && suffix.starts_with('.') && suffix.ends_with(".gz")))
                && clock::parse_date(date).is_some_and(|d| clock::date_at(d * 86400) == date)
            {
                date.to_owned()
            } else {
                continue;
            };
            let bytes = read_limited(File::open(entry.path())?)?;
            total += bytes.len() as u64;
            if total > MAX_BYTES {
                return Err("import at most 32 MiB of inbox files at a time".into());
            }
            files.push(Source {
                path: format!("{dir}/{name}"),
                day,
                archived,
                capture,
                bytes,
            });
        }
    }
    // A live checkbox takes precedence over an archived copy of the same event.
    files.sort_by(|a, b| (a.archived, &a.path).cmp(&(b.archived, &b.path)));
    Ok(files)
}

fn marker(line: &str) -> (&str, Option<&str>) {
    if let Some((body, suffix)) = line.rsplit_once(" <!-- zaindu:")
        && let Some(key) = suffix.strip_suffix(" -->")
        && key.len() == 32
        && key.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return (body, Some(key));
    }
    (line, None)
}

fn import_file(tx: &Transaction<'_>, file: &Source) -> Result<()> {
    let matches: Option<bool> = tx
        .query_row(
            "SELECT contents=? FROM inbox_imports WHERE path=?",
            params![file.bytes, file.path],
            |r| r.get(0),
        )
        .optional()?;
    match matches {
        Some(true) => return Ok(()),
        Some(false) => return Err("file changed since import, keeping both copies".into()),
        None => (),
    }
    tx.execute(
        "INSERT INTO inbox_imports(path,contents) VALUES (?,?)",
        params![file.path, file.bytes],
    )?;
    let decoded;
    let bytes = if file.path.ends_with(".gz") {
        decoded = read_limited(MultiGzDecoder::new(file.bytes.as_slice()))?;
        &decoded
    } else {
        &file.bytes
    };
    let text = std::str::from_utf8(bytes)?;
    if file.capture {
        if !text.trim().is_empty() {
            tx.execute(
                "INSERT INTO proposals(day,body) VALUES (?,?)",
                params![file.day, text.trim()],
            )?;
        }
        return Ok(());
    }
    let mut add = tx.prepare(
        "INSERT INTO proposals(event_id,day,body,done,archived)
         VALUES ((SELECT id FROM events WHERE event_key=?),?,?,?,?)
         ON CONFLICT(event_id) DO NOTHING",
    )?;
    for line in text.lines() {
        let (body, done) = if let Some(body) = line.strip_prefix("- [ ] ") {
            (body, false)
        } else if let Some(body) = line
            .strip_prefix("- [x] ")
            .or_else(|| line.strip_prefix("- [X] "))
        {
            (body, true)
        } else {
            // Prose, headers and timeline entries survive in inbox_imports only.
            continue;
        };
        let (body, key) = marker(body);
        add.execute(params![key, file.day, body, done, file.archived])?;
    }
    Ok(())
}

pub(super) fn import(
    root: &Path,
    db: &mut Connection,
    version: i64,
    remove: bool,
) -> Result<usize> {
    let files = sources(root)?;
    let tx = db.transaction()?;
    if version == 1 {
        tx.execute_batch(include_str!("inbox.sql"))?;
    }
    for file in &files {
        import_file(&tx, file).map_err(|e| format!("{}: {e}", file.path))?;
    }
    if version == 1 {
        // A crash between writing a checkbox and acknowledging delivery left
        // both copies. Prefer the file, which may have been edited or checked.
        tx.execute_batch(
            "INSERT INTO proposals(event_id,day,body)
             SELECT p.event_id, date(e.observed_at),
                    CASE WHEN substr(p.body,1,6)='- [ ] ' THEN substr(p.body,7) ELSE p.body END
             FROM pending_proposals p LEFT JOIN events e ON e.id=p.event_id
             ORDER BY p.event_id ON CONFLICT(event_id) DO NOTHING;
             DROP TABLE pending_proposals;",
        )?;
    }
    tx.commit()?;
    if remove {
        // Only remove byte-identical originals after their backup has committed.
        // A partial cleanup can safely be resumed.
        for file in &files {
            let path = root.join(&file.path);
            if !path.symlink_metadata()?.is_file()
                || read_limited(File::open(&path)?)? != file.bytes
                || !db.query_row(
                    "SELECT contents=? FROM inbox_imports WHERE path=?",
                    params![file.bytes, file.path],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(format!("{} changed during import, keeping it", file.path).into());
            }
            fs::remove_file(path)?;
        }
    }
    Ok(files.len())
}
