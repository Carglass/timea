use std::time::{Duration, Instant};

use chrono::{DateTime, Local};

use crate::models::{ActiveSession, TimerStatus};

/// In-memory representation of the active timer session.
///
/// Computing live elapsed seconds from this struct requires zero SQLite queries
/// and zero RFC3339 string parsing, keeping background ticks virtually free.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedActiveSession {
    pub project_id: i64,
    pub project_name: String,
    pub project_color: String,
    pub task: String,
    pub started_at: String,
    pub accumulated_secs: i64,
    pub resumed_at: Option<DateTime<Local>>,
}

impl CachedActiveSession {
    pub fn status(&self) -> TimerStatus {
        if self.resumed_at.is_some() {
            TimerStatus::Running
        } else {
            TimerStatus::Paused
        }
    }

    pub fn elapsed_secs_at(&self, now: DateTime<Local>) -> i64 {
        match self.resumed_at {
            Some(resumed_at) => {
                let extra = (now - resumed_at).num_seconds().max(0);
                self.accumulated_secs + extra
            }
            None => self.accumulated_secs,
        }
    }

    pub fn elapsed_secs_now(&self) -> i64 {
        self.elapsed_secs_at(Local::now())
    }

    pub fn to_active_session(&self, now: DateTime<Local>) -> ActiveSession {
        ActiveSession {
            project_id: self.project_id,
            project_name: self.project_name.clone(),
            project_color: self.project_color.clone(),
            task: self.task.clone(),
            started_at: self.started_at.clone(),
            status: self.status(),
            elapsed_secs: self.elapsed_secs_at(now),
        }
    }

    pub fn to_active_session_now(&self) -> ActiveSession {
        self.to_active_session(Local::now())
    }
}

/// Platform ticking policy for the background scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerPolicy {
    /// macOS / Linux: the menu bar / panel displays a live timer readout, so
    /// ticks are needed whenever a session is actively running.
    ContinuousTrayTitle,
    /// Windows: the tray shows only an icon and an on-hover tooltip, so ticks
    /// are only needed while the popover window is visible or the tray icon is hovered.
    OnDemandOnly,
}

impl SchedulerPolicy {
    pub const fn current_platform() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::OnDemandOnly
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self::ContinuousTrayTitle
        }
    }
}

/// Pure state machine driving the single Condvar-parked background thread.
///
/// When both ticking and idle WebView cleanup are unneeded, `next_wait_duration`
/// returns `None`, allowing the worker thread to sleep indefinitely in the OS
/// kernel with 0 wakeups and 0% CPU usage.
#[derive(Debug, Default)]
pub struct SchedulerState {
    pub active: Option<CachedActiveSession>,
    pub window_visible: bool,
    pub tray_hovered: bool,
    pub webview_destroy_at: Option<Instant>,
    pub shutdown: bool,
}

impl SchedulerState {
    pub fn new(active: Option<CachedActiveSession>) -> Self {
        Self {
            active,
            window_visible: false,
            tray_hovered: false,
            webview_destroy_at: None,
            shutdown: false,
        }
    }

    pub fn needs_tick(&self, policy: SchedulerPolicy) -> bool {
        let is_running = self
            .active
            .as_ref()
            .is_some_and(|s| s.status() == TimerStatus::Running);
        if !is_running {
            return false;
        }
        match policy {
            SchedulerPolicy::ContinuousTrayTitle => true,
            SchedulerPolicy::OnDemandOnly => self.window_visible || self.tray_hovered,
        }
    }

    pub fn is_webview_destroy_due(&self, now_mono: Instant) -> bool {
        !self.window_visible
            && self
                .webview_destroy_at
                .is_some_and(|deadline| now_mono >= deadline)
    }

