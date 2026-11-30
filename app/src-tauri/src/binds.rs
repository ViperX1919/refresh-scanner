//! Runs the user's keybinds while the game is focused. The keys still reach the
//! game as usual.

use crate::state::{lock, App, List};
use engine::binds::Group;
use engine::input::{foreground_pid, is_down};
use serde::Serialize;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

const POLL: Duration = Duration::from_millis(8);
/// Longest step counted at once, so a stall never causes a jump.
const MAX_STEP: Duration = Duration::from_millis(50);

pub fn spawn(app: Arc<App>, handle: AppHandle) {
    std::thread::spawn(move || {
        let mut last = Instant::now();
        // Listing modules is slow in big games, so refresh it once a second.
        let mut modules = Vec::new();
        let mut listed: Option<(u64, Instant)> = None;
        loop {
            std::thread::sleep(POLL);
            let seconds = last.elapsed().min(MAX_STEP).as_secs_f64();
            last = Instant::now();
            let Ok(process) = app.process() else { continue };
            if lock(&app.list).table.groups.is_empty() {
                continue;
            }
            if foreground_pid() != process.pid || !process.is_alive() {
                lock(&app.list).runner.release();
                continue;
            }
            if listed
                .is_none_or(|(s, at)| s != process.session || at.elapsed() > Duration::from_secs(1))
            {
                let Ok(fresh) = process.modules() else {
                    continue;
                };
                modules = fresh;
                listed = Some((process.session, Instant::now()));
            }
            let mut list = lock(&app.list);
            let List {
                table,
                frozen,
                runner,
                ..
            } = &mut *list;
            if runner.tick(&process, &modules, table, frozen, seconds, is_down) {
                let _ = handle.emit("binds-on", runner.on());
            }
        }
    });
}

#[derive(Serialize)]
pub struct BindState {
    groups: Vec<Group>,
    on: Vec<u64>,
}

fn state_of(list: &List) -> BindState {
    BindState {
        groups: list.table.groups.clone(),
        on: list.runner.on(),
    }
}

#[tauri::command]
pub fn get_binds(app: State<Arc<App>>) -> BindState {
    state_of(&lock(&app.list))
}

/// Replaces every group. New ones come in with id 0 and get one here.
#[tauri::command]
pub fn set_binds(app: State<Arc<App>>, groups: Vec<Group>) -> Result<BindState, String> {
    let mut list = lock(&app.list);
    let path = list.path.clone().ok_or("Attach to a process first")?;
    list.table.set_groups(groups);
    for id in list.runner.on() {
        if !list.table.groups.iter().any(|g| g.id == id) {
            list.runner.set_on(id, false);
        }
    }
    list.table.save(&path)?;
    Ok(state_of(&list))
}

#[tauri::command]
pub fn set_bind_on(app: State<Arc<App>>, id: u64, on: bool) -> Vec<u64> {
    let mut list = lock(&app.list);
    list.runner.set_on(id, on);
    list.runner.on()
}
