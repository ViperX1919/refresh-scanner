// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod keys;
mod state;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::Manager;

fn main() {
    let app = Arc::new(state::App::new());
    state::spawn_freezer(app.clone());
    let on_exit = app.clone();
    tauri::Builder::default()
        .manage(app)
        .setup(|tauri_app| {
            let app = tauri_app.state::<Arc<state::App>>().inner().clone();
            keys::spawn_watcher(app, tauri_app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_processes,
            commands::status,
            commands::attach,
            commands::detach,
            commands::first_scan,
            commands::next_scan,
            commands::new_scan,
            commands::cancel_scan,
            commands::scan_progress,
            commands::results,
            commands::list_add,
            commands::list_add_manual,
            commands::list_entries,
            commands::list_edit,
            commands::list_set_group,
            commands::list_remove,
            commands::list_set_value,
            commands::list_freeze,
            keys::set_hotkeys,
            keys::start_auto,
            keys::stop_auto,
        ])
        .build(tauri::generate_context!())
        .expect("failed to start the application")
        .run(move |_, event| {
            // The process exits without dropping state, so delete scan files here.
            if let tauri::RunEvent::Exit = event {
                on_exit.progress.cancel.store(true, Ordering::Relaxed);
                *state::lock(&on_exit.scanner) = None;
            }
        });
}
