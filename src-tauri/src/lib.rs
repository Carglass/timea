mod tray;

use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use timea_core::{ActiveSession, AppStateSnapshot, Database, Project, Report, TimeEntry, TimerStatus};

use crate::tray::{should_hide_on_blur, sync_tray, TraySyncState};

#[tauri::command]
fn get_state(db: State<'_, Mutex<Database>>) -> Result<AppStateSnapshot, String> {
    let guard = db.lock().unwrap();
    guard.get_snapshot()
}

#[tauri::command]
fn create_project(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
    name: String,
    color: String,
) -> Result<Project, String> {
    let project = {
        let guard = db.lock().unwrap();
        guard.create_project(&name, &color)?
    };
    let _ = app.emit("state-changed", ());
    Ok(project)
}

#[tauri::command]
fn set_project_archived(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
    id: i64,
    archived: bool,
) -> Result<(), String> {
    {
        let guard = db.lock().unwrap();
        guard.set_project_archived(id, archived)?;
    }
    let _ = app.emit("state-changed", ());
    Ok(())
}

#[tauri::command]
fn start_task(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
    project_id: i64,
    task: String,
) -> Result<ActiveSession, String> {
    let session = {
        let guard = db.lock().unwrap();
        guard.start_task(project_id, &task)?
    };
    sync_tray(&app, Some(&session));
    let _ = app.emit("state-changed", ());
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    Ok(session)
}

#[tauri::command]
fn toggle_pause(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
) -> Result<Option<ActiveSession>, String> {
    let session = {
        let guard = db.lock().unwrap();
        guard.toggle_pause()?
    };
    sync_tray(&app, session.as_ref());
    let _ = app.emit("state-changed", ());
    Ok(session)
}

#[tauri::command]
fn finish_task(
    app: AppHandle,
    db: State<'_, Mutex<Database>>,
) -> Result<Option<TimeEntry>, String> {
    let entry = {
        let guard = db.lock().unwrap();
        guard.finish_task()?
    };
    sync_tray(&app, None);
    let _ = app.emit("state-changed", ());
    Ok(entry)
}

#[tauri::command]
fn discard_task(app: AppHandle, db: State<'_, Mutex<Database>>) -> Result<(), String> {
    {
        let guard = db.lock().unwrap();
        guard.discard_task()?;
    }
    sync_tray(&app, None);
    let _ = app.emit("state-changed", ());
    Ok(())
}

#[tauri::command]
fn delete_entry(app: AppHandle, db: State<'_, Mutex<Database>>, id: i64) -> Result<(), String> {
    {
        let guard = db.lock().unwrap();
        guard.delete_entry(id)?;
    }
    let _ = app.emit("state-changed", ());
    Ok(())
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
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

pub fn run() {
    tauri::Builder::default()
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
            let initial_session = database.get_active_session().ok().flatten();

            app.manage(Mutex::new(database));
            app.manage(TraySyncState::default());

            tray::setup_tray(app.handle(), initial_session.as_ref())?;

            // Background 1-second ticker keeps tray title/tooltip and open UI in sync.
            let tick_handle = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(1));
                let active = {
                    let db_state = tick_handle.state::<Mutex<Database>>();
                    let guard = db_state.lock().unwrap();
                    guard.get_active_session().ok().flatten()
                };

                if let Some(ref session) = active {
                    if session.status == TimerStatus::Running {
                        sync_tray(&tick_handle, Some(session));
                        let _ = tick_handle.emit("timer-tick", session);
                    }
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            WindowEvent::Focused(false) => {
                if should_hide_on_blur(window.app_handle()) {
                    let _ = window.hide();
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            create_project,
            set_project_archived,
            start_task,
            toggle_pause,
            finish_task,
            discard_task,
            delete_entry,
            get_daily_report,
            get_weekly_report,
            hide_window,
            quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Timea");
}
