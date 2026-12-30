mod activity;
mod idle;
mod tray;

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use timea_core::{
    ActiveSession, AppStateSnapshot, CachedActiveSession, Database, Project, Report,
    SchedulerPolicy, SchedulerState, TimeEntry,
};

use crate::activity::ActivityState;
use crate::tray::{PopoverState, TraySyncState};

/// Keep a hidden popover WebView warm briefly for rapid re-opens, then destroy
/// it completely so the OS reclaims the WebView / renderer RAM while running
/// continuously in the menu bar.
pub(crate) const IDLE_WEBVIEW_TTL: Duration = Duration::from_secs(15);

pub(crate) struct RuntimeController {
    state: Mutex<SchedulerState>,
    cvar: Condvar,
}

impl RuntimeController {
    fn new(active: Option<CachedActiveSession>) -> Self {
        Self {
            state: Mutex::new(SchedulerState::new(active)),
            cvar: Condvar::new(),
        }
    }

    pub(crate) fn set_active(&self, active: Option<CachedActiveSession>) {
        let mut state = self.state.lock().unwrap();
        state.active = active;
        self.cvar.notify_one();
    }

    pub(crate) fn set_window_visible(&self) {
        let mut state = self.state.lock().unwrap();
        state.mark_window_visible();
        self.cvar.notify_one();
    }

    pub(crate) fn set_window_hidden(&self, ttl: Duration) {
        let mut state = self.state.lock().unwrap();
        state.mark_window_hidden(ttl, Instant::now());
        self.cvar.notify_one();
    }

