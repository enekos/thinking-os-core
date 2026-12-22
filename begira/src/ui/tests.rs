use super::*;
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyEvent, MouseButton, MouseEventKind},
};

pub(super) fn render(app: &mut App, w: u16, h: u16) -> Result<String> {
    let mut t = Terminal::new(TestBackend::new(w, h))?;
    t.draw(|f| app.draw(f))?;
    let buf = t.backend().buffer();
    Ok(buf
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

fn press(app: &mut App, k: KeyCode) -> Result<()> {
    assert!(app.handle(Event::Key(KeyEvent::new(k, KeyModifiers::empty())))?);
    Ok(())
}

#[test]
fn narrow_pane_renders_all_sections_and_reflows() -> Result<()> {
    let mut app = App::new(vec![Pr::parse("acme/harbor#182")?], true)?;
    let small = render(&mut app, 44, 46)?;
    for snippet in [
        "#182",
        "Open",
        "Keep the last successful",
        "@mira",
        "bug",
        "ready for review",
        "Verified?",
        "Publish",
        "Keep last",
        "Verification",
        "Changes",
        "src/cache.rs",
        "-     cache.clear();",
        "+     if next.verified()",
    ] {
        assert!(small.contains(snippet), "{snippet:?} missing in {small}");
    }
    let narrow = app.page.rows.len();
    let large = render(&mut app, 100, 40)?;
    assert!(large.contains("Keep the last successful build in the release cache"));
    assert!(app.page.rows.len() < narrow);
    for width in [1, 15, 16, 24, 32, 55, 80] {
        render(&mut app, width, 5)?;
    }
    Ok(())
}

#[test]
fn shortcuts_and_file_picker_reach_the_requested_patch() -> Result<()> {
    let mut app = App::new(vec![Pr::parse("acme/harbor#182")?], true)?;
    render(&mut app, 58, 8)?;
    press(&mut app, KeyCode::Char('d'))?;
    assert!(render(&mut app, 58, 8)?.contains("Changes   2 files"));
    press(&mut app, KeyCode::Char('f'))?;
    let files = render(&mut app, 58, 8)?;
    assert!(files.contains("› src/cache.rs") && files.contains("+3 −1"));
    press(&mut app, KeyCode::Down)?;
    press(&mut app, KeyCode::Enter)?;
    assert!(render(&mut app, 58, 8)?.contains("keeps_previous_release"));
    press(&mut app, KeyCode::Char('g'))?;
    assert!(render(&mut app, 58, 8)?.contains("@mira"));
    Ok(())
}

#[test]
fn diff_failure_keeps_description_and_terminal_controls_are_inert() -> Result<()> {
    let mut app = App::new(vec![Pr::parse("acme/harbor#182")?], true)?;
    app.data.patch = Load::Error("diff unavailable".into());
    if let Load::Ready(info) = &mut app.data.details {
        info.title = "hello\u{1b}]52;bad\u{07}".into();
        info.body = Some("<!-- template -->\n**Visible**".into());
    }
    let view = render(&mut app, 60, 24)?;
    assert!(view.contains("Visible") && view.contains("diff unavailable"));
    assert!(!view.contains("template") && !view.contains(['\u{1b}', '\u{7}']));
    Ok(())
}

#[test]
fn history_is_bounded_and_repeated_mentions_keep_the_scroll_position() -> Result<()> {
    let mut app = App::new(vec![Pr::parse("acme/harbor#1")?], true)?;
    for n in 2..40 {
        app.receive(vec![Pr::parse(&format!("acme/harbor#{n}"))?])?;
    }
    assert_eq!(app.prs.len(), 32);
    app.top = 3;
    app.receive(vec![Pr::parse("acme/harbor#39")?])?;
    assert_eq!(app.top, 3);
    press(&mut app, KeyCode::Right)?;
    assert!(render(&mut app, 60, 12)?.contains("#38 "));
    Ok(())
}

fn demo() -> Result<App> {
    App::new(vec![Pr::parse("acme/harbor#182")?], true)
}

fn review_body() -> Result<Load<Vec<ReviewBody>>> {
    Ok(Load::Ready(reviews::parse_bodies(
        r#"[{"data":{"repository":{"pullRequest":{"reviews":{
        "totalCount":1, "nodes":[{
            "fullDatabaseId":"6000000123", "author":{"login":"alex"},
            "state":"COMMENTED", "submittedAt":"2026-01-01T12:00:00Z",
            "body":"**Review summary**\n\n- first\n- second\n- third\n- fourth\n- fifth\n- sixth\n- final point"
        }]
    }}}}}]"#,
    )?))
}

#[test]
fn review_bodies_expand_without_affecting_unresolved_navigation() -> Result<()> {
    let mut app = demo()?;
    app.data.bodies = review_body()?;
    let page = render(&mut app, 90, 60)?;
    assert!(page.contains("2 unresolved"));
    assert!(page.contains("◆ 1 review") && page.contains("Review summary"));
    assert!(page.contains("c to open full review") && !page.contains("final point"));
    press(&mut app, KeyCode::Char('c'))?;
    let list = render(&mut app, 70, 13)?;
    let (_, after_open) = list
        .split_once("Open CodeRabbit")
        .context("missing open thread")?;
    let (_, after_body) = after_open
        .split_once("PR review @alex")
        .context("missing review")?;
    assert!(after_body.contains("Resolved"));
    press(&mut app, KeyCode::Down)?;
    press(&mut app, KeyCode::Down)?;
    press(&mut app, KeyCode::Enter)?;
    let full = render(&mut app, 70, 18)?;
    assert!(
        full.contains("›▎ @alex  Commented") && full.contains("final point"),
        "{full}"
    );
    press(&mut app, KeyCode::Char('u'))?;
    assert!(render(&mut app, 60, 12)?.contains("›▎ ● Unresolved"));
    Ok(())
}

#[test]
fn incoming_review_link_focuses_an_existing_pull_after_reflow() -> Result<()> {
    let mut app = demo()?;
    render(&mut app, 64, 12)?;
    app.receive(vec![Pr::parse(
        "https://github.com/acme/harbor/pull/182#pullrequestreview-6000000123",
    )?])?;
    assert_eq!(app.prs.len(), 1);
    app.data.bodies = review_body()?;
    app.data.reviews = Load::Ready(vec![]);
    for width in [65, 36] {
        let view = render(&mut app, width, 18)?;
        assert!(
            view.contains("›▎ @alex") && view.contains("final point"),
            "{view}"
        );
    }
    press(&mut app, KeyCode::Char('c'))?;
    assert!(render(&mut app, 60, 10)?.contains("› ◆ PR review @alex"));
    press(&mut app, KeyCode::Esc)?;
    press(&mut app, KeyCode::Char('g'))?;
    assert!(render(&mut app, 50, 10)?.contains("@mira"));
    Ok(())
}

