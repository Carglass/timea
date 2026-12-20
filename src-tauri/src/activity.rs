//! Background activity monitor: pauses the timer across standby and sends a
//! subtle reminder when the computer is in use but no time is being counted.
//!
//! Runs on its own thread, sleeping [`POLL_INTERVAL`] between samples (three
//! wakeups a minute, each a handful of syscalls), independent of the
//! condvar-parked UI scheduler.

use std::sync::Mutex;

use chrono::Local;
use tauri::{AppHandle, Emitter, Manager};
use timea_core::activity::POLL_INTERVAL;
use timea_core::{
    format_timer_hms, ActivityMonitor, CachedActiveSession, Database, Observation, TrackingState,
};

use crate::{tray, RuntimeController};

/// Shared with command handlers so user actions update reminder state at once.
#[derive(Default)]
pub struct ActivityState {
    monitor: Mutex<ActivityMonitor>,
}

impl ActivityState {
    pub fn on_tracking_changed(&self, app: &AppHandle, active: Option<&CachedActiveSession>) {
        let state = tracking_state(active);
        let mut monitor = self.monitor.lock().unwrap();
        let was_nudging = monitor.is_nudging();
        monitor.on_tracking_changed(state);
        let nudging = monitor.is_nudging();
        drop(monitor);
        if was_nudging != nudging {
            tray::set_nudge(app, nudging);
        }
    }
}

fn tracking_state(active: Option<&CachedActiveSession>) -> TrackingState {
    match active {
        None => TrackingState::Idle,
        Some(s) if s.resumed_at.is_some() => TrackingState::Running,
        Some(_) => TrackingState::Paused,
    }
}

pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        let mut probe = idle::IdleProbe::new();
        let mut notifier = notify::Notifier::default();
        // Set when we paused the timer for standby, so the reminder can say why.
        let mut paused_by_standby = false;

        loop {
            let runtime = app.state::<RuntimeController>();
            if runtime.is_shut_down() {
                return;
            }
            let active = runtime.cached_active();
            let tracking = tracking_state(active.as_ref());
            if tracking != TrackingState::Paused {
                paused_by_standby = false;
            }

            let idle_secs = probe.user_idle_secs();
            let (obs, nudge_changed) = {
                let activity = app.state::<ActivityState>();
                let mut monitor = activity.monitor.lock().unwrap();
                let was_nudging = monitor.is_nudging();
                let obs = monitor.observe(Local::now(), idle_secs, tracking);
                (obs, was_nudging != obs.nudging)
            };

            if let Some(since) = obs.suspended_since {
                if tracking == TrackingState::Running && pause_for_standby(&app, since) {
                    paused_by_standby = true;
                }
            }
            if nudge_changed {
                tray::set_nudge(&app, obs.nudging);
            }
            if obs.remind {
                let active = runtime.cached_active();
                let (title, body) = reminder_text(active.as_ref(), &obs, paused_by_standby);
                notifier.show(&app, &title, &body);
            }

            std::thread::sleep(POLL_INTERVAL);
        }
    });
}

fn pause_for_standby(app: &AppHandle, since: chrono::DateTime<Local>) -> bool {
    let (paused, cached) = {
        let db = app.state::<Mutex<Database>>();
        let db = db.lock().unwrap();
        let paused = db.pause_running_at(since).unwrap_or(false);
        (paused, db.get_cached_active_session().ok().flatten())
    };
    if paused {
        let runtime = app.state::<RuntimeController>();
        runtime.set_active(cached.clone());
        let session = cached
            .as_ref()
            .map(CachedActiveSession::to_active_session_now);
        tray::sync_tray(app, session.as_ref());
        if runtime.is_window_visible() {
            let _ = app.emit_to("main", "state-changed", ());
        }
    }
    paused
}

fn reminder_text(
    active: Option<&CachedActiveSession>,
    obs: &Observation,
    paused_by_standby: bool,
) -> (String, String) {
    let mins = (obs.untracked_secs / 60).max(1);
    match active {
        Some(s) if paused_by_standby => (
            "Timer paused during standby".to_string(),
            format!(
                "“{}” ({}) stopped at {} when the computer went to sleep. Resume it from the menu.",
                s.task,
                s.project_name,
                format_timer_hms(s.accumulated_secs)
            ),
        ),
        Some(s) => (
            "Timer is paused".to_string(),
            format!(
                "“{}” ({}) has been paused for {mins} min of activity.",
                s.task, s.project_name
            ),
        ),
        None => (
            "Not tracking time".to_string(),
            format!("You've been active for {mins} min with no timer running."),
        ),
    }
}

/// Time since the last keyboard/mouse input, per platform.
mod idle {
    #[cfg(target_os = "linux")]
    pub use linux::IdleProbe;

    #[cfg(target_os = "linux")]
    mod linux {
        use std::time::Duration;

        use dbus::blocking::Connection;

        const TIMEOUT: Duration = Duration::from_millis(500);

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Backend {
            /// GNOME (X11 and Wayland).
            Mutter,
            /// KDE Plasma and other freedesktop screensaver implementations.
            ScreenSaverIdle,
            /// Only lock state is known: locked = away.
            ScreenSaverLocked,
            Unsupported,
        }

        pub struct IdleProbe {
            conn: Option<Connection>,
            backend: Option<Backend>,
        }

        impl IdleProbe {
            pub fn new() -> Self {
                Self {
                    conn: Connection::new_session().ok(),
                    backend: None,
                }
            }

