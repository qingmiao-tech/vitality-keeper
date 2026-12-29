//! Physical bounds are kept separate from page-local CSS pixels.
use super::session::{ScreenState, Session};
use std::collections::BTreeMap;

const START_TIMEOUT_MS: u64 = 12_000;
const RETRY_GAP_MS: u64 = 1_500;

#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Display {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_milli: u32,
}

#[derive(Debug)]
pub(super) struct Slot {
    pub label: String,
    pub attempts: u8,
    pub created_ms: u64,
    shown_at_ms: Option<u64>,
}

impl Slot {
    pub fn is_shown(&self) -> bool {
        self.shown_at_ms.is_some()
    }
}

#[derive(Default)]
pub(super) struct Roster {
    pub slots: BTreeMap<Display, Slot>,
    serial: u32,
    pub checking: bool,
    pub next_check: u64,
    pub warned: bool,
    pub exhausted: bool,
    pub unready_since: Option<u64>,
}

#[derive(Default)]
pub(super) struct Plan {
    pub close: Vec<String>,
    pub open: Vec<(Display, String)>,
}

impl Session {
    pub fn plan(&mut self, displays: &[Display], now: u64, manual: bool) -> Plan {
        let mut plan = Plan::default();
        self.roster.slots.retain(|monitor, slot| {
            if displays.contains(monitor) {
                return true;
            }
            plan.close.push(slot.label.clone());
            false
        });
        for label in &plan.close {
            self.remove(label, now);
        }
        for monitor in displays {
            let mut attempt = 1;
            if let Some(slot) = self.roster.slots.get(monitor) {
                let state = self.screens.get(&slot.label);
                let age = now.saturating_sub(slot.created_ms);
                // Pages cannot load media before placement. A slow host must not
                // lose its window at the very tick that authorizes the first frame.
                // Completed pages only render the return panel, with no frame due.
                let timed_out = state == Some(&ScreenState::Starting)
                    && age >= START_TIMEOUT_MS
                    && slot.shown_at_ms.is_none_or(|shown| {
                        !self.media.completed && now.saturating_sub(shown) >= RETRY_GAP_MS
                    });
                // A renderer can stop sending events entirely. Recover only a
                // playing leader, never a deliberately paused or finished page.
                let silent_leader = self.media.leader.as_deref() == Some(&slot.label)
                    && !self.media.paused
                    && !self.media.completed
                    && !self.media.video_path.is_empty()
                    && now.saturating_sub(self.last_progress_ms) > 20_000;
                let failed = matches!(state, Some(ScreenState::Unavailable | ScreenState::Failed))
                    || timed_out
                    || silent_leader;
                if !failed {
                    continue;
                }
                if !manual && (slot.attempts >= 3 || age < RETRY_GAP_MS) {
                    if (silent_leader || timed_out) && slot.attempts >= 3 {
                        let label = slot.label.clone();
                        // Stop reporting a permanently silent page as still opening.
                        // Keep the healthy displays and allow an explicit retry.
                        self.lost(&label, now);
                        plan.close.push(label);
                    }
                    continue;
                }
                if !manual {
                    attempt = slot.attempts + 1;
                }
                let label = slot.label.clone();
                self.remove(&label, now);
                plan.close.push(label);
            }
            self.roster.serial += 1;
            let label = format!(
                "break_window_{}_{}",
                self.media.session_id, self.roster.serial
            );
            self.expect(label.clone());
            self.roster.slots.insert(
                monitor.clone(),
                Slot {
                    label: label.clone(),
                    attempts: attempt,
                    created_ms: now,
                    shown_at_ms: None,
                },
            );
            plan.open.push((monitor.clone(), label));
        }
        self.fallback_if_needed("decode", now);
        plan
    }

    pub fn is_shown(&self, label: &str) -> bool {
        self.roster
            .slots
            .values()
            .any(|slot| slot.label == label && slot.is_shown())
    }

    pub fn shown(&mut self, label: &str, now: u64) {
        if let Some(slot) = self
            .roster
            .slots
            .values_mut()
            .find(|slot| slot.label == label)
        {
            slot.shown_at_ms.get_or_insert(now);
        }
    }