#[test]
fn either_review_source_can_fail_independently() -> Result<()> {
    let mut app = demo()?;
    app.data.bodies = Load::Error("failed".into());
    press(&mut app, KeyCode::Char('c'))?;
    let list = render(&mut app, 70, 12)?;
    assert!(list.contains("PR reviews unavailable") && list.contains("Open @devon"));
    app.data.bodies = review_body()?;
    app.data.reviews = Load::Error("failed".into());
    let list = render(&mut app, 70, 12)?;
    assert!(list.contains("Inline threads unavailable") && list.contains("PR review @alex"));
    press(&mut app, KeyCode::Enter)?;
    assert!(render(&mut app, 70, 18)?.contains("final point"));
    Ok(())
}

#[test]
fn threads_anchor_to_the_correct_side_and_keep_replies() -> Result<()> {
    let mut app = demo()?;
    let screen = render(&mut app, 88, 60)?;
    let positions = [
        "cache.clear();",
        "Resolved  −27",
        "if next.verified()",
        "Unresolved  L27",
        "@devon",
        "↳ @mira",
        "cache.replace(next)",
        "assert_eq!",
        "Unresolved  L46",
        "CodeRabbit",
    ]
    .map(|s| screen.find(s).expect("missing inline row"));
    assert!(
        positions.windows(2).all(|p| p.first() < p.last()),
        "{screen}"
    );
    assert!(screen.contains("2 unresolved") && screen.contains("Resolved  −27  @soren"));
    press(&mut app, KeyCode::Char('c'))?;
    let list = render(&mut app, 76, 15)?;
    assert!(list.contains("@devon") && list.contains("CodeRabbit") && list.contains("↳ 1"));
    press(&mut app, KeyCode::End)?;
    press(&mut app, KeyCode::Enter)?;
    assert!(render(&mut app, 78, 13)?.contains("Thanks for replacing"));
    Ok(())
}

#[test]
fn unresolved_navigation_skips_resolved_and_wraps() -> Result<()> {
    let mut app = demo()?;
    render(&mut app, 55, 14)?;
    for (key, who) in [
        ('u', "@devon"),
        ('u', "CodeRabbit"),
        ('u', "@devon"),
        ('U', "CodeRabbit"),
    ] {
        press(&mut app, KeyCode::Char(key))?;
        let view = render(&mut app, 55, 14)?;
        assert!(
            view.contains(who) && view.contains("›▎ ● Unresolved"),
            "{view}"
        );
    }
    Ok(())
}

#[test]
fn outdated_threads_never_attach_to_reused_line_numbers() -> Result<()> {
    let mut app = demo()?;
    if let Load::Ready(threads) = &mut app.data.reviews {
        let t = threads.first_mut().context("missing thread")?;
        t.is_outdated = true;
        t.original_line = Some(27);
        t.line = None;
    }
    let view = render(&mut app, 75, 70)?;
    assert!(view.contains("● 1 unresolved  ◌ 1 outdated"));
    let (diff, detached) = view
        .split_once("Outdated threads")
        .context("missing section")?;
    assert!(!diff.contains("@devon"));
    assert!(detached.contains("◌ Outdated  src/cache.rs  was L27") && detached.contains("@devon"));
    press(&mut app, KeyCode::Char('c'))?;
    let view = render(&mut app, 75, 12)?;
    assert!(view.contains("› ● Open CodeRabbit"));
    Ok(())
}

#[test]
fn unavailable_diff_does_not_hide_unresolved_feedback() -> Result<()> {
    let mut app = demo()?;
    app.data.patch = Load::Error("Patch too large".to_owned());
    let view = render(&mut app, 76, 60)?;
    assert!(
        view.contains("Patch too large") && view.contains("@devon") && view.contains("CodeRabbit")
    );
    Ok(())
}

#[test]
fn label_autocomplete_needs_explicit_confirmation_and_preserves_labels() -> Result<()> {
    let mut app = demo()?;
    for confirm in [false, true] {
        for c in "lNEE".chars() {
            press(&mut app, KeyCode::Char(c))?;
        }
        press(&mut app, KeyCode::Tab)?;
        let view = render(&mut app, 65, 11)?;
        assert!(view.contains("Find label  needs tests") && !view.contains("documentation"));
        press(&mut app, KeyCode::Enter)?;
        assert!(render(&mut app, 65, 11)?.contains("Add “needs tests”"));
        press(
            &mut app,
            if confirm {
                KeyCode::Char('y')
            } else {
                KeyCode::Esc
            },
        )?;
        let summary = render(&mut app, 65, 16)?;
        assert_eq!(summary.contains("needs tests"), confirm);
        assert!(summary.contains("bug") && summary.contains("ready for review"));
    }
    Ok(())
}

#[test]
fn ci_states_and_errors_are_distinguishable_from_no_runs() -> Result<()> {
    let mut app = demo()?;
    assert!(render(&mut app, 70, 12)?.contains("CI 2/4"));
    press(&mut app, KeyCode::Char('i'))?;
    let view = render(&mut app, 70, 12)?;
    assert!(view.contains("Queued") && view.contains("macOS") && view.contains("Passed"));
    if let Load::Ready(report) = &mut app.data.checks
        && let Some(check) = report.checks.first_mut()
    {
        check.state = checks::State::Failed;
    }
    assert!(render(&mut app, 70, 12)?.contains("✕ CI 1 failed"));
    app.data.checks = Load::Error("Access denied".into());
    let view = render(&mut app, 70, 12)?;
    assert!(view.contains("CI unavailable") && !view.contains("No CI runs"));
    app.data.checks = demo()?.data.checks;
    if let Load::Ready(report) = &mut app.data.checks {
        report.checks.clear();
    }
    app.data.reviews = Load::Error("Reviews failed".into());
    let view = render(&mut app, 80, 12)?;
    assert!(view.contains("No CI runs") && view.contains("Threads unavailable"));
    Ok(())
}

#[test]
fn diagrams_keep_markdown_and_reflow_without_wrapping_edges() -> Result<()> {
    let mut app = demo()?;
    let Load::Ready(info) = &mut app.data.details else {
        anyhow::bail!("missing demo")
    };
    info.body = Some("## Before\n\n~~~MERMAID\nflowchart LR\nA[Compile] --> B[Verify] --> C[Release]\n~~~\n\n- [x] After".into());
    let wide = render(&mut app, 85, 32)?;
    assert!(
        wide.lines()
            .any(|l| l.contains("Compile") && l.contains("►") && l.contains("Release")),
        "{wide}"
    );
    let narrow = render(&mut app, 30, 42)?;
    assert_eq!(narrow.matches('▼').count(), 2, "{narrow}");
    assert!(!narrow.contains("flowchart LR"));
    assert!(narrow.contains("Before") && narrow.contains("[x] After"));
    assert!(
        app.page
            .rows
            .iter()
            .take(app.page.changes)
            .all(|l| l.width() <= 28)
    );
    press(&mut app, KeyCode::Char('m'))?;
    assert!(render(&mut app, 36, 24)?.contains("Flowchart   1/1"));
    press(&mut app, KeyCode::Char('s'))?;
    assert!(render(&mut app, 75, 12)?.contains("flowchart LR"));
    press(&mut app, KeyCode::Esc)?;
    press(&mut app, KeyCode::Char('d'))?;
    assert!(render(&mut app, 56, 10)?.contains("Changes   2 files"));
    Ok(())
}