            fn query(&self, backend: Backend) -> Option<u64> {
                let conn = self.conn.as_ref()?;
                match backend {
                    Backend::Mutter => conn
                        .with_proxy(
                            "org.gnome.Mutter.IdleMonitor",
                            "/org/gnome/Mutter/IdleMonitor/Core",
                            TIMEOUT,
                        )
                        .method_call::<(u64,), _, _, _>(
                            "org.gnome.Mutter.IdleMonitor",
                            "GetIdletime",
                            (),
                        )
                        .ok()
                        .map(|(ms,)| ms / 1000),
                    Backend::ScreenSaverIdle => conn
                        .with_proxy(
                            "org.freedesktop.ScreenSaver",
                            "/org/freedesktop/ScreenSaver",
                            TIMEOUT,
                        )
                        .method_call::<(u32,), _, _, _>(
                            "org.freedesktop.ScreenSaver",
                            "GetSessionIdleTime",
                            (),
                        )
                        .ok()
                        .map(|(ms,)| u64::from(ms) / 1000),
                    Backend::ScreenSaverLocked => conn
                        .with_proxy(
                            "org.freedesktop.ScreenSaver",
                            "/org/freedesktop/ScreenSaver",
                            TIMEOUT,
                        )
                        .method_call::<(bool,), _, _, _>(
                            "org.freedesktop.ScreenSaver",
                            "GetActive",
                            (),
                        )
                        .ok()
                        .map(|(locked,)| if locked { u64::MAX } else { 0 }),
                    Backend::Unsupported => None,
                }
            }

            pub fn user_idle_secs(&mut self) -> Option<u64> {
                if let Some(backend) = self.backend {
                    return self.query(backend);
                }
                // Probe once, then stick to the first backend that answers.
                for backend in [
                    Backend::Mutter,
                    Backend::ScreenSaverIdle,
                    Backend::ScreenSaverLocked,
                ] {
                    if let Some(secs) = self.query(backend) {
                        self.backend = Some(backend);
                        return Some(secs);
                    }
                }
                self.backend = Some(Backend::Unsupported);
                None
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub struct IdleProbe;

    #[cfg(target_os = "macos")]
    impl IdleProbe {
        pub fn new() -> Self {
            Self
        }

        pub fn user_idle_secs(&mut self) -> Option<u64> {
            #[link(name = "CoreGraphics", kind = "framework")]
            extern "C" {
                fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
            }
            const COMBINED_SESSION_STATE: i32 = 0;
            const ANY_INPUT_EVENT: u32 = !0;
            // SAFETY: pure CoreGraphics query with plain value arguments.
            let secs = unsafe {
                CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT_EVENT)
            };
            (secs.is_finite() && secs >= 0.0).then_some(secs as u64)
        }
    }

    #[cfg(target_os = "windows")]
    pub struct IdleProbe;

    #[cfg(target_os = "windows")]
    impl IdleProbe {
        pub fn new() -> Self {
            Self
        }

        pub fn user_idle_secs(&mut self) -> Option<u64> {
            #[repr(C)]
            struct LastInputInfo {
                cb_size: u32,
                dw_time: u32,
            }
            #[link(name = "user32")]
            extern "system" {
                fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
            }
            #[link(name = "kernel32")]
            extern "system" {
                fn GetTickCount() -> u32;
            }
            let mut info = LastInputInfo {
                cb_size: std::mem::size_of::<LastInputInfo>() as u32,
                dw_time: 0,
            };
            // SAFETY: `info` is a correctly sized LASTINPUTINFO on our stack.
            let ok = unsafe { GetLastInputInfo(&mut info) } != 0;
            if !ok {
                return None;
            }
            let now = unsafe { GetTickCount() };
            Some(u64::from(now.wrapping_sub(info.dw_time)) / 1000)
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    pub struct IdleProbe;

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    impl IdleProbe {
        pub fn new() -> Self {
            Self
        }

        pub fn user_idle_secs(&mut self) -> Option<u64> {
            None
        }
    }
}

/// Low-key desktop notifications.
mod notify {
    use tauri::AppHandle;

    /// On Linux, talk to the freedesktop notification service directly: it lets
    /// us mark reminders low-urgency and replace the previous one instead of
    /// stacking, without pulling in another D-Bus stack.
    #[cfg(target_os = "linux")]
    #[derive(Default)]
    pub struct Notifier {
        last_id: u32,
    }

    #[cfg(target_os = "linux")]
    impl Notifier {
        pub fn show(&mut self, _app: &AppHandle, title: &str, body: &str) {
            use dbus::arg::{PropMap, Variant};
            use dbus::blocking::Connection;
            use std::time::Duration;

            let Ok(conn) = Connection::new_session() else {
                return;
            };
            let mut hints = PropMap::new();
            hints.insert("urgency".to_string(), Variant(Box::new(0u8))); // low
            let proxy = conn.with_proxy(
                "org.freedesktop.Notifications",
                "/org/freedesktop/Notifications",
                Duration::from_secs(2),
            );
            let res: Result<(u32,), _> = proxy.method_call(
                "org.freedesktop.Notifications",
                "Notify",
                (
                    "Timea",
                    self.last_id,
                    "",
                    title,
                    body,
                    Vec::<String>::new(),
                    hints,
                    10_000i32,
                ),
            );
            if let Ok((id,)) = res {
                self.last_id = id;
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[derive(Default)]
    pub struct Notifier;

    #[cfg(not(target_os = "linux"))]
    impl Notifier {
        pub fn show(&mut self, app: &AppHandle, title: &str, body: &str) {
            use tauri_plugin_notification::NotificationExt;
            let _ = app.notification().builder().title(title).body(body).show();
        }
    }
}
