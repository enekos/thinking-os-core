use super::{App, Details, Feed, KeyCode, Load, Overlay, Request};
use crate::github::Pr;
use anyhow::{Context, Result, ensure};
use std::time::Instant;

#[derive(Debug)]
pub(super) struct Candidate {
    pub login: String,
    pub status: String,
}

#[derive(Debug)]
enum Stage {
    Choose,
    Checking(Request),
    Posting(Request),
}

#[derive(Debug)]
pub(super) struct ReviewRequest {
    pub choices: Vec<Candidate>,
    pub selected: usize,
    pub head: String,
    pub open: usize,
    stage: Stage,
}

pub(super) enum Action {
    Close,
    Stay,
    Demo(String),
}

fn requested(info: &Details, login: &str) -> bool {
    info.requested_reviewers
        .iter()
        .any(|u| u.login.eq_ignore_ascii_case(login))
}

fn check(info: &Details, head: &str) -> Result<()> {
    ensure!(
        info.state == "open" && !info.merged && !info.draft,
        "PR must be open and ready for review"
    );
    ensure!(
        info.head.sha.as_deref() == Some(head),
        "New commit · r refresh before requesting review"
    );
    Ok(())
}

impl ReviewRequest {
    pub fn open(feed: &Feed<'_>) -> Result<Self> {
        if let Some(warning) = feed.warning {
            anyhow::bail!("{warning}")
        }
        let info = feed.info.context("Missing pull request")?;
        let history = feed.history.context("Missing timeline")?;
        check(info, &history.head)?;
        ensure!(
            info.user
                .as_ref()
                .is_some_and(|u| u.login == history.viewer),
            "Request another review on your own PRs"
        );
        let choices = feed
            .reviewers()
            .into_iter()
            .filter_map(|review| {
                let login = review.human()?;
                if requested(info, login) {
                    return None;
                }
                Some(Candidate {
                    login: login.to_owned(),
                    status: history.since(review),
                })
            })
            .collect::<Vec<_>>();
        ensure!(
            !choices.is_empty(),
            "No previous reviewer available · check pending requests"
        );
        Ok(Self {
            choices,
            selected: 0,
            open: feed.open,
            head: history.head.clone(),
            stage: Stage::Choose,
        })
    }

    pub fn sending(&self) -> bool {
        !matches!(self.stage, Stage::Choose)
    }

    pub fn key(&mut self, key: KeyCode, pr: &Pr, demo: bool) -> Result<Action> {
        if self.sending() {
            return Ok(Action::Stay);
        }
        match key {
            KeyCode::Esc | KeyCode::Char('q' | 'R' | 'n') => return Ok(Action::Close),
            KeyCode::Down | KeyCode::Char('j') => {
                self.selected = (self.selected + 1).min(self.choices.len().saturating_sub(1))
            }
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Char('y') => {
                let reviewer = self
                    .choices
                    .get(self.selected)
                    .context("Select a reviewer")?;
                if demo {
                    return Ok(Action::Demo(reviewer.login.clone()));
                }
                self.stage = Stage::Checking(pr.metadata()?);
            }
            _ => {}
        }
        Ok(Action::Stay)
    }

    fn poll(&mut self, pr: &Pr) -> Result<Option<String>> {
        let (Stage::Checking(req) | Stage::Posting(req)) = &mut self.stage else {
            return Ok(None);
        };
        let Some(raw) = req.poll()? else {
            return Ok(None);
        };

        let login = &self
            .choices
            .get(self.selected)
            .context("Missing reviewer")?
            .login;
        if matches!(self.stage, Stage::Checking(_)) {
            let info: Details = serde_json::from_str(&raw)?;
            check(&info, &self.head)?;
            ensure!(
                !requested(&info, login),
                "Review already requested from @{login}"
            );
            self.stage = Stage::Posting(pr.request_review(login)?);
            return Ok(None);
        }
        #[derive(serde::Deserialize)]
        struct Requested {
            requested_reviewers: Vec<crate::github::User>,
        }
        let response: Requested = serde_json::from_str(&raw)
            .context("Request unconfirmed · check GitHub before retrying")?;
        ensure!(
            response
                .requested_reviewers
                .iter()
                .any(|u| u.login.eq_ignore_ascii_case(login)),
            "Request unconfirmed · check GitHub before retrying"
        );
        Ok(Some(login.clone()))
    }
}

impl App {
    pub(in crate::ui) fn poll_review_request(&mut self) -> bool {
        let Overlay::Timeline(view) = &mut self.overlay else {
            return false;
        };
        let (Some(panel), Some(pr)) = (&mut view.request, self.prs.get(self.selected)) else {
            return false;
        };
        match panel.poll(pr) {
            Ok(None) => return false,
            Ok(Some(login)) => {
                self.notice = Some(format!("Review requested from @{login}"));
                if let Load::Ready(info) = &mut self.data.details {
                    info.requested_reviewers.push(crate::github::User { login });
                }
            }
            Err(e) => self.notice = Some(format!("{e:#}")),
        }
        view.request = None;
        self.next_refresh = Instant::now();
        true
    }
}
