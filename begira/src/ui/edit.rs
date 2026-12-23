//! Only explicit confirmation in this panel can start a GitHub mutation.
//! While a panel is open Rex updates stay in the local socket queue.
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use ratatui::crossterm::{
    cursor::Show,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::widgets::Paragraph;

use super::*;
use crate::github::{Label, readiness::Readiness};
use crate::page::{GOLD, clean, label_color};

#[derive(Debug)]
enum Change {
    Readiness {
        pr: Pr,
        target: Readiness,
    },
    Label {
        catalog: Load<Vec<Label>>,
        query: String,
        selected: usize,
        confirm: Option<String>,
    },
    Approval {
        pr: Pr,
        commit: String,
        comment: String,
        top: usize,
        from_reviews: Option<usize>,
    },
    Body {
        draft: String,
        top: usize,
    },
}

#[derive(Debug)]
enum Progress {
    Ready,
    Check(Request),
    Submit(Request),
    Failed(String),
}

#[derive(Debug)]
pub(super) struct Edit {
    change: Change,
    progress: Progress,
    diagrams: Diagrams,
}

fn label_list(raw: &str) -> Result<Vec<Label>> {
    let pages: Vec<Vec<Label>> = serde_json::from_str(raw)?;
    Ok(pages.into_iter().flatten().collect())
}

fn matches<'a>(labels: &'a [Label], existing: &[Label], filter: &str) -> Vec<&'a Label> {
    let filter = filter.to_lowercase();
    let mut list = labels
        .iter()
        .filter(|l| {
            !existing
                .iter()
                .any(|e| e.name.eq_ignore_ascii_case(&l.name))
                && l.name.to_lowercase().contains(&filter)
        })
        .collect::<Vec<_>>();
    list.sort_by_cached_key(|l| {
        (
            !l.name.to_lowercase().starts_with(&filter),
            l.name.to_lowercase(),
        )
    });
    list
}

impl Edit {
    pub(super) fn labels(pr: &Pr, demo: bool) -> Self {
        let catalog = if demo {
            Load::Ready(
                [
                    "documentation",
                    "enhancement",
                    "good first issue",
                    "needs tests",
                    "security",
                    "ui",
                ]
                .into_iter()
                .map(|name| Label {
                    name: name.to_string(),
                    color: "85c4ff".into(),
                })
                .collect(),
            )
        } else {
            Load::start(pr.labels())
        };
        Self {
            change: Change::Label {
                catalog,
                query: String::new(),
                selected: 0,
                confirm: None,
            },
            progress: Progress::Ready,
            diagrams: Diagrams::default(),
        }
    }

