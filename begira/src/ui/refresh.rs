//! Initial results can paint independently. Background reads go into a second
//! set of slots so the reader never goes blank or mixes two in-flight batches.
use super::*;
use crate::github::timeline::{self, History};

pub(super) const PERIOD: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub(super) struct PullData {
    pub(super) details: Load<Details>,
    pub(super) patch: Load<String>,
    pub(super) reviews: Load<Vec<Thread>>,
    pub(super) bodies: Load<Vec<ReviewBody>>,
    pub(super) checks: Load<Report>,
    pub(super) draft: Load<Snapshot>,
    pub(super) timeline: Option<Load<History>>,
}

impl PullData {
    pub(super) fn new(pr: &Pr, demo: bool) -> Result<Self> {
        if !demo {
            return Ok(Self::fetch(pr, false));
        }
        Ok(Self {
            details: Load::Ready(serde_json::from_str(include_str!("../demo.json"))?),
            patch: Load::Ready(include_str!("../demo.diff").to_owned()),
            reviews: Load::Ready(reviews::parse(include_str!("../demo-reviews.json"))?),
            bodies: Load::Ready(vec![]),
            timeline: Some(Load::Ready(timeline::parse(include_str!(
                "../demo-timeline.json"
            ))?)),
            draft: Load::Ready(Snapshot::demo()),
            checks: Load::Ready(checks::parse(include_str!("../demo-checks.json"))?),
        })
    }

    fn fetch(pr: &Pr, timeline: bool) -> Self {
        Self {
            details: Load::start(pr.metadata()),
            patch: Load::start(pr.diff()),
            reviews: Load::start(pr.reviews()),
            bodies: Load::start(pr.review_bodies()),
            draft: Load::start(pr.draft()),
            checks: Load::start(pr.checks()),
            timeline: timeline.then(|| Load::start(pr.timeline())),
        }
    }

    pub(super) fn loading(&self) -> bool {
        matches!(self.details, Load::Loading(_))
            || matches!(self.patch, Load::Loading(_))
            || matches!(self.reviews, Load::Loading(_))
            || matches!(self.bodies, Load::Loading(_))
            || matches!(self.checks, Load::Loading(_))
            || matches!(self.draft, Load::Loading(_))
            || matches!(self.timeline, Some(Load::Loading(_)))
    }

    pub(super) fn poll(&mut self) -> bool {
        let details = self
            .details
            .poll(|s| serde_json::from_str(&s).context("Invalid GitHub PR response"));
        let patch = self.patch.poll(Ok);
        let threads = self.reviews.poll(|s| reviews::parse(&s));
        let bodies = self.bodies.poll(|s| reviews::parse_bodies(&s));
        let draft = self.draft.poll(|raw| Snapshot::parse(&raw));
        let checks = self.checks.poll(|s| checks::parse(&s));
        let timeline = self
            .timeline
            .as_mut()
            .is_some_and(|t| t.poll(|s| timeline::parse(&s)));
        details || patch || threads || bodies || checks || draft || timeline
    }

    // Positions can change when someone adds a review or resolves a thread.
    fn remap(&self, old: &Self, target: ReviewTarget) -> Option<ReviewTarget> {
        match target {
            ReviewTarget::Body(i) => {
                let id = &old.bodies.items().get(i)?.full_database_id;
                self.bodies
                    .items()
                    .iter()
                    .position(|b| &b.full_database_id == id)
                    .map(ReviewTarget::Body)
            }
            ReviewTarget::Thread(i) => {
                let id = &old.reviews.items().get(i)?.id;
                self.reviews
                    .items()
                    .iter()
                    .position(|t| &t.id == id)
                    .map(ReviewTarget::Thread)
            }
        }
    }
}

impl<T> Load<T> {
    fn replace_if_available(&mut self, fresh: Self) -> bool {
        if matches!(fresh, Self::Error(_)) && matches!(self, Self::Ready(_)) {
            return false;
        }
        *self = fresh;
        true
    }
}

impl App {
    pub(super) fn poll_refresh(&mut self, now: Instant) -> bool {
        if self.demo {
            return false;
        }
        if self.overlay.editing() {
            // A response started before an edit could overwrite the saved change.
            if self.refreshing.take().is_some() {
                self.next_refresh = now;
            }
            return false;
        }
        if let Some(batch) = &mut self.refreshing {
            batch.poll();
            if !batch.loading()
                && let Some(fresh) = self.refreshing.take()
            {
                self.apply_refresh(fresh);
                return true;
            }
        } else if now >= self.next_refresh
            && !self.data.loading()
            && let Some(pr) = self.prs.get(self.selected)
        {
            self.refreshing = Some(PullData::fetch(pr, self.data.timeline.is_some()));
            self.next_refresh = now + PERIOD;
        }
        false
    }

