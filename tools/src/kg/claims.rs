//! Durable inputs. Derived graph data and remote snapshots never enter Git.
use super::{Front, Node, Ontology, Paths, store::Result};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use serde_yaml::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

pub const DATABASE: &str = "graph/claims.sqlite3";
const FIELDS: &[&str] = &[
    "edges", "links", "parent", "sources", "project", "task", "issue", "commits", "commit",
    "exemplar",
];

fn open(paths: &Paths, write: bool) -> Result<Connection> {
    let path = paths.root.join(DATABASE);
    let mut db = if write {
        fs::create_dir_all(paths.graph())?;
        Connection::open(path)?
    } else {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?
    };
    if write {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 0
            && tx.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                r.get::<_, i64>(0)
            })? == 0
        {
            tx.execute_batch(include_str!("claims.sql"))?;
        }
        tx.commit()?;
    }
    if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? != 1 {
        return Err("unsupported claims database version".into());
    }
    Ok(db)
}

#[derive(Default)]
pub struct Claims {
    pages: HashMap<String, Vec<Claim>>,
    pub services: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
struct Claim {
    field: String,
    relation: String,
    target: String,
}

impl Claim {
    fn new(field: &str, relation: &str, target: &str) -> Self {
        Self {
            field: field.into(),
            relation: relation.into(),
            target: target.into(),
        }
    }

    fn insert(&self, db: &Connection, page: &str) -> Result<()> {
        db.execute("INSERT INTO claims VALUES (?,?,?,?) ON CONFLICT(page,field,relation,target) DO NOTHING",
            params![page,self.field,self.relation,self.target])?;
        Ok(())
    }