    fn draft(text: String) -> Self {
        Self {
            change: Change::Body {
                draft: text,
                top: 0,
            },
            progress: Progress::Ready,
            diagrams: Diagrams::default(),
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.busy()
            || self.diagrams.pending()
            || matches!(
                self.change,
                Change::Label {
                    catalog: Load::Loading(_),
                    ..
                }
            )
    }
    fn busy(&self) -> bool {
        matches!(self.progress, Progress::Check(_) | Progress::Submit(_))
    }

    fn advance(&mut self, pr: &Pr, details: &mut Details) -> Result<bool> {
        let (Progress::Check(req) | Progress::Submit(req)) = &mut self.progress else {
            return Ok(false);
        };
        let Some(raw) = req.poll()? else {
            return Ok(false);
        };
        match &self.change {
            Change::Readiness {
                pr: original,
                target,
            } => {
                ensure!(original.same_pull(pr), "PR changed · cancel and refresh");
                if matches!(self.progress, Progress::Check(_)) {
                    self.progress = Progress::Submit(target.submit(pr, details, &raw)?);
                    return Ok(false);
                }
                target.confirm(details, &raw)?;
                Ok(true)
            }
            Change::Approval {
                pr: target,
                commit,
                comment,
                ..
            } if matches!(self.progress, Progress::Check(_)) => {
                let latest: Details = serde_json::from_str(&raw)?;
                ensure!(
                    target.same_pull(pr) && latest.state == "open" && !latest.merged,
                    "PR is no longer open"
                );
                ensure!(
                    latest.head.sha.as_ref() == Some(commit),
                    "New commit. Esc, then r to review the latest changes."
                );
                self.progress = Progress::Submit(target.approve(commit, comment)?);
                Ok(false)
            }
            Change::Approval { commit, .. } => {
                let review: serde_json::Value = serde_json::from_str(&raw)?;
                ensure!(
                    review["state"] == "APPROVED"
                        && review["commit_id"].as_str() == Some(commit.as_str()),
                    "Approval unconfirmed. Check GitHub before retrying."
                );
                Ok(true)
            }
            Change::Body { draft, .. } if matches!(self.progress, Progress::Check(_)) => {
                let latest: Details = serde_json::from_str(&raw)?;
                ensure!(
                    latest.body.as_deref().unwrap_or_default()
                        == details.body.as_deref().unwrap_or_default(),
                    "Description changed on GitHub. Cancel and refresh before editing again."
                );
                self.progress = Progress::Submit(pr.edit_description(draft)?);
                Ok(false)
            }
            Change::Body { .. } => {
                *details = serde_json::from_str(&raw)?;
                Ok(true)
            }
            Change::Label { .. } => {
                details.labels = serde_json::from_str(&raw)?;
                Ok(true)
            }
        }
    }

    pub(super) fn poll(&mut self, pr: &Pr, details: &mut Details) -> (bool, bool) {
        if let Change::Label { catalog, .. } = &mut self.change
            && catalog.poll(|s| label_list(&s))
        {
            return (true, false);
        }
        if !self.busy() {
            return (self.diagrams.poll(), false);
        }
        let checking = matches!(self.progress, Progress::Check(_));
        match self.advance(pr, details) {
            Ok(finished) => (
                finished || (checking && matches!(self.progress, Progress::Submit(_))),
                finished,
            ),
            Err(err) => {
                self.progress = Progress::Failed(format!("{err:#}"));
                (true, false)
            }
        }
    }

    fn key(&mut self, key: KeyCode, pr: &Pr, details: &mut Details, demo: bool) -> Result<bool> {
        if self.busy() {
            return Ok(false);
        }
        if key == KeyCode::Esc {
            return Ok(true);
        }
        match &mut self.change {
            Change::Readiness {
                pr: original,
                target,
            } => match key {
                KeyCode::Char('n') => return Ok(true),
                KeyCode::Char('y') if matches!(self.progress, Progress::Ready) => {
                    ensure!(original.same_pull(pr), "PR changed · cancel and refresh");
                    if demo {
                        details.draft = target.is_draft();
                        return Ok(true);
                    }
                    self.progress = Progress::Check(original.metadata()?);
                }
                _ => {}
            },
            Change::Label {
                catalog,
                query,
                selected,
                confirm,
            } => {
                let Load::Ready(labels) = catalog else {
                    return Ok(false);
                };
                if let Some(name) = confirm {
                    if key == KeyCode::Char('y') {
                        if demo {
                            let label = labels
                                .iter()
                                .find(|l| l.name == *name)
                                .context("Label missing")?;
                            details.labels.push(Label {
                                name: label.name.clone(),
                                color: label.color.clone(),
                            });
                            return Ok(true);
                        }
                        self.progress = Progress::Submit(pr.add_label(name)?);
                    } else if matches!(key, KeyCode::Char('n') | KeyCode::Backspace) {
                        *confirm = None;
                        self.progress = Progress::Ready;
                    }
                    return Ok(false);
                }
                let results = matches(labels, &details.labels, query);
                let last = results.len().saturating_sub(1);
                match key {
                    KeyCode::Up => *selected = selected.saturating_sub(1),
                    KeyCode::Down => *selected = (*selected + 1).min(last),
                    KeyCode::Backspace => {
                        query.pop();
                        *selected = 0;
                    }
                    KeyCode::Char(c) if !c.is_control() && query.len() < 256 => {
                        query.push(c);
                        *selected = 0;
                    }
                    KeyCode::Tab => {
                        if let Some(label) = results.get(*selected) {
                            *query = label.name.clone();
                            *selected = 0;
                        }
                    }
                    KeyCode::Enter => {
                        if let Some(label) = results.get(*selected) {
                            *confirm = Some(label.name.clone());
                        }
                    }
                    _ => {}
                }
            }
            Change::Approval {
                pr: target, top, ..
            } => match key {
                KeyCode::Char('n') => return Ok(true),
                KeyCode::Char('y') if matches!(self.progress, Progress::Ready) => {
                    ensure!(target.same_pull(pr), "PR changed. Cancel and reopen.");
                    if demo {
                        return Ok(true);
                    }
                    self.progress = Progress::Check(target.metadata()?);
                }
                KeyCode::Char('j') | KeyCode::Down => *top = top.saturating_add(1),
                KeyCode::Char('k') | KeyCode::Up => *top = top.saturating_sub(1),
                _ => {}
            },
            Change::Body { draft, top } => match key {
                KeyCode::Char('y') => {
                    if demo {
                        details.body = Some(draft.clone());
                        return Ok(true);
                    }
                    self.progress = Progress::Check(pr.metadata()?);
                }
                KeyCode::Char('j') | KeyCode::Down => *top = top.saturating_add(1),
                KeyCode::Char('k') | KeyCode::Up => *top = top.saturating_sub(1),
                KeyCode::PageUp => *top = top.saturating_sub(10),
                KeyCode::PageDown => *top = top.saturating_add(10),
                _ => {}
            },
        }
        Ok(false)
    }

    pub(super) fn select_label(&mut self, i: usize) {
        if let Change::Label { selected, .. } = &mut self.change {
            *selected = i;
        }
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut Frame,
        width: u16,
        margin: u16,
        details: &Details,
        demo: bool,
        targets: &mut Targets,
    ) {
        let h = frame.area().height;
        let row = |y| Rect::new(margin, y, width, 1);
        let mut lines = Vec::<Line>::new();
        let hint = match &self.change {
            Change::Readiness { pr, target } => {
                let (question, consequence) = match target {
                    Readiness::Draft => (
                        "Convert to draft?",
                        "Merging is blocked until the PR is ready again.",
                    ),
                    Readiness::Ready => ("Ready for review?", "GitHub may notify reviewers."),
                };
                let mut preview = Page {
                    width,
                    ..Page::default()
                };
                preview.wrap(Line::from(question.fg(BLUE).bold()));
                preview.wrap(Line::from(pr.to_string().fg(INK)));
                if let Progress::Failed(err) = &self.progress {
                    preview.wrap(Line::from(clean(err).fg(RED)));
                    lines.extend(preview.rows);
                    "Esc back"
                } else {
                    preview.wrap(Line::from(clean(&details.title).fg(INK).bold()));
                    preview.wrap(Line::from(
                        if demo {
                            "Demo · Local only"
                        } else {
                            consequence
                        }
                        .fg(GOLD),
                    ));
                    lines.extend(preview.rows);
                    if width >= 19 {
                        "y confirm  Esc back"
                    } else {
                        "y confirm  Esc"
                    }
                }
            }
            Change::Label {
                catalog,
                query,
                selected,
                confirm,
            } => {
                let mut current = Line::from("Labels  ".fg(MUTED));
                if details.labels.is_empty() {
                    current.push_span("None".fg(MUTED));
                }
                for label in &details.labels {
                    current.push_span(
                        format!(" {} ", clean(&label.name))
                            .fg(label_color(label))
                            .bg(PANEL),
                    );
                    current.push_span(" ");
                }
                lines.push(current);
                if let Some(name) = confirm {
                    lines.push(Line::default());
                    lines.push(
                        format!("Add “{}” to this PR?", clean(name))
                            .fg(GOLD)
                            .bold()
                            .into(),
                    );
                    "y add   n back   Esc cancel"
                } else {
                    lines.push(Line::from(vec![
                        "Find label  ".fg(BLUE),
                        query.as_str().fg(INK),
                        "▏".fg(BLUE),
                    ]));
                    match catalog {
                        Load::Loading(_) => {
                            lines.push("Loading repository labels…".fg(MUTED).into())
                        }
                        Load::Error(e) => lines.push(clean(e).fg(RED).into()),
                        Load::Ready(labels) => {
                            let results = matches(labels, &details.labels, query);
                            if results.is_empty() {
                                lines.push("No matching labels to add".fg(MUTED).into());
                            }
                            let size = usize::from(h.saturating_sub(5)).max(1);
                            for (i, label) in results
                                .into_iter()
                                .enumerate()
                                .skip((selected + 1).saturating_sub(size))
                                .take(size)
                            {
                                let item = Line::from(vec![
                                    if i == *selected { "› " } else { "  " }.fg(INK),
                                    "● ".fg(label_color(label)),
                                    clean(&label.name).fg(INK),
                                ]);
                                if let Ok(y) = u16::try_from(lines.len() + 2)
                                    && y < h - 1
                                {
                                    targets.bind(row(y), Click::Select(i));
                                }
                                lines.push(if i == *selected {
                                    item.bg(FOCUS).bold()
                                } else {
                                    item
                                });
                            }
                        }
                    }
                    "Esc cancel  Tab complete  Enter select  ↑↓ pick"
                }
            }
            Change::Approval {
                pr,
                commit,
                comment,
                top,
                ..
            } => {
                let short = commit.get(..8).unwrap_or(commit);
                lines.push(Line::from(vec![
                    format!("Approve PR #{}?", pr.number).fg(GREEN).bold(),
                    format!("  {short}").fg(BLUE),
                ]));
                lines.push(clean(&details.title).fg(INK).bold().into());
                lines.push(Line::default());
                if let Progress::Failed(err) = &self.progress {
                    let mut error = Page {
                        width,
                        ..Page::default()
                    };
                    error.wrap(Line::from(clean(err).fg(RED)));
                    lines.extend(error.rows);
                    "Esc back"
                } else {
                    if comment.trim().is_empty() {
                        lines.push("No review comment".fg(MUTED).into());
                    } else {
                        lines.push("Review comment".fg(BLUE).bold().into());
                        let mut preview = Page {
                            width,
                            ..Page::default()
                        };
                        preview.description(comment, &mut self.diagrams);
                        let visible = usize::from(h.saturating_sub(7)).max(1);
                        let offset = (*top).min(preview.rows.len().saturating_sub(visible));
                        lines.extend(preview.rows.into_iter().skip(offset));
                    }
                    if demo {
                        lines.push("Demo · Local only".fg(GOLD).into());
                    }
                    if width >= 32 {
                        "y approve   e comment   Esc back"
                    } else {
                        "y approve  e comment  Esc"
                    }
                }
            }
            Change::Body { draft, top } => {
                if self.diagrams.draw(frame, width, margin, targets) {
                    return;
                }
                lines.push("Description preview".fg(BLUE).bold().into());
                let mut preview = Page {
                    width,
                    ..Page::default()
                };
                if draft.trim().is_empty() {
                    preview
                        .rows
                        .push("Remove the entire description?".fg(GOLD).into());
                } else {
                    preview.description(draft, &mut self.diagrams);
                }
                let offset = (*top).min(
                    preview
                        .rows
                        .len()
                        .saturating_sub(usize::from(h.saturating_sub(4))),
                );
                lines.extend(preview.rows.into_iter().skip(offset));
                if demo {
                    "y apply locally   e edit   Esc discard"
                } else {
                    "y publish   e edit   Esc discard"
                }
            }
        };
        for (y, line) in (2..h - 1).zip(lines) {
            frame.render_widget(line, row(y));
        }
        let footer = match &self.progress {
            Progress::Failed(_)
                if matches!(
                    self.change,
                    Change::Approval { .. } | Change::Readiness { .. }
                ) =>
            {
                hint.fg(RED)
            }
            Progress::Check(_) if matches!(self.change, Change::Approval { .. }) => {
                "Checking latest commit…".fg(GOLD)
            }
            Progress::Submit(_) if matches!(self.change, Change::Approval { .. }) => {
                "Approving on GitHub…".fg(GOLD)
            }
            Progress::Failed(err) => format!("{}  · Esc cancel", clean(err)).fg(RED),
            Progress::Check(_) => "Checking for newer edits…".fg(GOLD),
            Progress::Submit(_) => "Saving on GitHub…".fg(GOLD),
            Progress::Ready => {
                let bar = row(h - 1);
                frame.render_widget(targets.shortcuts(bar, hint), bar);
                return;
            }
        };
        frame.render_widget(Paragraph::new(Line::from(footer)), row(h - 1));
    }
}

impl App {
    pub(super) fn change_readiness(&mut self) {
        let (Some(pr), Load::Ready(info)) = (self.prs.get(self.selected), &self.data.details)
        else {
            self.notice = Some("PR details required · r retry".into());
            return;
        };
        if info.merged || info.state != "open" {
            self.notice = Some("Only open PRs can switch draft status".into());
            return;
        }
        self.overlay = Overlay::Edit(Box::new(Edit {
            change: Change::Readiness {
                pr: pr.clone(),
                target: if info.draft {
                    Readiness::Ready
                } else {
                    Readiness::Draft
                },
            },
            progress: Progress::Ready,
            diagrams: Diagrams::default(),
        }));
    }