    /// Returns how long the background thread should sleep before the next
    /// tick or idle WebView cleanup, or `None` to park indefinitely.
    pub fn next_wait_duration(
        &self,
        policy: SchedulerPolicy,
        now_wall: DateTime<Local>,
        now_mono: Instant,
    ) -> Option<Duration> {
        let tick_wait = if self.needs_tick(policy) {
            let resumed_at = self.active.as_ref().and_then(|s| s.resumed_at);
            Some(duration_until_next_second(resumed_at, now_wall))
        } else {
            None
        };

        let destroy_wait = if self.window_visible {
            None
        } else {
            self.webview_destroy_at
                .map(|deadline| deadline.saturating_duration_since(now_mono))
        };

        match (tick_wait, destroy_wait) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    pub fn next_wait_now(&self, policy: SchedulerPolicy, now_mono: Instant) -> Option<Duration> {
        self.next_wait_duration(policy, Local::now(), now_mono)
    }

    pub fn mark_window_visible(&mut self) {
        self.window_visible = true;
        self.webview_destroy_at = None;
    }

    pub fn mark_window_hidden(&mut self, destroy_after: Duration, now_mono: Instant) {
        self.window_visible = false;
        self.webview_destroy_at = Some(now_mono + destroy_after);
    }

    pub fn mark_window_destroyed(&mut self) {
        self.window_visible = false;
        self.webview_destroy_at = None;
    }
}

/// Computes the wait duration until the elapsed-second counter advances by 1,
/// adding a tiny 5ms margin so wall-clock arithmetic never wakes slightly early
/// and spins on the same second.
fn duration_until_next_second(
    resumed_at: Option<DateTime<Local>>,
    now_wall: DateTime<Local>,
) -> Duration {
    const BOUNDARY_MARGIN_MS: u64 = 5;
    let Some(resumed_at) = resumed_at else {
        return Duration::from_secs(1);
    };
    let diff_ms = (now_wall - resumed_at).num_milliseconds().max(0) as u64;
    let remaining_ms = 1000 - (diff_ms % 1000);
    Duration::from_millis(remaining_ms + BOUNDARY_MARGIN_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration as ChronoDuration, TimeZone};

    fn local_dt(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(y, m, d, h, min, s)
            .single()
            .expect("valid local datetime")
    }

    fn running_session(resumed_at: DateTime<Local>, accumulated_secs: i64) -> CachedActiveSession {
        CachedActiveSession {
            project_id: 1,
            project_name: "Timea".to_string(),
            project_color: "#ea580c".to_string(),
            task: "Optimize runtime".to_string(),
            started_at: resumed_at.to_rfc3339(),
            accumulated_secs,
            resumed_at: Some(resumed_at),
        }
    }

    fn paused_session(started_at: DateTime<Local>, accumulated_secs: i64) -> CachedActiveSession {
        CachedActiveSession {
            project_id: 1,
            project_name: "Timea".to_string(),
            project_color: "#ea580c".to_string(),
            task: "Optimize runtime".to_string(),
            started_at: started_at.to_rfc3339(),
            accumulated_secs,
            resumed_at: None,
        }
    }

    #[test]
    fn idle_and_paused_park_indefinitely_on_all_platforms() {
        let now_wall = local_dt(2026, 12, 19, 10, 0, 0);
        let now_mono = Instant::now();

        let idle = SchedulerState::new(None);
        assert_eq!(
            idle.next_wait_duration(SchedulerPolicy::ContinuousTrayTitle, now_wall, now_mono),
            None
        );
        assert_eq!(
            idle.next_wait_duration(SchedulerPolicy::OnDemandOnly, now_wall, now_mono),
            None
        );

        let paused = SchedulerState::new(Some(paused_session(now_wall, 120)));
        assert_eq!(
            paused.next_wait_duration(SchedulerPolicy::ContinuousTrayTitle, now_wall, now_mono),
            None
        );
        assert_eq!(
            paused.next_wait_duration(SchedulerPolicy::OnDemandOnly, now_wall, now_mono),
            None
        );
    }

    #[test]
    fn windows_policy_parks_while_running_when_hidden_and_unhovered() {
        let t0 = local_dt(2026, 12, 19, 10, 0, 0);
        let now_mono = Instant::now();
        let mut state = SchedulerState::new(Some(running_session(t0, 10)));

        // Hidden + unhovered -> 0 wakeups on Windows even while timer runs!
        assert!(!state.needs_tick(SchedulerPolicy::OnDemandOnly));
        assert_eq!(
            state.next_wait_duration(SchedulerPolicy::OnDemandOnly, t0, now_mono),
            None
        );

        // Hovering tray wakes ticks
        state.tray_hovered = true;
        assert!(state.needs_tick(SchedulerPolicy::OnDemandOnly));
        assert!(state
            .next_wait_duration(SchedulerPolicy::OnDemandOnly, t0, now_mono)
            .is_some());

        // Leaving tray parks again
        state.tray_hovered = false;
        assert_eq!(
            state.next_wait_duration(SchedulerPolicy::OnDemandOnly, t0, now_mono),
            None
        );

        // Showing popover wakes ticks
        state.mark_window_visible();
        assert!(state.needs_tick(SchedulerPolicy::OnDemandOnly));
        assert!(state
            .next_wait_duration(SchedulerPolicy::OnDemandOnly, t0, now_mono)
            .is_some());
    }

    #[test]
    fn continuous_policy_aligns_tick_to_next_second_boundary() {
        let t0 = local_dt(2026, 12, 19, 10, 0, 0);
        let now_wall = t0 + ChronoDuration::milliseconds(1350);
        let now_mono = Instant::now();
        let state = SchedulerState::new(Some(running_session(t0, 0)));

        let wait = state
            .next_wait_duration(SchedulerPolicy::ContinuousTrayTitle, now_wall, now_mono)
            .expect("should schedule tick");
        // 1350ms elapsed -> 650ms until 2000ms + 5ms margin = 655ms
        assert_eq!(wait, Duration::from_millis(655));
    }

    #[test]
    fn hidden_window_schedules_destroy_and_showing_cancels_it() {
        let now_wall = local_dt(2026, 12, 19, 10, 0, 0);
        let t0 = Instant::now();
        let mut state = SchedulerState::new(None);

        state.mark_window_hidden(Duration::from_secs(15), t0);
        assert!(!state.is_webview_destroy_due(t0));
        assert_eq!(
            state.next_wait_duration(SchedulerPolicy::OnDemandOnly, now_wall, t0),
            Some(Duration::from_secs(15))
        );
        assert!(state.is_webview_destroy_due(t0 + Duration::from_secs(15)));

        // Re-opening cancels pending destroy
        state.mark_window_visible();
        assert!(!state.is_webview_destroy_due(t0 + Duration::from_secs(20)));
        assert_eq!(
            state.next_wait_duration(SchedulerPolicy::OnDemandOnly, now_wall, t0),
            None
        );

        // After actual destruction, scheduler parks indefinitely
        state.mark_window_hidden(Duration::from_secs(15), t0);
        state.mark_window_destroyed();
        assert_eq!(
            state.next_wait_duration(SchedulerPolicy::OnDemandOnly, now_wall, t0),
            None
        );
    }

    #[test]
    fn cached_session_computes_elapsed_without_negative_clock_skew() {
        let t0 = local_dt(2026, 12, 19, 10, 0, 0);
        let session = running_session(t0, 42);
        assert_eq!(
            session.elapsed_secs_at(t0 + ChronoDuration::seconds(18)),
            60
        );
        // Wall clock jumped backwards -> clamped to accumulated_secs
        assert_eq!(
            session.elapsed_secs_at(t0 - ChronoDuration::seconds(30)),
            42
        );
    }
}
