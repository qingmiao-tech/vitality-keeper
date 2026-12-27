use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};

const MINUTES_PER_DAY: i64 = 24 * 60;

#[derive(Clone, Copy)]
pub(super) struct Clock {
    unix_ms: i64,
    local_minute: i64,
}

impl Clock {
    pub fn now() -> Self {
        let now = Local::now();
        Self {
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
    pub away_seconds: u64,
    pub quiet_active: bool,
    pub quiet_hours: QuietHours,
}

impl TimerStatus {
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
}

pub(super) struct FocusTimer {
    pub remaining: u64,
    pub work_duration: u64,
    pub reminders: Reminders,
    last_local_minute: i64,
    was_paused: bool,
}

impl FocusTimer {
    pub fn new(work_minutes: u64, reminders: Reminders, now: Clock) -> Self {
        Self {
            remaining: work_minutes * 60,
            work_duration: work_minutes * 60,
            reminders,
            last_local_minute: now.local_minute,
            was_paused: false,
        }
    }

    pub fn status(&self, now: Clock) -> TimerStatus {
        TimerStatus {
            remaining: self.remaining,
            away_seconds: self.reminders.away_seconds(now),
            quiet_active: self.reminders.quiet_hours.active(now),
            quiet_hours: self.reminders.quiet_hours,
        }
    }

    pub fn apply_reminders(&mut self, reminders: Reminders, now: Clock) {
        let paused = self.status(now).paused();
        self.reminders = reminders;
        self.last_local_minute = now.local_minute;
        if paused || self.status(now).paused() {
            self.remaining = self.work_duration;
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
        self.was_paused = paused;

        if break_open {
            return Tick::Wait;
        }
        if paused {
            self.remaining = self.work_duration;
        } else if resumed || quiet_ended || idle {
            self.remaining = self.work_duration;
            return Tick::Reset;
        } else if self.remaining > 0 {
            self.remaining -= 1;
        } else if busy() {
            self.remaining = super::DND_RECHECK_SECONDS;
        } else {
            self.remaining = self.work_duration;
            return Tick::StartBreak;
        }
        Tick::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: i64) -> Clock {
        Clock {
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
        timer.remaining = 0;
        assert_eq!(step(&mut timer, 1320), Tick::Wait);
        timer.remaining = 300;
        assert_eq!(step(&mut timer, 1440), Tick::Wait);
        assert_eq!(step(&mut timer, 1440 + 480), Tick::Reset);
        assert_eq!(timer.remaining, 2700);
        assert_eq!(step(&mut timer, 1440 + 480), Tick::Wait);
        assert_eq!(timer.remaining, 2699);
    }

    #[test]
    fn sleep_across_an_entire_night_restarts_focus_on_wake() {
        let mut timer = FocusTimer::new(25, night(), at(1319));
        timer.remaining = 0;
        assert_eq!(step(&mut timer, 1440 + 541), Tick::Reset);
        assert_eq!(timer.remaining, 1500);
    }

    #[test]
    fn away_is_absolute_and_survives_restart_until_the_deadline() {
        let mut settings = Reminders::default();
        settings.set_away(2, at(600)).unwrap();
        assert!(settings.set_away(25, at(600)).is_err());
        let stored = serde_json::to_value(settings).unwrap();
        let loaded = serde_json::from_value(stored).unwrap();
        let mut timer = FocusTimer::new(15, loaded, at(630));
        timer.remaining = 0;
        assert_eq!(timer.status(at(630)).away_seconds, 5400);
        assert_eq!(step(&mut timer, 719), Tick::Wait);
        assert_eq!(step(&mut timer, 720), Tick::Reset);
        assert!(!timer.status(at(720)).paused());
        assert_eq!(timer.remaining, 900);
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
        assert_eq!(timer.remaining, 1500);
    }

    #[test]
    fn existing_timers_still_handle_idle_fullscreen_and_manual_breaks() {
        let settings: Reminders = serde_json::from_str("{}").unwrap();
        let mut timer = FocusTimer::new(5, settings, at(0));
        assert!(!timer.status(at(0)).paused());
        timer.remaining = 0;
        assert_eq!(timer.tick(at(1), true, false, || false), Tick::Wait);
        assert_eq!(timer.tick(at(2), false, true, || false), Tick::Reset);
        timer.remaining = 0;
        assert_eq!(timer.tick(at(3), false, false, || true), Tick::Wait);
        assert_eq!(timer.remaining, crate::DND_RECHECK_SECONDS);
        timer.remaining = 0;
        assert_eq!(step(&mut timer, 4), Tick::StartBreak);
    }
}
