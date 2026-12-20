use std::sync::Mutex;
use std::time::Instant;

use tauri::image::Image;
#[cfg(not(target_os = "linux"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, Rect, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

#[cfg(target_os = "linux")]
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};

use timea_core::{format_timer_hms, ActiveSession, Database, TimerStatus};

use crate::{RuntimeController, IDLE_WEBVIEW_TTL};

pub const TRAY_ID: &str = "timea-tray";

const POPOVER_WIDTH: f64 = 348.0;
const POPOVER_HEIGHT: f64 = 484.0;

#[derive(Default)]
pub struct TraySyncState {
    last_status: Mutex<Option<TimerStatus>>,
    #[cfg(not(target_os = "windows"))]
    last_title: Mutex<Option<String>>,
    #[cfg(not(target_os = "linux"))]
    last_tooltip: Mutex<Option<String>>,
    #[cfg(target_os = "linux")]
    last_menu_key: Mutex<Option<(TimerStatus, String, String)>>,
}

#[derive(Default)]
pub struct PopoverState {
    pub creating: bool,
    pub pending_rect: Option<Rect>,
    pub pending_tab: Option<String>,
    pub last_shown_at: Option<Instant>,
}

/// Compile-time decoded RGBA tray icons (zero runtime PNG decoding or heap allocations).
fn tray_icon(status: TimerStatus) -> Image<'static> {
    match status {
        TimerStatus::Idle => tauri::include_image!("icons/tray-idle.png"),
        TimerStatus::Running => tauri::include_image!("icons/tray-running.png"),
        TimerStatus::Paused => tauri::include_image!("icons/tray-paused.png"),
    }
}

pub fn setup_tray(app: &AppHandle, initial_session: Option<&ActiveSession>) -> tauri::Result<()> {
    let initial_status = initial_session
        .map(|s| s.status)
        .unwrap_or(TimerStatus::Idle);

    #[allow(unused_mut)]
    let mut builder = TrayIconBuilder::with_id(TRAY_ID).icon(tray_icon(initial_status));

    #[cfg(not(target_os = "linux"))]
    {
        builder = builder
            .tooltip("Timea — Click to start tracking")
            .show_menu_on_left_click(false)
            .on_tray_icon_event(|tray, event| {
                handle_tray_event(tray.app_handle(), event);
            });
    }

    #[cfg(target_os = "linux")]
    {
        let menu = build_linux_menu(app, initial_session)?;
        builder = builder.menu(&menu).on_menu_event(|app, event| {
            handle_linux_menu_event(app, event.id().as_ref());
        });
    }

    let tray = builder.build(app)?;
    update_tray_visuals(app, &tray, initial_session);
    Ok(())
}

/// Full tray sync on status/task transitions (icon, menu, title, tooltip).
pub fn sync_tray(app: &AppHandle, session: Option<&ActiveSession>) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        update_tray_visuals(app, &tray, session);
    }
}

/// Minimal hot-path tray update called on 1-second ticks while running.
/// Avoids touching icon, menu, or unchanged OS tray properties.
pub fn sync_tray_tick(app: &AppHandle, session: &ActiveSession) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };

    #[cfg(target_os = "macos")]
    {
        let title = format_macos_title(Some(session));
        set_title_if_changed(app, &tray, title);
    }

    #[cfg(target_os = "linux")]
    {
        let title = format_linux_title(Some(session));
        set_title_if_changed(app, &tray, title);
    }

    #[cfg(target_os = "windows")]
    {
        let tooltip = format_windows_tooltip(Some(session));
        set_tooltip_if_changed(app, &tray, tooltip);
    }
}

