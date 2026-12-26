#[path = "sare/policy.rs"]
mod policy;

use os::kg::{Ontology, Paths};
use os::sare::{extract, fuse, retype, serve, viz};

const USAGE: &str = "\
sare — the thinking-os graph pipeline

  sare build [pages|local|all]    extract + fuse + serve (local: pages + git, no network)
  sare extract [all|pages|git|github|github-issues|linear]   (linear joins `all` once os.yaml has a `linear:` key)
  sare extract github --retry     retry failed scopes, reuse successful repositories
  sare migrate                    import legacy metadata and cached sources into SQLite
  sare edge list PAGE
  sare edge add|remove PAGE REL|FIELD TARGET
  sare fuse [--strict]
  sare serve
  sare context QUERY [--intent MODE] [--semantic] [--budget BYTES] [--cursor TOKEN]
       general, guidance, implementation, decision, debugging, verification, planning
  sare brief TASK                 task evidence, rejected approaches and dependencies
  sare verify commit:REPO@SHA     check recorded tests (or verify SHA --repo REPO)
  sare verify SOURCE --relation REL --target ID    check a directed claim
  sare session                    offline JSON lines of read-only argument arrays
  sare run start PLAN.json | list | inspect ID | resume ID
  sare run request ID TASK        queue an exact action for human review
  sare run claim ID TASK | complete ID TASK ATTEMPT | fail ID TASK ATTEMPT
  sare today [--refresh|--budget BYTES]          bounded JSON briefing inputs (offline by default)
  sare hop <node> [-d N] [--json] [--budget BYTES] [--cursor TOKEN]
  sare why <node> [--json] [--budget BYTES] [--cursor TOKEN]
  sare retype [page] [--apply]
  sare viz --out FILE [--dot] [--iterations N]
  sare --version

  os.yaml build_policy controls builds and extraction (allow, confirm, disabled).
";

fn extract_all(paths: &Paths, ont: &Ontology, which: &str) -> os::kg::store::Result<i32> {
    let order: Vec<&str> = if which == "all" {
        // Linear is opt-in (`linear:` in os.yaml); naming it explicitly always runs it.
        let mut all = vec!["pages", "git", "github"];
        if paths.github_issues() {
            all.push("github-issues");
        }
        if paths.linear().is_some() {
            all.push("linear");
        }
        all
    } else if which == "local" {
        vec!["pages", "git"]
    } else {
        vec![which]
    };
    let mut problems: Vec<String> = Vec::new();
    let mut repo_ids: Vec<String> = Vec::new();

    for name in order {
        let pull = match name {
            "pages" => extract::pages(paths, ont),
            "git" => {
                let p = extract::git(paths, ont)?;
                repo_ids = p.nodes.iter().map(|n| n.id.clone()).collect();
                Ok(p)
            }
            "github" | "github-retry" => {
                if repo_ids.is_empty() {
                    repo_ids = os::kg::load_raw(paths, "git")?
                        .nodes
                        .iter()
                        .map(|n| n.id.clone())
                        .collect();
                }
                if name == "github-retry" {
                    extract::retry_github(paths, ont, &repo_ids)
                } else {
                    extract::github(paths, ont, &repo_ids)
                }
            }
            "github-issues" => os::watch::github_issues::extract(paths, ont),
            "linear" => extract::linear(paths, ont),
            other => {
                eprintln!("sare: unknown extractor: {other}");
                return Ok(1);
            }
        }?;
        let tail = if pull.problems.is_empty() {
            String::new()
        } else {
            format!("  {} problems", pull.problems.len())
        };
        println!(
            "{name:8} {:5} nodes  {:5} edges{tail}",
            pull.nodes.len(),
            pull.edges.len()
        );
        problems.extend(pull.problems);
    }

    if !problems.is_empty() {
        println!("\nproblems:");
        for p in problems.iter().take(40) {
            println!("  - {p}");
        }
        if problems.len() > 40 {
            println!("  ... {} more", problems.len() - 40);
        }
    }
    Ok(0)
}

fn run_fuse(paths: &Paths, ont: &Ontology, strict: bool, quiet: bool, reuse: bool) -> i32 {
    let fused = match fuse::publish(paths, ont, reuse) {
        Ok(Some(fused)) => fused,
        Ok(None) => {
            println!("unchanged graph, reused publication");
            return 0;
        }
        Err(e) => {
            eprintln!("sare: cannot publish graph: {e}");
            return 1;
        }
    };
    if quiet {
        println!(
            "nodes {}   edges {}   rejected {}",
            fused.nodes.len(),
            fused.edges.len(),
            fused.rejected.len()
        );
        return 0;
    }
    fuse::report(ont, &fused, strict)
}

