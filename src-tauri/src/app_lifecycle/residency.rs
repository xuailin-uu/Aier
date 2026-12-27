use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, Deserialize, Type, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WindowResources {
    pub active_views: u32,
    pub retained_views: u32,
    pub empty_containers: u32,
    pub consumers: u32,
    pub dirty: u32,
    pub pending: u32,
    pub settings_blocked: u32,
    pub settings: bool,
    pub guarded: bool,
    pub composing: bool,
    pub prepared: bool,
}

#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WindowReport {
    pub generation: String,
    pub revision: u32,
    pub review: Option<u32>,
    pub resources: WindowResources,
}

#[derive(Clone, Serialize, Type, tauri_specta::Event)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum WindowResidencyChanged {
    Review { generation: String, revision: u32 },
    Visible,
    Minimized,
}

#[cfg(any(test, all(windows, feature = "desktop")))]
pub(super) mod host {
    use super::{WindowReport, WindowResources};
    use std::time::{Duration, Instant};
    use tokio_util::sync::CancellationToken;
    use uuid::Uuid;

    pub(crate) const LOW_AFTER: Duration = Duration::from_secs(15);
    pub(crate) const RELEASE_AFTER: Duration = Duration::from_secs(120);

    impl WindowResources {
        pub(crate) fn allows_release(&self) -> bool {
            self.prepared
                && !self.guarded
                && !self.composing
                && self.consumers == 0
                && self.dirty == 0
                && self.pending == 0
                && self.settings_blocked == 0
                && self.retained_views == 0
                && self.active_views == 0
        }
    }

    pub(crate) struct Hidden {
        pub generation: Uuid,
        pub started: Instant,
        pub finished: u64,
        pub timer: CancellationToken,
        pub revision: u32,
        pub resources: Option<WindowResources>,
        review: Option<u32>,
        due: bool,
        waiting: bool,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub(crate) enum Action {
        Unchanged,
        Observe,
        Review(u32),
        Release,
    }

    impl Hidden {
        pub fn new(finished: u64) -> Self {
            Self {
                generation: Uuid::new_v4(),
                started: Instant::now(),
                finished,
                timer: CancellationToken::new(),
                revision: 0,
                resources: None,
                review: None,
                due: false,
                waiting: false,
            }
        }

        pub fn mature(&mut self) -> Action {
            self.due = true;
            self.request_review()
        }

        pub fn wait_on_consumers(&mut self) -> Option<CancellationToken> {
            if self.waiting {
                return None;
            }
            self.waiting = true;
            Some(self.timer.clone())
        }

        pub fn consumers_idle(&mut self) -> Action {
            self.waiting = false;
            self.request_review()
        }

        fn request_review(&mut self) -> Action {
            if self.due && !self.waiting && self.resources.is_some_and(|r| r.allows_release()) {
                self.review = Some(self.revision);
                Action::Review(self.revision)
            } else {
                Action::Observe
            }
        }

        pub fn receive(&mut self, report: WindowReport) -> Action {
            if report.revision <= self.revision || report.generation != self.generation.to_string() {
                return Action::Unchanged;
            }
            let changed = self.resources != Some(report.resources);
            let approved = self.review.is_some() && self.review == report.review;
            self.revision = report.revision;
            self.resources = Some(report.resources);
            if approved && self.due && report.resources.allows_release() {
                self.review = None;
                return Action::Release;
            }
            if !changed && report.review.is_none() {
                return Action::Unchanged;
            }
            self.review = None;
            self.request_review()
        }
    }

    impl Drop for Hidden {
        fn drop(&mut self) {
            self.timer.cancel();
        }
    }

    #[derive(Default)]
    pub(crate) enum Phase {
        #[default]
        Visible,
        Hidden(Hidden),
        Releasing { hidden: Hidden, restore: bool },
        Dormant(Option<Uuid>),
        Opening(Option<Uuid>),
        Exiting,
    }

    #[derive(PartialEq, Eq, Debug)]
    pub(crate) enum Open {
        Existing,
        Create(Option<Uuid>),
        Deferred,
    }

    impl Phase {
        pub fn suspended(&self) -> bool {
            matches!(self, Self::Releasing { .. } | Self::Dormant(_) | Self::Opening(_))
        }

        pub fn begin_release(&mut self) {
            if matches!(self, Self::Hidden(_))
                && let Self::Hidden(hidden) = std::mem::take(self)
            {
                *self = Self::Releasing { hidden, restore: false };
            }
        }

        pub fn release_failed(&mut self) -> Option<bool> {
            if matches!(self, Self::Releasing { .. })
                && let Self::Releasing { hidden, restore } = std::mem::take(self)
            {
                *self = Self::Hidden(hidden);
                return Some(restore);
            }
            None
        }

        pub fn released(&mut self) -> Option<(Uuid, bool)> {
            let Self::Releasing { hidden, restore } = self else {
                return None;
            };
            let result = (hidden.generation, *restore);
            *self = Self::Dormant(Some(result.0));
            Some(result)
        }

        pub fn open(&mut self) -> Open {
            match self {
                Self::Visible | Self::Hidden(_) => Open::Existing,
                Self::Dormant(generation) => {
                    let generation = *generation;
                    *self = Self::Opening(generation);
                    Open::Create(generation)
                }
                Self::Releasing { restore, .. } => {
                    *restore = true;
                    Open::Deferred
                }
                Self::Opening(_) | Self::Exiting => Open::Deferred,
            }
        }

