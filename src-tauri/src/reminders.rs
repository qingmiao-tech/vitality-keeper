use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};

const MINUTES_PER_DAY: i64 = 24 * 60;

#[derive(Clone, Copy)]
pub(super) struct Clock {
    pub mono_ms: u64,
    pub unix_ms: i64,
    local_minute: i64,
}

impl Clock {
    pub fn now() -> Self {
        static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let origin = ORIGIN.get_or_init(std::time::Instant::now);
        let now = Local::now();
        Self {
            mono_ms: origin.elapsed().as_millis() as u64,
            unix_ms: now.timestamp_millis(),
            local_minute: i64::from(now.num_days_from_ce()) * MINUTES_PER_DAY
                + i64::from(now.hour() * 60 + now.minute()),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct QuietHours {
    enabled: bool,
    start: u16,
    end: u16,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: false,
            start: 22 * 60,
            end: 8 * 60,
        }
    }
}

impl QuietHours {
    pub fn valid(self) -> bool {
        self.start < 1440 && self.end < 1440 && self.start != self.end
    }

    fn active(self, now: Clock) -> bool {
        let minute = now.local_minute.rem_euclid(MINUTES_PER_DAY) as u16;
        if !self.enabled {
            return false;
        }
        if self.start < self.end {
            (self.start..self.end).contains(&minute)
        } else {
            minute >= self.start || minute < self.end
        }
    }