    fn remove(&self, db: &Connection, page: &str) -> Result<()> {
        if db.execute(
            "DELETE FROM claims WHERE page=? AND field=? AND relation=? AND target=?",
            params![page, self.field, self.relation, self.target],
        )? != 1
        {
            return Err(format!("missing claim for {page}").into());
        }
        Ok(())
    }
}

impl Claims {
    pub fn load(paths: &Paths) -> Result<Self> {
        if !paths.root.join(DATABASE).try_exists()? {
            if paths.graph().join("services.tsv").try_exists()? {
                return Err("legacy graph inputs found, run sare migrate first".into());
            }
            return Ok(Self::default());
        }
        let mut db = open(paths, false)?;
        let tx = db.transaction()?;
        let mut claims = Self::default();
        let mut stmt =
            tx.prepare("SELECT page,field,relation,target FROM claims ORDER BY rowid")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            claims.pages.entry(row.get(0)?).or_default().push(Claim {
                field: row.get(1)?,
                relation: row.get(2)?,
                target: row.get(3)?,
            });
        }
        claims.services = tx
            .prepare("SELECT id,title,summary FROM services ORDER BY id")?
            .query_map([], |row| {
                Ok(Node {
                    id: row.get(0)?,
                    kind: "service".into(),
                    title: row.get(1)?,
                    summary: row.get(2)?,
                    ..Node::default()
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(claims)
    }

    pub(crate) fn for_extraction(paths: &Paths) -> Result<Self> {
        if !paths.root.join(DATABASE).try_exists()?
            && !super::load_raw(paths, "pages")?.edges.is_empty()
        {
            return Err(
                "missing graph/claims.sqlite3, restore it before replacing page data".into(),
            );
        }
        Self::load(paths)
    }

    pub fn edges(&self, page: &str) -> impl Iterator<Item = (&str, &str)> {
        self.pages
            .get(page)
            .into_iter()
            .flatten()
            .filter(|claim| claim.field == "edges")
            .map(|claim| (claim.relation.as_str(), claim.target.as_str()))
    }

    /// Assemble the inputs used by both the page and git extractors in memory.
    pub fn page(&self, paths: &Paths, path: &Path) -> Result<Front> {
        self.assemble(paths, path, super::frontmatter(path))
    }

    pub(crate) fn page_key(&self, page: &str, text: &str, ontology: &str) -> Result<String> {
        super::version::fingerprint(("page-v1", page, text, self.pages.get(page), ontology))
    }

    pub(crate) fn assemble(&self, paths: &Paths, path: &Path, mut fm: Front) -> Result<Front> {
        if FIELDS.iter().any(|key| fm.get(key).is_some()) {
            return Err(format!(
                "{} contains legacy relationships, run sare migrate first",
                path.display()
            )
            .into());
        }
        for claim in self.pages.get(&paths.rel(path)).into_iter().flatten() {
            if claim.field == "edges" {
                continue;
            }
            let field = claim.field.as_str();
            let target = Value::String(claim.target.clone());
            let mut list = |value| {
                let seq = fm
                    .map
                    .entry(Value::String(field.into()))
                    .or_insert(Value::Sequence(vec![]));
                if let Value::Sequence(items) = seq {
                    items.push(value);
                }
            };
            match field {
                "sources" | "links" | "commits" => list(target),
                "project" | "task" | "issue" | "commit" | "parent" => {
                    fm.map.insert(Value::String(field.into()), target);
                }
                "concepts" | "why" => {
                    let block = fm
                        .map
                        .entry(Value::String("exemplar".into()))
                        .or_insert(Value::Mapping(Default::default()));
                    if field == "why" {
                        block["why"] = target;
                    } else {
                        if block["concepts"].is_null() {
                            block["concepts"] = Value::Sequence(vec![]);
                        }
                        if let Value::Sequence(items) = &mut block["concepts"] {
                            items.push(target);
                        }
                    }
                }
                _ => return Err(format!("unknown claim field {field}").into()),
            }
        }
        Ok(fm)
    }
}

pub fn edit(paths: &Paths, ont: &Ontology, args: &[String]) -> Result<()> {
    let Some((action, rest)) = args.split_first() else {
        return Err("expected edge list/add/remove".into());
    };
    let Some((id, args)) = rest.split_first() else {
        return Err("expected page id".into());
    };
    let matches: Vec<_> = super::wiki_pages(&paths.root)
        .into_iter()
        .filter(|(slug, _, path)| slug == id || paths.rel(path) == *id)
        .collect();
    let (page, kind) = match matches.as_slice() {
        [(.., kind, path)] => (paths.rel(path), Some(kind.as_str())),
        [] if action == "remove" || action == "list" => (id.clone(), None),
        [] => return Err(format!("unknown page {id}").into()),
        _ => {
            return Err(
                format!("multiple pages named {id}, specify the relative page path").into(),
            );
        }
    };
    if action == "list" && args.is_empty() {
        let data = Claims::load(paths)?;
        for c in data.pages.get(&page).into_iter().flatten() {
            println!(
                "{} {} {}",
                id,
                if c.field == "edges" {
                    &c.relation
                } else {
                    &c.field
                },
                c.target
            );
        }
        return Ok(());
    }
    let [key, dst] = args else {
        return Err("expected edge add/remove PAGE REL TARGET".into());
    };
    if dst.trim().is_empty() || dst.contains(['\n', '\r', '\t']) {
        return Err("invalid target".into());
    }
    let field = match (kind, key.as_str()) {
        (Some("task"), "project" | "commits" | "issue" | "concepts" | "why")
        | (Some("attempt" | "test"), "task")
        | (Some("test"), "commit")
        | (_, "parent" | "sources" | "links") => true,
        (_, rel) if ont.has_relation(rel) => false,
        _ if action == "remove" => !key.chars().all(|c| c.is_ascii_uppercase() || c == '_'),
        _ => return Err(format!("unknown relation or invalid reference {key} for {id}").into()),
    };
    let claim = if field {
        Claim::new(key, "", dst)
    } else {
        Claim::new("edges", key, dst)
    };
    match action.as_str() {
        "add" => {
            let Some(kind) = kind else {
                return Err(format!("unknown page {id}").into());
            };
            if matches!(key.as_str(), "VERIFIES" | "EXEMPLIFIES" | "links")
                || super::slug(&page) == *dst
                || ont
                    .relations
                    .get(key)
                    .is_some_and(|r| r.deprecated || !r.accepts_domain(kind))
            {
                return Err(format!("cannot declare {key} here").into());
            }
            claim.insert(&open(paths, true)?, &page)?;
        }
        "remove" => claim.remove(&open(paths, true)?, &page)?,
        _ => return Err(format!("unknown edge action {action}").into()),
    }
    Ok(())
}

pub(crate) type Conversion = (String, Option<(&'static str, String)>);

pub(crate) fn retype(paths: &Paths, page: &str, converted: &[Conversion]) -> Result<()> {
    let mut db = open(paths, true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (old, new) in converted {
        Claim::new("links", "", old).remove(&tx, page)?;
        if let Some((rel, dst)) = new {
            Claim::new("edges", rel, dst).insert(&tx, page)?;
        }
    }
    tx.commit()?;
    Ok(())
}

mod migrate;
pub use migrate::migrate;