    pub(super) fn request_approval(&mut self, from_reviews: Option<usize>) {
        if matches!(&self.data.draft, Load::Ready(draft) if draft.count().is_some()) {
            self.notice = Some("Pending review · R to choose a verdict and submit".into());
            return;
        }
        let (Some(pr), Load::Ready(info)) = (self.prs.get(self.selected), &self.data.details)
        else {
            self.notice = Some("PR details required · r retry".into());
            return;
        };
        if info.merged || info.state != "open" {
            self.notice = Some("Only open PRs can be approved".into());
            return;
        }
        let Some(commit) = info
            .head
            .sha
            .as_ref()
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            self.notice = Some("Missing commit · r refresh".into());
            return;
        };
        self.overlay = Overlay::Edit(Box::new(Edit {
            change: Change::Approval {
                pr: pr.clone(),
                commit: commit.clone(),
                comment: String::new(),
                top: 0,
                from_reviews,
            },
            progress: Progress::Ready,
            diagrams: Diagrams::default(),
        }));
    }

    pub(super) fn close_edit(&mut self, saved: bool) {
        let Overlay::Edit(panel) = std::mem::take(&mut self.overlay) else {
            return;
        };
        if let Change::Readiness { pr, target } = panel.change {
            if saved {
                self.page.width = 0;
                self.next_refresh = Instant::now();
                let prefix = if self.demo { "Demo · " } else { "" };
                let status = if target.is_draft() {
                    "Draft"
                } else {
                    "Ready for review"
                };
                self.notice = Some(format!("{prefix}#{} · {status}", pr.number));
            }
        } else if let Change::Approval {
            pr, from_reviews, ..
        } = panel.change
        {
            self.overlay = from_reviews.map_or(Overlay::None, Overlay::Reviews);
            if saved {
                let prefix = if self.demo { "Demo · " } else { "" };
                self.notice = Some(format!("{prefix}Approved #{}", pr.number));
                self.next_refresh = Instant::now();
            }
        } else if saved {
            self.page.width = 0;
            self.top = 0;
            if !self.demo {
                self.notice = Some("Saved on GitHub".into());
            }
        }
    }

