use os::clock;
use os::watch::model::Lifecycle;
use os::watch::{events, graph, linear, model, poll, proposals, store};
use std::collections::BTreeMap;
use std::path::PathBuf;

const USAGE: &str = "\
zaindu — GitHub and Linear state changes as events for the thinking-os graph

  zaindu poll [--dry-run] [--seed] [--since-days N]
              [--fixture FILE] [--json | --summary] [--root DIR]
  zaindu events [--kind K] [--subject ID] [--since YYYY-MM-DD] [--limit N] [--root DIR]
  zaindu proposals [--date YYYY-MM-DD] [--root DIR]
  zaindu status [--root DIR]
  zaindu --version
";

struct Args {
    command: String,
    flags: BTreeMap<String, String>,
    switches: Vec<String>,
}

fn parse_args() -> Args {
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
                "root" | "subject" | "fixture" | "since-days" | "kind" | "since" | "limit" | "date"
            );
            if takes_value {
                args.flags.insert(
                    name.to_string(),
                    raw.get(i + 1).cloned().unwrap_or_default(),
                );
                i += 2;
                continue;
            }
            args.switches.push(name.to_string());
        }
        i += 1;
    }
    args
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

fn show_proposals(args: &Args) -> Result<i32, String> {
    let root = resolve_root(args.get("root"));
    let date = args
        .get("date")
        .map(str::to_string)
        .unwrap_or_else(clock::today);
    let items = proposals::open_items(&root, &date);
    if items.is_empty() {
        println!("no open proposals for {date}");
    }
    for line in items {
        println!("{line}");
    }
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
    let args = parse_args();
    let result = match args.command.as_str() {
        "poll" => poll(&args),
        "events" => show_events(&args),
        "proposals" => show_proposals(&args),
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
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(message) => {
            eprintln!("zaindu: {message}");
            std::process::exit(1);
        }
    }
}
