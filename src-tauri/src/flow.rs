use super::{
    session::{Selection, Session},
    AppConfig, Clock, FocusTimer, Reminders, Tick, MAX_POSTPONES_PER_FLOW,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Focus,
    Postponed,
    Paused,
    Opening,
    Playing,
    Completed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Actions {
    pub phase: Phase,
    pub session: Option<u64>,
    pub can_skip: bool,
    pub can_postpone: bool,
    pub remaining: u8,
}

pub(super) struct Flow {
    pub timer: FocusTimer,
    pub current: Option<Session>,
    next_id: u64,
    failed_id: Option<u64>,
    advancing: Option<u64>,
    pending: Option<(u64, bool)>,
    retry: Option<Selection>,
    postponed: u8,
}

impl Flow {
    pub fn new(work_minutes: u64, reminders: Reminders, now: Clock) -> Self {
        Self {
            timer: FocusTimer::new(work_minutes, reminders, now),
            current: None,
            pending: None,
            next_id: 1,
            failed_id: None,
            advancing: None,
            retry: None,
            postponed: 0,
        }
    }

    pub fn owns(&self, id: u64) -> bool {
        self.pending.is_some_and(|p| p.0 == id)
            || self
                .current
                .as_ref()
                .is_some_and(|s| s.media.session_id == id)
    }

    pub fn active(&self) -> bool {
        self.current.is_some() || self.pending.is_some()
    }

    pub fn actions(&self, now: Clock) -> Actions {
        let status = self.timer.status(now);
        let paused = status.paused() || status.protected || (self.current.is_none() && status.idle);
        let remaining = MAX_POSTPONES_PER_FLOW.saturating_sub(self.postponed);
        let (phase, session, strict) = if let Some(s) = &self.current {
            let phase = if s.media.completed {
                Phase::Completed
            } else if s.media.ready_screens == 0 {
                Phase::Opening
            } else {
                Phase::Playing
            };
            (phase, Some(s.media.session_id), s.media.strict)
        } else if self.pending.is_some() {
            (Phase::Opening, None, false)
        } else if paused {
            (Phase::Paused, None, false)
        } else if self.retry.is_some() || self.postponed > 0 {
            (Phase::Postponed, None, false)
        } else {
            (Phase::Focus, None, false)
        };
        let can_skip = phase == Phase::Completed
            || (phase != Phase::Paused && self.pending.is_none() && !strict);
        Actions {
            phase,
            session,
            can_skip,
            can_postpone: can_skip && phase != Phase::Completed && !paused && remaining > 0,
            remaining,
        }
    }

    pub fn sync_actions(&mut self, now: Clock) -> bool {
        let can_postpone = self.actions(now).can_postpone;
        if let Some(s) = &mut self.current {
            if s.media.can_postpone != can_postpone {
                s.media.can_postpone = can_postpone;
                s.media.control_revision += 1;
                s.media.revision += 1;
                return true;
            }
        }
        false
    }

    pub fn reserve(&mut self, automatic: bool, now: Clock) -> Option<u64> {
        if self.active()
            || (automatic
                && (self.timer.status(now).paused()
                    || self.timer.unavailable
                    || self.timer.protected))
        {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.pending = Some((id, automatic));
        self.timer.opening();
        Some(id)
    }

    pub fn has_retry(&self) -> bool {
        self.retry.is_some()
    }

    pub fn clear_retry(&mut self) {
        self.retry = None;
    }

    // A deferred session is a temporary preview, not a second persistent cursor.
    // Both preview and launch use the current playable set, even after files vanish.
    pub fn preview(&self, snapshot: &mut super::VideoLibrarySnapshot) {
        if let Some(choice) = self.retry.as_ref().filter(|c| {
            c.revision == snapshot.queue_revision && snapshot.playable_videos.contains(&c.path)
        }) {
            snapshot.next_video_path.clone_from(&choice.path);
        }
    }

    pub fn open(
        &mut self,
        id: u64,
        config: &AppConfig,
        mut selection: Selection,
        now: Clock,
    ) -> bool {
        let Some((pending, automatic)) = self.pending else {
            return false;
        };
        if pending != id {
            return false;
        }
        self.pending = None;
        if automatic
            && (self.timer.status(now).paused() || self.timer.unavailable || self.timer.protected)
        {
            self.timer.reset(now);
            return false;
        }
        if let Some(retry) = self.retry.take() {
            if retry.revision == selection.revision && retry.path == selection.path {
                selection.consumed = retry.consumed;
            }
        }
        self.timer.opening();
        self.current = Some(Session::new(
            id,
            config,
            selection,
            now.mono_ms,
            automatic,
            self.postponed,
        ));
        self.sync_actions(now);
        true
    }

    pub fn begin_advance(&mut self, id: u64) {
        debug_assert!(self.advancing.is_none());
        self.advancing = Some(id);
    }

    pub fn advancing(&self) -> bool {
        self.advancing.is_some()
    }

    pub fn finish_advance(&mut self, id: u64, expected: u64, committed: Option<u64>) {
        if self.advancing != Some(id) {
            return;
        }
        self.advancing = None;
        let selection = match self.current.as_mut() {
            Some(session) if session.media.session_id == id => Some(&mut session.selection),
            None => self.retry.as_mut(),
            _ => None,
        };
        if let Some(selection) = selection.filter(|c| c.consumed && c.revision == expected) {
            if let Some(revision) = committed {
                selection.revision = revision;
            } else {
                selection.consumed = false;
            }
        }
    }

    pub fn tick(&mut self, now: Clock, idle: bool, busy: impl FnOnce() -> bool) -> Tick {
        let outcome = self.timer.tick(now, self.active(), idle, busy);
        if outcome == Tick::Reset {
            self.postponed = 0;
            self.retry = None;
        }
        outcome
    }

    pub fn failed(&self, id: u64) -> bool {
        self.failed_id == Some(id)
    }

    pub fn abort(&mut self, id: u64, now: Clock) -> Option<Session> {
        if !self.owns(id) {
            return None;
        }
        self.failed_id = Some(id);
        self.pending = None;
        let session = self.current.take();
        if let Some(active) = &session {
            self.retry = Some(active.selection.clone());
        }
        self.timer.reset(now);
        session
    }

    pub fn reset(&mut self, now: Clock) -> Option<Session> {
        self.pending = None;
        self.retry = None;
        self.postponed = 0;
        self.timer.reset(now);
        self.current.take()
    }

    pub fn finish(&mut self, id: u64, now: Clock) -> Result<Session, String> {
        let actions = self.actions(now);
        if actions.session != Some(id) {
            return Err("break.expired".into());
        }
        if !actions.can_skip {
            return Err("break.strict".into());
        }
        self.reset(now).ok_or_else(|| "break.expired".into())
    }

    pub fn postpone(
        &mut self,
        id: Option<u64>,
        delay: u64,
        now: Clock,
    ) -> Result<Option<Session>, String> {
        let actions = self.actions(now);
        if id != actions.session {
            return Err("break.expired".into());
        }
        if !actions.can_postpone || !matches!(delay, 180 | 300 | 600) {
            return Err("break.cannotPostpone".into());
        }
        self.postponed += 1;
        let session = self.current.take();
        if let Some(s) = &session {
            self.retry = Some(s.selection.clone());
            self.timer.postpone(delay, now);
        } else {
            self.timer.extend(delay, now);
        }
        Ok(session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reminders::test_clock;
    fn at(ms: u64) -> Clock {
        test_clock(ms)
    }
    fn config() -> AppConfig {
        AppConfig::default()
    }
    fn flow() -> Flow {
        Flow::new(45, Default::default(), at(0))
    }
    fn choice() -> Selection {
        Selection {
            path: "a.mp4".into(),
            next: "b.mp4".into(),
            revision: 0,
            issue: None,
            consumed: false,
        }
    }

    #[test]
    fn reset_cancels_a_pending_start_and_old_controls_cannot_end_a_new_session() {
        let mut flow = flow();
        let first = flow.reserve(false, at(0)).unwrap();
        assert!(flow.reserve(true, at(1)).is_none());
        flow.reset(at(5));
        assert!(!flow.open(first, &config(), choice(), at(6)));
        let second = flow.reserve(false, at(7)).unwrap();
        assert_ne!(first, second);
        assert!(flow.open(second, &config(), choice(), at(8)));
        assert!(flow.finish(first, at(9)).is_err());
        assert!(flow.postpone(Some(first), 180, at(10)).is_err());
        assert_eq!(flow.current.as_ref().unwrap().media.session_id, second);
    }

    #[test]
    fn extensions_never_shorten_focus_and_one_flow_allows_only_three_deferrals() {
        let mut flow = flow();
        flow.postpone(None, 180, at(0)).unwrap();
        assert_eq!(flow.timer.status(at(0)).remaining, 48 * 60);
        let id = flow.reserve(false, at(40)).unwrap();
        flow.open(id, &config(), choice(), at(45));
        flow.current.as_mut().unwrap().selection.consumed = true;
        flow.begin_advance(id);
        flow.finish_advance(id, 0, Some(1));
        flow.postpone(Some(id), 300, at(50)).unwrap();
        assert_eq!(flow.timer.status(at(50)).remaining, 300);
        let id2 = flow.reserve(true, at(300_050)).unwrap();
        let mut snapshot = super::super::VideoLibrarySnapshot {
            queue_revision: 1,
            next_video_path: "b.mp4".into(),
            playable_videos: vec!["a.mp4".into(), "b.mp4".into()],
            ..Default::default()
        };
        flow.preview(&mut snapshot);
        assert_eq!(snapshot.next_video_path, "a.mp4");
        let mut next = Selection::from_snapshot(snapshot);
        flow.open(id2, &config(), next.clone(), at(300_051));
        assert_eq!(flow.current.as_ref().unwrap().selection.path, "a.mp4");
        flow.postpone(Some(id2), 600, at(400_000)).unwrap();
        let id3 = flow.reserve(false, at(400_005)).unwrap();
        next.path = "c.mp4".into();
        next.revision = 2;
        flow.open(id3, &config(), next, at(400_010));
        assert_eq!(flow.current.as_ref().unwrap().selection.path, "c.mp4");
        assert!(flow.postpone(Some(id3), 180, at(400_100)).is_err());
        assert!(flow.current.is_some());
        assert!(flow.finish(id3, at(400_110)).is_ok());
        assert_eq!(flow.actions(at(400_110)).remaining, 3);
    }

    #[test]
    fn strict_mode_prevents_skipping_and_postponing_but_keeps_emergency_reset() {
        let mut flow = flow();
        let id = flow.reserve(false, at(0)).unwrap();
        let strict = AppConfig {
            strict_mode: true,
            ..config()
        };
        flow.open(id, &strict, choice(), at(0));
        assert!(!flow.actions(at(0)).can_skip);
        assert!(flow.postpone(Some(id), 180, at(0)).is_err());
        assert!(flow.finish(id, at(0)).is_err());
        assert!(flow.reset(at(1)).is_some());
        assert!(!flow.active());
    }

    #[test]
    fn thirty_thousand_interleavings_keep_one_session_and_one_cursor_advance() {
        use crate::session::{Action, Intent};
        let mut f = flow();
        let config = config();
        let mut previous = 0;
        for n in 0..30_000 {
            let now = at(n * 1_000);
            let id = f.reserve(n % 2 == 0, now).unwrap();
            assert!(f.reserve(n % 2 != 0, now).is_none());
            if n % 7 == 0 {
                f.reset(now);
                assert!(!f.open(id, &config, choice(), now));
                continue;
            }
            assert!(f.open(id, &config, choice(), now));
            assert!(f.finish(previous, now).is_err());
            let s = f.current.as_mut().unwrap();
            let names = if n % 2 == 0 {
                ["left", "right"]
            } else {
                ["right", "left"]
            };
            s.expect(names[0].into());
            s.expect(names[1].into());
            let mut advances = 0;
            for (i, name) in [names[0], names[1], names[0]].iter().enumerate() {
                let outcome = s.apply(
                    name,
                    Intent {
                        session_id: id,
                        action: Action::Ready {
                            position: 0.,
                            duration: 60.,
                        },
                    },
                    now.mono_ms + [50, 200, 800][i],
                );
                advances += usize::from(outcome.advance.is_some());
            }
            assert_eq!(advances, 1);
            assert!(s.all_ready());
            assert!(
                !s.apply(
                    names[0],
                    Intent {
                        session_id: previous,
                        action: Action::Ended { position: 60. }
                    },
                    now.mono_ms + 830
                )
                .changed
            );
            if n % 3 == 0 {
                assert!(s.remove(names[0], now.mono_ms + 900));
            }
            let owner = s.media.leader.clone().unwrap();
            assert!(
                s.apply(
                    &owner,
                    Intent {
                        session_id: id,
                        action: Action::Ended { position: 60. }
                    },
                    now.mono_ms + 950
                )
                .changed
            );
            assert!(
                !s.apply(
                    &owner,
                    Intent {
                        session_id: id,
                        action: Action::Ended { position: 60. }
                    },
                    now.mono_ms + 960
                )
                .changed
            );
            assert!(f.finish(id, at(now.mono_ms + 999)).is_ok());
            previous = id;
        }
    }

    #[test]
    fn deferred_video_disappearing_or_being_disabled_cannot_override_an_empty_snapshot() {
        let mut f = flow();
        let id = f.reserve(false, at(0)).unwrap();
        f.open(id, &config(), choice(), at(5));
        f.postpone(Some(id), 180, at(10)).unwrap();
        let mut snapshot = super::super::VideoLibrarySnapshot::default();
        f.preview(&mut snapshot);
        assert!(snapshot.next_video_path.is_empty());
        let next = f.reserve(false, at(50)).unwrap();
        assert!(f.open(next, &config(), Selection::from_snapshot(snapshot), at(100)));
        assert!(f.current.unwrap().media.video_path.is_empty());
    }

    #[test]
    fn manual_breaks_in_quiet_time_keep_the_action_matrix_consistent() {
        let mut f = flow();
        let mut settings = f.timer.reminders;
        settings.set_away(1, at(0)).unwrap();
        f.timer.apply_reminders(settings, at(0));
        assert_eq!(f.actions(at(0)).phase, Phase::Paused);
        assert!(!f.actions(at(0)).can_postpone);
        assert!(f.reserve(true, at(1)).is_none());
        let id = f.reserve(false, at(2)).unwrap();
        assert_eq!(f.actions(at(2)).phase, Phase::Opening);
        assert!(f.open(id, &config(), choice(), at(3)));
        assert!(!f.current.as_ref().unwrap().media.can_postpone);
        assert!(f.postpone(Some(id), 180, at(4)).is_err());
        assert!(f.sync_actions(at(3_600_001)));
        assert!(f.current.as_ref().unwrap().media.can_postpone);
        assert!(f.postpone(Some(id), 180, at(3_600_002)).is_ok());
        assert_eq!(f.actions(at(3_600_003)).phase, Phase::Postponed);
    }

    #[test]
    fn failed_creation_is_distinct_from_cancellation_and_can_retry_exactly_one_session() {
        let mut f = flow();
        let id = f.reserve(false, at(0)).unwrap();
        assert!(f.open(id, &config(), choice(), at(5)));
        assert!(f.abort(id, at(1000)).is_some());
        assert!(f.failed(id));
        let retry = f.reserve(false, at(1001)).unwrap();
        assert!(f.abort(id, at(1002)).is_none());
        assert!(!f.failed(retry));
        assert!(f.open(retry, &config(), choice(), at(1003)));
        f.reset(at(1004));
        assert!(!f.failed(retry));
    }

    #[test]
    fn a_long_video_without_mouse_input_does_not_clear_the_users_postponement() {
        let mut f = flow();
        let id = f.reserve(false, at(0)).unwrap();
        assert!(f.open(id, &config(), choice(), at(2)));
        assert_eq!(f.tick(at(700_000), true, || false), Tick::Wait);
        assert!(!f.timer.status(at(700_001)).idle);
        f.postpone(Some(id), 300, at(701_000)).unwrap();
        assert_eq!(f.tick(at(701_030), false, || false), Tick::Wait);
        assert_eq!(f.timer.status(at(701_030)).remaining, 300);
        assert_eq!(f.actions(at(701_030)).remaining, 2);
        assert!(f.has_retry());
        assert_eq!(f.tick(at(1_001_000), false, || false), Tick::StartBreak);
    }

    #[test]
    fn opening_does_not_read_through_an_uncommitted_cursor_or_a_late_result() {
        let mut flow = flow();
        let id = flow.reserve(false, at(0)).unwrap();
        assert!(flow.open(id, &config(), choice(), at(1)));
        flow.current.as_mut().unwrap().selection.consumed = true;
        flow.begin_advance(id);
        assert!(flow.postpone(Some(id), 300, at(2)).is_ok());
        let next = flow.reserve(false, at(3)).unwrap();
        assert!(flow.advancing());
        flow.finish_advance(next, 0, Some(2));
        assert!(flow.advancing());
        flow.finish_advance(id, 0, Some(1));
        assert!(!flow.advancing());
        let mut snapshot = super::super::VideoLibrarySnapshot {
            queue_revision: 1,
            next_video_path: "b.mp4".into(),
            playable_videos: vec!["a.mp4".into(), "b.mp4".into()],
            ..Default::default()
        };
        flow.preview(&mut snapshot);
        assert_eq!(snapshot.next_video_path, "a.mp4");
        assert!(flow.open(next, &config(), Selection::from_snapshot(snapshot), at(4)));
        assert!(flow.current.as_ref().unwrap().selection.consumed);
        flow.begin_advance(next);
        flow.reset(at(5));
        assert!(flow.advancing());
        flow.finish_advance(next, 1, None);
        assert!(!flow.advancing());
        assert!(!flow.has_retry());
    }
}
