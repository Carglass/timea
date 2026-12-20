//! Time since the last keyboard/mouse input, per platform.
#[cfg(target_os = "linux")]
pub use linux::IdleProbe;

#[cfg(target_os = "linux")]
pub mod linux {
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
        /// Preferred: the compositor's own idle signal (KDE Plasma, GNOME 46+,
        /// wlroots...). KWin implements no D-Bus idle-time query on Wayland.
        wayland: Option<wayland::WaylandIdle>,
        conn: Option<Connection>,
        backend: Option<Backend>,
    }

    impl IdleProbe {
        pub fn new() -> Self {
            let wayland = wayland::WaylandIdle::connect(Duration::from_secs(
                timea_core::activity::AWAY_AFTER_IDLE_SECS,
            ));
            Self {
                conn: if wayland.is_some() {
                    None
                } else {
                    Connection::new_session().ok()
                },
                wayland,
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
                    .method_call::<(bool,), _, _, _>("org.freedesktop.ScreenSaver", "GetActive", ())
                    .ok()
                    .map(|(locked,)| if locked { u64::MAX } else { 0 }),
                Backend::Unsupported => None,
            }
        }

        pub fn user_idle_secs(&mut self) -> Option<u64> {
            if self.wayland.is_none() && self.conn.is_none() && self.backend.is_none() {
                self.conn = Connection::new_session().ok();
            }
            if let Some(wayland) = self.wayland.as_mut() {
                if let Some(secs) = wayland.idle_secs() {
                    return Some(secs);
                }
                // Compositor connection lost: fall back to D-Bus.
                self.wayland = None;
            }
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

    /// `ext-idle-notify-v1` client. The compositor tells us when input has
    /// been idle for the "away" threshold and when it resumes; idle time
    /// is reconstructed from that (exact only beyond the threshold, which
    /// is all the activity monitor needs).
    pub mod wayland {
        use std::time::{Duration, Instant};

        use wayland_client::globals::{registry_queue_init, GlobalListContents};
        use wayland_client::protocol::{wl_registry, wl_seat};
        use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
            self, ExtIdleNotificationV1,
        };
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

        #[derive(Default)]
        pub struct State {
            idle_since: Option<Instant>,
        }

        impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
            fn event(
                _: &mut Self,
                _: &wl_registry::WlRegistry,
                _: wl_registry::Event,
                _: &GlobalListContents,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<wl_seat::WlSeat, ()> for State {
            fn event(
                _: &mut Self,
                _: &wl_seat::WlSeat,
                _: wl_seat::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<ExtIdleNotifierV1, ()> for State {
            fn event(
                _: &mut Self,
                _: &ExtIdleNotifierV1,
                _: <ExtIdleNotifierV1 as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<ExtIdleNotificationV1, ()> for State {
            fn event(
                state: &mut Self,
                _: &ExtIdleNotificationV1,
                event: ext_idle_notification_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    ext_idle_notification_v1::Event::Idled => {
                        state.idle_since = Some(Instant::now());
                    }
                    ext_idle_notification_v1::Event::Resumed => state.idle_since = None,
                    _ => {}
                }
            }
        }

        pub struct WaylandIdle {
            queue: EventQueue<State>,
            state: State,
            threshold_secs: u64,
            _notification: ExtIdleNotificationV1,
            _conn: Connection,
        }

        impl WaylandIdle {
            pub fn connect(threshold: Duration) -> Option<Self> {
                let conn = Connection::connect_to_env().ok()?;
                let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
                let qh = queue.handle();
                let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=2, ()).ok()?;
                let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).ok()?;
                let timeout_ms = u32::try_from(threshold.as_millis()).unwrap_or(u32::MAX);
                // v2: track input only, ignoring idle inhibitors (e.g. a video
                // playing does not mean someone is at the keyboard).
                let notification = if notifier.version() >= 2 {
                    notifier.get_input_idle_notification(timeout_ms, &seat, &qh, ())
                } else {
                    notifier.get_idle_notification(timeout_ms, &seat, &qh, ())
                };
                let mut state = State::default();
                queue.roundtrip(&mut state).ok()?;
                Some(Self {
                    queue,
                    state,
                    threshold_secs: threshold.as_secs(),
                    _notification: notification,
                    _conn: conn,
                })
            }

            pub fn idle_secs(&mut self) -> Option<u64> {
                self.queue.roundtrip(&mut self.state).ok()?;
                Some(match self.state.idle_since {
                    None => 0,
                    Some(since) => self.threshold_secs + since.elapsed().as_secs(),
                })
            }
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