#[test]
fn diagrams_pan_and_switch_without_switching_prs() -> Result<()> {
    let mut app = App::new(vec![Pr::parse("a/b#1")?, Pr::parse("a/b#2")?], true)?;
    let Load::Ready(info) = &mut app.data.details else {
        anyhow::bail!("missing demo")
    };
    info.body = Some("```mermaid\ngraph TD; A-->B\n```\n\nSome text\n\n```mermaid\nsequenceDiagram\nClient->>Middle: Call\nMiddle->>VeryLast: Call\n```".into());
    let page = render(&mut app, 32, 38)?;
    assert!(
        page.contains("m pan") && page.contains("Some text"),
        "{page}"
    );
    press(&mut app, KeyCode::Char('m'))?;
    press(&mut app, KeyCode::Char('n'))?;
    let left = render(&mut app, 32, 20)?;
    assert!(
        left.contains("2/2") && left.contains("Client") && !left.contains("VeryLast"),
        "{left}"
    );
    for _ in 0..15 {
        press(&mut app, KeyCode::Right)?;
    }
    let right = render(&mut app, 32, 20)?;
    assert!(
        right.contains("VeryLast") && !right.contains("Client"),
        "{right}"
    );
    assert_eq!(app.selected, 0);
    press(&mut app, KeyCode::Char('p'))?;
    assert!(render(&mut app, 32, 20)?.contains("Flowchart   1/2"));
    press(&mut app, KeyCode::Esc)?;
    press(&mut app, KeyCode::Right)?;
    assert_eq!(app.selected, 1);
    Ok(())
}

#[test]
fn unrenderable_mermaid_keeps_source_and_literal_examples_stay_literal() -> Result<()> {
    let mut app = demo()?;
    let Load::Ready(info) = &mut app.data.details else {
        anyhow::bail!("missing demo")
    };
    info.body = Some("````md\n```mermaid\nflowchart LR\nA-->B\n```\n````\n\n```mermaid\ngantt\n  title Roadmap\n```\n\n```mermaid\ngraph TD\nA[unfinished\n```\n\n**Done**".into());
    let page = render(&mut app, 80, 48)?;
    assert!(
        page.contains("A-->B")
            && page.contains("title Roadmap")
            && page.contains("A[unfinished")
            && page.contains("Done"),
        "{page}"
    );
    assert_eq!(page.matches("Mermaid · source").count(), 2);
    assert!(!page.contains("m expand") && !page.contains('\u{1f}'));
    Ok(())
}

#[test]
fn browser_shortcut_and_mouse_target_current_pr_without_stealing_label_input() -> Result<()> {
    use ratatui::crossterm::event::MouseEvent;
    let mut app = App::new(vec![Pr::parse("a/b#1")?, Pr::parse("c/d#2")?], true)?;
    assert!(render(&mut app, 58, 12)?.contains("o browser"));
    press(&mut app, KeyCode::Char('o'))?;
    assert!(render(&mut app, 58, 12)?.contains("https://github.com/a/b/pull/1"));
    press(&mut app, KeyCode::Right)?;
    render(&mut app, 58, 12)?;
    app.handle(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 3,
        row: 0,
        modifiers: KeyModifiers::empty(),
    }))?;
    assert!(render(&mut app, 58, 12)?.contains("https://github.com/c/d/pull/2"));
    press(&mut app, KeyCode::Char('l'))?;
    press(&mut app, KeyCode::Char('o'))?;
    assert!(render(&mut app, 58, 12)?.contains("Find label  o"));
    Ok(())
}

#[test]
fn tab_titles_are_bounded_and_terminal_controls_are_inert() -> Result<()> {
    let mut app = demo()?;
    let Load::Ready(info) = &mut app.data.details else {
        anyhow::bail!("missing demo")
    };
    info.title = format!("  Cache\u{1b}\u{07}\u{202e}{}", "á".repeat(140));
    let title = app.title();
    assert!(title.starts_with("Cacheá"));
    assert_eq!(title.chars().count(), 128);
    app.data.details = Load::Error("unavailable".into());
    assert_eq!(app.title(), "acme/harbor#182");
    Ok(())
}

#[test]
fn approve_from_the_pr_or_comments_requires_confirmation_and_preserves_position() -> Result<()> {
    for from_comments in [false, true] {
        let mut app = demo()?;
        render(&mut app, 45, 14)?;
        press(&mut app, KeyCode::Char('u'))?;
        render(&mut app, 45, 14)?;
        let top = app.top;
        let focus = app.review_focus;
        if from_comments {
            press(&mut app, KeyCode::Char('c'))?;
            press(&mut app, KeyCode::Down)?;
        }
        let view = render(&mut app, 45, 14)?;
        assert!(view.contains("a approve"), "{view}");
        press(&mut app, KeyCode::Char('a'))?;
        press(&mut app, KeyCode::Enter)?;
        let confirm = render(&mut app, 45, 14)?;
        assert!(
            confirm.contains("Approve PR #182?") && confirm.contains("abc12345"),
            "{confirm}"
        );
        assert!(confirm.contains("e comment") && confirm.contains("y approve"));
        press(&mut app, KeyCode::Esc)?;
        assert!(app.notice.is_none());
        assert_eq!(matches!(app.overlay, Overlay::Reviews(1)), from_comments);
        press(&mut app, KeyCode::Char('a'))?;
        press(&mut app, KeyCode::Char('y'))?;
        assert!(render(&mut app, 45, 14)?.contains("Demo · Approved #182"));
        assert_eq!(matches!(app.overlay, Overlay::Reviews(1)), from_comments);
        assert_eq!(app.top, top);
        assert_eq!(app.review_focus, focus);
    }
    Ok(())
}

#[test]
fn approval_requires_an_open_pr_and_a_known_commit() -> Result<()> {
    let mut app = demo()?;
    for (state, sha) in [("closed", Some("a".repeat(40))), ("open", None)] {
        let Load::Ready(info) = &mut app.data.details else {
            anyhow::bail!("missing demo")
        };
        info.state = state.into();
        info.head.sha = sha;
        press(&mut app, KeyCode::Char('a'))?;
        assert!(matches!(app.overlay, Overlay::None));
        assert!(app.notice.is_some());
    }
    Ok(())
}