    pub(crate) fn set_window_destroyed(&self) {
        let mut state = self.state.lock().unwrap();
        state.mark_window_destroyed();
        self.cvar.notify_one();
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn set_tray_hovered(&self, hovered: bool) {
        let mut state = self.state.lock().unwrap();
        if state.tray_hovered != hovered {
            state.tray_hovered = hovered;
            self.cvar.notify_one();
        }
    }

    pub(crate) fn snapshot_active_session(&self) -> Option<ActiveSession> {
        self.state
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(CachedActiveSession::to_active_session_now)
    }

    pub(crate) fn cached_active(&self) -> Option<CachedActiveSession> {
        self.state.lock().unwrap().active.clone()
    }

    pub(crate) fn is_shut_down(&self) -> bool {
        self.state.lock().unwrap().shutdown
    }

    pub(crate) fn is_window_visible(&self) -> bool {
        self.state.lock().unwrap().window_visible
    }

    fn shutdown(&self) {
        let mut state = self.state.lock().unwrap();
        state.shutdown = true;
        self.cvar.notify_all();
    }
}

/// Propagate a new active session to the scheduler, the activity monitor and
/// the tray after any user-driven change.
pub(crate) fn apply_active(app: &AppHandle, cached: Option<CachedActiveSession>) {
    app.state::<ActivityState>()
        .on_tracking_changed(app, cached.as_ref());
    let session = cached
        .as_ref()
        .map(CachedActiveSession::to_active_session_now);
    app.state::<RuntimeController>().set_active(cached);
    tray::sync_tray(app, session.as_ref());
}

fn parse_user_time(ts: &str) -> Result<DateTime<Local>, String> {
    timea_core::parse_local(ts).ok_or_else(|| format!("Invalid time '{ts}'"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PopoverBootPayload {
    snapshot: AppStateSnapshot,
    tab: Option<String>,
}

#[tauri::command]
fn popover_boot(
    db: State<'_, Mutex<Database>>,
    popover: State<'_, Mutex<PopoverState>>,
) -> Result<PopoverBootPayload, String> {
    let snapshot = {
        let guard = db.lock().unwrap();
        guard.get_snapshot()?
    };
    let tab = popover.lock().unwrap().pending_tab.take();
    Ok(PopoverBootPayload { snapshot, tab })
}

#[tauri::command]
fn popover_ready(app: AppHandle) {
    tray::complete_popover_show(&app);
}

#[tauri::command]
fn get_state(db: State<'_, Mutex<Database>>) -> Result<AppStateSnapshot, String> {
    let guard = db.lock().unwrap();
    guard.get_snapshot()
}

#[tauri::command]
fn create_project(
    db: State<'_, Mutex<Database>>,
    name: String,
    color: String,
) -> Result<Project, String> {
    let guard = db.lock().unwrap();
    guard.create_project(&name, &color)
}

#[tauri::command]
fn set_project_archived(
    db: State<'_, Mutex<Database>>,
    id: i64,
    archived: bool,
) -> Result<(), String> {
    let guard = db.lock().unwrap();
    guard.set_project_archived(id, archived)
}

#[tauri::command]
fn set_project_color(
    db: State<'_, Mutex<Database>>,
    runtime: State<'_, RuntimeController>,
    id: i64,
    color: String,
) -> Result<(), String> {
    let cached = {
        let guard = db.lock().unwrap();
        guard.set_project_color(id, &color)?;
        guard.get_cached_active_session()?
    };
    // The cached session carries its project's color.
    runtime.set_active(cached);
    Ok(())
}

/// Start a timer, optionally as of an earlier `started_at` (RFC3339) for when
/// the user forgot to start it.
#[tauri::command]
fn start_task(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
    project_id: i64,
    task: String,
    started_at: Option<String>,
) -> Result<ActiveSession, String> {
    let now = Local::now();
    let started_at = match started_at {
        Some(ts) => parse_user_time(&ts)?,
        None => now,
    };
    let (session, cached) = {
        let guard = db.lock().unwrap();
        let session = guard.start_task_from(project_id, &task, started_at, now)?;
        let cached = guard.get_cached_active_session().ok().flatten();
        (session, cached)
    };
    apply_active(&app, cached);
    tray::hide_popover(&app);
    Ok(session)
}

#[tauri::command]
fn toggle_pause(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
) -> Result<Option<ActiveSession>, String> {
    let (session, cached) = {
        let guard = db.lock().unwrap();
        let session = guard.toggle_pause()?;
        let cached = guard.get_cached_active_session().ok().flatten();
        (session, cached)
    };
    apply_active(&app, cached);
    Ok(session)
}

/// Override when the active timer started (RFC3339 timestamp).
#[tauri::command]
fn set_start_time(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
    started_at: String,
) -> Result<Option<ActiveSession>, String> {
    let started_at = parse_user_time(&started_at)?;
    let (session, cached) = {
        let guard = db.lock().unwrap();
        let session = guard.set_active_start_at(started_at, Local::now())?;
        let cached = guard.get_cached_active_session().ok().flatten();
        (session, cached)
    };
    apply_active(&app, cached);
    Ok(session)
}

/// Finish the active timer, optionally as of an earlier `ended_at` (RFC3339)
/// for when the user forgot to stop it.
#[tauri::command]
fn finish_task(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
    ended_at: Option<String>,
) -> Result<Option<TimeEntry>, String> {
    let now = Local::now();
    let ended_at = match ended_at {
        Some(ts) => parse_user_time(&ts)?,
        None => now,
    };
    let entry = {
        let guard = db.lock().unwrap();
        guard.finish_task_ending_at(ended_at, now)?
    };
    apply_active(&app, None);
    Ok(entry)
}

#[tauri::command]
fn discard_task(app: AppHandle, db: State<'_, Mutex<Database>>) -> Result<(), String> {
    {
        let guard = db.lock().unwrap();
        guard.discard_task()?;
    }
    apply_active(&app, None);
    Ok(())
}

/// Log a full session after the fact (RFC3339 timestamps).
#[tauri::command]
fn add_entry(
    db: State<'_, Mutex<Database>>,
    project_id: i64,
    task: String,
    started_at: String,
    ended_at: String,
) -> Result<TimeEntry, String> {
    let started_at = parse_user_time(&started_at)?;
    let ended_at = parse_user_time(&ended_at)?;
    let guard = db.lock().unwrap();
    guard.add_entry(project_id, &task, started_at, ended_at, Local::now())
}

/// Change the start and end of a logged session (RFC3339 timestamps).
#[tauri::command]
fn update_entry_times(
    db: State<'_, Mutex<Database>>,
    id: i64,
    started_at: String,
    ended_at: String,
) -> Result<TimeEntry, String> {
    let started_at = parse_user_time(&started_at)?;
    let ended_at = parse_user_time(&ended_at)?;
    let guard = db.lock().unwrap();
    guard.update_entry_times(id, started_at, ended_at, Local::now())
}

#[tauri::command]
fn delete_entry(db: State<'_, Mutex<Database>>, id: i64) -> Result<(), String> {
    let guard = db.lock().unwrap();
    guard.delete_entry(id)
}

#[tauri::command]
fn get_daily_report(db: State<'_, Mutex<Database>>, date: String) -> Result<Report, String> {
    let guard = db.lock().unwrap();
    guard.get_daily_report(&date)
}

#[tauri::command]
fn get_weekly_report(db: State<'_, Mutex<Database>>, date: String) -> Result<Report, String> {
    let guard = db.lock().unwrap();
    guard.get_weekly_report(&date)
}

#[tauri::command]
fn hide_window(app: AppHandle) {
    tray::hide_popover(&app);
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

fn reclaim_process_memory(app: &AppHandle) {
    if let Ok(guard) = app.state::<Mutex<Database>>().lock() {
        guard.shrink_memory();
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // Return freed glibc heap arenas immediately to the OS after WebView teardown.
        unsafe {
            malloc_trim(0);
        }
    }
}

fn destroy_idle_webview(app: &AppHandle) {
    let runtime = app.state::<RuntimeController>();
    let popover = app.state::<Mutex<PopoverState>>();
    let can_destroy = !runtime.is_window_visible() && !popover.lock().unwrap().creating;
    if can_destroy {
        if let Some(window) = app.get_webview_window("main") {
            if !window.is_visible().unwrap_or(false) {
                let _ = window.destroy();
            }
        }
    }
    reclaim_process_memory(app);
}

fn spawn_scheduler(app: AppHandle) {
    let policy = SchedulerPolicy::current_platform();
    std::thread::spawn(move || {
        let runtime = app.state::<RuntimeController>();
        loop {
            let (should_destroy, tick_snapshot, emit_to_window, update_tray) = {
                let mut state = runtime.state.lock().unwrap();
                loop {
                    if state.shutdown {
                        return;
                    }
                    let now_mono = Instant::now();
                    if state.is_webview_destroy_due(now_mono) {
                        state.mark_window_destroyed();
                        break (true, None, false, false);
                    }
                    match state.next_wait_now(policy, now_mono) {
                        None => {
                            // Completely idle / parked: 0 wakeups, 0% CPU.
                            state = runtime.cvar.wait(state).unwrap();
                        }
                        Some(wait) => {
                            let (guard, timeout_res) =
                                runtime.cvar.wait_timeout(state, wait).unwrap();
                            state = guard;
                            if state.shutdown {
                                return;
                            }
                            let now_mono = Instant::now();
                            if state.is_webview_destroy_due(now_mono) {
                                state.mark_window_destroyed();
                                break (true, None, false, false);
                            }
                            if timeout_res.timed_out() && state.needs_tick(policy) {
                                let snap = state
                                    .active
                                    .as_ref()
                                    .map(CachedActiveSession::to_active_session_now);
                                let visible = state.window_visible;
                                let tray_needs_tick = match policy {
                                    SchedulerPolicy::ContinuousTrayTitle => true,
                                    SchedulerPolicy::OnDemandOnly => state.tray_hovered,
                                };
                                break (false, snap, visible, tray_needs_tick);
                            }
                        }
                    }
                }
            };

            if should_destroy {
                destroy_idle_webview(&app);
                continue;
            }

            if let Some(ref session) = tick_snapshot {
                if update_tray {
                    tray::sync_tray_tick(&app, session);
                }
                if emit_to_window {
                    let _ = app.emit_to("main", "timer-tick", session.elapsed_secs);
                }
            }
        }
    });
}

pub fn run() {
    let builder = tauri::Builder::default();
    // Linux sends reminders straight over D-Bus (see activity.rs).
    #[cfg(not(target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_notification::init());

    let app = builder
        .setup(|app| {
            // Keep Timea as a menu bar accessory on macOS (no Dock icon).
            #[cfg(target_os = "macos")]
            {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }

            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("failed to resolve app data dir: {e}"))?;
            let db_path = data_dir.join("timea.db");
            let database = Database::open(&db_path)?;
            let initial_cached = database.get_cached_active_session().ok().flatten();
            let initial_session = initial_cached
                .as_ref()
                .map(CachedActiveSession::to_active_session_now);
            database.shrink_memory();

            app.manage(Mutex::new(database));
            app.manage(RuntimeController::new(initial_cached));
            app.manage(TraySyncState::default());
            app.manage(Mutex::new(PopoverState::default()));
            app.manage(ActivityState::default());

            tray::setup_tray(app.handle(), initial_session.as_ref())?;
            spawn_scheduler(app.handle().clone());
            activity::spawn(app.handle().clone());

            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                tray::hide_popover(window.app_handle());
            }
            WindowEvent::Focused(false)
                if window.is_visible().unwrap_or(false)
                    && tray::should_hide_on_blur(window.app_handle()) =>
            {
                tray::hide_popover(window.app_handle());
            }
            WindowEvent::Destroyed => {
                tray::on_window_destroyed(window.app_handle());
                window
                    .app_handle()
                    .state::<RuntimeController>()
                    .set_window_destroyed();
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            popover_boot,
            popover_ready,
            get_state,
            create_project,
            set_project_archived,
            set_project_color,
            start_task,
            toggle_pause,
            set_start_time,
            finish_task,
            discard_task,
            add_entry,
            update_entry_times,
            delete_entry,
            get_daily_report,
            get_weekly_report,
            hide_window,
            quit_app,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Timea");

    app.run(|app_handle, event| {
        if let RunEvent::ExitRequested { api, code, .. } = event {
            // Destroying the idle popover WebView closes the last window and fires
            // ExitRequested with code == None. Keep the tray app alive unless the
            // user explicitly quit via app.exit(...) (code.is_some()).
            if code.is_none() {
                api.prevent_exit();
            } else {
                app_handle.state::<RuntimeController>().shutdown();
            }
        }
    });
}
