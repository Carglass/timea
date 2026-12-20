//! Pure state machine behind the background activity monitor.
//!
//! A low-frequency poller feeds it the wall clock and the user's input-idle
//! time. From that it derives two things:
//!
//! * **Standby detection:** the poller sleeps on a monotonic clock that stops
//!   while the machine is suspended, so a wall-clock gap much larger than the
//!   poll interval means the computer was asleep. A running timer should then
//!   be paused as of the last observation before the gap.
//! * **Untracked-use reminders:** while the user is active and no timer is
//!   running, untracked time accumulates; once it crosses a threshold a subtle
//!   reminder fires, then again at a slow repeat interval.

use std::time::Duration;

use chrono::{DateTime, Local};

/// How often the background monitor samples activity.
pub const POLL_INTERVAL: Duration = Duration::from_secs(20);

/// Extra slack on top of [`POLL_INTERVAL`] before a gap counts as standby, so a
/// briefly starved thread never pauses a timer by mistake.
const SUSPEND_GAP_SLACK_SECS: i64 = 60;

/// Input-idle time after which the user is considered away from the computer.
pub const AWAY_AFTER_IDLE_SECS: u64 = 3 * 60;

/// Input-idle time after which untracked usage resets, so returning from a
/// break starts a fresh grace period.
const RESET_AFTER_IDLE_SECS: u64 = 10 * 60;

/// Active, untracked time before the first reminder.
pub const FIRST_REMINDER_SECS: i64 = 5 * 60;

