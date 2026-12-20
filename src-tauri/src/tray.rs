use std::sync::Mutex;
use std::time::Instant;

use tauri::image::Image;
use tauri::tray::{TrayIcon, TrayIconBuilder};
#[cfg(not(target_os = "linux"))]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, Rect, WebviewWindow};

#[cfg(target_os = "linux")]
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};

use timea_core::{format_timer_hms, ActiveSession, Database, TimerStatus};

pub const TRAY_ID: &str = "timea-tray";

const TRAY_IDLE_PNG: &[u8] = include_bytes!("../icons/tray-idle.png");
const TRAY_RUNNING_PNG: &[u8] = include_bytes!("../icons/tray-running.png");
const TRAY_PAUSED_PNG: &[u8] = include_bytes!("../icons/tray-paused.png");

pub struct TraySyncState {
    pub last_status: Mutex<Option<TimerStatus>>,
    pub last_shown_at: Mutex<Option<Instant>>,
}

impl Default for TraySyncState {
    fn default() -> Self {
        Self {
            last_status: Mutex::new(None),
            last_shown_at: Mutex::new(None),
        }
    }
}

fn load_icon(status: TimerStatus) -> tauri::Result<Image<'static>> {
    let bytes = match status {
        TimerStatus::Idle => TRAY_IDLE_PNG,
        TimerStatus::Running => TRAY_RUNNING_PNG,
        TimerStatus::Paused => TRAY_PAUSED_PNG,
    };
    Image::from_bytes(bytes)
}

pub fn setup_tray(app: &AppHandle, initial_session: Option<&ActiveSession>) -> tauri::Result<()> {
    let initial_status = initial_session
        .map(|s| s.status)
        .unwrap_or(TimerStatus::Idle);
    let icon = load_icon(initial_status)?;

    #[allow(unused_mut)]
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Timea — Click to start tracking");

    #[cfg(target_os = "linux")]
    {
        let menu = build_linux_menu(app, initial_session)?;
        builder = builder.menu(&menu).on_menu_event(|app, event| {
            handle_linux_menu_event(app, event.id().as_ref());
        });
    }

    #[cfg(not(target_os = "linux"))]
    {
        builder = builder
            .show_menu_on_left_click(false)
            .on_tray_icon_event(|tray, event| {
                handle_tray_click(tray.app_handle(), event);
            });
    }

    let tray = builder.build(app)?;
    update_tray_visuals(app, &tray, initial_session);
    Ok(())
}

pub fn sync_tray(app: &AppHandle, session: Option<&ActiveSession>) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        update_tray_visuals(app, &tray, session);
    }
}

fn update_tray_visuals(app: &AppHandle, tray: &TrayIcon, session: Option<&ActiveSession>) {
    let status = session.map(|s| s.status).unwrap_or(TimerStatus::Idle);

    // Swap icon (and Linux native menu) only on status transitions.
    let status_changed = {
        let sync_state = app.state::<TraySyncState>();
        let mut last = sync_state.last_status.lock().unwrap();
        let changed = *last != Some(status);
        *last = Some(status);
        changed
    };

    if status_changed {
        if let Ok(icon) = load_icon(status) {
            let _ = tray.set_icon(Some(icon));
        }

        #[cfg(target_os = "linux")]
        {
            if let Ok(menu) = build_linux_menu(app, session) {
                let _ = tray.set_menu(Some(menu));
            }
        }
    }

    // Update tooltip on all platforms (especially important on Windows).
    let tooltip = match session {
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
    };
    let _ = tray.set_tooltip(Some(tooltip));

    // Update menu bar / panel text on macOS and Linux (Windows uses icon + tooltip).
    #[cfg(target_os = "macos")]
    {
        let title = match session {
            None => None,
            Some(s) => {
                let hms = format_timer_hms(s.elapsed_secs);
                match s.status {
                    TimerStatus::Running => Some(format!(" {hms}")),
                    TimerStatus::Paused => Some(format!(" ❚❚ {hms}")),
                    TimerStatus::Idle => None,
                }
            }
        };
        let _ = tray.set_title(title);
    }

    #[cfg(target_os = "linux")]
    {
        let title = match session {
            None => Some(String::new()),
            Some(s) => {
                let hms = format_timer_hms(s.elapsed_secs);
                match s.status {
                    TimerStatus::Running => Some(hms),
                    TimerStatus::Paused => Some(format!("❚❚ {hms}")),
                    TimerStatus::Idle => Some(String::new()),
                }
            }
        };
        let _ = tray.set_title(title);
    }
}