    fn apply_refresh(&mut self, fresh: PullData) {
        let selected = match self.overlay {
            Overlay::Reviews(i) => self.review_order().get(i).copied(),
            _ => None,
        };
        let remap = |target| match target {
            ReviewTarget::Thread(_) if matches!(fresh.reviews, Load::Error(_)) => Some(target),
            ReviewTarget::Body(_) if matches!(fresh.bodies, Load::Error(_)) => Some(target),
            _ => fresh.remap(&self.data, target),
        };
        self.expanded = self.expanded.and_then(remap);
        self.review_focus = self.review_focus.and_then(remap);
        let selected = selected.and_then(remap);
        let file = self
            .page
            .files
            .iter()
            .rev()
            .find(|f| f.row <= self.top && self.top < self.page.detached.unwrap_or(usize::MAX))
            .map(|f| (f.name.clone(), self.top - f.row));

        // A temporary GitHub failure should not erase a user's last good data.
        let timeline_ok = match (&mut self.data.timeline, fresh.timeline) {
            (Some(old), Some(new)) => old.replace_if_available(new),
            _ => true,
        };
        // Never allow writes against a cached pending review.
        self.data.draft = fresh.draft;
        self.stale = [
            timeline_ok,
            self.data.details.replace_if_available(fresh.details),
            self.data.patch.replace_if_available(fresh.patch),
            self.data.reviews.replace_if_available(fresh.reviews),
            self.data.bodies.replace_if_available(fresh.bodies),
            self.data.checks.replace_if_available(fresh.checks),
        ]
        .contains(&false);

        let width = self.page.width;
        self.page.width = 0;
        if width != 0 {
            self.reflow(width);
        }
        if self.review_focus.is_none()
            && !self.jump_to_diff
            && let Some((name, offset)) = file
            && let Some(file) = self.page.files.iter().find(|f| f.name == name)
        {
            self.top = file.row + offset;
        }
        let clamp = |i: usize, len: usize| i.min(len.saturating_sub(1));
        self.overlay = match self.overlay {
            Overlay::Reviews(i) => {
                let order = self.review_order();
                Overlay::Reviews(
                    selected
                        .and_then(|t| order.iter().position(|v| *v == t))
                        .unwrap_or_else(|| clamp(i, order.len())),
                )
            }
            Overlay::Checks(i) => Overlay::Checks(clamp(i, self.data.checks.items().len())),
            Overlay::Files(i) => Overlay::Files(clamp(i, self.page.files.len())),
            _ => return,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn demo() -> Result<App> {
        App::new(vec![Pr::parse("acme/harbor#182")?], true)
    }

    #[test]
    fn refresh_preserves_selected_review_and_file_with_more_rows_above_it() -> Result<()> {
        let mut app = demo()?;
        app.reflow(65);
        app.jump_review(ReviewTarget::Thread(2));
        app.reflow(65);
        app.overlay = Overlay::Reviews(2);
        let mut fresh = demo()?.data;
        if let Load::Ready(threads) = &mut fresh.reviews {
            threads.reverse();
        }
        app.apply_refresh(fresh);
        assert_eq!(app.review_focus, Some(ReviewTarget::Thread(0)));
        assert_eq!(app.expanded, app.review_focus);
        assert!(matches!(app.overlay, Overlay::Reviews(2)));
        app.review_focus = None;
        app.overlay = Overlay::None;
        app.top = app.page.files.first().context("missing file")?.row + 2;
        let mut fresh = demo()?.data;
        if let Load::Ready(info) = &mut fresh.details {
            info.body = Some("Another body".into());
        }
        app.apply_refresh(fresh);
        assert_eq!(
            app.top,
            app.page.files.first().context("missing file")?.row + 2
        );
        Ok(())
    }

    #[test]
    fn failed_refresh_keeps_old_comments_and_recovers() -> Result<()> {
        let mut app = demo()?;
        let mut batch = demo()?.data;
        batch.reviews = Load::Error("offline".into());
        batch.patch = Load::Ready("new diff".into());
        app.apply_refresh(batch);
        assert!(app.stale);
        assert_eq!(app.data.reviews.items().len(), 3);
        assert!(matches!(app.data.patch,Load::Ready(ref patch) if patch=="new diff"));
        app.apply_refresh(demo()?.data);
        assert!(!app.stale);
        Ok(())
    }

    #[test]
    fn never_install_an_older_response_during_an_edit_or_pr_switch() -> Result<()> {
        let mut app = demo()?;
        let now = Instant::now();
        app.refreshing = Some(demo()?.data);
        app.overlay = Overlay::Edit(Box::new(Edit::labels(
            app.prs.first().context("missing pr")?,
            true,
        )));
        app.demo = false;
        assert!(!app.poll_refresh(now));
        assert_eq!(app.next_refresh, now);
        assert!(app.refreshing.is_none());
        assert!(!app.poll_refresh(now));
        assert!(app.refreshing.is_none());
        app.demo = true;
        app.refreshing = Some(demo()?.data);
        app.receive(vec![Pr::parse("acme/harbor#7")?])?;
        assert!(app.refreshing.is_none());
        assert!(!app.poll_refresh(now + PERIOD + PERIOD));
        assert!(app.refreshing.is_none());
        Ok(())
    }

    #[test]
    fn timeline_keeps_the_selected_comment_through_resolution_and_refresh_failure() -> Result<()> {
        use crate::ui::tests::render;
        let mut app = demo()?;
        app.show_timeline();
        app.timeline_key(KeyCode::Char('u'));
        assert!(render(&mut app, 70, 20)?.contains("› ● Open @devon"));
        let mut fresh = demo()?.data;
        if let Load::Ready(threads) = &mut fresh.reviews {
            let t = threads.first_mut().context("missing thread")?;
            t.is_resolved = true;
            t.comments
                .nodes
                .first_mut()
                .context("missing comment")?
                .published_at = Some("2026-03-19T13:40:00Z".into());
            threads.reverse();
        }
        app.apply_refresh(fresh);
        let view = render(&mut app, 70, 20)?;
        assert!(
            view.contains("› ✓ Resolved @devon") && view.contains("1 open  ✓ 2 resolved"),
            "{view}"
        );
        let mut failed = demo()?.data;
        failed.timeline = Some(Load::Error("offline".into()));
        app.apply_refresh(failed);
        let cached = render(&mut app, 70, 20)?;
        assert!(
            cached.contains("Cached data") && cached.contains("abc1234"),
            "{cached}"
        );
        app.timeline_key(KeyCode::Char('R'));
        assert!(!app.overlay.editing());
        Ok(())
    }
}
