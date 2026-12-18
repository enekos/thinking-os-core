//! Durable coordination for skill-owned workers. No commands, transcripts, or
//! model output are stored. Workers own execution and return artifact paths.
pub mod approval;
use super::{PollWriter, Result, reader};
use crate::{clock, kg::version};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

const MAX_TASKS: usize = 64;
const MAX_ATTEMPTS: u32 = 3;
const MAX_ACTIVE: usize = 3;
const FILE_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    tasks: Vec<Spec>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    id: String,
    #[serde(default)]
    needs: Vec<String>,
    #[serde(default)]
    inputs: Vec<String>,
    artifact: String,
    #[serde(default)]
    role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    action: Option<approval::Action>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    #[default]
    Worker,
    Verify,
    Merge,
}

#[derive(Debug, Deserialize, Serialize)]
struct Task {
    spec: Spec,
    attempts: u32,
    state: State,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum State {
    Pending,
    Waiting(approval::Review),
    Approved(approval::Review),
    Rejected,
    Running { inputs: String },
    Failed,
    Complete { inputs: String, output: String },
}

#[derive(Debug, Deserialize, Serialize)]
struct Run {
    // Always stored in topological order, independent of JSON input order.
    tasks: Vec<Task>,
}

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    if !path.metadata()?.is_file() {
        return Err("expected a regular file".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} exceeds {limit} bytes", path.display()).into());
    }
    Ok(bytes)
}

fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 512
        && !path.contains(['\\', '\0', '\r', '\n'])
        && path.split('/').all(|c| !matches!(c, "" | "." | ".."))
        && !Path::new(path).is_absolute()
}

fn file_hash(root: &Path, path: &str) -> Result<String> {
    if !valid_path(path) {
        return Err("expected a plain wiki-relative file path".into());
    }
    let file = root
        .join(path)
        .canonicalize()
        .map_err(|e| format!("{path}: {e}"))?;
    if !file.starts_with(root.canonicalize()?) {
        return Err("file outside wiki".into());
    }
    Ok(version::digest(&read_file(&file, FILE_LIMIT)?))
}

