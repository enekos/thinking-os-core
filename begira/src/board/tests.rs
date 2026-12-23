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
        "createdAt":"2026-03-12T08:00:00Z",
        "reviewDecision":null,"latestReviews":{"nodes":[{"state":"COMMENTED"}]},
        "reviewThreads":{"totalCount":3,"nodes":[{"isResolved":true},{"isResolved":false},{"isResolved":false}]},
        "reviewRequests":{"nodes":requests},
        "commits":{"nodes":[{"commit":{"oid":"aaaaaaaabbbb","statusCheckRollup":{"state":"SUCCESS"},
            "deployments":{"nodes":[deployment("dev","aaaaaaaabbbb","SUCCESS"),deployment("production","ffffffff","FAILURE")]}}}]}})
}

pub(super) fn page(total: usize, nodes: Value) -> Value {
    let mut merged = pr(6, "sam", false);
    merged["commits"] = Value::Null;
    merged["mergedAt"] = json!("2026-03-19T13:00:00Z");
    merged["updatedAt"] = merged["mergedAt"].clone();
    merged["mergeCommit"] = json!({"oid":"ffffffff", "deployments":{"nodes":[deployment("production","ffffffff","FAILURE")]}});
    json!({"data":{"viewer":{"login":"devon"},"repository":{
        "description":"Release cache for the harbor fleet","isArchived":false,
        "defaultBranchRef":{"name":"main","target":{"oid":"ffffffff00","committedDate":"2026-03-21T09:00:00Z","statusCheckRollup":{"state":"SUCCESS"}}},
        "tags":{"totalCount":41,"nodes":[
            {"name":"v2.1","target":{"oid":"tagobject","target":{"oid":"ffffffff","committedDate":"2026-03-20T11:00:00Z"}}},
            {"name":"v2.0","target":{"oid":"aaaaaaaa","committedDate":"2026-03-01T11:00:00Z"}},
            {"name":"nightly","target":null}]},
        "releases":{"nodes":[{"tagName":"v2.1","name":"Harbor 2.1","isDraft":false,"isPrerelease":false,"isLatest":true,"publishedAt":"2026-03-20T12:00:00Z"}]},
        "open":{"totalCount":total,"nodes":nodes}, "merged":{"nodes":[merged],"pageInfo":{"more":false,"cursor":null}},
        "deployments":{"nodes":[deployment("production","ffffffff","FAILURE"),deployment("production","aaaaaaaa","SUCCESS"),deployment("dev","aaaaaaaabbbb","SUCCESS")]}
    }}})
}

/// PR pages, plus the catalog the first page carries.
fn load(board: &mut Board, pages: &[Value]) -> Result<()> {
    board.apply(data::parse(&Value::from(pages.to_vec()).to_string())?);
    let first = pages.first().context("missing page")?;
    board.apply_catalog(data::parse_catalog(&first.to_string())?);
    Ok(())
}

fn render(board: &mut Board, w: u16, h: u16) -> Result<String> {
    let mut t = Terminal::new(TestBackend::new(w, h))?;
    t.draw(|f| board.draw(f, &mut Targets::default()))?;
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
    load(&mut b, &[first, second])?;
    let list = |b: &Board| b.cards().iter().map(|c| c.number.get()).collect::<Vec<_>>();
    assert_eq!(list(&b), [2, 3, 1]);
    b.selected = 2;
    load(
        &mut b,
        &[page(2, json!([pr(1, "sam", false), pr(2, "devon", false)]))],
    )?;
    assert_eq!(b.selected, 1);
    b.filter = Filter::Mine;
    assert_eq!(list(&b), [2]);
    b.filter = Filter::Requested;
    assert!(list(&b).is_empty());
    assert!(render(&mut b, 52, 10)?.contains("No PRs"));
    Ok(())
}

#[test]
fn repo_and_commit_deployments_stay_separate_and_latest_failure_wins() -> Result<()> {
    let mut b = Board::new("acme/repo");
    load(&mut b, &[page(1, json!([pr(4, "devon", false)]))])?;
    let view = render(&mut b, 80, 15)?;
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
    assert!(render(&mut b, 80, 14)?.contains("✕prod"));
    b.history = Some(0);
    let log = render(&mut b, 68, 16)?;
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
        load(&mut b, &[raw.clone()])?;
        let view = render(&mut b, 68, 14)?;
        assert!(
            view.contains(expected) && view.contains("2+ open") && !view.contains(['\x1b', '\x07'])
        );
        for (w, h) in [(12, 5), (22, 7), (38, 9), (56, 12)] {
            render(&mut b, w, h)?;
        }
    }
    Ok(())
}

