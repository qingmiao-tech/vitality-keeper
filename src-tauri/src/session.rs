//! Break policy and playback state. No filesystem, window calls, or event emission here.
use super::{
    library::{LibraryIssue, VideoLibrarySnapshot},
    AppConfig, MAX_POSTPONES_PER_FLOW,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub(super) struct Selection {
    pub path: String,
    pub next: String,
    pub revision: u64,
    pub issue: Option<LibraryIssue>,
    pub consumed: bool,
}

impl Selection {
    pub fn from_snapshot(snapshot: VideoLibrarySnapshot) -> Self {
        Self {
            next: snapshot.successor(),
            path: snapshot.next_video_path,
            revision: snapshot.queue_revision,
            issue: snapshot.issue,
            consumed: false,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Media {
    pub session_id: u64,
    pub revision: u64,
    pub video_path: String,
    pub leader: Option<String>,
    pub paused: bool,
    pub muted: bool,
    pub fullscreen: bool,
    pub fullscreen_fit_mode: String,
    pub strict: bool,
    pub can_postpone: bool,
    pub completed: bool,
    pub break_strategy: String,
    pub break_duration_seconds: f64,
    pub video_duration: f64,
    pub reason: Option<String>,
    pub expected_screens: usize,
    pub ready_screens: usize,
    // Only a position sample, pause, handover, or completion can change this anchor.
    pub anchor_revision: u64,
    pub current_time: f64,
    pub anchor_ms: u64,
    pub loop_index: u64,
    pub sampled_at_ms: u64,
    pub fixed_remaining_ms: Option<u64>,
    pub control_revision: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Intent {
    pub session_id: u64,
    pub action: Action,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(super) enum Action {
    Ready {
        position: f64,
        duration: f64,
    },
    Progress {
        sampled_at_ms: Option<u64>,
        position: f64,
        loop_index: u64,
        anchor_revision: u64,
    },
    SetPaused {
        anchor_revision: u64,
        loop_index: u64,
        paused: bool,
        position: f64,
        control_revision: u64,
    },
    SetMuted {
        muted: bool,
        control_revision: u64,
    },
    SetFullscreen {
        fullscreen: bool,
        control_revision: u64,
    },
    Ended {
        position: f64,
    },
    Failed {
        reason: String,
    },
    CheckDeadline,
}

#[derive(Default, Debug)]
pub(super) struct Outcome {
    pub changed: bool,
    pub advance: Option<(u64, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScreenState {
    Starting,
    Ready,
    Failed,
    Unavailable,
}

#[derive(Clone, Copy)]
enum Control {
    Pause,
    Mute,
    Fullscreen,
}

pub(super) struct Session {
    last_control: [u64; 3],
    pub media: Media,
    pub selection: Selection,
    pub source: String,
    pub language: String,
    pub copy_style: String,
    pub screens: BTreeMap<String, ScreenState>,
    pub roster: super::displays::Roster,
    pub opened_ms: u64,
    pub fallback_ms: u64,
    pub automatic: bool,
    pub deadline: Option<u64>,
    pub last_progress_ms: u64,
}

impl Session {
    pub fn new(
        id: u64,
        config: &AppConfig,
        selection: Selection,
        now: u64,
        automatic: bool,
        postpones: u8,
    ) -> Self {
        let fixed = config.break_strategy == "fixed" || selection.path.is_empty();
        let fallback_ms = config.break_minutes * 60_000;
        let reason = selection.issue.map(|issue| {
            match issue {
                LibraryIssue::AllDisabled => "media.allDisabled",
                LibraryIssue::Empty => "media.noneMatched",
                LibraryIssue::Missing => "media.missing",
                LibraryIssue::Unavailable => "media.unavailable",
                LibraryIssue::NoSource => "media.noSourcePlaylist",
            }
            .to_string()
        });
        let media = Media {
            session_id: id,
            revision: 1,
            video_path: selection.path.clone(),
            leader: None,
            paused: false,
            muted: cfg!(all(feature = "diagnostics", not(test))),
            fullscreen: config.fullscreen,
            fullscreen_fit_mode: config.fullscreen_fit_mode.clone(),
            strict: config.strict_mode,
            can_postpone: postpones < MAX_POSTPONES_PER_FLOW && !config.strict_mode,
            completed: false,
            break_strategy: if fixed { "fixed" } else { "video" }.into(),
            break_duration_seconds: if fixed {
                config.break_minutes as f64 * 60.
            } else {
                0.
            },
            video_duration: 0.,
            reason,
            expected_screens: 0,
            ready_screens: 0,
            anchor_revision: 0,
            current_time: 0.,
            anchor_ms: now,
            loop_index: 0,
            sampled_at_ms: now,
            fixed_remaining_ms: None,
            control_revision: 0,
        };
        Self {
            last_control: [0; 3],
            media,
            selection,
            source: config.video_source.clone(),
            language: config.language.clone(),
            copy_style: config.copy_style.clone(),
            screens: BTreeMap::new(),
            roster: Default::default(),
            opened_ms: now,
            automatic,
            deadline: None,
            fallback_ms,
            last_progress_ms: now,
        }
    }

    pub fn snapshot(&self, now: u64) -> Media {
        let mut media = self.media.clone();
        media.sampled_at_ms = now;
        if let Some(deadline) = self.deadline {
            media.fixed_remaining_ms = Some(deadline.saturating_sub(now));
        }
        media
    }

    pub fn expect(&mut self, label: String) {
        self.screens.entry(label).or_insert(ScreenState::Starting);
        self.media.revision += 1;
        self.update_counts();
    }

    pub fn update_counts(&mut self) {
        self.media.expected_screens = self.screens.len();
        self.media.ready_screens = self
            .screens
            .values()
            .filter(|s| **s == ScreenState::Ready)
            .count();
        if self.media.ready_screens > 0 {
            self.roster.unready_since = None;
        }
    }

    pub fn all_ready(&self) -> bool {
        !self.screens.is_empty() && self.media.ready_screens == self.media.expected_screens
    }

    fn anchor(&mut self, position: f64, now: u64) {
        self.media.current_time = position;
        self.media.anchor_ms = now;
        self.media.anchor_revision += 1;
        self.last_progress_ms = now;
    }

    fn handover(&mut self, now: u64) {
        self.media.leader = self
            .screens
            .iter()
            .find(|(_, v)| **v == ScreenState::Ready)
            .map(|(k, _)| k.clone());
        self.last_progress_ms = now;
        self.media.control_revision += 1;
    }

    pub fn remove(&mut self, label: &str, now: u64) -> bool {
        if self.screens.remove(label).is_none() {
            return false;
        }
        if self.media.leader.as_deref() == Some(label) {
            self.handover(now);
        }
        self.update_counts();
        self.media.revision += 1;
        true
    }

    fn ready(&mut self, label: &str, now: u64, position: f64, duration: f64) -> Outcome {
        if self.screens.get(label) == Some(&ScreenState::Ready)
            || !position.is_finite()
            || !duration.is_finite()
        {
            return Outcome::default();
        }
        self.screens.insert(label.into(), ScreenState::Ready);
        if self.media.leader.is_none() {
            self.media.leader = Some(label.into());
            if self.media.anchor_revision == 0 {
                self.anchor(position.max(0.), now);
            } else {
                self.anchor(self.media.current_time, now);
            }
            self.last_progress_ms = now;
            if self.media.break_strategy == "fixed" && self.deadline.is_none() {
                self.deadline = Some(now + self.fallback_ms);
            }
            if duration > 0. {
                self.media.video_duration = duration;
                if self.media.break_strategy == "video" {
                    self.media.break_duration_seconds = duration;
                }
            }
        }
        self.update_counts();
        self.media.revision += 1;
        let advance = if !self.media.video_path.is_empty() && !self.selection.consumed {
            self.selection.consumed = true;
            (self.selection.next != self.selection.path)
                .then(|| (self.selection.revision, self.selection.next.clone()))
        } else {
            None
        };
        Outcome {
            changed: true,
            advance,
        }
    }

    fn complete(&mut self) {
        self.media.completed = true;
        self.media.paused = true;
        self.media.can_postpone = false;
        self.media.revision += 1;
        self.media.control_revision += 1;
    }

    pub fn expire(&mut self, now: u64) -> bool {
        if !self.media.completed && self.deadline.is_some_and(|end| now >= end) {
            self.complete();
            return true;
        }
        false
    }

    fn position(&self, now: u64) -> f64 {
        let media = &self.media;
        let elapsed = if media.paused {
            0.
        } else {
            now.saturating_sub(media.anchor_ms) as f64 / 1000.
        };
        let position = media.current_time + elapsed;
        if media.video_duration <= 0. {
            position
        } else if media.break_strategy == "fixed" {
            position % media.video_duration
        } else {
            position.min(media.video_duration)
        }
    }

    fn control(&mut self, rev: u64, kind: Control) -> bool {
        // Changes to independent controls can be accepted in either order.
        // A second command using an older value of the same control cannot.
        let last = &mut self.last_control[kind as usize];
        if rev < *last || rev > self.media.control_revision || self.media.strict {
            return false;
        }
        self.media.control_revision += 1;
        *last = self.media.control_revision;
        true
    }

    pub fn fail(&mut self, label: &str, reason: &str, now: u64) -> bool {
        if self.media.completed
            || self.media.video_path.is_empty()
            || self.screens.get(label) == Some(&ScreenState::Failed)
        {
            return false;
        }
        self.screens.insert(label.into(), ScreenState::Failed);
        if self.media.leader.as_deref() == Some(label) {
            self.handover(now);
        }
        self.update_counts();
        self.fallback_if_needed(reason, now);
        self.media.revision += 1;
        true
    }

    pub fn fallback_if_needed(&mut self, reason: &str, now: u64) {
        if !self.media.completed
            && !self.media.video_path.is_empty()
            && self.screens.values().any(|v| *v == ScreenState::Failed)
            && self
                .screens
                .values()
                .all(|s| matches!(s, ScreenState::Failed | ScreenState::Unavailable))
        {
            self.media.video_path.clear();
            self.media.paused = false;
            self.media.break_strategy = "fixed".into();
            self.media.break_duration_seconds = self.fallback_ms as f64 / 1000.;
            self.media.reason = Some(
                match reason {
                    "stall" => "break.stalled",
                    "metadata" => "break.metadataTimeout",
                    "firstFrame" => "break.frameTimeout",
                    _ => "break.decodeFailed",
                }
                .into(),
            );
            self.deadline.get_or_insert(now + self.fallback_ms);
            self.media.leader = None;
            for screen in self.screens.values_mut() {
                if *screen != ScreenState::Unavailable {
                    *screen = ScreenState::Starting;
                }
            }
            self.media.control_revision += 1;
            self.update_counts();
        }
    }

    pub fn apply(&mut self, label: &str, request: Intent, now: u64) -> Outcome {
        if request.session_id != self.media.session_id
            || !self.screens.contains_key(label)
            || self.screens.get(label) == Some(&ScreenState::Unavailable)
            || self.media.completed
        {
            return Outcome::default();
        }
        if self.expire(now) {
            return Outcome {
                changed: true,
                advance: None,
            };
        }
        let leader = self.media.leader.as_deref() == Some(label);
        let fixed = self.media.break_strategy == "fixed";
        match request.action {
            Action::Ready { position, duration } => {
                return self.ready(label, now, position, duration)
            }
            Action::Failed { reason } => {
                return Outcome {
                    changed: self.fail(label, &reason, now),
                    advance: None,
                }
            }
            Action::SetPaused {
                anchor_revision,
                loop_index,
                paused,
                position,
                control_revision,
            } => {
                if self.media.video_path.is_empty()
                    || paused == self.media.paused
                    || !self.control(control_revision, Control::Pause)
                {
                    return Outcome::default();
                }
                // Followers request a state change; their local clock may trail the leader.
                let wrap = fixed && loop_index == self.media.loop_index + 1;
                let current_sample = leader
                    && paused
                    && position.is_finite()
                    && position >= 0.
                    && anchor_revision == self.media.anchor_revision
                    && (wrap
                        || (loop_index == self.media.loop_index
                            && position >= self.media.current_time));
                let target = if current_sample {
                    self.media.loop_index = loop_index;
                    position
                } else {
                    let projected = self.position(now);
                    if fixed && projected < self.media.current_time {
                        self.media.loop_index += 1;
                    }
                    projected
                };
                self.anchor(target, now);
                self.media.paused = paused;
            }
            Action::SetMuted {
                muted,
                control_revision,
            } => {
                if self.media.muted == muted || !self.control(control_revision, Control::Mute) {
                    return Outcome::default();
                }
                self.media.muted = muted;
            }
            Action::SetFullscreen {
                fullscreen,
                control_revision,
            } => {
                if self.media.fullscreen == fullscreen
                    || !self.control(control_revision, Control::Fullscreen)
                {
                    return Outcome::default();
                }
                self.media.fullscreen = fullscreen;
            }
            Action::Ended { position }
                if leader
                    && !fixed
                    && position.is_finite()
                    && position >= 0.
                    && (self.media.video_duration <= 0.
                        || position + 0.25 >= self.media.video_duration) =>
            {
                self.anchor(position.max(self.media.current_time), now);
                self.complete();
                return Outcome {
                    changed: true,
                    advance: None,
                };
            }
            Action::Progress {
                sampled_at_ms,
                position,
                loop_index,
                anchor_revision,
            } if leader && !self.media.paused => {
                let m = &self.media;
                if !position.is_finite()
                    || position < 0.
                    || anchor_revision != m.anchor_revision
                    || m.video_path.is_empty()
                {
                    return Outcome::default();
                }
                let sampled = sampled_at_ms.unwrap_or(now).min(now);
                if sampled < m.anchor_ms || now.saturating_sub(sampled) > 3000 {
                    return Outcome::default();
                }
                let wrap = fixed && loop_index == m.loop_index + 1;
                if !wrap && (loop_index != m.loop_index || position <= m.current_time) {
                    return Outcome::default();
                }
                self.media.loop_index = loop_index;
                self.anchor(position, sampled);
            }
            _ => return Outcome::default(),
        }
        self.media.revision += 1;
        Outcome {
            changed: true,
            advance: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn start(strategy: &str, screens: usize) -> Session {
        let cfg = AppConfig {
            break_strategy: strategy.into(),
            ..Default::default()
        };
        let queue = Selection {
            path: "a.mp4".into(),
            next: "b.mp4".into(),
            revision: 3,
            issue: None,
            consumed: false,
        };
        let mut s = Session::new(9, &cfg, queue, 100, false, 0);
        for i in 0..screens {
            s.expect(format!("screen{i}"));
        }
        s
    }
    fn ready(s: &mut Session, screen: &str, now: u64) -> Outcome {
        s.apply(
            screen,
            Intent {
                session_id: 9,
                action: Action::Ready {
                    position: 0.0,
                    duration: 60.,
                },
            },
            now,
        )
    }

    #[test]
    fn first_ready_screen_owns_audio_and_advances_once_even_if_zero_failed() {
        let mut s = start("video", 2);
        let a = ready(&mut s, "screen1", 500);
        assert_eq!(a.advance, Some((3, "b.mp4".into())));
        assert_eq!(s.media.leader.as_deref(), Some("screen1"));
        assert!(!s.all_ready());
        assert!(ready(&mut s, "screen0", 800).advance.is_none());
        assert!(s.all_ready());
        assert_eq!(s.media.leader.as_deref(), Some("screen1"));
        assert!(s.remove("screen1", 1000));
        assert_eq!(s.media.leader.as_deref(), Some("screen0"));
        assert!(ready(&mut s, "screen0", 1100).advance.is_none());
    }

    fn act(s: &mut Session, who: &str, action: Action, now: u64) -> bool {
        s.apply(
            who,
            Intent {
                session_id: 9,
                action,
            },
            now,
        )
        .changed
    }
    #[test]
    fn only_the_leader_can_end_the_video_and_completion_is_terminal() {
        let mut s = start("video", 2);
        ready(&mut s, "screen0", 100);
        ready(&mut s, "screen1", 130);
        assert!(!act(
            &mut s,
            "screen1",
            Action::Ended { position: 60. },
            900
        ));
        assert!(!s.media.completed);
        assert!(act(
            &mut s,
            "screen0",
            Action::Ended { position: 60. },
            60_100
        ));
        let end = s.snapshot(60_100);
        assert!(end.completed && end.paused);
        assert_eq!(end.current_time, 60.);
        assert!(!act(
            &mut s,
            "screen0",
            Action::Ended { position: 60. },
            60_200
        ));
        assert!(!act(
            &mut s,
            "screen1",
            Action::SetPaused {
                anchor_revision: 1,
                loop_index: 0,
                paused: false,
                position: 59.5,
                control_revision: 0
            },
            60_300
        ));
    }

    #[test]
    fn fixed_deadline_stops_loop_even_when_the_video_was_paused() {
        let mut s = start("fixed", 1);
        ready(&mut s, "screen0", 200);
        assert!(!act(
            &mut s,
            "screen0",
            Action::Ended { position: 60. },
            60_200
        ));
        assert!(act(
            &mut s,
            "screen0",
            Action::SetPaused {
                anchor_revision: 1,
                loop_index: 0,
                paused: true,
                position: 2.,
                control_revision: 0
            },
            62_200
        ));
        assert_eq!(s.snapshot(62_200).fixed_remaining_ms, Some(238_000));
        assert!(!act(&mut s, "screen0", Action::CheckDeadline, 300_199));
        assert!(act(&mut s, "screen0", Action::CheckDeadline, 300_200));
        assert!(s.media.completed && s.media.paused);
    }

    #[test]
    fn fallback_runs_once_after_the_last_decoder_fails_and_preserves_unconsumed_choice() {
        let mut s = start("video", 2);
        let failed = || Action::Failed {
            reason: "decode".into(),
        };
        assert!(act(&mut s, "screen0", failed(), 5_000));
        assert_eq!(s.media.video_path, "a.mp4");
        assert!(act(&mut s, "screen1", failed(), 6_000));
        assert_eq!(s.media.break_strategy, "fixed");
        assert!(s.media.video_path.is_empty());
        assert_eq!(s.snapshot(6_000).fixed_remaining_ms, Some(300_000));
        assert!(!s.selection.consumed);
        assert!(!act(&mut s, "screen1", failed(), 8_000));
        assert_eq!(s.snapshot(8_000).fixed_remaining_ms, Some(298_000));
    }

    #[test]
    fn only_explicit_loop_transitions_can_rewind_and_display_changes_do_not_seek() {
        let mut s = start("fixed", 2);
        ready(&mut s, "screen0", 10);
        ready(&mut s, "screen1", 20);
        let progress = |position, loop_index, anchor_revision| Action::Progress {
            sampled_at_ms: None,
            position,
            loop_index,
            anchor_revision,
        };
        assert!(act(&mut s, "screen0", progress(10., 0, 1), 10_010));
        assert!(!act(&mut s, "screen0", progress(9.8, 0, 2), 10_012));
        assert!(!act(&mut s, "screen1", progress(11., 0, 2), 10_015));
        assert!(act(
            &mut s,
            "screen1",
            Action::SetFullscreen {
                fullscreen: false,
                control_revision: 0
            },
            10_800
        ));
        assert!(act(
            &mut s,
            "screen1",
            Action::SetMuted {
                muted: true,
                control_revision: 1
            },
            10_900
        ));
        assert_eq!(s.media.anchor_ms, 10_010);
        assert_eq!(s.media.anchor_revision, 2);
        assert!(!act(
            &mut s,
            "screen0",
            Action::SetMuted {
                muted: false,
                control_revision: 1
            },
            11_000
        ));
        assert!(act(&mut s, "screen0", progress(59.8, 0, 2), 59_810));
        assert!(act(&mut s, "screen0", progress(0.2, 1, 3), 60_210));
        assert!(!act(&mut s, "screen0", progress(59.9, 0, 3), 60_215));
        assert!(
            !s.apply(
                "screen1",
                Intent {
                    session_id: 8,
                    action: Action::SetPaused {
                        anchor_revision: 1,
                        loop_index: 0,
                        paused: true,
                        position: 0.,
                        control_revision: 2
                    }
                },
                61_000
            )
            .changed
        );
        assert!(act(
            &mut s,
            "screen1",
            Action::SetPaused {
                anchor_revision: 1,
                loop_index: 0,
                paused: true,
                position: 0.,
                control_revision: 2
            },
            61_010
        ));
        assert!((s.media.current_time - 1.).abs() < 0.001);
    }

    #[test]
    fn independent_controls_commute_but_delayed_replays_and_early_ends_do_not() {
        let mut s = start("video", 2);
        ready(&mut s, "screen0", 0);
        ready(&mut s, "screen1", 20);
        assert!(act(
            &mut s,
            "screen0",
            Action::SetMuted {
                muted: true,
                control_revision: 0
            },
            100
        ));
        assert!(act(
            &mut s,
            "screen1",
            Action::SetFullscreen {
                fullscreen: false,
                control_revision: 0
            },
            110
        ));
        assert!(act(
            &mut s,
            "screen1",
            Action::SetPaused {
                anchor_revision: 1,
                loop_index: 0,
                paused: true,
                position: 0.,
                control_revision: 0
            },
            120
        ));
        assert!(!act(
            &mut s,
            "screen0",
            Action::SetPaused {
                anchor_revision: 1,
                loop_index: 0,
                paused: false,
                position: 20.,
                control_revision: 0
            },
            900
        ));
        assert!(!act(
            &mut s,
            "screen0",
            Action::Ended { position: 0.5 },
            950
        ));
        assert!(s.media.paused && s.media.muted && !s.media.fullscreen && !s.media.completed);
        assert!(act(
            &mut s,
            "screen0",
            Action::SetPaused {
                anchor_revision: 1,
                loop_index: 0,
                paused: false,
                position: 0.,
                control_revision: 3
            },
            1000
        ));
        assert!(!act(
            &mut s,
            "screen0",
            Action::SetPaused {
                anchor_revision: 1,
                loop_index: 0,
                paused: true,
                position: 0.,
                control_revision: 2
            },
            1100
        ));
    }

    #[test]
    fn unavailable_windows_do_not_keep_failed_media_in_limbo() {
        let mut s = start("video", 2);
        s.screens.insert("screen0".into(), ScreenState::Unavailable);
        assert!(!ready(&mut s, "screen0", 1).changed);
        assert!(s.fail("screen1", "firstFrame", 8_000));
        assert_eq!(s.media.reason.as_deref(), Some("break.frameTimeout"));
        assert!(s.media.video_path.is_empty());
        assert!(!s.selection.consumed);
        assert!(ready(&mut s, "screen1", 8_100).advance.is_none());
        assert_eq!(s.media.ready_screens, 1);
        assert_eq!(s.media.expected_screens, 2);
        assert!(s.expire(308_000));
    }

    #[test]
    fn an_old_pause_sample_never_rewinds_but_an_explicit_loop_is_valid() {
        let mut s = start("fixed", 2);
        ready(&mut s, "screen0", 0);
        ready(&mut s, "screen1", 10);
        let pause =
            |paused, position, anchor_revision, loop_index, control_revision| Action::SetPaused {
                paused,
                position,
                anchor_revision,
                loop_index,
                control_revision,
            };
        assert!(act(
            &mut s,
            "screen0",
            Action::Progress {
                sampled_at_ms: None,
                position: 10.,
                loop_index: 0,
                anchor_revision: 1
            },
            10_000
        ));
        assert!(act(&mut s, "screen0", pause(true, 9.8, 1, 0, 0), 10_025));
        assert!(s.media.current_time >= 10.);
        assert!(act(&mut s, "screen1", pause(false, 9., 3, 0, 1), 11_000));
        assert!(act(
            &mut s,
            "screen0",
            Action::Progress {
                sampled_at_ms: None,
                position: 59.8,
                loop_index: 0,
                anchor_revision: 4
            },
            60_800
        ));
        assert!(act(&mut s, "screen0", pause(true, 0.1, 5, 1, 2), 61_100));
        assert_eq!(s.media.loop_index, 1);
        assert_eq!(s.media.current_time, 0.1);
    }

    #[test]
    fn progress_uses_the_leader_sample_instead_of_late_delivery_time() {
        let mut s = start("video", 2);
        ready(&mut s, "screen0", 100);
        for (i, delay) in [50, 200, 800].into_iter().enumerate() {
            let time = (i as u64 + 1) * 1_000;
            let position = time as f64 / 1_000.;
            let action = Action::Progress {
                sampled_at_ms: Some(time),
                position,
                loop_index: 0,
                anchor_revision: s.media.anchor_revision,
            };
            assert!(act(&mut s, "screen0", action, time + delay));
            assert!((s.position(time + delay) - (position + delay as f64 / 1000.)).abs() < 0.001);
        }
        let old = Action::Progress {
            sampled_at_ms: Some(2500),
            position: 3.5,
            loop_index: 0,
            anchor_revision: s.media.anchor_revision,
        };
        assert!(!act(&mut s, "screen0", old, 3900));
    }
}