#[test]
fn timeline_interleaves_commits_conversation_reviews_and_replies() -> Result<()> {
    let mut app = demo()?;
    press(&mut app, KeyCode::Char('c'))?;
    press(&mut app, KeyCode::Char('t'))?;
    let screen = render(&mut app, 82, 24)?;
    let positions = [
        "Timeline  ● 2 open  ✓ 1 resolved  ◆ 2 commits",
        "1 commit since review · @devon",
        "Comment @mira",
        "abc1234",
        "Open ↳ @mira",
        "Changes requested @devon",
        "Open @devon",
        "Open CodeRabbit",
        "Resolved @soren",
        "def4567 @mira",
    ]
    .map(|text| {
        screen
            .find(text)
            .unwrap_or_else(|| panic!("missing {text:?} in {screen}"))
    });
    assert!(
        positions.windows(2).all(|p| p.first() < p.last()),
        "{screen}"
    );
    assert!(screen.lines().nth(1).is_some_and(|s| s.ends_with("UTC")));
    for (width, height) in [(16, 5), (26, 8), (42, 14), (80, 25)] {
        let view = render(&mut app, width, height)?;
        assert!(view.contains("Timeline"), "{view}");
    }
    press(&mut app, KeyCode::Down)?;
    press(&mut app, KeyCode::Enter)?;
    assert!(render(&mut app, 75, 12)?.contains("Cover the path where verification"));
    press(&mut app, KeyCode::Esc)?;
    press(&mut app, KeyCode::Char('u'))?;
    assert!(render(&mut app, 48, 13)?.contains("› ● Open @devon"));
    press(&mut app, KeyCode::Char('U'))?;
    assert!(render(&mut app, 48, 13)?.contains("› ● Open CodeRabbit"));
    press(&mut app, KeyCode::Down)?;
    press(&mut app, KeyCode::Char(' '))?;
    assert!(render(&mut app, 60, 12)?.contains("Resolved by @mira"));
    press(&mut app, KeyCode::Esc)?;
    press(&mut app, KeyCode::Enter)?;
    assert!(render(&mut app, 76, 15)?.contains("Thanks for replacing"));
    Ok(())
}

#[test]
fn timeline_review_bodies_open_in_the_reader_and_missing_data_is_explicit() -> Result<()> {
    let mut app = demo()?;
    app.data.bodies = review_body()?;
    if let Load::Ready(list) = &mut app.data.bodies {
        list.first_mut().context("missing body")?.full_database_id = "44".into();
    }
    app.start_at(Start::Timeline);
    let view = render(&mut app, 70, 25)?;
    assert!(view.contains("Review summary"), "{view}");
    for _ in 0..3 {
        press(&mut app, KeyCode::Down)?
    }
    press(&mut app, KeyCode::Enter)?;
    assert!(render(&mut app, 60, 14)?.contains("final point"));
    app.data.reviews = Load::Error("offline".to_owned());
    app.show_timeline();
    let partial = render(&mut app, 70, 19)?;
    assert!(partial.contains("Threads unavailable") && !partial.contains("0 open"));
    press(&mut app, KeyCode::Char('R'))?;
    assert!(!app.overlay.editing());
    app.data.timeline = Some(Load::Error("offline".to_owned()));
    assert!(render(&mut app, 70, 19)?.contains("Timeline unavailable"));
    Ok(())
}

#[test]
fn timeline_request_needs_explicit_confirmation_and_an_eligible_reviewer() -> Result<()> {
    let mut app = demo()?;
    app.show_timeline();
    press(&mut app, KeyCode::Char('R'))?;
    press(&mut app, KeyCode::Enter)?;
    let view = render(&mut app, 64, 14)?;
    assert!(
        view.contains("Request review · abc1234")
            && view.contains("› @devon")
            && view.contains("y send"),
        "{view}"
    );
    assert!(!view.contains("CodeRabbit") && !view.contains("unresolved"));
    press(&mut app, KeyCode::Esc)?;
    assert!(!app.overlay.editing());
    press(&mut app, KeyCode::Char('R'))?;
    press(&mut app, KeyCode::Char('y'))?;
    assert!(render(&mut app, 62, 14)?.contains("Demo · Review requested from @devon"));
    if let Load::Ready(info) = &mut app.data.details {
        info.requested_reviewers.push(crate::github::User {
            login: "devon".into(),
        });
    }
    press(&mut app, KeyCode::Char('R'))?;
    assert!(!app.overlay.editing());
    assert!(render(&mut app, 60, 14)?.contains("Requested @devon"));
    if let Load::Ready(info) = &mut app.data.details {
        info.requested_reviewers.clear();
        info.draft = true;
    }
    press(&mut app, KeyCode::Char('R'))?;
    assert!(!app.overlay.editing());
    if let Load::Ready(info) = &mut app.data.details {
        info.draft = false;
        info.head.sha = Some("changed".into());
    }
    press(&mut app, KeyCode::Char('R'))?;
    assert!(!app.overlay.editing());
    assert!(render(&mut app, 60, 14)?.contains("Head changed"));
    Ok(())
}

fn mouse_at(screen: &str, label: &str) -> Result<event::MouseEvent> {
    let (row, column) = screen
        .lines()
        .enumerate()
        .find_map(|(y, line)| {
            let (before, _) = line.split_once(label)?;
            Some((y, before.width() + label.width() / 2))
        })
        .with_context(|| format!("Missing control {label:?} in {screen}"))?;
    Ok(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        row: row.try_into()?,
        column: column.try_into()?,
        modifiers: KeyModifiers::empty(),
    })
}

fn click_text(app: &mut App, screen: &str, label: &str) -> Result<()> {
    assert!(app.handle(Event::Mouse(mouse_at(screen, label)?))?);
    Ok(())
}

#[test]
fn mouse_opens_the_visible_file_review_diagram_and_check() -> Result<()> {
    let mut app = demo()?;
    let screen = render(&mut app, 82, 28)?;
    click_text(&mut app, &screen, "m expand")?;
    let diagram = render(&mut app, 62, 14)?;
    click_text(&mut app, &diagram, "s source")?;
    let source = render(&mut app, 62, 14)?;
    assert!(source.contains("flowchart LR"));
    click_text(&mut app, &source, "Esc back")?;
    let screen = render(&mut app, 82, 14)?;
    click_text(&mut app, &screen, "CI 2/4")?;
    let checks = render(&mut app, 48, 9)?;
    assert!(checks.contains("Queued"));
    click_text(&mut app, &checks, "Esc back")?;
    let screen = render(&mut app, 82, 14)?;
    click_text(&mut app, &screen, "f files")?;
    let files = render(&mut app, 42, 9)?;
    click_text(&mut app, &files, "tests/cache.rs")?;
    let patch = render(&mut app, 72, 10)?;
    assert!(patch.contains("keeps_previous_release"), "{patch}");
    click_text(&mut app, &patch, "2 unresolved")?;
    press(&mut app, KeyCode::End)?;
    let list = render(&mut app, 55, 7)?;
    click_text(&mut app, &list, "Thanks for replacing")?;
    let inline = render(&mut app, 72, 14)?;
    assert!(
        inline.contains("›▎ ✓ Resolved") && inline.contains("@soren"),
        "{inline}"
    );
    Ok(())
}