pub(super) fn merge(number: u64, day: u8, updated: u8) -> Value {
    let mut entry = pr(number, "sam", false);
    entry["mergedAt"] = json!(format!("2026-03-{day:02}T13:00:00Z"));
    entry["updatedAt"] = json!(format!("2026-03-{updated:02}T13:00:00Z"));
    entry["commits"] = Value::Null;
    entry["mergeCommit"] = json!({"oid":"ffffffff", "deployments":{"nodes":[deployment("production","ffffffff","SUCCESS")]}});
    entry
}

#[test]
fn the_default_view_keeps_three_actual_merges_below_my_open_prs() -> Result<()> {
    let mut mine = pr(4, "devon", false);
    mine["isDraft"] = json!(true);
    let mut raw = page(3, json!([pr(1, "sam", true), mine, pr(3, "sky", false)]));
    raw["data"]["repository"]["merged"]["nodes"] = json!([
        merge(40, 1, 29),
        merge(43, 23, 25),
        merge(42, 24, 24),
        merge(41, 22, 22)
    ]);
    let mut board = Board::new("acme/repo");
    load(&mut board, &[raw])?;
    for (width, height) in [(80, 22), (46, 12), (32, 10)] {
        let view = render(&mut board, width, height)?;
        let (open, merged) = view
            .split_once("Latest merges")
            .context("missing pinned merges")?;
        assert!(open.contains("› #4 ") && open.contains("you"), "{view}");
        let ids = merged
            .lines()
            .filter_map(|row| row.split_once('#')?.1.split_whitespace().next())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["42", "43", "41"], "{view}");
        assert!(merged.contains("03-24"), "{view}");
        if width == 80 {
            assert!(merged.contains("✓prod"));
        }
    }
    board.filter = Filter::Merged;
    let detail = render(&mut board, 80, 22)?;
    assert!(detail.contains("› #42 ") && detail.contains("#40 "));
    assert_eq!(detail.matches("#42 ").count(), 1);
    Ok(())
}

#[test]
fn board_targets_follow_visible_cards_and_filters() -> Result<()> {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let mut b = Board::new("acme/repo");
    load(
        &mut b,
        &[page(2, json!([pr(1, "sam", false), pr(2, "devon", false)]))],
    )?;
    let mut t = Terminal::new(TestBackend::new(72, 15))?;
    let mut targets = Targets::default();
    t.draw(|f| b.draw(f, &mut targets))?;
    let hit = |column, row| {
        targets.hit(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::empty(),
        })
    };
    assert_eq!(hit(19, 0), Some(Click::Key(KeyCode::Char('m'))));
    assert_eq!(hit(5, 1), Some(Click::Key(KeyCode::Char('d'))));
    assert_eq!(hit(5, 5), hit(5, 6));
    assert_eq!(
        b.click(hit(5, 6).context("missing card")?),
        Some(KeyCode::Enter)
    );
    assert_eq!(b.selected, 1);
    assert_eq!(hit(5, 13), Some(Click::Merge(0)));
    assert_eq!(hit(4, 14), Some(Click::Key(KeyCode::Enter)));
    Ok(())
}

#[test]
fn a_tall_pane_shows_environment_tiles_tabs_ages_and_tags() -> Result<()> {
    let mut b = Board::new("acme/harbor");
    load(
        &mut b,
        &[page(2, json!([pr(4, "devon", false), pr(5, "sam", true)]))],
    )?;
    let view = render(&mut b, 96, 30)?;
    println!("{view}");
    for text in [
        "harbor   acme  ·  main ✓ fffffff  ·  pushed 3h ago",
        "Release cache for the harbor fleet",
        "╭ ✓ dev ",
        "╭ ✕ prod ",
        "v2.1",
        " Open 2   Mine 1   Requested 1   Merged   Deploys   Tags 41",
        "◷ 9d  you",
        "◷ 9d  @sam",
        "opened 12 Mar",
        "Latest tags",
        "Nothing merged since · R all",
        "◆ v2.1",
        "Latest",
        "✕prod",
        "◇ v2.0",
        "2w ago",
    ] {
        assert!(view.contains(text), "{text} missing in\n{view}");
    }
    // An annotated tag resolves to its commit. A tag of something else is skipped.
    assert_eq!(b.releases().len(), 2);
    b.show(Tab::Tags);
    let tags = render(&mut b, 96, 30)?;
    println!("{tags}");
    assert!(tags.contains("› ◆ v2.1") && tags.contains("#6") && tags.contains("Harbor 2.1"));
    assert!(tags.contains("20 Mar 12:00 UTC") && tags.contains(" Tags 41 "));
    b.show(Tab::Deploys);
    b.next_environment();
    let deploys = render(&mut b, 96, 30)?;
    println!("{deploys}");
    assert_eq!(b.environment.as_deref(), Some("dev"));
    assert_eq!(b.rollouts().len(), 1);
    assert!(deploys.contains("› ✓ dev") && !deploys.contains("✕ prod    failure"));
    b.next_environment();
    assert_eq!(b.rollouts().len(), 2);
    b.next_environment();
    assert_eq!(b.environment, None);
    Ok(())
}

