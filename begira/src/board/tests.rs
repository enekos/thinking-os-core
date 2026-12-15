use super::*;
use anyhow::Context;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};

fn deployment(env: &str, sha: &str, state: &str) -> Value {
    json!({"environment":env, "ref":{"name":"v2.1"}, "commitOid":sha, "createdAt":"2026-03-20T12:05:00Z",
        "latestStatus":{"state":state,"createdAt":"2026-03-20T12:06:00Z"}})
}

fn pr(number: u64, author: &str, requested: bool) -> Value {
    let requests = if requested {
        json!([{"requestedReviewer":{"login":"devon"}}])
    } else {
        json!([{"requestedReviewer":{}}])
    };
    json!({"number":number,"title":"Fix cache expiry","author":{"login":author},"headRefName":"fix/cache","isDraft":false,
        "reviewDecision":null,"latestReviews":{"nodes":[{"state":"COMMENTED"}]},
        "reviewThreads":{"totalCount":3,"nodes":[{"isResolved":true},{"isResolved":false},{"isResolved":false}]},
        "reviewRequests":{"nodes":requests},
        "commits":{"nodes":[{"commit":{"oid":"aaaaaaaabbbb","statusCheckRollup":{"state":"SUCCESS"},
            "deployments":{"nodes":[deployment("dev","aaaaaaaabbbb","SUCCESS"),deployment("production","ffffffff","FAILURE")]}}}]}})
}

fn page(total: usize, nodes: Value) -> Value {
    let mut merged = pr(6, "sam", false);
    merged["commits"] = Value::Null;
    merged["mergeCommit"] = json!({"oid":"ffffffff", "deployments":{"nodes":[deployment("production","ffffffff","FAILURE")]}});
    json!({"data":{"viewer":{"login":"devon"},"repository":{
        "open":{"totalCount":total,"nodes":nodes}, "merged":{"nodes":[merged]},
        "deployments":{"nodes":[deployment("production","ffffffff","FAILURE"),deployment("production","aaaaaaaa","SUCCESS"),deployment("dev","aaaaaaaabbbb","SUCCESS")]}
    }}})
}

fn render(board: &Board, w: u16, h: u16) -> Result<String> {
    let mut t = Terminal::new(TestBackend::new(w, h))?;
    t.draw(|f| board.draw(f))?;
    Ok(t.backend()
        .buffer()
        .content
        .chunks(usize::from(w))
        .map(|row| {
            row.iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

#[test]
fn accurate_paging_personal_filters_and_selection_survive_refresh() -> Result<()> {
    assert!(data::parse("[false]").is_err());
    let first = page(3, json!([pr(1, "sam", false), pr(2, "devon", false)]));
    let second = page(3, json!([pr(3, "sky", true)]));
    assert!(data::parse(&json!([first]).to_string()).is_err());
    let mut b = Board::new("acme/repo");
    b.apply(data::parse(&json!([first, second]).to_string())?);
    let list = |b: &Board| b.cards().iter().map(|c| c.number.get()).collect::<Vec<_>>();
    assert_eq!(list(&b), [3, 2, 1]);
    b.selected = 1;
    b.apply(data::parse(
        &json!([page(2, json!([pr(1, "sam", false), pr(2, "devon", false)]))]).to_string(),
    )?);
    assert_eq!(b.selected, 0);
    b.filter = Filter::Mine;
    assert_eq!(list(&b), [2]);
    b.filter = Filter::Requested;
    assert!(list(&b).is_empty());
    assert!(render(&b, 52, 10)?.contains("No PRs"));
    Ok(())
}

#[test]
fn repo_and_commit_deployments_stay_separate_and_latest_failure_wins() -> Result<()> {
    let mut b = Board::new("acme/repo");
    b.apply(data::parse(
        &json!([page(1, json!([pr(4, "devon", false)]))]).to_string(),
    )?);
    let view = render(&b, 80, 15)?;
    assert!(
        view.contains("✕ prod v2.1") && !view.contains("✓ prod"),
        "{view}"
    );
    let status = view
        .lines()
        .find(|line| line.contains("Commented"))
        .context("missing card")?;
    assert!(status.contains("2 open") && status.contains("1 resolved") && status.contains("CI ✓"));
    assert!(status.contains("✓dev") && !status.contains("prod"));
    b.filter = Filter::Merged;
    assert!(render(&b, 80, 14)?.contains("✕prod"));
    b.history = Some(0);
    let log = render(&b, 68, 16)?;
    assert!(
        log.contains("failure") && log.contains("03-20 12:06Z") && log.contains("#6"),
        "{log}"
    );
    Ok(())
}

#[test]
fn no_deployments_and_permission_failures_are_distinct() -> Result<()> {
    let mut b = Board::new("acme/service");
    let mut card = pr(8, "sam", false);
    card["reviewThreads"]["totalCount"] = json!(101);
    card["title"] = json!("\u{001b}]52;bad\u{0007}🚀");
    let mut raw = page(1, json!([card]));
    for (field, expected) in [
        (Value::Null, "Deployments unavailable"),
        (json!({"nodes":[]}), "No GitHub deployments"),
    ] {
        raw["data"]["repository"]["deployments"] = field;
        b.apply(data::parse(&json!([raw]).to_string())?);
        let view = render(&b, 68, 14)?;
        assert!(
            view.contains(expected) && view.contains("2+ open") && !view.contains(['\x1b', '\x07'])
        );
        for (w, h) in [(12, 5), (22, 7), (38, 9), (56, 12)] {
            render(&b, w, h)?;
        }
    }
    Ok(())
}