    pub fn lost(&mut self, label: &str, now: u64) -> bool {
        if self.screens.get(label) == Some(&ScreenState::Unavailable) {
            return false;
        }
        let Some(slot) = self
            .roster
            .slots
            .values_mut()
            .find(|slot| slot.label == label)
        else {
            return false;
        };
        slot.shown_at_ms = None;
        if !self.remove(label, now) {
            return false;
        }
        self.screens.insert(label.into(), ScreenState::Unavailable);
        self.update_counts();
        self.fallback_if_needed("decode", now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        session::{Action, Intent, Selection},
        AppConfig,
    };
    fn display(x: i32) -> Display {
        Display {
            name: format!("out{x}"),
            x,
            y: 0,
            width: 1920,
            height: 1080,
            scale_milli: 1250,
        }
    }
    fn session() -> Session {
        Session::new(
            4,
            &AppConfig::default(),
            Selection {
                path: "a.mp4".into(),
                next: "b.mp4".into(),
                revision: 0,
                issue: None,
                consumed: false,
            },
            0,
            false,
            0,
        )
    }
    #[test]
    fn a_missing_output_is_retried_without_rebuilding_the_healthy_one() {
        let mut s = session();
        let monitors = [display(-1920), display(0)];
        let initial = s.plan(&monitors, 0, false);
        let first = &initial.open[0].1;
        let second = &initial.open[1].1;
        assert!(s.lost(first, 1));
        s.shown(second, 5);
        s.apply(
            second,
            Intent {
                session_id: 4,
                action: Action::Ready {
                    position: 0.,
                    duration: 60.,
                },
            },
            10,
        );
        let retry = s.plan(&monitors, 2100, false);
        assert_eq!(retry.close.as_slice(), std::slice::from_ref(first));
        assert_eq!(retry.open.len(), 1);
        assert_eq!(retry.open[0].0, monitors[0]);
        assert_ne!(&retry.open[0].1, first);
        assert_eq!(s.media.leader.as_ref(), Some(second));
        assert_eq!(s.media.expected_screens, 2);
        let detached = s.plan(&monitors[1..], 2200, false);
        assert_eq!(detached.close.len(), 1);
        assert!(detached.open.is_empty());
        assert_eq!(s.media.expected_screens, 1);
        assert!(s.all_ready());
    }

    #[test]
    fn a_silent_leader_is_replaced_without_disturbing_paused_or_healthy_screens() {
        let mut s = session();
        let monitors = [display(-1920), display(0)];
        let initial = s.plan(&monitors, 0, false);
        for (_, name) in &initial.open {
            s.shown(name, 5);
            s.apply(
                name,
                Intent {
                    session_id: 4,
                    action: Action::Ready {
                        position: 0.,
                        duration: 60.,
                    },
                },
                10,
            );
        }
        s.media.paused = true;
        assert!(s.plan(&monitors, 120_000, false).open.is_empty());
        s.media.paused = false;
        s.last_progress_ms = 120_001;
        assert!(s.plan(&monitors, 140_000, false).open.is_empty());
        let retry = s.plan(&monitors, 140_002, false);
        assert_eq!(retry.open.len(), 1);
        assert_eq!(retry.close, [initial.open[0].1.clone()]);
        assert_eq!(s.media.leader.as_ref(), Some(&initial.open[1].1));
        assert_eq!(s.media.ready_screens, 1);
    }

    #[test]
    fn retries_are_bounded_and_manual_repair_does_not_reuse_a_stale_label() {
        let mut s = session();
        let monitors = [display(0)];
        let mut labels = Vec::new();
        for i in 0..3 {
            let plan = s.plan(&monitors, i * 2100, false);
            assert!(s.lost(&plan.open[0].1, i * 2100 + 10));
            labels.push(plan.open[0].1.clone());
        }
        assert!(s.plan(&monitors, 10_000, false).open.is_empty());
        let retry = s.plan(&monitors, 10_100, true);
        assert_eq!(retry.open.len(), 1);
        assert!(!labels.contains(&retry.open[0].1));
        for old in labels {
            assert!(!s.lost(&old, 11_000));
        }
        assert_eq!(s.media.expected_screens, 1);
    }
    #[test]
    fn queued_windows_are_not_mistaken_for_unavailable_monitors() {
        let mut s = session();
        let monitors = [display(0), display(-1920)];
        let opening = s.plan(&monitors, 0, false);
        assert_eq!(opening.open.len(), 2);
        assert!(s.plan(&monitors, 2100, false).open.is_empty());
        assert!(s.plan(&monitors, 2200, true).open.is_empty());
        let label = &opening.open[0].1;
        assert!(s.lost(label, 2500));
        assert!(!s.lost(label, 2600));
        let retry = s.plan(&monitors, 3000, false);
        assert_eq!(retry.open.len(), 1);
        assert_eq!(retry.open[0].0, monitors[0]);
        assert!(s.plan(&monitors, 11_999, false).open.is_empty());
        let late = s.plan(&monitors, 12_000, false);
        assert_eq!(late.open.len(), 1);
        assert_eq!(late.open[0].0, monitors[1]);
    }
    #[test]
    fn just_positioned_windows_survive_the_first_watchdog_tick_without_unbounded_waiting() {
        let mut s = session();
        let outputs = [display(0), display(-1920)];
        let opening = s.plan(&outputs, 0, false);
        let first = &opening.open[0].1;
        let second = &opening.open[1].1;
        // Placement is late, but there is still time before the 15 s session limit.
        s.shown(first, 11_900);
        s.shown(second, 11_900);
        let check = s.plan(&outputs, 12_000, false);
        assert!(check.open.is_empty() && check.close.is_empty());
        let ready = s.apply(
            first,
            Intent {
                session_id: 4,
                action: Action::Ready {
                    position: 0.,
                    duration: 60.,
                },
            },
            12_150,
        );
        assert!(ready.advance.is_some());
        s.shown(second, 13_000);
        assert!(s.plan(&outputs, 13_399, false).open.is_empty());
        let retry = s.plan(&outputs, 13_400, false);
        assert_eq!(retry.close.as_slice(), std::slice::from_ref(second));
        assert_eq!(retry.open.len(), 1);
        assert_eq!(s.media.leader.as_ref(), Some(first));
    }

    #[test]
    fn a_never_acknowledged_output_becomes_unavailable_until_manual_retry() {
        let mut s = session();
        let outputs = [display(0), display(-1920)];
        let initial = s.plan(&outputs, 0, false);
        let healthy = &initial.open[0].1;
        s.shown(healthy, 5);
        s.apply(
            healthy,
            Intent {
                session_id: 4,
                action: Action::Ready {
                    position: 0.,
                    duration: 60.,
                },
            },
            10,
        );
        s.media.paused = true;
        for i in 1..=2 {
            let retry = s.plan(&outputs, i * 12_000, false);
            assert_eq!(retry.open.len(), 1);
            assert_eq!(retry.open[0].0, outputs[1]);
        }
        let exhausted = s.plan(&outputs, 36_000, false);
        assert!(exhausted.open.is_empty());
        assert_eq!(exhausted.close.len(), 1);
        assert_eq!(
            s.screens.get(&exhausted.close[0]),
            Some(&ScreenState::Unavailable)
        );
        assert_eq!(s.media.leader.as_ref(), Some(healthy));
        assert_eq!(s.media.ready_screens, 1);
        assert_eq!(s.plan(&outputs, 36_001, true).open.len(), 1);
    }
    #[test]
    fn a_newly_attached_completed_screen_never_restarts_the_player() {
        let mut s = session();
        let displays = [display(0), display(-1920)];
        let initial = s.plan(&displays[..1], 0, false);
        let owner = &initial.open[0].1;
        s.shown(owner, 5);
        let ready = s.apply(
            owner,
            Intent {
                session_id: 4,
                action: Action::Ready {
                    position: 0.,
                    duration: 60.,
                },
            },
            10,
        );
        assert!(ready.advance.is_some());
        assert!(
            s.apply(
                owner,
                Intent {
                    session_id: 4,
                    action: Action::Ended { position: 60. }
                },
                60_010
            )
            .changed
        );
        let extra = s.plan(&displays, 60_030, false);
        assert_eq!(extra.open.len(), 1);
        s.shown(&extra.open[0].1, 60_040);
        for now in [73_000, 90_000, 300_000] {
            let keep = s.plan(&displays, now, false);
            assert!(keep.open.is_empty() && keep.close.is_empty());
            assert!(s.media.completed && s.selection.consumed);
        }
    }
}