#[test]
fn click_resolve_requires_confirmation_then_updates_counts_and_navigation() -> Result<()> {
    let mut app = demo()?;
    render(&mut app, 76, 18)?;
    press(&mut app, KeyCode::Char('u'))?;
    let thread = render(&mut app, 76, 18)?;
    assert!(!thread.contains(['╭', '╰', '╮', '╯']));
    click_text(&mut app, &thread, "x Resolve")?;
    let confirm = render(&mut app, 76, 18)?;
    assert!(
        confirm.contains("Resolve thread?")
            && confirm.contains("L27  src/cache.rs")
            && confirm.contains("@devon")
    );
    assert!(app.overlay.editing());
    // An old reader target cannot activate behind the prompt.
    click_text(&mut app, &thread, "2 unresolved")?;
    press(&mut app, KeyCode::Enter)?;
    assert!(app.overlay.editing());
    click_text(&mut app, &confirm, "Esc cancel")?;
    let again = render(&mut app, 76, 18)?;
    assert!(again.contains("2 unresolved"));
    click_text(&mut app, &again, "x Resolve")?;
    let confirm = render(&mut app, 50, 9)?;
    click_text(&mut app, &confirm, "y Resolve")?;
    let resolved = render(&mut app, 76, 18)?;
    assert!(
        resolved.contains("1 unresolved") && resolved.contains("›▎ ✓ Resolved  L27"),
        "{resolved}"
    );
    assert_eq!(
        app.page.files.first().context("missing file")?.unresolved,
        0
    );
    press(&mut app, KeyCode::Char('u'))?;
    assert_eq!(app.review_focus, Some(ReviewTarget::Thread(1)));
    Ok(())
}

#[test]
fn keyboard_resolution_keeps_selected_thread_after_sorting_and_allows_reopening() -> Result<()> {
    let mut app = demo()?;
    app.data.bodies = review_body()?;
    render(&mut app, 70, 18)?;
    press(&mut app, KeyCode::Char('c'))?;
    press(&mut app, KeyCode::Char('x'))?;
    press(&mut app, KeyCode::Char('y'))?;
    let list = render(&mut app, 70, 18)?;
    assert!(list.contains("› ✓ Resolved @devon"), "{list}");
    assert_eq!(app.selected_thread(), Some(0));
    press(&mut app, KeyCode::Char('x'))?;
    assert!(render(&mut app, 44, 8)?.contains("Reopen thread?"));
    press(&mut app, KeyCode::Char('y'))?;
    let list = render(&mut app, 70, 18)?;
    assert!(list.contains("› ● Open @devon") && list.contains("2 unresolved"));
    assert!(matches!(app.overlay, Overlay::Reviews(0)));
    click_text(&mut app, &list, "Review summary")?;
    press(&mut app, KeyCode::Char('x'))?;
    assert!(!app.overlay.editing());
    assert!(render(&mut app, 70, 18)?.contains("Select an inline thread"));
    Ok(())
}

#[test]
fn timeline_resolves_a_reply_as_one_thread_and_rejects_general_comments() -> Result<()> {
    let mut app = demo()?;
    let page = render(&mut app, 70, 18)?;
    click_text(&mut app, &page, "t timeline")?;
    press(&mut app, KeyCode::Char('x'))?;
    assert!(!app.overlay.editing());
    press(&mut app, KeyCode::Down)?;
    press(&mut app, KeyCode::Down)?;
    let timeline = render(&mut app, 80, 24)?;
    assert!(timeline.contains("› ● Open ↳ @mira"));
    click_text(&mut app, &timeline, "Space text")?;
    let detail = render(&mut app, 80, 24)?;
    click_text(&mut app, &detail, "x resolve")?;
    let confirm = render(&mut app, 80, 24)?;
    assert!(confirm.contains("all 2 comments"));
    click_text(&mut app, &confirm, "y Resolve")?;
    let detail = render(&mut app, 80, 24)?;
    assert!(detail.contains("Resolved by @mira") && detail.contains("1 open  ✓ 2 resolved"));
    press(&mut app, KeyCode::Esc)?;
    let list = render(&mut app, 80, 24)?;
    assert!(list.contains("Resolved @devon") && list.contains("› ✓ Resolved ↳ @mira"));
    click_text(&mut app, &list, "Open CodeRabbit")?;
    assert_eq!(app.review_focus, Some(ReviewTarget::Thread(1)));
    Ok(())
}

#[test]
fn label_picker_and_board_return_work_with_mouse_only() -> Result<()> {
    let mut app = demo()?;
    app.from_board = true;
    let screen = render(&mut app, 80, 16)?;
    click_text(&mut app, &screen, "ready for review")?;
    let picker = render(&mut app, 80, 16)?;
    click_text(&mut app, &picker, "needs tests")?;
    let confirm = render(&mut app, 80, 16)?;
    assert!(confirm.contains("Add “needs tests”"));
    click_text(&mut app, &confirm, "Esc cancel")?;
    let screen = render(&mut app, 80, 16)?;
    assert!(!screen.contains("needs tests"));
    assert!(screen.contains("q back"));
    assert!(!app.handle(Event::Mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        row: 15,
        column: 5,
        modifiers: KeyModifiers::empty()
    }))?);
    Ok(())
}

#[test]
fn double_click_does_not_confirm_a_newly_drawn_send_button() -> Result<()> {
    let mut app = demo()?;
    app.show_timeline();
    let screen = render(&mut app, 16, 10)?;
    assert!(screen.contains("u  R  Esc"), "{screen}");
    let click = Event::Mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        row: 9,
        column: 4,
        modifiers: KeyModifiers::empty(),
    });
    app.handle(click.clone())?;
    assert!(render(&mut app, 16, 10)?.contains("y send"));
    app.handle(click)?;
    assert!(app.overlay.editing());
    press(&mut app, KeyCode::Esc)?;
    assert!(app.notice.is_none());
    Ok(())
}

#[test]
fn merge_control_follows_the_summary_and_stays_above_the_diff() -> Result<()> {
    for width in [16, 28, 44, 80, 120] {
        let mut app = demo()?;
        let screen = render(&mut app, width, 24)?;
        assert!(screen.contains(if width < 28 { "M" } else { "M Merge" }));
        if width >= 80 {
            let mut rows = screen.lines();
            for text in [
                "+5 −1   Open",
                "Keep the last",
                "@mira  fix/cache-cleanup → main",
                "● ready for review",
                "",
                "✓ Mergeable",
                "▸ Answer 2 unresolved threads u  · Wait for 2 checks i",
            ] {
                assert!(
                    rows.next().is_some_and(|row| row.contains(text)),
                    "{text} missing in {screen}"
                );
            }
            assert!(screen.contains("opened 3d ago · updated 23h ago"));
            assert!(!screen.contains("UTC") && !screen.contains("18 Mar"));
        }
        press(&mut app, KeyCode::Char('d'))?;
        let diff = render(&mut app, width, 10)?;
        assert!(
            diff.lines()
                .nth(1)
                .is_some_and(|row| row.contains("2/4") && row.contains('✓')),
            "{diff}"
        );
        let top = app.top;
        click_text(&mut app, &diff, " M")?;
        assert!(app.overlay.editing());
        press(&mut app, KeyCode::Enter)?;
        let panel = render(&mut app, width, 10)?;
        assert!(
            panel.contains("Merge #182?") && panel.contains("Squash") && panel.contains("abc12345"),
            "{panel}"
        );
        press(&mut app, KeyCode::Tab)?;
        press(&mut app, KeyCode::Esc)?;
        assert_eq!(app.top, top);
        assert_eq!(render(&mut app, width, 10)?, diff);
    }
    Ok(())
}