#[test]
fn tabs_tiles_and_pinned_tags_are_clickable_and_keys_cycle() -> Result<()> {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let mut b = Board::new("acme/harbor");
    load(&mut b, &[page(1, json!([pr(4, "devon", false)]))])?;
    let mut t = Terminal::new(TestBackend::new(96, 30))?;
    let mut targets = Targets::default();
    t.draw(|f| b.draw(f, &mut targets))?;
    let view = render(&mut b, 96, 30)?;
    let at = |text: &str| -> Result<(u16, u16)> {
        let (row, line) = view
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(text))
            .context("missing text")?;
        let column = line.split(text).next().unwrap_or_default().chars().count();
        Ok((u16::try_from(column + 1)?, u16::try_from(row)?))
    };
    let hit = |(column, row): (u16, u16)| {
        targets.hit(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::empty(),
        })
    };
    assert_eq!(hit(at("Tags 41")?), Some(Click::Key(KeyCode::Char('6'))));
    assert_eq!(hit(at("Merged")?), Some(Click::Key(KeyCode::Char('4'))));
    assert_eq!(hit(at("✕ prod")?), Some(Click::Environment(1)));
    assert_eq!(hit(at("◇ v2.0")?), Some(Click::Tag(1)));
    assert_eq!(b.click(Click::Environment(1)), None);
    assert_eq!(b.tab(), Tab::Deploys);
    assert_eq!(b.environment.as_deref(), Some("production"));
    assert_eq!(b.click(Click::Tag(1)), None);
    assert_eq!((b.tab(), b.tags), (Tab::Tags, Some(1)));
    assert_eq!(escape("release/v1 #2"), "release/v1%20%232");
    Ok(())
}

#[test]
fn slash_opens_the_repository_picker_over_the_board() -> Result<()> {
    let mut b = Board::new("acme/harbor");
    load(&mut b, &[page(1, json!([pr(4, "devon", false)]))])?;
    b.directory = picker::Directory::with(&[("acme/harbor", false), ("acme/hull", true)]);
    b.picker = Some(picker::Picker::default());
    let view = render(&mut b, 80, 20)?;
    assert!(
        view.contains("Open repository") && view.contains("acme/harbor") && view.contains("here"),
        "{view}"
    );
    assert!(view.contains("archived") && view.contains("2/2"), "{view}");
    let mut t = Terminal::new(TestBackend::new(80, 20))?;
    let mut targets = Targets::default();
    t.draw(|f| b.draw(f, &mut targets))?;
    let row = view
        .lines()
        .position(|l| l.contains("acme/hull"))
        .context("missing row")?;
    let hit = targets.hit(ratatui::crossterm::event::MouseEvent {
        kind: ratatui::crossterm::event::MouseEventKind::Down(
            ratatui::crossterm::event::MouseButton::Left,
        ),
        column: 10,
        row: u16::try_from(row)?,
        modifiers: KeyModifiers::empty(),
    });
    assert_eq!(hit, Some(Click::Select(1)));
    b.picker = None;
    assert!(!render(&mut b, 80, 20)?.contains("Open repository"));
    Ok(())
}

#[test]
fn a_board_without_a_catalog_says_it_is_loading() -> Result<()> {
    let mut b = Board::new("acme/harbor");
    b.apply(data::parse(
        &json!([page(1, json!([pr(4, "devon", false)]))]).to_string(),
    )?);
    let view = render(&mut b, 80, 16)?;
    assert!(
        view.contains("Loading deployments") && view.contains("#4"),
        "{view}"
    );
    b.show(Tab::Tags);
    assert!(b.all_tags);
    assert!(render(&mut b, 80, 16)?.contains("Loading…"));
    Ok(())
}

#[test]
fn board_and_repository_picker_use_the_same_theme() -> Result<()> {
    let mut b = Board::new("acme/harbor");
    load(&mut b, &[page(1, json!([pr(4, "devon", false)]))])?;
    b.directory = picker::Directory::with(&[("acme/harbor", false), ("acme/hull", false)]);
    let mut terminal = Terminal::new(TestBackend::new(90, 28))?;
    for theme in [Theme::Light, Theme::Dark] {
        b.theme = theme;
        for picker in [None, Some(picker::Picker::default())] {
            b.picker = picker;
            terminal.draw(|frame| b.draw(frame, &mut Targets::default()))?;
            let buffer = terminal.backend().buffer();
            theme.assert_readable(buffer);
            let bg = buffer.cell((0, 0)).context("missing cell")?.bg;
            assert!(
                matches!(bg, ratatui::style::Color::Rgb(r, _, _) if (r > 128) == (theme == Theme::Light))
            );
        }
    }
    Ok(())
}