#[cfg(not(target_os = "linux"))]
fn handle_tray_click(app: &AppHandle, event: TrayIconEvent) {
    let TrayIconEvent::Click {
        button,
        button_state: MouseButtonState::Up,
        rect,
        ..
    } = event
    else {
        return;
    };

    let db_mutex = app.state::<Mutex<Database>>();

    match button {
        MouseButton::Left => {
            let active = {
                let db = db_mutex.lock().unwrap();
                db.get_active_session().ok().flatten()
            };

            if active.is_some() {
                // Active timer: left-click immediately pauses or resumes.
                let updated = {
                    let db = db_mutex.lock().unwrap();
                    db.toggle_pause().ok().flatten()
                };
                sync_tray(app, updated.as_ref());
                let _ = app.emit("state-changed", ());
            } else {
                // Idle: left-click toggles the start-task popover.
                toggle_popover(app, Some(rect), Some("timer"));
            }
        }
        MouseButton::Right => {
            // Right-click always opens the popover menu (to finish/pause/discard or navigate).
            show_popover(app, Some(rect), Some("timer"));
            let _ = app.emit("state-changed", ());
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
        let finish_item = MenuItem::with_id(app, "finish_now", "Finish & Log Task", true, None::<&str>)?;
        let sep = PredefinedMenuItem::separator(app)?;
        menu.append_items(&[&status_item, &toggle_item, &finish_item, &sep])?;
    }

    let open_item = MenuItem::with_id(app, "open_timer", "Open Timea…", true, None::<&str>)?;
    let projects_item = MenuItem::with_id(app, "open_projects", "Projects", true, None::<&str>)?;
    let reports_item = MenuItem::with_id(app, "open_reports", "Daily / Weekly Report", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Timea", true, None::<&str>)?;

    menu.append_items(&[&open_item, &projects_item, &reports_item, &sep2, &quit_item])?;
    Ok(menu)
}

#[cfg(target_os = "linux")]
fn handle_linux_menu_event(app: &AppHandle, id: &str) {
    let db_mutex = app.state::<Mutex<Database>>();

    match id {
        "toggle_pause" => {
            let updated = {
                let db = db_mutex.lock().unwrap();
                db.toggle_pause().ok().flatten()
            };
            sync_tray(app, updated.as_ref());
            let _ = app.emit("state-changed", ());
        }
        "finish_now" => {
            {
                let db = db_mutex.lock().unwrap();
                let _ = db.finish_task();
            }
            sync_tray(app, None);
            let _ = app.emit("state-changed", ());
            show_popover(app, None, Some("reports"));
        }
        "open_timer" => show_popover(app, None, Some("timer")),
        "open_projects" => show_popover(app, None, Some("projects")),
        "open_reports" => show_popover(app, None, Some("reports")),
        "quit" => app.exit(0),
        _ => {}
    }
}

#[allow(dead_code)]
pub fn toggle_popover(app: &AppHandle, tray_rect: Option<Rect>, tab: Option<&str>) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
    } else {
        show_popover(app, tray_rect, tab);
    }
}

pub fn show_popover(app: &AppHandle, tray_rect: Option<Rect>, tab: Option<&str>) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };

    position_window(&window, tray_rect);

    {
        let sync_state = app.state::<TraySyncState>();
        let mut last_shown = sync_state.last_shown_at.lock().unwrap();
        *last_shown = Some(Instant::now());
    }

    if let Some(target_tab) = tab {
        let _ = app.emit("navigate", target_tab);
    }
    let _ = app.emit("state-changed", ());
    let _ = window.show();
    let _ = window.set_focus();
}

pub fn should_hide_on_blur(app: &AppHandle) -> bool {
    let sync_state = app.state::<TraySyncState>();
    let last_shown = sync_state.last_shown_at.lock().unwrap();
    match *last_shown {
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
    let win_size = match window.outer_size() {
        Ok(sz) => sz,
        Err(_) => return,
    };

    let win_w = win_size.width as f64;
    let win_h = win_size.height as f64;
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
