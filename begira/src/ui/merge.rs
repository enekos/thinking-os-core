use super::{App, KeyCode, Load, Overlay, Page, PullData, Report, Request, checks};
use crate::github::{
    Pr,
    merge::{self, Method, Verdict},
};
use crate::page::{BG, BLUE, GOLD, GREEN, INK, MUTED, PANEL, RED, VIOLET, clean, fit};
use anyhow::{Context, Result, ensure};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize},
    text::Line,
};
use std::time::Instant;

#[derive(Debug)]
enum Stage {
    Inspect,
    Checking(Request),
    Submitting(Request),
    Failed(String),
}

#[derive(Debug)]
pub(super) struct Panel {
    stage: Stage,
    methods: Vec<Method>,
    selected: usize,
    top: usize,
}

impl Panel {
    pub(super) fn busy(&self) -> bool {
        matches!(self.stage, Stage::Checking(_) | Stage::Submitting(_))
    }

    fn method(&self) -> Option<Method> {
        self.methods.get(self.selected).copied()
    }

    fn poll(&mut self, pr: &Pr, data: &PullData) -> Result<bool> {
        match &mut self.stage {
            Stage::Checking(req) => {
                let Some(raw) = req.poll()? else {
                    return Ok(false);
                };
                let fresh = data.recheck(&raw)?;
                let method = self.method().context("Missing merge method")?;
                self.stage = Stage::Submitting(fresh.merge.submit(pr, method)?);
                Ok(false)
            }
            Stage::Submitting(req) => {
                let Some(raw) = req.poll()? else {
                    return Ok(false);
                };
                merge::confirm(&raw)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

impl PullData {
    // PR switches and background refreshes are paused by the overlay. Compare
    // GitHub's new answer to the head, base and warning the user confirmed.
    fn recheck(&self, raw: &str) -> Result<Report> {
        let fresh = checks::parse(raw)?;
        let verdict = self.verdict(&fresh);
        ensure!(
            matches!(verdict, Verdict::Ready(_)),
            "{}",
            description(&verdict).1
        );
        ensure!(
            verdict == Verdict::Ready(None) || verdict == self.merge_verdict(false),
            "Merge conditions changed · review again"
        );
        Ok(fresh)
    }

    fn verdict(&self, report: &Report) -> Verdict {
        let Load::Ready(info) = &self.details else {
            return Verdict::Unknown("Waiting for PR details".into());
        };
        report.merge.verdict(
            info,
            &report.checks,
            self.reviews.items().iter().any(|t| !t.is_resolved),
        )
    }

    fn merge_verdict(&self, stale: bool) -> Verdict {
        match &self.details {
            Load::Ready(info) if info.merged => return Verdict::Merged,
            Load::Ready(info) if info.state == "closed" => return Verdict::Closed,
            Load::Ready(info) if info.draft => {
                return Verdict::Blocked("Draft · mark ready for review".into());
            }
            Load::Ready(info) if info.state == "open" => {}
            Load::Loading(_) => return Verdict::Unknown("Loading PR details…".into()),
            _ => return Verdict::Unknown("PR details unavailable · r refresh".into()),
        }
        if stale {
            return Verdict::Unknown("Cached data · r refresh".into());
        }
        match &self.checks {
            Load::Loading(_) => Verdict::Unknown("Checking GitHub…".into()),
            Load::Error(e) => Verdict::Unknown(format!("Status unavailable · {e}")),
            Load::Ready(report) => self.verdict(report),
        }
    }
}

fn description(verdict: &Verdict) -> (&'static str, &str, Color) {
    match verdict {
        Verdict::Ready(warning) => ("✓ Mergeable", warning.unwrap_or_default(), GREEN),
        Verdict::Blocked(reason) => ("✕ Merge blocked", reason, RED),
        Verdict::Unknown(reason) => ("? Merge unknown", reason, GOLD),
        Verdict::Merged => ("✓ Merged", "Already merged", VIOLET),
        Verdict::Closed => ("✕ Closed", "Reopen this PR to merge", RED),
    }
}

impl App {
    pub(super) fn merge_line(&self, width: u16) -> Line<'static> {
        let verdict = self.data.merge_verdict(self.stale);
        let (label, detail, color) = description(&verdict);
        let label = match (&verdict, width) {
            (Verdict::Blocked(_), ..46) => "✕ Blocked",
            (Verdict::Unknown(_), ..46) => "? Unknown",
            _ => label,
        };
        let ready = matches!(verdict, Verdict::Ready(_));
        let mut line = Line::from(label.fg(color).bold()).bg(PANEL);
        let space = usize::from(width).saturating_sub(line.width());
        let action = match (ready, space) {
            (true, 10..) => " M Merge ",
            (false, 36..) => " M Details ",
            (false, 20..) => " M Why? ",
            _ => " M ",
        };
        let room = space.saturating_sub(action.len());
        if room > 4 && !detail.is_empty() {
            line.push_span("  ");
            line.push_span(fit(detail, room - 3).fg(if ready { GOLD } else { INK }));
        }
        line.push_span(" ".repeat(usize::from(width).saturating_sub(line.width() + action.len())));
        line.push_span(action.bg(if ready { GREEN } else { BLUE }).fg(BG).bold());
        line
    }

    pub(super) fn open_merge(&mut self) {
        if matches!(self.data.details, Load::Loading(_))
            || matches!(self.data.checks, Load::Loading(_))
        {
            self.notice = Some("Checking GitHub…".into());
            return;
        }
        let methods = match (&self.data.checks, self.data.merge_verdict(self.stale)) {
            (Load::Ready(report), Verdict::Ready(_)) => report.merge.methods(),
            _ => vec![],
        };
        self.overlay = Overlay::Merge(Box::new(Panel {
            methods,
            selected: 0,
            stage: Stage::Inspect,
            top: 0,
        }));
    }

    pub(super) fn merge_key(&mut self, key: KeyCode) -> Result<()> {
        let Overlay::Merge(panel) = &mut self.overlay else {
            return Ok(());
        };
        if panel.busy() {
            return Ok(());
        }
        match key {
            KeyCode::Esc | KeyCode::Char('n' | 'q' | 'M') => self.overlay = Overlay::None,
            KeyCode::Char('o') => self.open_pr(),
            KeyCode::Char('r') => self.load(self.selected)?,
            KeyCode::Down | KeyCode::Char('j') => panel.top = panel.top.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => panel.top = panel.top.saturating_sub(1),
            KeyCode::Tab | KeyCode::Right if panel.methods.len() > 1 => {
                panel.selected = (panel.selected + 1) % panel.methods.len();
            }
            KeyCode::Left if panel.methods.len() > 1 => {
                panel.selected = (panel.selected + panel.methods.len() - 1) % panel.methods.len();
            }
            KeyCode::Char('y')
                if panel.method().is_some()
                    && matches!(panel.stage, Stage::Inspect)
                    && matches!(self.data.merge_verdict(self.stale), Verdict::Ready(_)) =>
            {
                if self.demo {
                    self.merged();
                } else if let Some(pr) = self.prs.get(self.selected) {
                    panel.stage = match pr.checks() {
                        Ok(req) => Stage::Checking(req),
                        Err(err) => Stage::Failed(err.to_string()),
                    };
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn poll_merge(&mut self) -> bool {
        let (Overlay::Merge(panel), Some(pr)) = (&mut self.overlay, self.prs.get(self.selected))
        else {
            return false;
        };
        let checking = matches!(panel.stage, Stage::Checking(_));
        match panel.poll(pr, &self.data) {
            Ok(false) => return checking && matches!(panel.stage, Stage::Submitting(_)),
            Ok(true) => self.merged(),
            Err(err) => {
                panel.stage = Stage::Failed(if checking {
                    format!("{err:#}")
                } else {
                    format!("Merge unconfirmed · {err:#} · Check GitHub before retrying")
                });
                panel.top = 0;
                self.stale = true;
                self.next_refresh = Instant::now();
            }
        }
        true
    }

    fn merged(&mut self) {
        if let Load::Ready(info) = &mut self.data.details {
            info.merged = true;
            info.state = "closed".into();
        }
        self.overlay = Overlay::None;
        self.page.width = 0;
        self.next_refresh = Instant::now();
        self.notice = Some(
            if self.demo {
                "Demo · Merged locally"
            } else {
                "Merged on GitHub"
            }
            .into(),
        );
    }

    pub(super) fn draw_merge(&mut self, frame: &mut Frame, width: u16, margin: u16) {
        let (Overlay::Merge(panel), Some(pr)) = (&mut self.overlay, self.prs.get(self.selected))
        else {
            return;
        };
        let row = |y| Rect::new(margin, y, width, 1);
        let bottom = frame.area().height - 1;
        let verdict = self.data.merge_verdict(self.stale);
        let (label, reason, color) = description(&verdict);
        let mut body = Page {
            width,
            ..Page::default()
        };
        let mut end = bottom;
        let bar = row(bottom);
        if let Stage::Failed(error) = &panel.stage {
            frame.render_widget("Merge stopped".fg(RED).bold(), row(1));
            body.wrap(clean(error).fg(INK).into());
            frame.render_widget(
                self.targets.shortcuts(bar, "Esc back  r refresh  o GitHub"),
                bar,
            );
        } else if let (Some(method), Load::Ready(info)) = (panel.method(), &self.data.details)
            && matches!(verdict, Verdict::Ready(_))
        {
            let suffix = if self.demo { "  ·  Demo only" } else { "" };
            frame.render_widget(
                format!("Merge #{}?{suffix}", pr.number).fg(GOLD).bold(),
                row(1),
            );
            let head = info
                .head
                .sha
                .as_deref()
                .and_then(|sha| sha.get(..8))
                .unwrap_or_default();
            body.wrap(Line::from(vec![
                head.to_owned().fg(GOLD),
                "  →  ".fg(MUTED),
                clean(&info.base.name).fg(GREEN).bold(),
            ]));
            if !reason.is_empty() {
                body.wrap(reason.to_owned().fg(GOLD).into());
            }
            body.wrap(
                format!("{}  ·  {}", pr.repo, clean(&info.head.name))
                    .fg(BLUE)
                    .into(),
            );
            body.wrap(clean(&info.title).fg(INK).bold().into());
            end -= 1;
            let name = match (method, width) {
                (Method::Squash, ..22) => "Squash",
                (Method::Merge, ..22) => "Merge",
                (Method::Rebase, ..22) => "Rebase",
                _ => method.label(),
            };
            let mut method_line = Line::from(name.fg(INK).bold()).bg(PANEL);
            if panel.methods.len() > 1 && !panel.busy() {
                let hint = if width >= 32 { "  Tab change" } else { "  Tab" };
                method_line.push_span(hint.fg(BLUE));
                self.targets.key(
                    row(end),
                    0,
                    method_line.width().min(usize::from(width)),
                    KeyCode::Tab,
                );
            }
            frame.render_widget(method_line, row(end));
            match panel.stage {
                Stage::Checking(_) => frame.render_widget("Rechecking GitHub…".fg(GOLD), bar),
                Stage::Submitting(_) => frame.render_widget("Merging on GitHub…".fg(GOLD), bar),
                _ => {
                    let back = if width >= 21 { "Esc cancel" } else { "Esc" };
                    let yes = " y Merge ";
                    let start = usize::from(width).saturating_sub(yes.len());
                    self.targets.key(bar, 0, back.len(), KeyCode::Esc);
                    self.targets.key(bar, start, yes.len(), KeyCode::Char('y'));
                    frame.render_widget(
                        Line::from(vec![
                            back.fg(MUTED),
                            " ".repeat(start.saturating_sub(back.len())).into(),
                            yes.fg(BG).bg(GREEN).bold(),
                        ]),
                        bar,
                    );
                }
            }
        } else {
            frame.render_widget(label.fg(color).bold(), row(1));
            body.wrap(clean(reason).fg(INK).into());
            frame.render_widget(
                self.targets.shortcuts(bar, "Esc back  r refresh  o GitHub"),
                bar,
            );
        }
        panel.top = panel
            .top
            .min(body.rows.len().saturating_sub(usize::from(end - 2)));
        for (y, line) in (2..end).zip(body.rows.iter().skip(panel.top)) {
            frame.render_widget(line, row(y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::render;
    use std::{process::Command, time::Duration};

    const DEMO: &str = include_str!("../demo-checks.json");

    #[test]
    fn preflight_stops_on_a_push_retarget_new_block_or_new_warning() -> Result<()> {
        let data = PullData::new(&Pr::parse("acme/harbor#182")?, true)?;
        for (old, new, expected) in [
            ("abc12345", "11111111", "Head or base changed"),
            ("main", "release", "Head or base changed"),
            ("OPEN", "CLOSED", "Reopen this PR"),
            ("UNSTABLE", "DIRTY", "Resolve merge conflicts"),
            ("UNSTABLE", "BLOCKED", "Branch rules unmet"),
            ("UNSTABLE", "HAS_HOOKS", "conditions changed"),
        ] {
            let error = data
                .recheck(&DEMO.replace(old, new))
                .expect_err("unsafe merge");
            assert!(error.to_string().contains(expected), "{error}");
        }
        data.recheck(DEMO)?;
        Ok(())
    }

    #[test]
    fn a_rejected_write_cannot_be_repeated_or_displayed_as_merged() -> Result<()> {
        let mut app = App::new(vec![Pr::parse("acme/harbor#182")?], true)?;
        app.open_merge();
        let Overlay::Merge(panel) = &mut app.overlay else {
            anyhow::bail!("missing panel")
        };
        panel.stage = Stage::Submitting(Request::start(
            Command::new("printf").args(["%s", r#"{"merged":false,"message":"branch protected"}"#]),
            8192,
            Duration::from_secs(2),
        )?);
        app.merge_key(KeyCode::Esc)?;
        app.merge_key(KeyCode::Char('y'))?;
        assert!(matches!(&app.overlay, Overlay::Merge(panel) if panel.busy()));
        while !app.poll_merge() {
            std::thread::yield_now();
        }
        app.merge_key(KeyCode::Char('y'))?;
        let view = render(&mut app, 70, 12)?;
        assert!(
            view.contains("branch protected") && !view.contains("y Merge"),
            "{view}"
        );
        app.merge_key(KeyCode::Esc)?;
        assert!(matches!(app.data.details, Load::Ready(info) if !info.merged));
        assert!(app.stale);
        Ok(())
    }
}