impl Run {
    fn new(plan: Plan) -> Result<Self> {
        if !(1..=MAX_TASKS).contains(&plan.tasks.len()) {
            return Err("expected 1..64 tasks".into());
        }
        let mut pending = BTreeMap::new();
        let mut writers = BTreeMap::new();
        for spec in plan.tasks {
            if let Some(action) = &spec.action {
                action.validate()?;
            }
            if spec.id.is_empty()
                || spec.id.len() > 64
                || !spec
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return Err("invalid task ID".into());
            }
            if spec.inputs.len() > 32
                || spec.inputs.iter().any(|p| !valid_path(p))
                || !valid_path(&spec.artifact)
            {
                return Err("expected up to 32 inputs and one wiki-relative artifact".into());
            }
            if writers
                .insert(spec.artifact.clone(), spec.id.clone())
                .is_some()
                || pending.insert(spec.id.clone(), spec).is_some()
            {
                return Err("duplicate task ID or artifact writer".into());
            }
        }
        let mut ordered = BTreeSet::new();
        let mut tasks = Vec::new();
        while !pending.is_empty() {
            let Some(id) = pending
                .values()
                .find(|t| t.needs.iter().all(|id| ordered.contains(id)))
                .map(|t| t.id.clone())
            else {
                return Err("unknown dependency or task cycle".into());
            };
            let spec = pending.remove(&id).ok_or("missing task")?;
            if spec
                .inputs
                .iter()
                .any(|path| writers.get(path).is_some_and(|id| !spec.needs.contains(id)))
            {
                return Err("a generated input requires its producer in needs".into());
            }
            ordered.insert(id);
            tasks.push(Task {
                spec,
                attempts: 0,
                state: State::Pending,
            });
        }
        Ok(Self { tasks })
    }

    fn task(&self, id: &str) -> Result<&Task> {
        self.tasks
            .iter()
            .find(|t| t.spec.id == id)
            .ok_or_else(|| format!("unknown task {id}").into())
    }

    fn inputs(&self, root: &Path, spec: &Spec) -> Result<String> {
        let mut hashes = BTreeMap::new();
        for path in &spec.inputs {
            hashes.insert(path, file_hash(root, path)?);
        }
        for id in &spec.needs {
            let dep = self.task(id)?;
            let State::Complete { output, .. } = &dep.state else {
                return Err(format!("waiting for {id}").into());
            };
            hashes.insert(&dep.spec.artifact, output.clone());
        }
        version::fingerprint((spec, hashes))
    }

    // One forward pass propagates a stale dependency through the whole diamond.
    fn stale(&self, root: &Path) -> BTreeSet<String> {
        let mut invalid = BTreeSet::new();
        for task in &self.tasks {
            let inputs = match &task.state {
                State::Complete { inputs, output } => {
                    if !file_hash(root, &task.spec.artifact).is_ok_and(|hash| hash == *output) {
                        invalid.insert(task.spec.id.clone());
                        continue;
                    }
                    inputs
                }
                State::Waiting(review) | State::Approved(review) => &review.inputs,
                _ => continue,
            };
            if task.spec.needs.iter().any(|n| invalid.contains(n))
                || !self
                    .inputs(root, &task.spec)
                    .is_ok_and(|hash| hash == *inputs)
            {
                invalid.insert(task.spec.id.clone());
            }
        }
        invalid
    }

    fn blocked_by_drift(&self, root: &Path, task: &Task) -> bool {
        let invalid = self.stale(root);
        invalid.contains(&task.spec.id) || task.spec.needs.iter().any(|id| invalid.contains(id))
    }

    fn ready(&self) -> Vec<&str> {
        let active = self
            .tasks
            .iter()
            .filter(|t| matches!(t.state, State::Running { .. }))
            .count();
        self.tasks
            .iter()
            .filter(|task| {
                matches!(
                    (&task.state, &task.spec.action),
                    (State::Pending, None) | (State::Approved(_), Some(_))
                ) && task.attempts < MAX_ATTEMPTS
                    && task.spec.needs.iter().all(|id| {
                        self.task(id)
                            .is_ok_and(|t| matches!(t.state, State::Complete { .. }))
                    })
            })
            .take(MAX_ACTIVE.saturating_sub(active))
            .map(|t| t.spec.id.as_str())
            .collect()
    }

    fn transition(&mut self, root: &Path, args: &[String]) -> Result<()> {
        let op = args.first().ok_or("missing transition")?.as_str();
        if op == "resume" && args.len() == 1 {
            let invalid = self.stale(root);
            for task in &mut self.tasks {
                if invalid.contains(&task.spec.id) || matches!(task.state, State::Failed) {
                    if task.attempts >= MAX_ATTEMPTS {
                        task.state = State::Failed;
                    } else {
                        task.state = State::Pending;
                    }
                }
            }
            return Ok(());
        }
        let id = args.get(1).ok_or("missing task ID")?;
        let i = self
            .tasks
            .iter()
            .position(|t| &t.spec.id == id)
            .ok_or("unknown task")?;
        let task = &self.tasks[i];
        if op == "claim" && args.len() == 2 {
            if self.blocked_by_drift(root, task) {
                return Err("stale artifacts, resume the run first".into());
            }
            if !self.ready().contains(&id.as_str()) {
                return Err("task blocked, exhausted or already claimed".into());
            }
            let inputs = self.inputs(root, &task.spec)?;
            if let State::Approved(review) = &task.state
                && review.inputs != inputs
            {
                return Err("approval inputs changed".into());
            }
            self.tasks[i].attempts += 1;
            self.tasks[i].state = State::Running { inputs };
            return Ok(());
        }
        let State::Running { inputs } = &task.state else {
            return Err("task is not running".into());
        };
        if args.len() != 3 || args[2].parse::<u32>()? != task.attempts {
            return Err("expected current attempt number".into());
        }
        let state = match op {
            "fail" => State::Failed,
            "complete" => {
                if self.blocked_by_drift(root, task) || self.inputs(root, &task.spec)? != *inputs {
                    return Err("inputs changed, fail this attempt and resume".into());
                }
                State::Complete {
                    inputs: inputs.clone(),
                    output: file_hash(root, &task.spec.artifact)?,
                }
            }
            _ => return Err("expected claim, complete, fail or resume".into()),
        };
        self.tasks[i].state = state;
        Ok(())
    }

    fn report(&self, id: i64) -> Value {
        json!({"id":id,"ready":self.ready(),"tasks":self.tasks,
            "complete":self.tasks.iter().all(|t|matches!(t.state,State::Complete{..}))})
    }
}

