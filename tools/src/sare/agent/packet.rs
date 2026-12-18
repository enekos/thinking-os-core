use super::Request;
use crate::kg::{store::Result, version};
use serde_json::{Value, json};

/// Never skip an item to fit a smaller, lower-ranked one. Bind the offset
/// to the actual ranked results, including local excerpts and query options.
pub(super) fn page(r: &Request, mut meta: Value, items: Vec<Value>) -> Result<String> {
    let hash = version::fingerprint((
        &r.command,
        &r.query,
        r.intent,
        r.depth,
        r.semantic,
        &r.repo,
        &r.relation,
        &r.target,
        &meta,
        &items,
    ))?;
    let token = |offset| format!("{}-{offset}", &hash[..16]);
    let offset = if let Some(s) = &r.cursor {
        let n = s
            .split_once('-')
            .ok_or("invalid cursor")?
            .1
            .parse::<usize>()?;
        if n >= items.len() || *s != token(n) {
            return Err("stale cursor, restart query".into());
        }
        n
    } else {
        0
    };
    let limit = if r.command == "context" { 24 } else { 256 };
    let mut rows = Vec::new();
    let mut bytes = 0;
    for item in items.iter().skip(offset).take(limit) {
        let size = item.to_string().len() + usize::from(!rows.is_empty());
        if bytes + size >= r.budget {
            break;
        }
        rows.push(item);
        bytes += size;
    }
    loop {
        let end = offset + rows.len();
        meta["truncated"] = json!(end < items.len());
        meta["omitted"] = json!(items.len() - end);
        if end < items.len() {
            meta["next_cursor"] = json!(token(end));
        }
        // Count escaped strings, brackets, separators and the CLI newline.
        meta["items"] = json!([]);
        if meta.to_string().len() + bytes < r.budget && (!rows.is_empty() || items.is_empty()) {
            meta["items"] = json!(rows);
            return Ok(meta.to_string());
        }
        let Some(last) = rows.pop() else {
            break;
        };
        bytes -= last.to_string().len() + usize::from(!rows.is_empty());
    }
    if r.command == "context"
        && let Some(item) = items.get(offset)
    {
        meta["truncated"] = json!(true);
        meta["omitted"] = json!(items.len() - offset);
        meta.as_object_mut()
            .ok_or("invalid envelope")?
            .remove("next_cursor");
        meta["items"] = json!([{"id":item["id"],"kind":item["kind"],"signals":item["signals"]}]);
        if meta.to_string().len() >= r.budget {
            meta["items"] = json!([]);
        }
        if meta.to_string().len() < r.budget {
            return Ok(meta.to_string());
        }
    }
    Err("budget too small for the next record, increase --budget".into())
}

pub(super) fn briefing(r: &Request, brief: Value) -> Result<String> {
    let mut rows = vec![json!({"section":"source_freshness","value":brief["source_freshness"]})];
    for key in [
        "warnings",
        "approvals",
        "proposals",
        "active_projects",
        "git",
        "last_log_entries_newest_first",
    ] {
        if let Some(items) = brief[key].as_array() {
            rows.extend(
                items
                    .iter()
                    .map(|value| json!({"section":key,"value":value})),
            );
        }
    }
    let publication = &brief["publication"];
    let meta = json!({"revision":publication["revision"],"pending_fusion":publication["pending_fusion"],"proposals_truncated":brief["proposals_truncated"]});
    page(r, meta, rows)
}