fn update_tray_visuals(app: &AppHandle, tray: &TrayIcon, session: Option<&ActiveSession>) {
    let status = session.map(|s| s.status).unwrap_or(TimerStatus::Idle);
    let sync_state = app.state::<TraySyncState>();

    let status_changed = {
        let mut last = sync_state.last_status.lock().unwrap();
        let changed = *last != Some(status);
        *last = Some(status);
        changed
    };

    if status_changed {
        let _ = tray.set_icon(Some(tray_icon(status)));
    }

    #[cfg(target_os = "linux")]
    {
        let menu_key = match session {
            Some(s) => (s.status, s.project_name.clone(), s.task.clone()),
            None => (TimerStatus::Idle, String::new(), String::new()),
        };
        let menu_changed = {
            let mut last = sync_state.last_menu_key.lock().unwrap();
            let changed = last.as_ref() != Some(&menu_key);
            if changed {
                *last = Some(menu_key);
            }
            changed
        };
        if menu_changed {
            if let Ok(menu) = build_linux_menu(app, session) {
                let _ = tray.set_menu(Some(menu));
            }
        }

        // Note: tray-icon's GTK/AppIndicator backend ignores tooltips (no-op),
        // so we skip set_tooltip on Linux to avoid wasted allocations and main-thread dispatches.
        let title = format_linux_title(session);
        set_title_if_changed(app, tray, title);
    }

    #[cfg(target_os = "macos")]
    {
        // Live elapsed time is already shown in the menu bar title, so keep the
        // tooltip static per session/status to avoid 2x AppKit layout passes/sec.
        let tooltip = format_macos_tooltip(session);
        set_tooltip_if_changed(app, tray, tooltip);

        let title = format_macos_title(session);
        set_title_if_changed(app, tray, title);
    }

    #[cfg(target_os = "windows")]
    {
        let tooltip = format_windows_tooltip(session);
        set_tooltip_if_changed(app, tray, tooltip);
    }
}