fn load(root: &Path, id: i64) -> Result<(Run, i64)> {
    let db = reader(root)?.ok_or("no local runs")?;
    let (body, generation): (String, i64) = db
        .query_row(
            "SELECT body,generation FROM task_runs WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or("unknown run")?;
    Ok((serde_json::from_str(&body)?, generation))
}

fn save(root: &Path, run: &Run, prior: Option<(i64, i64)>) -> Result<i64> {
    let mut writer = PollWriter::acquire(root)?;
    let tx = writer.db.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_runs(
        id INTEGER PRIMARY KEY AUTOINCREMENT, generation INTEGER NOT NULL,
        updated TEXT NOT NULL, body TEXT NOT NULL CHECK(json_valid(body))
    ) STRICT;",
    )?;
    let body = serde_json::to_string(run)?;
    let id = if let Some((id, generation)) = prior {
        let changed = tx.execute(
            "UPDATE task_runs SET generation=generation+1, updated=?, body=? WHERE id=? AND generation=?",
            params![clock::stamp(), body, id, generation],
        )?;
        if changed != 1 {
            return Err("run changed concurrently, inspect and retry".into());
        }
        id
    } else {
        tx.execute(
            "INSERT INTO task_runs(generation,updated,body) VALUES(1,?,?)",
            (clock::stamp(), body),
        )?;
        tx.last_insert_rowid()
    };
    tx.commit()?;
    Ok(id)
}

fn list(db: &Connection) -> Result<Vec<Value>> {
    if !db.table_exists(None, "task_runs")? {
        return Ok(Vec::new());
    }
    let mut stmt =
        db.prepare("SELECT id,updated,body FROM task_runs ORDER BY updated DESC,id DESC LIMIT 50")?;
    let mut rows = stmt.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let run: Run = serde_json::from_str(&row.get::<_, String>(2)?)?;
        let completed = run
            .tasks
            .iter()
            .filter(|t| matches!(t.state, State::Complete { .. }))
            .count();
        result.push(json!({
            "id": row.get::<_,i64>(0)?, "updated": row.get::<_,String>(1)?,
            "tasks": run.tasks.len(), "completed": completed, "ready": run.ready()
        }));
    }
    Ok(result)
}

pub fn command(root: &Path, args: &[String]) -> Result<Value> {
    match args {
        [op] if op == "list" => Ok(match reader(root)? {
            None => json!([]),
            Some(db) => json!(list(&db)?),
        }),
        [op, file] if op == "start" => {
            let run = Run::new(serde_json::from_slice(&read_file(
                Path::new(file),
                64 * 1024,
            )?)?)?;
            let id = save(root, &run, None)?;
            Ok(run.report(id))
        }
        [op, id, rest @ ..] => {
            let id = id.parse::<i64>()?;
            let (mut run, generation) = load(root, id)?;
            if op == "inspect" && rest.is_empty() {
                let mut report = run.report(id);
                report["stale"] = json!(run.stale(root));
                return Ok(report);
            }
            if op == "request"
                && let [name] = rest
            {
                run.request(root, id, generation, name)?;
                save(root, &run, Some((id, generation)))?;
                return Ok(run.report(id));
            }
            let mut action = vec![op.clone()];
            action.extend_from_slice(rest);
            run.transition(root, &action)?;
            save(root, &run, Some((id, generation)))?;
            Ok(run.report(id))
        }
        _ => Err("expected start PLAN, list, inspect ID, resume ID or a task transition".into()),
    }
}