fn run_serve(paths: &Paths, ont: &Ontology) -> i32 {
    match serve::write_views(paths, ont) {
        Ok(written) => {
            for (path, lines) in written {
                println!("wrote {path:28} {lines:5} lines");
            }
            0
        }
        Err(e) => {
            eprintln!("sare: cannot write views: {e}");
            1
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("sare: {e}");
        std::process::exit(1);
    }
}

fn run() -> os::kg::store::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().cloned().unwrap_or_default();
    if matches!(command.as_str(), "--version" | "-V") {
        println!("sare {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let refresh = matches!(command.as_str(), "build" | "extract");
    if refresh
        && args
            .iter()
            .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        print!("{USAGE}");
        return Ok(());
    }
    let mut positional: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let token = &args[i];
        if refresh {
            match token.as_str() {
                "--root" if args.get(i + 1).is_some() => {}
                "--retry" if command == "extract" => {}
                _ if token.starts_with('-') => {
                    return Err(format!("invalid {command} option {token}").into());
                }
                _ if !positional.is_empty() => {
                    return Err(format!("unexpected {command} argument {token}").into());
                }
                _ => {}
            }
        }
        if token == "--budget"
            || token == "--root"
            || token == "-d"
            || token == "--out"
            || token == "--iterations"
        {
            i += 2;
            continue;
        }
        if !token.starts_with('-') {
            positional.push(token.clone());
        }
        i += 1;
    }
    let flag = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };

    let paths = Paths::resolve(value("--root").as_deref());
    let mut clean = Vec::new();
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        if token == "--root" {
            tokens.next().ok_or("missing --root path")?;
        } else {
            clean.push(token.clone());
        }
    }
    let paged = flag("--budget") || flag("--cursor") || flag("--json");
    if command == "session" {
        if clean.len() != 1 {
            return Err("session accepts only --root".into());
        }
        return os::sare::agent::session(&paths);
    }
    if matches!(command.as_str(), "brief" | "verify" | "context")
        || (paged && matches!(command.as_str(), "hop" | "why" | "today"))
    {
        println!("{}", os::sare::agent::run(&paths, &clean)?);
        return Ok(());
    }
    if command == "run" {
        println!(
            "{}",
            os::watch::store::runs::command(&paths.root, &clean[1..])?
        );
        return Ok(());
    }
    if command == "today" {
        if flag("--refresh") {
            let result = std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|exe| {
                    os::kg::run_capture(
                        std::process::Command::new(exe)
                            .args(["build", "--root"])
                            .arg(&paths.root),
                        std::time::Duration::from_secs(600),
                    )
                });
            match result {
                Ok(log) => eprint!("{log}"),
                Err(error) => {
                    eprintln!("sare today: refresh failed: {error}");
                    std::process::exit(1);
                }
            }
        }
        println!("{}", os::sare::today::collect(&paths));
        return Ok(());
    }
    let ont = match Ontology::load(&paths.ontology()) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("sare: {e}");
            std::process::exit(1);
        }
    };

    let code = match command.as_str() {
        "migrate" => {
            os::kg::claims::migrate(&paths)?;
            0
        }
        "edge" => {
            os::kg::claims::edit(&paths, &ont, &positional)?;
            0
        }
        "build" => {
            let which = positional.first().map(String::as_str).unwrap_or("all");
            if !matches!(which, "pages" | "local" | "all") {
                return Err(format!("unknown build scope {which}").into());
            }
            let _lock = policy::acquire(&paths, "build", which)?;
            let mut code = extract_all(&paths, &ont, which)?;
            if code == 0 {
                code = run_fuse(&paths, &ont, false, false, true);
            }
            if code == 0 {
                code = run_serve(&paths, &ont);
            }
            code
        }
        "extract" => {
            let which = positional.first().map(String::as_str).unwrap_or("all");
            if flag("--retry") && which != "github" {
                return Err("--retry requires extract github".into());
            }
            if !matches!(
                which,
                "all" | "local" | "git" | "pages" | "github" | "github-issues" | "linear"
            ) {
                return Err(format!("unknown extractor {which}").into());
            }
            let _lock = policy::acquire(&paths, "extract", which)?;
            extract_all(
                &paths,
                &ont,
                if flag("--retry") {
                    "github-retry"
                } else {
                    which
                },
            )?
        }
        "fuse" => run_fuse(&paths, &ont, flag("--strict"), flag("--quiet"), false),
        "serve" => run_serve(&paths, &ont),
        "hop" => {
            let Some(node) = positional.first() else {
                eprintln!("sare: hop needs a node id");
                std::process::exit(1);
            };
            let depth = value("-d").and_then(|d| d.parse().ok()).unwrap_or(2);
            serve::Graph::load(&paths)?.hop(node, depth)
        }
        "why" => {
            let Some(node) = positional.first() else {
                eprintln!("sare: why needs a node id");
                std::process::exit(1);
            };
            serve::Graph::load(&paths)?.why(node)
        }
        "viz" => {
            let iterations = value("--iterations")
                .and_then(|n| n.parse().ok())
                .unwrap_or(260);
            viz::run(&paths, value("--out").as_deref(), flag("--dot"), iterations)
        }
        "retype" => {
            let only = positional.first().map(|s| os::kg::slug(s));
            retype::run(&paths, &ont, only.as_deref(), flag("--apply"))?
        }
        "help" | "--help" | "-h" | "" => {
            print!("{USAGE}");
            0
        }
        other => {
            eprintln!("sare: unknown command {other}\n\n{USAGE}");
            1
        }
    };
    std::process::exit(code);
}
