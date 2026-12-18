//! Read-only agent commands. One-shot and streaming requests use the same
//! parser, budgets and revision checks. The session owns no durable state.
mod graph;
mod packet;
use super::{context, today};
use crate::kg::{
    Ontology, Paths,
    store::{self, Result},
    version,
};
use packet::page;
use serde_json::json;
use std::io::{BufRead, Read, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Intent {
    #[default]
    General,
    Guidance,
    Implementation,
    Decision,
    Debugging,
    Verification,
    Planning,
}

impl Intent {
    pub(super) fn scope(self) -> (&'static [&'static str], &'static [&'static str]) {
        match self {
            Self::General => (&[], &[]),
            Self::Guidance => (
                &["concept", "decision", "source"],
                &["DECIDES", "EVIDENCED_BY"],
            ),
            Self::Implementation => (
                &["task", "project", "commit", "path", "repo", "concept", "pr"],
                &[
                    "IMPLEMENTS",
                    "TOUCHES",
                    "EXEMPLIFIES",
                    "PART_OF",
                    "LIVES_IN",
                    "OPENED_IN",
                ],
            ),
            Self::Decision => (
                &["decision", "project", "concept", "source"],
                &["DECIDES", "SUPERSEDES", "EVIDENCED_BY", "AFFECTS"],
            ),
            Self::Debugging => (
                &["attempt", "task", "test", "commit", "issue", "project"],
                &["ATTEMPTS", "TESTS", "VERIFIES", "IMPLEMENTS", "PART_OF"],
            ),
            Self::Verification => (
                &["test", "task", "commit"],
                &["TESTS", "VERIFIES", "IMPLEMENTS"],
            ),
            Self::Planning => (
                &[
                    "issue",
                    "project",
                    "task",
                    "pr",
                    "cycle",
                    "milestone",
                    "decision",
                    "briefing",
                ],
                &[
                    "DEPENDS_ON",
                    "PART_OF",
                    "BLOCKS",
                    "SUBTASK_OF",
                    "TRACKS",
                    "PLANNED_IN",
                    "SCOPED_TO",
                    "DECIDES",
                    "IMPLEMENTS",
                ],
            ),
        }
    }
}

pub(super) struct Request {
    command: String,
    pub query: String,
    pub intent: Intent,
    pub semantic: bool,
    budget: usize,
    cursor: Option<String>,
    depth: usize,
    repo: Option<String>,
    relation: Option<String>,
    target: Option<String>,
}

impl Request {
    fn parse(args: &[String]) -> Result<Self> {
        let (command, tail) = args.split_first().ok_or("missing read command")?;
        let mut r = Self {
            command: command.clone(),
            query: String::new(),
            intent: Intent::General,
            semantic: false,
            budget: 8192,
            cursor: None,
            depth: 2,
            repo: None,
            relation: None,
            target: None,
        };
        let mut tokens = tail.iter();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(t) = tokens.next() {
            if !seen.insert(t) {
                return Err("duplicate argument".into());
            }
            let mut value = || tokens.next().ok_or("missing option value");
            match t.as_str() {
                "--budget" => r.budget = value()?.parse()?,
                "--cursor" => r.cursor = Some(value()?.clone()),
                "--intent" if command == "context" => {
                    r.intent = serde_json::from_value(json!(value()?))?
                }
                "--semantic" if command == "context" => r.semantic = true,
                "--relation" if command == "verify" => r.relation = Some(value()?.clone()),
                "--target" if command == "verify" => r.target = Some(value()?.clone()),
                "--repo" if command == "verify" => r.repo = Some(value()?.clone()),
                "--json" => (),
                "-d" if command == "hop" => r.depth = value()?.parse()?,
                q if !q.starts_with('-')
                    && !q.trim().is_empty()
                    && r.query.is_empty()
                    && command != "today" =>
                {
                    r.query = q.trim().to_owned()
                }
                _ => return Err("unexpected option or extra query".into()),
            }
        }
        if command != "today" && (r.query.is_empty() || r.query.len() > 1024) {
            return Err("expected one query of 1..1024 bytes".into());
        }
        if !(256..=65536).contains(&r.budget) || r.depth > 8 {
            return Err("expected a budget of 256..65536 bytes and depth up to 8".into());
        }
        Ok(r)
    }
}

#[derive(Default)]
struct Session {
    index: Option<context::Index>,
    history: today::History,
}

impl Session {
    fn execute(&mut self, paths: &Paths, args: &[String]) -> Result<String> {
        let r = Request::parse(args)?;
        if r.command == "today" {
            let brief = today::collect_with(paths, &mut self.history);
            return packet::briefing(&r, brief);
        }
        let ont = Ontology::load(&paths.ontology())?;
        self.read(paths, &ont, r)
    }

    fn read(&mut self, paths: &Paths, ont: &Ontology, r: Request) -> Result<String> {
        let mut db = store::reader(&paths.root)?;
        let tx = db.transaction()?;
        let rev = store::revision(&tx)?;
        let pending = version::pending(&tx, paths, ont)?;
        let mut meta = json!({"revision":rev,"pending_fusion":pending});
        let items = match r.command.as_str() {
            "context" => {
                let key = version::fingerprint((&rev, &ont, r.intent))?;
                if !self.index.as_ref().is_some_and(|idx| idx.key == key) {
                    let (kinds, rels) = r.intent.scope();
                    let snapshot = store::search_snapshot(&tx, kinds, rels)?;
                    self.index = Some(context::Index::new(paths, ont, snapshot, key)?);
                }
                drop(tx);
                let idx = self.index.as_mut().ok_or("index unavailable")?;
                let (items, limited) = idx.search(&r)?;
                meta["body_scan_limited"] = json!(limited);
                if r.budget >= 512 {
                    meta["intent"] = json!(r.intent);
                    meta["text_source"] = json!("published metadata + current local Markdown");
                }
                items
            }
            "hop" | "why" | "brief" => graph::neighborhood(&tx, &r, &mut meta)?,
            "verify" if r.relation.is_some() || r.target.is_some() => {
                graph::claim(&tx, &r, &mut meta)?
            }
            "verify" => graph::verify(&tx, &r, &mut meta)?,
            _ => return Err("expected context, hop, why, brief, verify or today".into()),
        };
        page(&r, meta, items)
    }
}

pub(super) fn search(paths: &Paths, ont: &Ontology, query: &str, budget: usize) -> Result<String> {
    let req = Request::parse(&[
        "context".into(),
        query.into(),
        "--budget".into(),
        budget.to_string(),
    ])?;
    Session::default().read(paths, ont, req)
}

pub fn run(paths: &Paths, args: &[String]) -> Result<String> {
    Session::default().execute(paths, args)
}

/// Each line is a JSON argv array. No shell, arbitrary file reads, refresh
/// switches, run mutations or approvals are available through this channel.
pub fn session(paths: &Paths) -> Result<()> {
    let mut session = Session::default();
    let mut reader = std::io::stdin().lock();
    let mut writer = std::io::stdout().lock();
    loop {
        let mut line = Vec::new();
        if reader.by_ref().take(16385).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.len() > 16384 {
            return Err("request exceeds 16 KiB".into());
        }
        let result = serde_json::from_slice::<Vec<String>>(&line)
            .map_err(Into::into)
            .and_then(|args| session.execute(paths, &args));
        match result {
            Ok(out) => writeln!(writer, "{out}")?,
            Err(e) => writeln!(
                writer,
                "{}",
                json!({"error":e.to_string().chars().take(240).collect::<String>()})
            )?,
        }
        writer.flush()?;
    }
    Ok(())
}