    // A sleeping computer can miss every tick of a quiet interval.
    fn ended_since(self, previous: i64, now: Clock) -> bool {
        let interval = |minute: i64| (minute - i64::from(self.end)).div_euclid(MINUTES_PER_DAY);
        self.enabled && interval(previous) < interval(now.local_minute)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Reminders {
    pub quiet_hours: QuietHours,
    away_until_ms: i64,
}

impl Reminders {
    pub fn set_away(&mut self, hours: u8, now: Clock) -> Result<(), String> {
        if hours > 24 {
            return Err("Invalid away duration".into());
        }
        self.away_until_ms = if hours == 0 {
            0
        } else {
            now.unix_ms + i64::from(hours) * 3_600_000
        };
        Ok(())
    }

    fn away_seconds(self, now: Clock) -> u64 {
        let ms = self.away_until_ms.saturating_sub(now.unix_ms).max(0) as u64;
        ms.div_ceil(1000)
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TimerStatus {
    pub remaining: u64,
    pub held: bool,
    pub on_break: bool,
    pub idle: bool,
    pub protected: bool,
    pub sampled_at_ms: i64,
    pub sampled_mono_ms: u64,
    pub focus_left_ms: u64,
    pub away_until_ms: i64,
    pub away_seconds: u64,
    pub quiet_active: bool,
    pub quiet_hours: QuietHours,
}

impl TimerStatus {
    pub fn needs_sync(self, previous: Self) -> bool {
        self.held != previous.held
            || self.on_break != previous.on_break
            || self.idle != previous.idle
            || self.quiet_active != previous.quiet_active
            || self.quiet_hours != previous.quiet_hours
            || self.away_until_ms != previous.away_until_ms
            || (self.away_seconds > 0) != (previous.away_seconds > 0)
            || (!self.held
                && self
                    .sampled_mono_ms
                    .saturating_sub(previous.sampled_mono_ms)
                    >= 30_000)
            || ((self.sampled_at_ms - previous.sampled_at_ms)
                - self
                    .sampled_mono_ms
                    .saturating_sub(previous.sampled_mono_ms) as i64)
                .unsigned_abs()
                > 1000
    }

    pub fn paused(self) -> bool {
        self.away_seconds > 0 || self.quiet_active
    }

    pub fn quiet_end(self) -> String {
        let end = self.quiet_hours.end;
        format!("{:02}:{:02}", end / 60, end % 60)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Tick {
    Wait,
    Reset,
    StartBreak,
    Deferred,
}

pub(super) struct FocusTimer {
    deadline_ms: u64,
    work_ms: u64,
    pub reminders: Reminders,
    last_local_minute: i64,
    was_paused: bool,
    was_idle: bool,
    break_open: bool,
    pub protected: bool,
    pub unavailable: bool,
}

impl FocusTimer {
    pub fn new(work_minutes: u64, reminders: Reminders, now: Clock) -> Self {
        let work_ms = work_minutes * 60_000;
        Self {
            deadline_ms: now.mono_ms + work_ms,
            work_ms,
            reminders,
            last_local_minute: now.local_minute,
            was_paused: reminders.away_seconds(now) > 0 || reminders.quiet_hours.active(now),
            was_idle: false,
            break_open: false,
            protected: false,
            unavailable: false,
        }
    }

    pub fn status(&self, now: Clock) -> TimerStatus {
        let quiet_active = self.reminders.quiet_hours.active(now);
        let away_seconds = self.reminders.away_seconds(now);
        let held = self.protected
            || quiet_active
            || away_seconds > 0
            || self.was_idle
            || self.was_paused
            || self.break_open;
        let left_ms = if held {
            self.work_ms
        } else {
            self.deadline_ms.saturating_sub(now.mono_ms)
        };
        TimerStatus {
            remaining: left_ms.div_ceil(1000),
            away_seconds,
            quiet_active,
            quiet_hours: self.reminders.quiet_hours,
            held,
            on_break: self.break_open,
            idle: self.was_idle,
            protected: self.protected,
            sampled_at_ms: now.unix_ms,
            sampled_mono_ms: now.mono_ms,
            focus_left_ms: left_ms,
            away_until_ms: self.reminders.away_until_ms,
        }
    }

    pub fn opening(&mut self) {
        self.break_open = true;
        self.was_idle = false;
    }

    pub fn reset(&mut self, now: Clock) {
        self.break_open = false;
        self.deadline_ms = now.mono_ms + self.work_ms;
    }

    pub fn set_work_minutes(&mut self, minutes: u64, now: Clock) {
        self.work_ms = minutes * 60_000;
        self.deadline_ms = now.mono_ms + self.work_ms;
    }

    pub fn postpone(&mut self, seconds: u64, now: Clock) {
        self.break_open = false;
        self.was_idle = false;
        self.was_paused = self.status(now).paused();
        self.deadline_ms = now.mono_ms + seconds * 1000;
    }

    pub fn extend(&mut self, seconds: u64, now: Clock) {
        self.deadline_ms = self.deadline_ms.max(now.mono_ms) + seconds * 1000;
    }

    pub fn apply_reminders(&mut self, reminders: Reminders, now: Clock) {
        let before = self.status(now).paused();
        self.reminders = reminders;
        self.last_local_minute = now.local_minute;
        if before || self.status(now).paused() {
            self.deadline_ms = now.mono_ms + self.work_ms;
            self.was_paused = true;
        }
    }

    pub fn tick(
        &mut self,
        now: Clock,
        break_open: bool,
        idle: bool,
        busy: impl FnOnce() -> bool,
    ) -> Tick {
        let quiet_ended = self
            .reminders
            .quiet_hours
            .ended_since(self.last_local_minute, now);
        self.last_local_minute = now.local_minute;
        let paused = self.status(now).paused();
        let resumed = self.was_paused && !paused;
        // Following a long video without typing is a break, not a new period of
        // idle focus. Otherwise the click to postpone can erase its own deadline.
        let idle = idle && !break_open;
        let idle_changed = self.was_idle != idle;
        self.was_paused = paused;
        self.was_idle = idle;
        self.break_open = break_open;
        if break_open || paused {
            return Tick::Wait;
        }
        if resumed || quiet_ended || idle_changed {
            self.reset(now);
            return Tick::Reset;
        }
        if self.unavailable || self.protected || idle || now.mono_ms < self.deadline_ms {
            return Tick::Wait;
        }
        if busy() {
            self.postpone(super::DND_RECHECK_SECONDS, now);
            return Tick::Deferred;
        }
        self.reset(now);
        Tick::StartBreak
    }

    pub fn next_wake_ms(&self, now: Clock) -> u64 {
        let status = self.status(now);
        if self.break_open {
            return 2000;
        }
        if self.protected {
            return 120_000;
        }
        if status.paused() {
            // A quiet night needs no per-second countdown; recheck clock changes periodically.
            let mut sleep = 120_000;
            if status.away_seconds > 0 {
                let left = (self.reminders.away_until_ms - now.unix_ms) as u64;
                sleep = sleep.min((left - 1) % 60_000 + 1);
            }
            if self.reminders.quiet_hours.enabled {
                let target = if status.quiet_active {
                    self.reminders.quiet_hours.end
                } else {
                    self.reminders.quiet_hours.start
                };
                let minutes = (i64::from(target) - now.local_minute).rem_euclid(MINUTES_PER_DAY);
                if minutes > 0 {
                    sleep = sleep.min((minutes * 60_000 - now.unix_ms.rem_euclid(60_000)) as u64);
                }
            }
            return sleep.max(1);
        }
        // The native tray has no portable open/close callback. Keep visible seconds accurate.
        if self.was_idle || self.unavailable {
            return 1000;
        }
        (self
            .deadline_ms
            .saturating_sub(now.mono_ms)
            .saturating_sub(1)
            % 1000)
            + 1
    }
}

#[cfg(test)]
pub(super) fn test_clock(ms: u64) -> Clock {
    Clock {
        mono_ms: ms,
        unix_ms: ms as i64,
        local_minute: ms as i64 / 60_000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: i64) -> Clock {
        Clock {
            mono_ms: (minute * 60_000) as u64,
            unix_ms: minute * 60_000,
            local_minute: minute,
        }
    }

    fn night() -> Reminders {
        let mut settings = Reminders::default();
        settings.quiet_hours.enabled = true;
        settings
    }

    fn step(timer: &mut FocusTimer, minute: i64) -> Tick {
        timer.tick(at(minute), false, false, || false)
    }

    #[test]
    fn a_delayed_tick_accounts_for_elapsed_time_and_fires_at_the_deadline() {
        let mut timer = FocusTimer::new(45, Reminders::default(), at(0));
        assert_eq!(step(&mut timer, 1), Tick::Wait);
        assert_eq!(timer.status(at(1)).remaining, 44 * 60);
        assert_eq!(step(&mut timer, 45), Tick::StartBreak);
        assert_eq!(step(&mut timer, 45), Tick::Wait);
    }

    #[test]
    fn quiet_ranges_include_start_but_exclude_end() {
        let overnight = night().quiet_hours;
        assert!(!overnight.active(at(21 * 60 + 59)));
        assert!(overnight.active(at(22 * 60)));
        assert!(overnight.active(at(0)));
        assert!(overnight.active(at(8 * 60 - 1)));
        assert!(!overnight.active(at(8 * 60)));
        let lunch = QuietHours {
            enabled: true,
            start: 720,
            end: 790,
        };
        assert!(!lunch.active(at(719)));
        assert!(lunch.active(at(720)));
        assert!(lunch.active(at(789)));
        assert!(!lunch.active(at(790)));
        assert!(!QuietHours {
            start: 790,
            ..lunch
        }
        .valid());
        assert!(!QuietHours { end: 1440, ..lunch }.valid());
    }

    #[test]
    fn due_break_and_postponement_do_not_survive_a_quiet_interval() {
        let mut timer = FocusTimer::new(45, night(), at(1319));
        timer.deadline_ms = 0;
        assert_eq!(step(&mut timer, 1320), Tick::Wait);
        timer.postpone(300, at(1320));
        assert_eq!(step(&mut timer, 1440), Tick::Wait);
        assert_eq!(step(&mut timer, 1440 + 480), Tick::Reset);
        assert_eq!(timer.status(at(1440 + 480)).remaining, 2700);
        let later = Clock {
            mono_ms: at(1440 + 480).mono_ms + 1000,
            ..at(1440 + 480)
        };
        assert_eq!(timer.tick(later, false, false, || false), Tick::Wait);
        assert_eq!(timer.status(later).remaining, 2699);
    }

    #[test]
    fn sleep_across_an_entire_night_restarts_focus_on_wake() {
        let mut timer = FocusTimer::new(25, night(), at(1319));
        timer.deadline_ms = 0;
        assert_eq!(step(&mut timer, 1440 + 541), Tick::Reset);
        assert_eq!(timer.status(at(1440 + 541)).remaining, 1500);
    }

    #[test]
    fn away_is_absolute_and_survives_restart_until_the_deadline() {
        let mut settings = Reminders::default();
        settings.set_away(2, at(600)).unwrap();
        assert!(settings.set_away(25, at(600)).is_err());
        let stored = serde_json::to_value(settings).unwrap();
        let loaded = serde_json::from_value(stored).unwrap();
        let mut timer = FocusTimer::new(15, loaded, at(630));
        timer.deadline_ms = 0;
        assert_eq!(timer.status(at(630)).away_seconds, 5400);
        assert_eq!(step(&mut timer, 719), Tick::Wait);
        assert_eq!(step(&mut timer, 720), Tick::Reset);
        assert!(!timer.status(at(720)).paused());
        assert_eq!(timer.status(at(720)).remaining, 900);
    }

    #[test]
    fn overlapping_pauses_resume_only_after_both_are_over() {
        let mut settings = night();
        settings.set_away(3, at(420)).unwrap();
        let mut timer = FocusTimer::new(25, settings, at(420));
        assert!(timer.status(at(420)).quiet_active);
        assert_eq!(step(&mut timer, 480), Tick::Wait);
        assert!(timer.status(at(480)).paused());
        assert_eq!(step(&mut timer, 600), Tick::Reset);
        settings.set_away(2, at(1300)).unwrap();
        timer.apply_reminders(settings, at(1300));
        assert_eq!(step(&mut timer, 1420), Tick::Wait);
        assert_eq!(timer.status(at(1420)).away_seconds, 0);
        assert!(timer.status(at(1420)).quiet_active);
    }

    #[test]
    fn ending_away_early_does_not_disable_daily_quiet_hours() {
        let mut settings = night();
        settings.set_away(24, at(360)).unwrap();
        let mut timer = FocusTimer::new(25, settings, at(360));
        settings.set_away(0, at(361)).unwrap();
        timer.apply_reminders(settings, at(361));
        assert!(timer.status(at(361)).paused());
        settings.quiet_hours.enabled = false;
        timer.apply_reminders(settings, at(362));
        assert!(!timer.status(at(362)).paused());
        assert_eq!(step(&mut timer, 362), Tick::Reset);
        assert_eq!(timer.status(at(362)).remaining, 1500);
    }

    #[test]
    fn existing_timers_still_handle_idle_fullscreen_and_manual_breaks() {
        let settings: Reminders = serde_json::from_str("{}").unwrap();
        let mut timer = FocusTimer::new(5, settings, at(0));
        assert!(!timer.status(at(0)).paused());
        timer.deadline_ms = 0;
        assert_eq!(timer.tick(at(1), true, false, || false), Tick::Wait);
        assert_eq!(timer.tick(at(2), false, true, || false), Tick::Reset);
        assert_eq!(timer.tick(at(2), false, false, || false), Tick::Reset);
        timer.deadline_ms = 0;
        assert_eq!(timer.tick(at(3), false, false, || true), Tick::Deferred);
        assert_eq!(timer.status(at(3)).remaining, crate::DND_RECHECK_SECONDS);
        timer.deadline_ms = 0;
        assert_eq!(step(&mut timer, 4), Tick::StartBreak);
    }

    #[test]
    fn deadline_does_not_accumulate_scheduler_jitter() {
        for jitter in [0, 5, 15] {
            let mut clock = test_clock(0);
            let mut timer = FocusTimer::new(45, Reminders::default(), clock);
            let mut ticks = 0;
            loop {
                let wait = timer.next_wake_ms(clock);
                clock = test_clock(clock.mono_ms + wait + jitter);
                let outcome = timer.tick(clock, false, false, || false);
                ticks += 1;
                if outcome == Tick::StartBreak {
                    break;
                }
                assert!(ticks < 2701);
            }
            assert_eq!(clock.mono_ms, 2_700_000 + jitter);
        }
    }

    #[test]
    fn a_ten_hour_quiet_night_wakes_on_the_boundary_and_never_queues_a_break() {
        let mut now = at(1320);
        let mut timer = FocusTimer::new(45, night(), now);
        let mut checks = 0;
        while now.local_minute < 1920 {
            assert_eq!(
                timer.tick(now, false, false, || panic!(
                    "quiet hours must not query DND"
                )),
                Tick::Wait
            );
            now = test_clock(now.mono_ms + timer.next_wake_ms(now));
            checks += 1;
            assert!(checks <= 360);
        }
        assert_eq!(now.local_minute, 1920);
        assert_eq!(timer.tick(now, false, false, || false), Tick::Reset);
        assert_eq!(timer.status(now).remaining, 2700);
    }

    #[test]
    fn local_time_jumps_only_affect_quiet_hours_not_elapsed_focus() {
        let mut timer = FocusTimer::new(45, night(), at(465));
        let spring = Clock {
            local_minute: 526,
            ..at(466)
        };
        assert_eq!(timer.tick(spring, false, false, || false), Tick::Reset);
        let autumn = Clock {
            local_minute: 467,
            ..at(467)
        };
        assert_eq!(timer.tick(autumn, false, false, || false), Tick::Wait);
        assert!(timer.status(autumn).paused());
        assert_eq!(step(&mut timer, 480), Tick::Reset);
        let advance = Clock {
            local_minute: 541,
            unix_ms: at(541).unix_ms,
            ..at(481)
        };
        assert_eq!(timer.tick(advance, false, false, || false), Tick::Wait);
        assert_eq!(timer.status(advance).remaining, 2640);
    }

    #[test]
    fn no_automatic_break_with_invalid_settings_or_a_locked_session() {
        let mut timer = FocusTimer::new(1, Default::default(), at(0));
        timer.protected = true;
        assert_eq!(step(&mut timer, 10), Tick::Wait);
        timer.protected = false;
        timer.unavailable = true;
        assert_eq!(step(&mut timer, 20), Tick::Wait);
        timer.unavailable = false;
        assert_eq!(step(&mut timer, 21), Tick::StartBreak);
        assert_eq!(step(&mut timer, 21), Tick::Wait);
    }
}
