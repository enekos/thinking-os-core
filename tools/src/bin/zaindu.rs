use os::clock;
use os::watch::model::Lifecycle;
use os::watch::store::inbox::{self, Change, Window};
use os::watch::{events, graph, linear, model, poll, store};
use std::collections::BTreeMap;
use std::path::PathBuf;

const USAGE: &str = "\
zaindu — GitHub and Linear state changes as events for the thinking-os graph

  zaindu poll [--dry-run] [--seed] [--since-days N]
              [--fixture FILE] [--json | --summary] [--root DIR]
  zaindu events [--kind K] [--subject ID] [--since YYYY-MM-DD] [--limit N] [--root DIR]
  zaindu proposals [--date YYYY-MM-DD] [--all] [--root DIR]
  zaindu proposals (--add TEXT | --edit ID --text TEXT | --done ID | --reopen ID | --archive ID) [--root DIR]
  zaindu approvals [--approve TOKEN | --reject TOKEN | --edit TOKEN --action FILE] [--root DIR]
  zaindu migrate-inbox [--remove-files] [--root DIR]
  zaindu status [--root DIR]
  zaindu --version
";

struct Args {
    command: String,
    flags: BTreeMap<String, String>,
    switches: Vec<String>,
}

fn parse_args() -> Result<Args, String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut args = Args {
        command: raw.first().cloned().unwrap_or_default(),
        flags: BTreeMap::new(),
        switches: Vec::new(),
    };
    let mut i = 1;
    while i < raw.len() {
        let token = raw[i].clone();
        if let Some(name) = token.strip_prefix("--") {
            let takes_value = matches!(
                name,
                "root"
                    | "subject"
                    | "fixture"
                    | "since-days"
                    | "kind"
                    | "since"
                    | "limit"
                    | "date"
                    | "add"
                    | "edit"
                    | "text"
                    | "done"
                    | "reopen"
                    | "archive"
                    | "approve"
                    | "reject"
                    | "action"
            );
            if takes_value {
                let value = raw
                    .get(i + 1)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| format!("--{name} requires a value"))?;
                if args.flags.insert(name.to_string(), value.clone()).is_some() {
                    return Err(format!("duplicate --{name}"));
                }
                i += 2;
                continue;
            }
            args.switches.push(name.to_string());
        } else {
            return Err(format!("unexpected argument: {token}"));
        }
        i += 1;
    }
    Ok(args)
}

impl Args {
    fn on(&self, name: &str) -> bool {
        self.switches.iter().any(|s| s == name)
    }
    fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }
    fn num(&self, name: &str, fallback: i64) -> i64 {
        self.get(name)
            .and_then(|v| v.parse().ok())
            .unwrap_or(fallback)
    }
}