#[test]
fn merge_confirmation_freezes_navigation_and_demo_only_changes_local_state() -> Result<()> {
    let mut app = App::new(
        vec![Pr::parse("acme/harbor#182")?, Pr::parse("acme/harbor#42")?],
        true,
    )?;
    let screen = render(&mut app, 76, 20)?;
    click_text(&mut app, &screen, "M Merge")?;
    let panel = render(&mut app, 76, 15)?;
    assert!(panel.contains("abc12345  →  main") && panel.contains("Demo only"));
    click_text(&mut app, &panel, "Tab change")?;
    assert!(render(&mut app, 76, 15)?.contains("Merge commit"));
    press(&mut app, KeyCode::Right)?;
    press(&mut app, KeyCode::Char(']'))?;
    assert_eq!(app.selected, 0);
    let confirm = render(&mut app, 76, 15)?;
    assert!(confirm.contains("Rebase and merge"));
    click_text(&mut app, &confirm, "y Merge")?;
    let merged = render(&mut app, 76, 15)?;
    assert!(
        merged.contains("Merged locally") && !merged.contains("M Merge"),
        "{merged}"
    );
    press(&mut app, KeyCode::Char('M'))?;
    assert!(!render(&mut app, 76, 15)?.contains("y Merge"));
    Ok(())
}

#[test]
fn blocked_and_unknown_states_explain_why_and_never_ask_for_confirmation() -> Result<()> {
    for (from, to, reason) in [
        ("UNSTABLE", "DIRTY", "Resolve merge conflicts"),
        ("UNSTABLE", "BLOCKED", "Branch rules unmet"),
        ("UNSTABLE", "UNKNOWN", "Waiting for GitHub"),
        ("WRITE", "READ", "Write access required"),
        ("OPEN", "CLOSED", "Reopen this PR"),
        ("OPEN", "MERGED", "Already merged"),
        (
            "\"isDraft\":false",
            "\"isDraft\":true",
            "ark ready for review",
        ),
        (
            "\"isInMergeQueue\":false",
            "\"isInMergeQueue\":true",
            "Already in the merge queue",
        ),
        (
            "\"isMergeQueueEnabled\":false",
            "\"isMergeQueueEnabled\":true",
            "Use the merge queue",
        ),
    ] {
        let mut app = demo()?;
        let response = include_str!("../demo-checks.json").replace(from, to);
        app.data.checks = Load::Ready(checks::parse(&response)?);
        let screen = render(&mut app, 90, 16)?;
        assert!(
            screen.contains(reason) && !screen.contains("M Merge"),
            "{screen}"
        );
        press(&mut app, KeyCode::Char('M'))?;
        press(&mut app, KeyCode::Char('y'))?;
        let details = render(&mut app, 50, 12)?;
        assert!(
            details.contains(reason) && !details.contains("y Merge"),
            "{details}"
        );
    }
    let mut app = demo()?;
    app.stale = true;
    assert!(render(&mut app, 65, 16)?.contains("▸ Cached data"));
    app.stale = false;
    app.data.checks = Load::Error("Access denied".into());
    let screen = render(&mut app, 44, 16)?;
    click_text(&mut app, &screen, "M Why?")?;
    let details = render(&mut app, 44, 16)?;
    assert!(
        details.contains("Access denied") && !details.contains("y Merge"),
        "{details}"
    );
    Ok(())
}

#[test]
fn diff_clicks_must_be_close_in_time_and_position_on_the_same_target() -> Result<()> {
    let mut app = demo()?;
    render(&mut app, 80, 26)?;
    press(&mut app, KeyCode::Char('d'))?;
    let diff = render(&mut app, 80, 26)?;
    let mouse = mouse_at(&diff, "cache.replace(next)")?;
    let target = app.targets.hit(mouse);
    let other = app.targets.hit(mouse_at(&diff, "cache.clear();")?);
    let now = Instant::now();
    assert!(!app.accept_click(mouse, target, now));
    let later = now + Duration::from_secs(1);
    assert!(!app.accept_click(mouse, target, later));
    assert!(!app.accept_click(mouse, other, later));
    assert!(!app.accept_click(mouse, target, later));
    let far = event::MouseEvent {
        column: mouse.column + 5,
        ..mouse
    };
    assert!(!app.accept_click(far, target, later));
    assert!(app.accept_click(far, target, later));
    assert!(!app.accept_click(far, target, later));
    Ok(())
}

#[test]
fn drag_or_scroll_interrupts_a_double_click_and_release_does_not() -> Result<()> {
    let mut app = demo()?;
    render(&mut app, 80, 26)?;
    press(&mut app, KeyCode::Char('d'))?;
    let diff = render(&mut app, 80, 26)?;
    let mouse = mouse_at(&diff, "cache.replace(next)")?;
    app.handle(Event::Mouse(mouse))?;
    for kind in [
        MouseEventKind::Drag(MouseButton::Left),
        MouseEventKind::ScrollDown,
    ] {
        app.handle(Event::Mouse(event::MouseEvent { kind, ..mouse }))?;
        app.handle(Event::Mouse(mouse))?;
        assert!(matches!(app.overlay, Overlay::None));
    }
    app.handle(Event::Mouse(event::MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        ..mouse
    }))?;
    app.handle(Event::Mouse(mouse))?;
    let view = render(&mut app, 80, 26)?;
    assert!(
        view.contains("new L28 · src/cache.rs") && view.contains("▌  28 +"),
        "{view}"
    );
    let tiny = render(&mut app, 16, 5)?;
    assert!(
        tiny.contains("new L28") && tiny.contains("Tab  Esc") && tiny.contains("▏"),
        "{tiny}"
    );
    Ok(())
}

#[test]
fn comment_modal_keeps_the_target_and_neighbors_visible_and_blocks_the_reader() -> Result<()> {
    let mut app = demo()?;
    render(&mut app, 80, 26)?;
    press(&mut app, KeyCode::Char('d'))?;
    let diff = render(&mut app, 80, 26)?;
    let source = "cache.clear();";
    let row = diff
        .lines()
        .position(|l| l.contains(source))
        .context("removed line")?;
    click_text(&mut app, &diff, source)?;
    let single = render(&mut app, 80, 26)?;
    assert_eq!(single, diff);
    click_text(&mut app, &single, source)?;
    let compose = render(&mut app, 80, 26)?;
    assert!(
        compose.contains("old L27 · src/cache.rs") && compose.contains("Tab preview"),
        "{compose}"
    );
    assert!(
        compose.lines().nth(row).is_some_and(|l| l.contains(source)),
        "{compose}"
    );
    assert!(
        compose.contains("let next = build()?;") && compose.contains("next.verified()"),
        "{compose}"
    );
    app.handle(Event::Paste("Keep this?".into()))?;
    click_text(&mut app, &compose, "next.verified()")?;
    click_text(&mut app, &compose, "next.verified()")?;
    press(&mut app, KeyCode::Tab)?;
    let preview = render(&mut app, 80, 26)?;
    assert!(
        preview.contains("Keep this?")
            && preview.contains("y Start review")
            && preview.contains(source),
        "{preview}"
    );
    click_text(&mut app, &preview, "Esc back")?;
    assert_eq!(render(&mut app, 80, 26)?, diff);
    Ok(())
}