    pub(super) fn edit_key(&mut self, key: KeyCode) {
        let (Overlay::Edit(panel), Load::Ready(info), Some(pr)) = (
            &mut self.overlay,
            &mut self.data.details,
            self.prs.get(self.selected),
        ) else {
            return;
        };
        if let Change::Body { top, .. } = &panel.change
            && !panel.busy()
            && panel.diagrams.key(key, *top)
        {
            return;
        }
        if key == KeyCode::Char('e')
            && (matches!(panel.change, Change::Body { .. })
                || matches!(panel.change, Change::Approval { .. })
                    && matches!(panel.progress, Progress::Ready))
            && !panel.busy()
        {
            self.wants_editor = true;
            return;
        }
        match panel.key(key, pr, info, self.demo) {
            Ok(true) => self.close_edit(key == KeyCode::Char('y')),
            Ok(false) => {}
            Err(e) => panel.progress = Progress::Failed(format!("{e:#}")),
        }
    }

    pub(super) fn editor(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.wants_editor = false;
        let Load::Ready(info) = &self.data.details else {
            return Ok(());
        };
        let original = info.body.as_deref().unwrap_or_default();
        let input = match &self.overlay {
            Overlay::Edit(panel) => match &panel.change {
                Change::Body { draft, .. } => draft,
                Change::Approval { comment, .. } => comment,
                _ => return Ok(()),
            },
            _ => original,
        };
        execute!(
            io::stdout(),
            DisableMouseCapture,
            Show,
            LeaveAlternateScreen
        )?;
        terminal::disable_raw_mode()?;
        let approval = matches!(&self.overlay, Overlay::Edit(panel) if matches!(panel.change, Change::Approval { .. }));
        let edited = edit_file(
            input,
            if approval {
                "review.md"
            } else {
                "description.md"
            },
        );
        terminal::enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture)?;
        terminal.hide_cursor()?;
        terminal.clear()?;
        match edited {
            Ok(Some(text)) if approval => {
                if let Overlay::Edit(panel) = &mut self.overlay
                    && let Change::Approval { comment, top, .. } = &mut panel.change
                {
                    *comment = text;
                    *top = 0;
                }
            }
            Ok(Some(body)) if body != original => {
                self.overlay = Overlay::Edit(Box::new(Edit::draft(body)))
            }
            Ok(Some(_)) => self.overlay = Overlay::None,
            Ok(None) => {}
            Err(err) => self.notice = Some(format!("{err:#}")),
        }
        Ok(())
    }
}

