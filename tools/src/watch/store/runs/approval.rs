//! A decision is valid for one proposed operation and one set of inputs.
//! The token identifies that proposal. It is not a user credential.
use super::{Result, Run, State, load, read_file, reader, save, version};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    kind: Kind,
    target: String,
    args: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Push,
    Merge,
    Publish,
    Send,
    Delete,
    Deploy,
}

impl Action {
    pub(super) fn validate(&self) -> Result<()> {
        if self.target.trim().is_empty()
            || self.target.chars().any(char::is_control)
            || self.args.is_empty()
            || self.args.keys().any(|k| k.trim().is_empty())
            || serde_json::to_vec(self)?.len() > 4096
        {
            return Err("action needs a target and explicit arguments within 4096 bytes".into());
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Review {
    pub(super) inputs: String,
    token: String,
}

impl Run {
    pub(super) fn request(
        &mut self,
        root: &Path,
        id: i64,
        generation: i64,
        name: &str,
    ) -> Result<()> {
        let task = self.task(name)?;
        if task.spec.action.is_none()
            || !matches!(task.state, State::Pending)
            || task.attempts >= super::MAX_ATTEMPTS
            || self.blocked_by_drift(root, task)
        {
            return Err("request requires a pending action with current dependencies".into());
        }
        let inputs = self.inputs(root, &task.spec)?;
        let digest = version::fingerprint((
            root.canonicalize()?,
            id,
            generation,
            name,
            task.attempts,
            &inputs,
        ))?;
        let token = format!("{id}.{name}.{digest}");
        let task = self
            .tasks
            .iter_mut()
            .find(|t| t.spec.id == name)
            .ok_or("unknown task")?;
        task.state = State::Waiting(Review { inputs, token });
        Ok(())
    }
}

pub fn pending(root: &Path) -> Result<Vec<Value>> {
    let Some(db) = reader(root)? else {
        return Ok(Vec::new());
    };
    if !db.table_exists(None, "task_runs")? {
        return Ok(Vec::new());
    }
    let mut stmt = db.prepare(
        "SELECT r.id,t.value FROM task_runs r, json_each(r.body,'$.tasks') t
        WHERE json_extract(t.value,'$.state.status')='waiting' ORDER BY r.id,t.key LIMIT 101",
    )?;
    let mut rows = stmt.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let task: super::Task = serde_json::from_str(&row.get::<_, String>(1)?)?;
        if let State::Waiting(review) = task.state {
            result.push(json!({"run":row.get::<_,i64>(0)?,"task":task.spec.id,
                "action":task.spec.action,"inputs":task.spec.inputs,"needs":task.spec.needs,
                "fingerprint":review.inputs,"token":review.token}));
        }
    }
    Ok(result)
}

pub enum Decision<'a> {
    Approve,
    Reject,
    Edit(&'a Path),
}

pub fn decide(root: &Path, token: &str, decision: Decision<'_>) -> Result<Value> {
    let mut parts = token.split('.');
    let id = parts.next().ok_or("missing run")?.parse::<i64>()?;
    let name = parts.next().ok_or("missing task")?;
    let (mut run, generation) = load(root, id)?;
    let i = run
        .tasks
        .iter()
        .position(|t| t.spec.id == name)
        .ok_or("unknown task")?;
    let State::Waiting(review) = &run.tasks[i].state else {
        return Err("no pending request".into());
    };
    if review.token != token {
        return Err("stale approval token".into());
    }
    match decision {
        Decision::Reject => run.tasks[i].state = State::Rejected,
        Decision::Edit(file) => {
            let action: Action = serde_json::from_slice(&read_file(file, 8192)?)?;
            action.validate()?;
            run.tasks[i].spec.action = Some(action);
            run.tasks[i].state = State::Pending;
            run.request(root, id, generation, name)?;
        }
        Decision::Approve => {
            if run.stale(root).contains(name) {
                return Err("inputs changed, resume and request a new review".into());
            }
            run.tasks[i].state = State::Approved(Review {
                inputs: review.inputs.clone(),
                token: review.token.clone(),
            });
        }
    }
    save(root, &run, Some((id, generation)))?;
    Ok(run.report(id))
}
