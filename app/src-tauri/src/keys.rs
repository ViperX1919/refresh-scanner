//! Global hotkeys and auto scan. Keys are only watched while the game (or, for
//! hotkeys, this app) has focus, and are never taken away from the game.

use crate::state::{lock, App};
use engine::auto::{AutoScan, Direction, Movement, Outcome};
use engine::input::{foreground_pid, Key};
use engine::Compare;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

const POLL: Duration = Duration::from_millis(8);

#[derive(Clone, Deserialize)]
pub struct Hotkey {
    /// Passed back to the front end when the key is pressed.
    action: String,
    key: Key,
}

#[derive(Default)]
pub struct Controls {
    hotkeys: Mutex<Vec<Hotkey>>,
    /// The (value goes up, value goes down) keys while auto scan runs.
    auto_keys: Mutex<Option<(Key, Key)>>,
    movement: Mutex<Movement>,
    /// Bumped to stop the running auto scan.
    generation: AtomicU64,
}

/// Tells the front end about the auto scan.
#[derive(Clone, PartialEq, Serialize)]
struct AutoEvent {
    state: &'static str,
    direction: &'static str,
    count: u64,
    error: Option<String>,
}

pub fn spawn_watcher(app: Arc<App>, handle: AppHandle) {
    std::thread::spawn(move || {
        let mut held: Vec<String> = Vec::new();
        loop {
            std::thread::sleep(POLL);
            let game = lock(&app.process).as_ref().map(|p| p.pid);
            let focused = foreground_pid();
            let in_game = game == Some(focused);

            if let Some((up, down)) = *lock(&app.controls.auto_keys) {
                let direction = match (in_game, up.is_held(), down.is_held()) {
                    (false, _, _) | (true, true, true) => Direction::Paused,
                    (true, true, false) => Direction::Up,
                    (true, false, true) => Direction::Down,
                    (true, false, false) => Direction::Idle,
                };
                lock(&app.controls.movement).update(direction);
            }

            let hotkeys = lock(&app.controls.hotkeys).clone();
            if hotkeys.is_empty() || !(in_game || focused == std::process::id()) {
                held.clear();
                continue;
            }
            let pressed: Vec<String> = hotkeys
                .iter()
                .filter(|h| h.key.is_pressed())
                .map(|h| h.action.clone())
                .collect();
            // Fire once per press, not for as long as the key is held.
            for action in pressed.iter().filter(|a| !held.contains(a)) {
                let _ = handle.emit("hotkey", action);
            }
            held = pressed;
        }
    });
}

#[tauri::command]
pub fn set_hotkeys(app: State<Arc<App>>, hotkeys: Vec<Hotkey>) {
    *lock(&app.controls.hotkeys) = hotkeys;
}

/// Safe to call when nothing is running.
pub fn stop(app: &App) {
    app.controls.generation.fetch_add(1, SeqCst);
    if lock(&app.controls.auto_keys).take().is_some() {
        app.progress.cancel.store(true, SeqCst);
    }
}

#[tauri::command]
pub fn stop_auto(app: State<Arc<App>>) {
    stop(&app);
}

#[tauri::command]
pub async fn start_auto(
    app: State<'_, Arc<App>>,
    handle: AppHandle,
    up: Key,
    down: Key,
) -> Result<(), String> {
    let app = app.inner().clone();
    if up.vk == down.vk {
        return Err("Choose two different keys".into());
    }
    stop(&app);
    let numeric = lock(&app.scanner)
        .as_ref()
        .is_some_and(|s| s.value_type.is_numeric());
    if !numeric {
        return Err("Auto scan needs a first scan with a number type".into());
    }
    let generation = app.controls.generation.load(SeqCst);
    // Forget what happened before; the epoch keeps counting up.
    lock(&app.controls.movement).update(Direction::Paused);
    *lock(&app.controls.auto_keys) = Some((up, down));
    std::thread::spawn(move || run(&app, &handle, generation));
    Ok(())
}

fn run(app: &App, handle: &AppHandle, generation: u64) {
    let current = || app.controls.generation.load(SeqCst) == generation;
    let movement = || *lock(&app.controls.movement);
    let mut auto = AutoScan::default();
    let mut last_event = None;
    let mut count = 0;
    while current() {
        let result = {
            let mut guard = lock(&app.scanner);
            if !current() {
                break;
            }
            match (app.process(), guard.as_mut()) {
                (Ok(process), Some(scanner)) if process.is_alive() => {
                    app.progress.reset();
                    let result = auto.step(scanner, &process, &app.progress, movement);
                    count = scanner.count();
                    result
                }
                (Ok(_), Some(_)) => Err("The program has closed".into()),
                _ => Err("The scan was cleared".into()),
            }
        };
        if !current() {
            break;
        }
        let direction = match movement().direction {
            Direction::Idle => "idle",
            Direction::Up => "up",
            Direction::Down => "down",
            Direction::Paused => "paused",
        };
        let (state, pause) = match &result {
            Ok(Outcome::Waiting) => ("waiting", 30),
            Ok(Outcome::Refreshed) => ("refreshed", 150),
            Ok(Outcome::Interrupted) => ("interrupted", 30),
            Ok(Outcome::NothingMatched) => ("nothing", 300),
            Ok(Outcome::Narrowed(Compare::Unchanged)) => ("narrowed", 300),
            Ok(Outcome::Narrowed(_)) => ("narrowed", 150),
            Err(_) => ("stopped", 0),
        };
        let failed = result.is_err();
        let event = AutoEvent {
            state,
            direction,
            count,
            error: result.err(),
        };
        // "Waiting" repeats many times a second; only send changes.
        if state != "waiting" || last_event.as_ref() != Some(&event) {
            let _ = handle.emit("auto", &event);
        }
        last_event = Some(event);
        if failed {
            stop(app);
            break;
        }
        // Gives the value time to change, and lets the result list be read.
        std::thread::sleep(Duration::from_millis(pause));
    }
}