fn edit_file(body: &str, name: &str) -> Result<Option<String>> {
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let path = dir.path().join(name);
    std::fs::write(&path, body)?;
    for program in ["nvim", "vim", "vi"] {
        let mut editor = Command::new(program);
        if program == "nvim" {
            editor.arg("--clean");
        } else {
            editor.args(["-Nu", "NONE"]);
        }
        let status = editor
            .args([
                "-n",
                "-i",
                "NONE",
                "--cmd",
                "set nomodeline nobackup nowritebackup nofixeol",
                "-c",
                "setlocal filetype=markdown wrap linebreak",
                "--",
            ])
            .arg(&path)
            .status();
        match status {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
            Ok(s) if !s.success() => return Ok(None),
            Ok(_) => {}
        }
        let mut text = String::new();
        std::fs::File::open(&path)?
            .take(262145)
            .read_to_string(&mut text)?;
        ensure!(text.len() <= 262144, "Text exceeds 256 KiB");
        return Ok(Some(text));
    }
    bail!("Install Neovim or Vim to edit text")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_needs_confirmation_and_can_be_discarded() -> Result<()> {
        let mut info: Details = serde_json::from_str(include_str!("../demo.json"))?;
        let original = info.body.clone();
        let pr = Pr::parse("acme/harbor#182")?;
        let mut panel = Edit::draft("New description".into());
        assert!(!panel.key(KeyCode::Enter, &pr, &mut info, true)?);
        assert!(panel.key(KeyCode::Esc, &pr, &mut info, true)?);
        assert_eq!(info.body, original);
        assert!(panel.key(KeyCode::Char('y'), &pr, &mut info, true)?);
        assert_eq!(info.body.as_deref(), Some("New description"));
        Ok(())
    }

    #[test]
    fn new_push_cancels_approval_before_any_write() -> Result<()> {
        let pr = Pr::parse("acme/harbor#182")?;
        let mut app = App::new(vec![pr.clone()], true)?;
        app.request_approval(None);
        let (Overlay::Edit(panel), Load::Ready(info)) = (&mut app.overlay, &mut app.data.details)
        else {
            bail!("missing approval")
        };
        let latest = include_str!("../demo.json").replace("abc12345", "11111111");
        panel.progress = Progress::Check(Request::start(
            Command::new("printf").args(["%s", &latest]),
            8192,
            Duration::from_secs(2),
        )?);
        while panel.busy() {
            let (_, finished) = panel.poll(&pr, info);
            assert!(!finished);
            assert!(!matches!(panel.progress, Progress::Submit(_)));
            std::thread::yield_now();
        }
        assert!(
            matches!(&panel.progress, Progress::Failed(message) if message.contains("New commit"))
        );
        assert!(!panel.key(KeyCode::Char('y'), &pr, info, true)?);
        Ok(())
    }

    #[test]
    fn stale_description_aborts_before_submission() -> Result<()> {
        let pr = Pr::parse("acme/harbor#182")?;
        let mut details: Details = serde_json::from_str(include_str!("../demo.json"))?;
        details.body = Some("Earlier version".into());
        let mut panel = Edit::draft("Unsaved work".into());
        panel.progress = Progress::Check(Request::start(
            Command::new("printf").args(["%s", include_str!("../demo.json")]),
            8192,
            Duration::from_secs(2),
        )?);
        while panel.busy() {
            let (_, finished) = panel.poll(&pr, &mut details);
            assert!(!finished);
            assert!(!matches!(panel.progress, Progress::Submit(_)));
            std::thread::yield_now();
        }
        assert!(
            matches!(panel.progress,Progress::Failed(ref e) if e.contains("changed on GitHub"))
        );
        assert!(matches!(panel.change,Change::Body{ref draft,..} if draft=="Unsaved work"));
        Ok(())
    }
}