#[cfg(target_os = "macos")]
fn format_macos_title(session: Option<&ActiveSession>) -> Option<String> {
    match session {
        None => None,
        Some(s) => {
            let hms = format_timer_hms(s.elapsed_secs);
            match s.status {
                TimerStatus::Running => Some(format!(" {hms}")),
                TimerStatus::Paused => Some(format!(" ❚❚ {hms}")),
                TimerStatus::Idle => None,
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn format_macos_tooltip(session: Option<&ActiveSession>) -> String {
    match session {
        None => "Timea — Click to start tracking".to_string(),
        Some(s) => match s.status {
            TimerStatus::Running => format!(
                "Timea — {}: {}\nLeft-click to pause · Right-click for menu",
                s.project_name, s.task
            ),
            TimerStatus::Paused => format!(
                "Timea — Paused • {}: {}\nLeft-click to resume · Right-click for menu",
                s.project_name, s.task
            ),
            TimerStatus::Idle => "Timea — Click to start tracking".to_string(),
        },
    }
}

#[cfg(target_os = "linux")]
fn format_linux_title(session: Option<&ActiveSession>) -> Option<String> {
    match session {
        None => Some(String::new()),
        Some(s) => {
            let hms = format_timer_hms(s.elapsed_secs);
            match s.status {
                TimerStatus::Running => Some(hms),
                TimerStatus::Paused => Some(format!("❚❚ {hms}")),
                TimerStatus::Idle => Some(String::new()),
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn format_windows_tooltip(session: Option<&ActiveSession>) -> String {
    match session {
        None => "Timea — Click to start tracking".to_string(),
        Some(s) => {
            let hms = format_timer_hms(s.elapsed_secs);
            match s.status {
                TimerStatus::Running => format!(
                    "Timea — {hms} • {}: {}\nLeft-click to pause · Right-click for menu",
                    s.project_name, s.task
                ),
                TimerStatus::Paused => format!(
                    "Timea — Paused {hms} • {}: {}\nLeft-click to resume · Right-click for menu",
                    s.project_name, s.task
                ),
                TimerStatus::Idle => "Timea — Click to start tracking".to_string(),
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn set_title_if_changed(app: &AppHandle, tray: &TrayIcon, title: Option<String>) {
    let sync_state = app.state::<TraySyncState>();
    let mut last = sync_state.last_title.lock().unwrap();
    if *last == title {
        return;
    }
    *last = title.clone();
    drop(last);
    let _ = tray.set_title(title);
}

#[cfg(not(target_os = "linux"))]
fn set_tooltip_if_changed(app: &AppHandle, tray: &TrayIcon, tooltip: String) {
    let sync_state = app.state::<TraySyncState>();
    let mut last = sync_state.last_tooltip.lock().unwrap();
    if last.as_deref() == Some(tooltip.as_str()) {
        return;
    }
    *last = Some(tooltip.clone());
    drop(last);
    let _ = tray.set_tooltip(Some(tooltip));
}

#[cfg(not(target_os = "linux"))]
fn handle_tray_event(app: &AppHandle, event: TrayIconEvent) {
    match event {
        #[cfg(target_os = "windows")]
        TrayIconEvent::Enter { .. } => {
            let runtime = app.state::<RuntimeController>();
            let snap = runtime.snapshot_active_session();
            if let Some(ref session) = snap {
                sync_tray_tick(app, session);
            }
            runtime.set_tray_hovered(true);
        }
        #[cfg(target_os = "windows")]
        TrayIconEvent::Leave { .. } => {
            app.state::<RuntimeController>().set_tray_hovered(false);
        }
        TrayIconEvent::Click {
            button,
            button_state: MouseButtonState::Up,
            rect,
            ..
        } => {
            let runtime = app.state::<RuntimeController>();
            match button {
                MouseButton::Left => {
                    if runtime.has_active_session() {
                        // Active timer: left-click immediately pauses or resumes.
                        let (updated, cached) = {
                            let db_mutex = app.state::<Mutex<Database>>();
                            let db = db_mutex.lock().unwrap();
                            let updated = db.toggle_pause().ok().flatten();
                            let cached = db.get_cached_active_session().ok().flatten();
                            (updated, cached)
                        };
                        runtime.set_active(cached);
                        sync_tray(app, updated.as_ref());
                        if runtime.is_window_visible() {
                            let _ = app.emit_to("main", "state-changed", ());
                        }
                    } else {
                        // Idle: left-click toggles the start-task popover.
                        toggle_popover(app, Some(rect), Some("timer"));
                    }
                }
                MouseButton::Right => {
                    // Right-click always opens the popover menu.
                    show_popover(app, Some(rect), Some("timer"));
                }
                _ => {}
            }
        }
        _ => {}
    }
}

#[cfg(target_os = "linux")]
fn build_linux_menu(
    app: &AppHandle,
    session: Option<&ActiveSession>,
) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::new(app)?;

    if let Some(s) = session {
        let prefix = if s.status == TimerStatus::Running {
            "Running"
        } else {
            "Paused"
        };
        let status_label = format!("{prefix}: {} — {}", s.project_name, s.task);
        let status_item = MenuItem::with_id(app, "status_info", status_label, false, None::<&str>)?;
        let toggle_label = if s.status == TimerStatus::Running {
            "Pause Timer"
        } else {
            "Resume Timer"
        };
        let toggle_item = MenuItem::with_id(app, "toggle_pause", toggle_label, true, None::<&str>)?;
        let finish_item =
            MenuItem::with_id(app, "finish_now", "Finish & Log Task", true, None::<&str>)?;
        let sep = PredefinedMenuItem::separator(app)?;
        menu.append_items(&[&status_item, &toggle_item, &finish_item, &sep])?;
    }

    let open_item = MenuItem::with_id(app, "open_timer", "Open Timea…", true, None::<&str>)?;
    let projects_item = MenuItem::with_id(app, "open_projects", "Projects", true, None::<&str>)?;
    let reports_item = MenuItem::with_id(
        app,
        "open_reports",
        "Daily / Weekly Report",
        true,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Timea", true, None::<&str>)?;

    menu.append_items(&[&open_item, &projects_item, &reports_item, &sep2, &quit_item])?;
    Ok(menu)
}

#[cfg(target_os = "linux")]
fn handle_linux_menu_event(app: &AppHandle, id: &str) {
    let runtime = app.state::<RuntimeController>();

    match id {
        "toggle_pause" => {
            let (updated, cached) = {
                let db_mutex = app.state::<Mutex<Database>>();
                let db = db_mutex.lock().unwrap();
                let updated = db.toggle_pause().ok().flatten();
                let cached = db.get_cached_active_session().ok().flatten();
                (updated, cached)
            };
            runtime.set_active(cached);
            sync_tray(app, updated.as_ref());
            if runtime.is_window_visible() {
                let _ = app.emit_to("main", "state-changed", ());
            }
        }
        "finish_now" => {
            {
                let db_mutex = app.state::<Mutex<Database>>();
                let db = db_mutex.lock().unwrap();
                let _ = db.finish_task();
            }
            runtime.set_active(None);
            sync_tray(app, None);
            show_popover(app, None, Some("reports"));
        }
        "open_timer" => show_popover(app, None, Some("timer")),
        "open_projects" => show_popover(app, None, Some("projects")),
        "open_reports" => show_popover(app, None, Some("reports")),
        "quit" => app.exit(0),
        _ => {}
    }
}

#[cfg(not(target_os = "linux"))]
pub fn toggle_popover(app: &AppHandle, tray_rect: Option<Rect>, tab: Option<&str>) {
    if let Some(window) = app.get_webview_window("main") {
        if window.is_visible().unwrap_or(false) {
            hide_popover(app);
            return;
        }
    }
    show_popover(app, tray_rect, tab);
}

pub fn hide_popover(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
        app.state::<RuntimeController>()
            .set_window_hidden(IDLE_WEBVIEW_TTL);
    }
}

pub fn show_popover(app: &AppHandle, tray_rect: Option<Rect>, tab: Option<&str>) {
    let popover_mutex = app.state::<Mutex<PopoverState>>();

    if let Some(window) = app.get_webview_window("main") {
        let is_creating = {
            let mut state = popover_mutex.lock().unwrap();
            if state.creating {
                state.pending_rect = tray_rect;
                state.pending_tab = tab.map(str::to_string);
                true
            } else {
                state.pending_rect = None;
                state.pending_tab = None;
                state.last_shown_at = Some(Instant::now());
                false
            }
        };

        if is_creating {
            return;
        }

        position_window(&window, tray_rect);
        app.state::<RuntimeController>().set_window_visible();
        let _ = app.emit_to("main", "popover-open", tab.unwrap_or(""));
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }

    // Cold path: no WebView exists yet (startup or after idle teardown).
    // Build on a worker thread to avoid WebView2 deadlocks inside tray event handlers.
    {
        let mut state = popover_mutex.lock().unwrap();
        state.pending_rect = tray_rect;
        state.pending_tab = tab.map(str::to_string);
        if state.creating {
            return;
        }
        state.creating = true;
    }

    let app_handle = app.clone();
    std::thread::spawn(move || {
        if build_popover_window(&app_handle).is_err() {
            let popover_mutex = app_handle.state::<Mutex<PopoverState>>();
            popover_mutex.lock().unwrap().creating = false;
        }
    });
}

fn build_popover_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Timea")
        .inner_size(POPOVER_WIDTH, POPOVER_HEIGHT)
        .resizable(false)
        .fullscreen(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .shadow(true)
        .incognito(true)
        .disable_drag_drop_handler()
        .zoom_hotkeys_enabled(false)
        .browser_accelerator_keys(false)
        .general_autofill_enabled(false)
        .background_throttling(BackgroundThrottlingPolicy::Suspend);

    #[cfg(target_os = "windows")]
    {
        builder = builder.additional_browser_args(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
             --disable-background-networking \
             --disable-component-update \
             --disable-sync \
             --no-first-run \
             --disable-domain-reliability",
        );
    }

    builder.build()
}

/// Called by the frontend once its initial render completes after a cold WebView launch.
pub fn complete_popover_show(app: &AppHandle) {
    let (pending_rect, late_tab) = {
        let popover_mutex = app.state::<Mutex<PopoverState>>();
        let mut state = popover_mutex.lock().unwrap();
        state.creating = false;
        state.last_shown_at = Some(Instant::now());
        (state.pending_rect.take(), state.pending_tab.take())
    };

    let Some(window) = app.get_webview_window("main") else {
        return;
    };

    if !window.is_visible().unwrap_or(false) {
        position_window(&window, pending_rect);
        app.state::<RuntimeController>().set_window_visible();
        let _ = window.show();
        let _ = window.set_focus();
    }

    if let Some(tab) = late_tab {
        let _ = app.emit_to("main", "popover-open", tab);
    }
}

pub fn on_window_destroyed(app: &AppHandle) {
    let popover_mutex = app.state::<Mutex<PopoverState>>();
    let mut state = popover_mutex.lock().unwrap();
    state.creating = false;
    state.pending_rect = None;
    state.pending_tab = None;
}

pub fn should_hide_on_blur(app: &AppHandle) -> bool {
    let popover_mutex = app.state::<Mutex<PopoverState>>();
    let last_shown = popover_mutex.lock().unwrap().last_shown_at;
    match last_shown {
        Some(ts) => ts.elapsed().as_millis() > 250,
        None => true,
    }
}

fn position_window(window: &WebviewWindow, tray_rect: Option<Rect>) {
    let Some(rect) = tray_rect else {
        // Fallback for Linux Wayland / environments without global tray coordinates.
        let _ = window.center();
        return;
    };

    let scale = window.scale_factor().unwrap_or(1.0);
    let tray_pos = rect.position.to_physical::<f64>(scale);
    let tray_size = rect.size.to_physical::<f64>(scale);
    let (win_w, win_h) = match window.outer_size() {
        Ok(sz) if sz.width > 0 && sz.height > 0 => (sz.width as f64, sz.height as f64),
        _ => (POPOVER_WIDTH * scale, POPOVER_HEIGHT * scale),
    };

    let margin = 8.0 * scale;

    // Pick monitor containing the tray click, falling back to primary monitor.
    let tray_cx = tray_pos.x + tray_size.width / 2.0;
    let tray_cy = tray_pos.y + tray_size.height / 2.0;

    let monitor = window
        .available_monitors()
        .ok()
        .and_then(|monitors| {
            monitors.into_iter().find(|m| {
                let p = m.position();
                let s = m.size();
                tray_cx >= p.x as f64
                    && tray_cx <= (p.x as f64 + s.width as f64)
                    && tray_cy >= p.y as f64
                    && tray_cy <= (p.y as f64 + s.height as f64)
            })
        })
        .or_else(|| window.primary_monitor().ok().flatten());

    let (mon_x, mon_y, mon_w, mon_h) = match monitor {
        Some(m) => {
            let p = m.position();
            let s = m.size();
            (p.x as f64, p.y as f64, s.width as f64, s.height as f64)
        }
        None => (0.0, 0.0, 1920.0, 1080.0),
    };

    // Align popover right edge with tray icon right edge, clamped inside monitor.
    let mut x = tray_pos.x + tray_size.width - win_w;
    let min_x = mon_x + margin;
    let max_x = mon_x + mon_w - win_w - margin;
    if max_x >= min_x {
        x = x.clamp(min_x, max_x);
    }

    // Open below if tray is in upper half (macOS / GNOME), above if in lower half (Windows / KDE).
    let in_top_half = tray_cy < (mon_y + mon_h / 2.0);
    let mut y = if in_top_half {
        tray_pos.y + tray_size.height + margin
    } else {
        tray_pos.y - win_h - margin
    };

    let min_y = mon_y + margin;
    let max_y = mon_y + mon_h - win_h - margin;
    if max_y >= min_y {
        y = y.clamp(min_y, max_y);
    }

    let _ = window.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
}