/// Active, untracked time between subsequent reminders.
pub const REPEAT_REMINDER_SECS: i64 = 30 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackingState {
    /// No active session at all.
    Idle,
    /// A session exists but is paused.
    Paused,
    /// Time is being counted.
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Observation {
    /// The machine was asleep; anything running should be paused as of this time.
    pub suspended_since: Option<DateTime<Local>>,
    /// A reminder should be shown now.
    pub remind: bool,
    /// Active, untracked seconds accumulated so far.
    pub untracked_secs: i64,
    /// Whether the untracked threshold has been crossed (for persistent hints
    /// such as a tray label). Cleared as soon as tracking resumes.
    pub nudging: bool,
}

#[derive(Debug)]
pub struct ActivityMonitor {
    last_seen: Option<DateTime<Local>>,
    untracked_secs: i64,
    next_reminder_at: i64,
}

impl Default for ActivityMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl ActivityMonitor {
    pub fn new() -> Self {
        Self {
            last_seen: None,
            untracked_secs: 0,
            next_reminder_at: FIRST_REMINDER_SECS,
        }
    }

    fn reset_untracked(&mut self) {
        self.untracked_secs = 0;
        self.next_reminder_at = FIRST_REMINDER_SECS;
    }

    /// Tracking state changed through user action (start, resume, finish...).
    /// Starting a timer clears any pending reminder immediately.
    pub fn on_tracking_changed(&mut self, state: TrackingState) {
        if state == TrackingState::Running {
            self.reset_untracked();
        }
    }

    pub fn is_nudging(&self) -> bool {
        self.untracked_secs >= FIRST_REMINDER_SECS
    }

    /// Record one poll.
    ///
    /// `user_idle_secs` is the time since the last keyboard/mouse input, or
    /// `None` when the platform cannot tell (then the user is assumed present
    /// whenever the machine is awake).
    pub fn observe(
        &mut self,
        now: DateTime<Local>,
        user_idle_secs: Option<u64>,
        tracking: TrackingState,
    ) -> Observation {
        let gap_secs = self
            .last_seen
            .map(|last| (now - last).num_seconds())
            .unwrap_or(0);
        let suspend_threshold = POLL_INTERVAL.as_secs() as i64 + SUSPEND_GAP_SLACK_SECS;

        let suspended_since = match self.last_seen {
            Some(last) if gap_secs > suspend_threshold => Some(last),
            _ => None,
        };
        self.last_seen = Some(now);

        if suspended_since.is_some() {
            // Coming back from standby: start a fresh grace period.
            self.reset_untracked();
        } else if tracking == TrackingState::Running {
            self.reset_untracked();
        } else {
            let idle = user_idle_secs.unwrap_or(0);
            if idle >= RESET_AFTER_IDLE_SECS {
                self.reset_untracked();
            } else if idle < AWAY_AFTER_IDLE_SECS {
                self.untracked_secs += gap_secs.clamp(0, suspend_threshold);
            }
        }

        let remind = self.untracked_secs >= self.next_reminder_at;
        if remind {
            self.next_reminder_at = self.untracked_secs + REPEAT_REMINDER_SECS;
        }

        Observation {
            suspended_since,
            remind,
            untracked_secs: self.untracked_secs,
            nudging: self.is_nudging(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration as ChronoDuration, TimeZone};

    fn t0() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 20, 9, 0, 0)
            .single()
            .expect("valid local datetime")
    }

    /// Poll every 20s for `secs`, returning the reminder count and the last observation.
    fn run(
        m: &mut ActivityMonitor,
        start: DateTime<Local>,
        secs: i64,
        idle: Option<u64>,
        tracking: TrackingState,
    ) -> (usize, Observation, DateTime<Local>) {
        let mut reminders = 0;
        let mut last = Observation::default();
        let mut now = start;
        let mut elapsed = 0;
        while elapsed < secs {
            now += ChronoDuration::seconds(20);
            elapsed += 20;
            last = m.observe(now, idle, tracking);
            if last.remind {
                reminders += 1;
            }
        }
        (reminders, last, now)
    }

    #[test]
    fn reminds_after_five_active_untracked_minutes_then_every_thirty() {
        let mut m = ActivityMonitor::new();
        m.observe(t0(), Some(0), TrackingState::Idle);

        let (n, obs, now) = run(&mut m, t0(), 4 * 60 + 40, Some(5), TrackingState::Idle);
        assert_eq!(n, 0);
        assert!(!obs.nudging);

        let (n, obs, now) = run(&mut m, now, 20, Some(5), TrackingState::Idle);
        assert_eq!(n, 1);
        assert!(obs.remind && obs.nudging);
        assert_eq!(obs.untracked_secs, 300);

        // No repeat for the next 29 minutes...
        let (n, _, now) = run(&mut m, now, 29 * 60, Some(5), TrackingState::Paused);
        assert_eq!(n, 0);
        // ...then one more.
        let (n, _, _) = run(&mut m, now, 60, Some(5), TrackingState::Paused);
        assert_eq!(n, 1);
    }

    #[test]
    fn running_timer_never_reminds_and_clears_nudge() {
        let mut m = ActivityMonitor::new();
        m.observe(t0(), Some(0), TrackingState::Idle);
        let (n, _, now) = run(&mut m, t0(), 3600, Some(0), TrackingState::Running);
        assert_eq!(n, 0);

        let (_, obs, now) = run(&mut m, now, 6 * 60, Some(0), TrackingState::Idle);
        assert!(obs.nudging);
        let obs = m.observe(
            now + ChronoDuration::seconds(20),
            Some(0),
            TrackingState::Running,
        );
        assert!(!obs.nudging);
        assert_eq!(obs.untracked_secs, 0);
    }

    #[test]
    fn away_user_does_not_accumulate_and_long_break_resets() {
        let mut m = ActivityMonitor::new();
        m.observe(t0(), Some(0), TrackingState::Idle);
        let (_, obs, now) = run(&mut m, t0(), 4 * 60, Some(0), TrackingState::Idle);
        assert_eq!(obs.untracked_secs, 240);

        // Away (idle 5 min): frozen.
        let (_, obs, now) = run(&mut m, now, 2 * 60, Some(5 * 60), TrackingState::Idle);
        assert_eq!(obs.untracked_secs, 240);

        // Long break: reset.
        let (_, obs, _) = run(&mut m, now, 20, Some(11 * 60), TrackingState::Idle);
        assert_eq!(obs.untracked_secs, 0);
    }

    #[test]
    fn unknown_idle_time_assumes_user_present() {
        let mut m = ActivityMonitor::new();
        m.observe(t0(), None, TrackingState::Idle);
        let (n, _, _) = run(&mut m, t0(), 5 * 60, None, TrackingState::Idle);
        assert_eq!(n, 1);
    }

    #[test]
    fn wall_clock_gap_reports_standby_from_last_observation() {
        let mut m = ActivityMonitor::new();
        let slept_at = t0();
        assert_eq!(
            m.observe(slept_at, Some(0), TrackingState::Running)
                .suspended_since,
            None
        );

        // Normal poll jitter is not standby.
        let t1 = slept_at + ChronoDuration::seconds(45);
        assert_eq!(
            m.observe(t1, Some(0), TrackingState::Running)
                .suspended_since,
            None
        );

        // Woke up two hours later.
        let woke = t1 + ChronoDuration::hours(2);
        let obs = m.observe(woke, Some(0), TrackingState::Running);
        assert_eq!(obs.suspended_since, Some(t1));
        assert_eq!(obs.untracked_secs, 0);
        assert!(!obs.remind);
    }

    #[test]
    fn standby_gap_does_not_count_as_untracked_use() {
        let mut m = ActivityMonitor::new();
        m.observe(t0(), Some(0), TrackingState::Idle);
        let obs = m.observe(
            t0() + ChronoDuration::hours(8),
            Some(0),
            TrackingState::Idle,
        );
        assert!(obs.suspended_since.is_some());
        assert_eq!(obs.untracked_secs, 0);
        assert!(!obs.remind);
    }
}