fn resolve_root(explicit: Option<&str>) -> PathBuf {
    if let Some(p) = explicit {
        return PathBuf::from(p);
    }
    for var in ["THINKING_OS_ROOT", "ZAINDU_ROOT"] {
        if let Ok(p) = std::env::var(var)
            && !p.is_empty()
        {
            return PathBuf::from(p);
        }
    }
    let mut here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    loop {
        if here.join("graph/ontology.yaml").exists() {
            return here;
        }
        if !here.pop() {
            break;
        }
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("thinking-os")
}

fn poll(args: &Args) -> Result<i32, String> {
    let root = resolve_root(args.get("root"));
    let poll::Report {
        curr,
        found,
        wrote,
        warnings,
        seeding,
        widened,
        seeding_issues,
        seeding_github,
    } = poll::run(
        &root,
        args.get("fixture"),
        args.num("since-days", 14),
        args.on("seed"),
        args.on("dry-run"),
    )?;

    if args.on("summary") {
        for warning in &warnings {
            eprintln!("zaindu: partial poll — {warning}");
        }
        println!(
            "{} PRs, {} GitHub issues, {} Linear issues, {} events, {} warnings",
            curr.prs.len(),
            curr.github_issues.len(),
            curr.issues.len(),
            found.len(),
            warnings.len()
        );
        return Ok(0);
    }
    if args.on("json") {
        let report = serde_json::json!({
            "seeded": seeding,
            "watched": curr.prs.len(),
            "issues": curr.issues.len(),
            "github_issues": curr.github_issues.len(),
            "github_issues_seeded": seeding_github,
            "events": found.iter().map(|e| serde_json::json!({
                "kind": e.kind.tag(), "subject": e.subject, "detail": e.summary(), "source": e.source.tag()
            })).collect::<Vec<_>>(),
            "wrote": wrote,
            "warnings": warnings,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        return Ok(0);
    }

    let mine = curr.prs.values().filter(|p| p.mine).count();
    let reviewing = curr
        .prs
        .values()
        .filter(|p| p.review_requested_of_me)
        .count();
    let open_issues = curr.issues.values().filter(|i| i.is_open()).count();
    let tickets = if curr.issues.is_empty() {
        String::new()
    } else {
        format!(" · {open_issues} open issues")
    };
    if seeding {
        let why = if widened {
            "the watched window grew; no events on this run"
        } else {
            "no events on a first run"
        };
        println!(
            "zaindu · seeded {} PRs ({mine} mine, {reviewing} to review) — {why}",
            curr.prs.len()
        );
    } else {
        println!(
            "zaindu · {} PRs watched ({mine} mine, {reviewing} to review){tickets} · {} events",
            curr.prs.len(),
            found.len()
        );
    }
    if seeding_issues {
        println!(
            "zaindu · seeded {} Linear issues ({open_issues} open) — no issue events on a first read",
            curr.issues.len()
        );
    }
    if seeding_github {
        println!(
            "zaindu · seeded {} GitHub issues — no issue events on first read",
            curr.github_issues.len()
        );
    }
    for e in &found {
        println!(
            "  {:<22} {:<28} {}",
            e.kind.tag(),
            e.slug(),
            e.summary().replace(['\n', '\r', '\t'], " ")
        );
    }
    if !wrote.is_empty() {
        println!("wrote {}", wrote.join(", "));
    }
    for w in &warnings {
        eprintln!("zaindu: partial poll — {w}");
    }
    Ok(0)
}

fn show_events(args: &Args) -> Result<i32, String> {
    let root = resolve_root(args.get("root"));
    let kind = args
        .get("kind")
        .map(|tag| events::Kind::parse(tag).ok_or_else(|| format!("unknown event kind: {tag}")))
        .transpose()?;
    let since = args
        .get("since")
        .map(|date| {
            if clock::parse_date(date).is_some_and(|days| clock::date_at(days * 86400) == date) {
                Ok(format!("{date}T00:00:00Z"))
            } else {
                Err("expected --since YYYY-MM-DD".to_string())
            }
        })
        .transpose()?;
    let limit = args
        .get("limit")
        .unwrap_or("40")
        .parse::<u32>()
        .map_err(|_| "expected a non-negative --limit".to_string())?;
    let subject = args.get("subject");
    if subject == Some("") {
        return Err("--subject requires a graph ID".to_string());
    }
    let rows = store::recent(&root, kind, since.as_deref(), subject, limit)
        .map_err(|e| format!("{}: {e}", store::DATABASE))?;
    for e in rows {
        let slug = e.subject.strip_prefix("gh:").unwrap_or(&e.subject);
        println!(
            "{}  {:<22} {:<28} {}",
            e.ts,
            e.kind,
            slug,
            e.detail.replace(['\n', '\r', '\t'], " ")
        );
    }
    Ok(0)
}

fn proposals(args: &Args) -> Result<i32, String> {
    let root = resolve_root(args.get("root"));
    let flags: Vec<_> = args
        .flags
        .keys()
        .map(String::as_str)
        .filter(|k| *k != "root")
        .collect();
    if args.switches.iter().any(|s| s != "all") {
        return Err("unknown proposals option".into());
    }
    if !matches!(flags.as_slice(), [] | ["date"]) {
        if args.on("all") {
            return Err("--all is only for listing proposals".into());
        }
        let value = |name| args.get(name).unwrap_or_default();
        let id = |name| {
            value(name)
                .parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("--{name} requires a positive proposal ID"))
        };
        let change = match flags.as_slice() {
            ["add"] => Change::Add(value("add")),
            ["edit", "text"] => Change::Edit(id("edit")?, value("text")),
            ["done"] => Change::Done(id("done")?),
            ["reopen"] => Change::Reopen(id("reopen")?),
            ["archive"] => Change::Archive(id("archive")?),
            _ => return Err(format!("expected one proposal action\n{USAGE}")),
        };
        let id = inbox::change(&root, change).map_err(|e| e.to_string())?;
        println!("proposal {id}");
        return Ok(0);
    }
    let today = clock::today();
    let date = args.get("date").unwrap_or(&today);
    if !clock::parse_date(date).is_some_and(|days| clock::date_at(days * 86400) == date) {
        return Err("expected --date YYYY-MM-DD".into());
    }
    let all = args.on("all");
    let items = inbox::list(&root, Window::Day { date, all })
        .map_err(|e| format!("{}: {e}", store::DATABASE))?;
    if items.is_empty() {
        let which = if all { "" } else { "open " };
        println!("no {which}proposals for {date}");
    }
    for item in items {
        let archived = if item.archived { " (archived)" } else { "" };
        println!("{}  {}{archived}", item.id, item.text);
    }
    Ok(0)
}

fn approvals(args: &Args) -> Result<i32, String> {
    use store::runs::approval::{self, Decision};
    let root = resolve_root(args.get("root"));
    let count = args.flags.len() - usize::from(args.get("root").is_some());
    if !args.switches.is_empty() {
        return Err("unexpected approval flag".into());
    }
    let report = match (
        count,
        args.get("approve"),
        args.get("reject"),
        args.get("edit"),
        args.get("action"),
    ) {
        (0, None, None, None, None) => {
            let mut requests = approval::pending(&root).map_err(|e| e.to_string())?;
            let truncated = requests.len() > 100;
            requests.truncate(100);
            serde_json::json!({"requests":requests,"truncated":truncated})
        }
        (1, Some(token), None, None, None) => {
            approval::decide(&root, token, Decision::Approve).map_err(|e| e.to_string())?
        }
        (1, None, Some(token), None, None) => {
            approval::decide(&root, token, Decision::Reject).map_err(|e| e.to_string())?
        }
        (2, None, None, Some(token), Some(file)) => {
            approval::decide(&root, token, Decision::Edit(std::path::Path::new(file)))
                .map_err(|e| e.to_string())?
        }
        _ => {
            return Err(
                "choose --approve TOKEN, --reject TOKEN or --edit TOKEN --action FILE".into(),
            );
        }
    };
    println!("{report}");
    Ok(0)
}

fn migrate_inbox(args: &Args) -> Result<i32, String> {
    if args.flags.keys().any(|s| s != "root") || args.switches.iter().any(|s| s != "remove-files") {
        return Err("expected migrate-inbox [--remove-files] [--root DIR]".into());
    }
    let root = resolve_root(args.get("root"));
    let remove = args.on("remove-files");
    let count = inbox::migrate(&root, remove).map_err(|e| e.to_string())?;
    let action = if remove { "removed" } else { "kept" };
    println!(
        "verified {count} inbox files in {}, {action} originals",
        store::DATABASE
    );
    Ok(0)
}

fn show_status(args: &Args) -> Result<i32, String> {
    let root = resolve_root(args.get("root"));
    let Some(snap) = store::snapshot(&root).map_err(|e| format!("{}: {e}", store::DATABASE))?
    else {
        println!("no state yet — run `zaindu poll` once to seed");
        return Ok(0);
    };
    println!("taken at {} as @{}", snap.taken_at, snap.login);
    for pr in snap.sorted() {
        let flag = graph::headline(pr);
        let role = if pr.mine { "mine" } else { "review" };
        println!(
            "  {:<28} {:<7} {:<18} {}",
            pr.slug(),
            role,
            if flag.is_empty() { "open".into() } else { flag },
            pr.title.chars().take(60).collect::<String>()
        );
    }
    let open_red = snap
        .prs
        .values()
        .filter(|p| p.lifecycle == Lifecycle::Open && p.checks == model::Checks::Red)
        .count();
    println!("{} watched · {open_red} red", snap.prs.len());
    if !snap.github_issues_at.is_empty() {
        println!("GitHub issues as of {}", snap.github_issues_at);
        for issue in snap.github_issues.values().filter(|i| i.is_open()) {
            println!(
                "  {}  {}  {}",
                issue.id,
                issue.state,
                issue.title.chars().take(60).collect::<String>()
            );
        }
    }
    if !snap.issues.is_empty() {
        println!("issues as of {}", snap.issues_at);
        for issue in snap.sorted_issues().into_iter().filter(|i| i.is_open()) {
            println!(
                "  {:<28} {:<7} {:<18} {}",
                issue.id,
                linear::priority_label(issue.priority),
                issue.state,
                issue.title.chars().take(60).collect::<String>()
            );
        }
    }
    Ok(0)
}

fn main() {
    if std::env::args()
        .skip(2)
        .any(|s| s == "--state" || s.starts_with("--state="))
    {
        eprintln!("zaindu: --state was removed. Use --root to select the wiki database.");
        std::process::exit(1);
    }
    let result = parse_args().and_then(|args| match args.command.as_str() {
        "poll" => poll(&args),
        "events" => show_events(&args),
        "approvals" => approvals(&args),
        "proposals" => proposals(&args),
        "migrate-inbox" => migrate_inbox(&args),
        "status" => show_status(&args),
        "--version" | "-V" => {
            println!("zaindu {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        "help" | "--help" | "-h" | "" => {
            print!("{USAGE}");
            Ok(0)
        }
        other => Err(format!("unknown command {other}\n\n{USAGE}")),
    });
    match result {
        Ok(code) => std::process::exit(code),
        Err(message) => {
            eprintln!("zaindu: {message}");
            std::process::exit(1);
        }
    }
}
