// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autofind;
mod binds;
mod commands;
mod finder;
mod inspect;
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
            binds::spawn(app.clone(), tauri_app.handle().clone());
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
            commands::ignore_results,
            commands::cancel_scan,
            commands::scan_progress,
            commands::results,
            commands::list_add,
            commands::list_add_manual,
            commands::list_add_neighbour,
            commands::list_entries,
            commands::list_edit,
            commands::list_set_group,
            commands::list_remove,
            commands::list_set_value,
            commands::list_freeze,
            commands::list_copy,
            commands::list_copy_results,
            commands::list_paste,
            commands::list_refind,
            inspect::memory_view,
            inspect::watch_start,
            inspect::watch_state,
            inspect::watch_stop,
            binds::get_binds,
            binds::set_binds,
            binds::set_bind_on,
            binds::get_fly,
            binds::set_fly,
            binds::set_fly_on,
            autofind::auto_find_start,
            autofind::auto_find_stop,
            keys::set_hotkeys,
            keys::start_auto,
            keys::stop_auto,
            finder::pointer_start,
            finder::pointer_running,
            finder::pointer_cancel,
            finder::pointer_jobs,
            finder::pointer_check,
            finder::pointer_confirm,
            finder::pointer_undo,
            finder::pointer_list,
            finder::pointer_add,
        ])
        .build(tauri::generate_context!())
        .expect("failed to start the application")
        .run(move |_, event| {
            // The process exits without dropping state, so delete scan files here.
            if let tauri::RunEvent::Exit = event {
                on_exit.progress.cancel.store(true, Ordering::Relaxed);
                on_exit.autofind.cancel();
                on_exit
                    .finder
                    .progress
                    .cancel
                    .store(true, Ordering::Relaxed);
                *state::lock(&on_exit.scanner) = None;
                // Detach from the game cleanly.
                *state::lock(&on_exit.debugger) = None;
            }
        });
}