#[test]
fn diff_double_click_adds_multiple_private_comments_then_submits_once() -> Result<()> {
    let mut app = demo()?;
    render(&mut app, 86, 60)?;
    press(&mut app, KeyCode::Char('d'))?;
    for (index, (source, heading, comment, save)) in [
        (
            "cache.clear();",
            "old L27 · src/cache.rs",
            "Keep this?",
            "y Start review",
        ),
        (
            "assert_eq!(cache.current()",
            "new L46 · tests/cache.rs",
            "Cover an empty cache",
            "y Add to review",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let view = render(&mut app, 86, 60)?;
        click_text(&mut app, &view, source)?;
        assert!(matches!(app.overlay, Overlay::None));
        click_text(&mut app, &view, source)?;
        let compose = render(&mut app, 86, 12)?;
        assert!(
            compose.contains(heading)
                && compose.contains("Tab preview")
                && compose.contains(source),
            "{compose}"
        );
        press(&mut app, KeyCode::Tab)?;
        app.handle(Event::Paste(comment.into()))?;
        press(&mut app, KeyCode::Char('y'))?;
        press(&mut app, KeyCode::Backspace)?;
        let typed = render(&mut app, 86, 12)?;
        assert!(typed.contains(comment), "{typed}");
        click_text(&mut app, &typed, "Tab preview")?;
        let preview = render(&mut app, 86, 12)?;
        assert!(
            preview.contains(comment) && !preview.contains("y Submit"),
            "{preview}"
        );
        click_text(&mut app, &preview, save)?;
        assert!(matches!(app.overlay, Overlay::None));
        let view = render(&mut app, 86, 60)?;
        assert!(
            view.contains(&format!("R Submit ({})", index + 1)),
            "{view}"
        );
    }
    let view = render(&mut app, 86, 60)?;
    click_text(&mut app, &view, "R Submit (2)")?;
    let review = render(&mut app, 76, 15)?;
    for item in [
        "2 pending",
        "src/cache.rs:27",
        "cache.clear();",
        "Keep this?",
        "tests/cache.rs:46",
        "Cover an empty cache",
    ] {
        assert!(review.contains(item), "{item} in {review}");
    }
    press(&mut app, KeyCode::Esc)?;
    press(&mut app, KeyCode::Char('R'))?;
    press(&mut app, KeyCode::Tab)?;
    press(&mut app, KeyCode::Tab)?;
    press(&mut app, KeyCode::Char('y'))?;
    assert!(render(&mut app, 76, 15)?.contains("add a summary"));
    press(&mut app, KeyCode::Char('e'))?;
    app.handle(Event::Paste("One more test, please.".into()))?;
    press(&mut app, KeyCode::Tab)?;
    let confirm = render(&mut app, 76, 15)?;
    assert!(confirm.contains("Request changes") && confirm.contains("One more test, please."));
    click_text(&mut app, &confirm, "y Submit")?;
    let done = render(&mut app, 76, 15)?;
    assert!(
        done.contains("Review submitted") && !done.contains("R Submit ("),
        "{done}"
    );
    Ok(())
}

#[test]
fn wrapped_context_double_click_keeps_coordinates_and_cancel_is_private() -> Result<()> {
    let mut app = demo()?;
    app.data.patch=Load::Ready("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -11 +20 @@\n abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ\n".into());
    render(&mut app, 32, 14)?;
    press(&mut app, KeyCode::Char('d'))?;
    let screen = render(&mut app, 32, 14)?;
    click_text(&mut app, &screen, "RSTUVW")?;
    click_text(&mut app, &screen, "RSTUVW")?;
    let view = render(&mut app, 32, 12)?;
    assert!(
        view.contains("new L20 · a") && view.contains("RSTUVW"),
        "{view}"
    );
    app.handle(Event::Paste("why?\r\nR q M y é".into()))?;
    press(&mut app, KeyCode::Left)?;
    press(&mut app, KeyCode::Delete)?;
    press(&mut app, KeyCode::Tab)?;
    let panel = render(&mut app, 36, 12)?;
    assert!(
        panel.contains("why?") && panel.contains("R q M y") && !panel.contains("é"),
        "{panel}"
    );
    press(&mut app, KeyCode::Esc)?;
    press(&mut app, KeyCode::Char('R'))?;
    assert!(render(&mut app, 48, 14)?.contains("Double-click a diff line"));
    Ok(())
}

#[test]
fn readiness_badge_and_key_confirm_both_directions_without_moving_the_reader() -> Result<()> {
    let mut app = demo()?;
    render(&mut app, 58, 15)?;
    press(&mut app, KeyCode::Char('d'))?;
    let screen = render(&mut app, 58, 15)?;
    let top = app.top;
    click_text(&mut app, &screen, "Open")?;
    press(&mut app, KeyCode::Enter)?;
    let prompt = render(&mut app, 58, 15)?;
    assert!(
        prompt.contains("Convert to draft?") && prompt.contains("acme/harbor#182"),
        "{prompt}"
    );
    press(&mut app, KeyCode::Esc)?;
    assert!(render(&mut app, 58, 15)?.contains("M Merge"));
    press(&mut app, KeyCode::Char('D'))?;
    press(&mut app, KeyCode::Char('y'))?;
    let draft = render(&mut app, 58, 15)?;
    assert!(
        draft.lines().next().is_some_and(|s| s.contains("Draft")) && !draft.contains("M Merge"),
        "{draft}"
    );
    assert_eq!(app.top, top);
    click_text(&mut app, &draft, "Draft")?;
    let ready = render(&mut app, 58, 15)?;
    assert!(ready.contains("Ready for review?"), "{ready}");
    press(&mut app, KeyCode::Char('n'))?;
    assert!(matches!(&app.data.details, Load::Ready(info) if info.draft));
    press(&mut app, KeyCode::Char('D'))?;
    click_text(&mut app, &ready, "y confirm")?;
    let open = render(&mut app, 58, 15)?;
    assert!(
        open.lines().next().is_some_and(|s| s.contains("Open")) && open.contains("M Merge"),
        "{open}"
    );
    assert_eq!(app.top, top);
    Ok(())
}

#[test]
fn readiness_is_unavailable_for_closed_merged_or_missing_prs() -> Result<()> {
    let mut app = demo()?;
    for (state, merged) in [("closed", false), ("open", true)] {
        if let Load::Ready(info) = &mut app.data.details {
            info.state = state.into();
            info.merged = merged;
        }
        press(&mut app, KeyCode::Char('D'))?;
        assert!(matches!(app.overlay, Overlay::None));
        assert!(
            app.notice
                .as_deref()
                .is_some_and(|s| s.contains("open PRs"))
        );
    }
    app.data.details = Load::Error("unavailable".into());
    press(&mut app, KeyCode::Char('D'))?;
    assert!(matches!(app.overlay, Overlay::None));
    assert!(app.notice.is_some());
    Ok(())
}

#[test]
fn the_repository_name_opens_its_board_and_returns_to_the_one_that_opened_it() -> Result<()> {
    let mut app = demo()?;
    let screen = render(&mut app, 80, 24)?;
    click_text(&mut app, &screen, "acme/harbor")?;
    assert!(!app.wants_board);
    assert!(app.notice.as_deref().is_some_and(|n| n.contains("Demo")));
    app.demo = false;
    click_text(&mut app, &screen, "acme/harbor")?;
    assert!(app.wants_board);
    app.wants_board = false;
    app.from_board = true;
    assert!(!app.key(KeyCode::Char('B'))?);
    // A panel over the header must not leave the name clickable.
    app.from_board = false;
    press(&mut app, KeyCode::Char('c'))?;
    let reviews = render(&mut app, 80, 24)?;
    click_text(&mut app, &reviews, "acme/harbor")?;
    assert!(!app.wants_board);
    Ok(())
}

fn standing(app: &mut App, resolved: bool, outdated: bool) {
    if let Load::Ready(threads) = &mut app.data.reviews {
        for t in threads {
            t.is_resolved = resolved;
            t.is_outdated = outdated;
        }
    }
}

#[test]
fn the_track_fits_every_width_and_its_gates_open_their_panels() -> Result<()> {
    let mut app = demo()?;
    for width in 14..160 {
        for outdated in [false, true] {
            standing(&mut app, false, outdated);
            for (line, hits) in [app.track(width), app.next_line(width)] {
                assert!(line.width() <= usize::from(width), "{line}");
                assert!(hits.iter().all(|(at, len, _)| at + len <= line.width()));
            }
        }
    }
    let mut app = demo()?;
    let screen = render(&mut app, 90, 20)?;
    click_text(&mut app, &screen, "✓ Mergeable")?;
    assert!(matches!(app.overlay, Overlay::Merge(_)));
    press(&mut app, KeyCode::Esc)?;
    let screen = render(&mut app, 90, 20)?;
    click_text(&mut app, &screen, "Wait for 2 checks")?;
    assert!(matches!(app.overlay, Overlay::Checks(_)));
    press(&mut app, KeyCode::Esc)?;
    let screen = render(&mut app, 90, 20)?;
    click_text(&mut app, &screen, "Answer 2 unresolved")?;
    assert_eq!(app.review_focus, Some(ReviewTarget::Thread(0)));
    Ok(())
}

#[test]
fn only_unfinished_checks_animate_the_reader() -> Result<()> {
    let mut app = demo()?;
    assert!(app.animated());
    let first = render(&mut app, 80, 20)?;
    app.beat = 3;
    let next = render(&mut app, 80, 20)?;
    assert!(first.contains("⠋ CI 2/4") && next.contains("⠸ CI 2/4"));
    press(&mut app, KeyCode::Char('i'))?;
    assert!(app.animated() && render(&mut app, 80, 20)?.contains("⠸ Running"));
    press(&mut app, KeyCode::Esc)?;
    press(&mut app, KeyCode::Char('M'))?;
    assert!(!app.animated());
    press(&mut app, KeyCode::Esc)?;
    if let Load::Ready(report) = &mut app.data.checks {
        for check in &mut report.checks {
            check.state = checks::State::Passed;
        }
    }
    assert!(!app.animated() && render(&mut app, 80, 20)?.contains("✓ CI passed"));
    app.data.checks = Load::Error("offline".into());
    assert!(!app.animated());
    Ok(())
}

#[test]
fn next_steps_follow_the_viewer_and_end_at_the_merge() -> Result<()> {
    let set = |app: &mut App, edits: &[(&str, &str)]| -> Result<()> {
        let mut raw = include_str!("../demo-checks.json").to_owned();
        for (from, to) in edits {
            assert!(raw.contains(from), "{from}");
            raw = raw.replace(from, to);
        }
        app.data.checks = Load::Ready(checks::parse(&raw)?);
        Ok(())
    };
    let passed = (
        "\"IN_PROGRESS\",\"conclusion\":null",
        "\"COMPLETED\",\"conclusion\":\"SUCCESS\"",
    );
    let built = (
        "\"QUEUED\",\"conclusion\":null",
        "\"COMPLETED\",\"conclusion\":\"SUCCESS\"",
    );
    let broken = (
        "\"QUEUED\",\"conclusion\":null",
        "\"COMPLETED\",\"conclusion\":\"FAILURE\"",
    );
    let theirs = ("\"viewerDidAuthor\":true", "\"viewerDidAuthor\":false");
    let needed = (
        "\"reviewDecision\":null",
        "\"reviewDecision\":\"REVIEW_REQUIRED\"",
    );
    let mut app = demo()?;

    set(&mut app, &[passed, broken, needed])?;
    let mine = app.next_line(140).0.to_string();
    assert!(
        mine.starts_with(
            "▸ Fix 1 failed check: Build release i  · Answer 2 unresolved threads u  · Get an approval t"
        ),
        "{mine}"
    );
    set(&mut app, &[passed, broken, needed, theirs])?;
    let other = app.next_line(140).0.to_string();
    assert!(
        other.starts_with("▸ Review this PR d  · 1 failed check: Build release i"),
        "{other}"
    );
    // Without room for everything, say how much is hidden.
    let narrow = app.next_line(44).0.to_string();
    assert!(narrow.contains("Review this PR d  +3"), "{narrow}");

    standing(&mut app, false, true);
    set(&mut app, &[passed, built])?;
    let line = app.next_line(80).0.to_string();
    assert!(
        line.starts_with("▸ Close out 3 outdated threads c"),
        "{line}"
    );
    standing(&mut app, true, false);
    let line = app.next_line(80).0.to_string();
    assert!(line.starts_with("▸ Ready to merge M"), "{line}");
    assert!(app.track(80).0.to_string().contains("✓ 3 resolved"));
    Ok(())
}

#[test]
fn outdated_threads_show_the_code_they_were_written_about() -> Result<()> {
    let mut app = demo()?;
    let raw = include_str!("../demo-reviews.json").replacen(
        "\"isOutdated\":false",
        r#""isOutdated":true,"origin":{"nodes":[{"diffHunk":"@@ -20,3 +20,4 @@ fn old\n first\n second\n-gone\n+cache.swap(next);"}]}"#,
        1,
    );
    app.data.reviews = Load::Ready(reviews::parse(&raw)?);
    let view = render(&mut app, 76, 70)?;
    let (_, old) = view
        .split_once("Outdated threads")
        .context("missing section")?;
    assert!(
        old.contains("┊ -gone") && old.contains("┊ +cache.swap(next);") && old.contains("@devon"),
        "{view}"
    );
    assert!(!view.contains(" first") && !view.contains("fn old"));
    Ok(())
}