        pub fn open_failed(&mut self) {
            if let Self::Opening(generation) = *self {
                *self = Self::Dormant(generation);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{WindowReport, WindowResources, host::*};

    fn report(h: &Hidden, revision: u32, review: Option<u32>, resources: WindowResources) -> WindowReport {
        WindowReport {
            generation: h.generation.to_string(),
            revision,
            review,
            resources,
        }
    }
    fn clean() -> WindowResources {
        WindowResources { prepared: true, ..Default::default() }
    }

    #[test]
    fn old_review_cannot_authorize_destruction_after_a_new_consumer_or_a_new_hide() {
        let mut h = Hidden::new(2);
        let dirty = WindowResources { dirty: 1, ..clean() };
        assert_eq!(h.receive(report(&h, 1, None, clean())), Action::Observe);
        assert_eq!(h.mature(), Action::Review(1));
        assert_eq!(h.receive(report(&h, 3, None, dirty)), Action::Observe);
        assert_eq!(h.receive(report(&h, 2, Some(1), clean())), Action::Unchanged);
        let other = Hidden::new(2);
        assert_eq!(h.receive(report(&other, 8, Some(1), clean())), Action::Unchanged);
        assert_eq!(h.receive(report(&h, 4, None, clean())), Action::Review(4));
        assert_eq!(h.receive(report(&h, 5, Some(1), clean())), Action::Review(5));
        assert_eq!(h.receive(report(&h, 6, Some(5), clean())), Action::Release);
    }

    #[test]
    fn any_unacknowledged_owner_blocks_release_even_if_snapshot_was_written() {
        let cases = [
            WindowResources { consumers: 1, ..clean() },
            WindowResources { settings_blocked: 1, ..clean() },
            WindowResources { guarded: true, ..clean() },
            WindowResources { composing: true, ..clean() },
            WindowResources { pending: 1, ..clean() },
            WindowResources { retained_views: 1, ..clean() },
            WindowResources { active_views: 1, ..clean() },
            WindowResources::default(),
        ];
        for resources in cases {
            let mut h = Hidden::new(0);
            assert_eq!(h.receive(report(&h, 1, None, resources)), Action::Observe);
            assert_eq!(h.mature(), Action::Observe);
            assert_eq!(h.receive(report(&h, 2, Some(1), resources)), Action::Observe);
            assert_eq!(h.receive(report(&h, 3, None, clean())), Action::Review(3));
        }
    }

    #[test]
    fn a_late_show_waits_for_destruction_and_failed_creation_keeps_the_same_record() {
        let hidden = Hidden::new(0);
        let id = hidden.generation;
        let mut p = Phase::Hidden(hidden);
        p.begin_release();
        assert_eq!(p.open(), Open::Deferred);
        assert_eq!(p.open(), Open::Deferred);
        assert_eq!(p.released(), Some((id, true)));
        assert_eq!(p.open(), Open::Create(Some(id)));
        assert!(p.suspended());
        assert_eq!(p.open(), Open::Deferred);
        assert_eq!(p.released(), None);
        p.open_failed();
        assert_eq!(p.open(), Open::Create(Some(id)));
        let mut p = Phase::Dormant(None);
        assert_eq!(p.open(), Open::Create(None));
        let mut p = Phase::Exiting;
        assert_eq!(p.open(), Open::Deferred);
    }

    #[test]
    fn outstanding_host_consumer_defers_until_a_fresh_snapshot_is_reviewed() {
        let mut h = Hidden::new(0);
        h.receive(report(&h, 1, None, clean()));
        assert_eq!(h.mature(), Action::Review(1));
        assert_eq!(h.receive(report(&h, 2, Some(1), clean())), Action::Release);
        let wait = h.wait_on_consumers().expect("one waiter");
        assert!(h.wait_on_consumers().is_none());
        assert_eq!(h.receive(report(&h, 3, None, WindowResources::default())), Action::Observe);
        assert_eq!(h.receive(report(&h, 4, None, clean())), Action::Observe);
        assert_eq!(h.consumers_idle(), Action::Review(4));
        assert_eq!(h.receive(report(&h, 5, Some(4), clean())), Action::Release);
        let mut p = Phase::Hidden(h);
        p.begin_release();
        assert_eq!(p.open(), Open::Deferred);
        assert_eq!(p.release_failed(), Some(true));
        assert!(matches!(p, Phase::Hidden(_)));
        assert!(!wait.is_cancelled());
        assert_eq!(p.released(), None);
        assert_eq!(p.open(), Open::Existing);
        drop(p);
        assert!(wait.is_cancelled());
    }

    #[test]
    fn hiding_arms_one_clock_and_returning_disarms_it() {
        assert_eq!(LOW_AFTER.as_secs(), 15);
        assert_eq!(RELEASE_AFTER.as_secs(), 120);
        let h = Hidden::new(19);
        let cancel = h.timer.clone();
        let mut p = Phase::Hidden(h);
        assert!(!p.suspended());
        assert_eq!(p.open(), Open::Existing);
        p = Phase::Visible;
        assert!(!p.suspended());
        assert!(cancel.is_cancelled());
    }
}

