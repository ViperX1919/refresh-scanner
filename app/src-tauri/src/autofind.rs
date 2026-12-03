//! Runs Auto find, moving the mouse and keys only while the game is focused.

use crate::state::{lock, App};
use engine::autofind::{find, Found, Hands, Walk};
use engine::input::{is_down, move_mouse, Key, Press};
use engine::{Process, Progress};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

const ESCAPE: u16 = 0x1B;
/// How long a movement key is held for one walk.
const WALK: Duration = Duration::from_millis(300);
/// Time for the camera and character to stop moving.
const REST: Duration = Duration::from_millis(700);
/// How long to wait for the user to click into the game.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct AutoFind {
    running: AtomicBool,
    pub stop: AtomicBool,
    pub progress: Progress,
}

impl AutoFind {
    pub fn cancel(&self) {
        self.stop.store(true, SeqCst);
        self.progress.cancel.store(true, SeqCst);
    }
}

#[derive(Clone, Serialize)]
struct Event {
    message: String,
    done: bool,
    /// Something was found and saved.
    saved: bool,
}

struct Player {
    app: Arc<App>,
    process: Arc<Process>,
    /// Forward, back, left, right.
    keys: [u16; 4],
}

impl Player {
    fn check(&self) -> Result<(), String> {
        if self.app.autofind.stop.load(SeqCst) {
            return Err("Stopped".into());
        }
        if is_down(ESCAPE) {
            return Err("Stopped with Escape".into());
        }
        if !self.process.is_alive() {
            return Err("The game has closed".into());
        }
        if !self.process.has_focus() {
            return Err("Stopped, as the game lost focus".into());
        }
        Ok(())
    }

    fn pause(&self, time: Duration) -> Result<(), String> {
        let until = Instant::now() + time;
        while Instant::now() < until {
            self.check()?;
            sleep(Duration::from_millis(10));
        }
        self.check()
    }
}

impl Hands for Player {
    fn look(&mut self, mut dx: i32, mut dy: i32) -> Result<(), String> {
        // In small pieces, as a hand would move; games may limit one jump.
        while dx != 0 || dy != 0 {
            self.check()?;
            let step = (dx.clamp(-40, 40), dy.clamp(-40, 40));
            move_mouse(step.0, step.1);
            dx -= step.0;
            dy -= step.1;
            sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    fn walk(&mut self, way: Walk) -> Result<(), String> {
        let vk = self.keys[match way {
            Walk::Forward => 0,
            Walk::Back => 1,
            Walk::Left => 2,
            Walk::Right => 3,
        }];
        self.check()?;
        let _press = Press::new(Key {
            vk,
            ctrl: false,
            shift: false,
            alt: false,
        });
        self.pause(WALK)
    }

    fn rest(&mut self) -> Result<(), String> {
        self.pause(REST)
    }
}

/// Waits for the game to be focused, then a little for the user to let go.
fn wait_for_game(player: &Player) -> Result<(), String> {
    let until = Instant::now() + PATIENCE;
    while !player.process.has_focus() {
        if player.app.autofind.stop.load(SeqCst) {
            return Err("Stopped".into());
        }
        if Instant::now() > until {
            return Err("Gave up waiting for the game to be focused".into());
        }
        sleep(Duration::from_millis(100));
    }
    player.pause(Duration::from_secs(3))
}

/// Saves the findings, unless another game has been attached meanwhile.
fn save(app: &App, process: &Process, found: &Found) -> Result<(), String> {
    let modules = process.modules()?;
    let current = app.process()?;
    if current.session != process.session {
        return Ok(());
    }
    let mut list = lock(&app.list);
    let path = list.path.clone().ok_or("Attach to a process first")?;
    let changed = found.apply(&mut list.table, process.session, &modules);
    // A value held for the old address must not be written to the new one.
    list.frozen.retain(|id, _| !changed.contains(id));
    list.table.save(&path)
}

fn run(app: &Arc<App>, handle: &AppHandle, process: Arc<Process>) {
    let say = |message: String, done, saved| {
        let _ = handle.emit(
            "autofind",
            Event {
                message,
                done,
                saved,
            },
        );
    };
    let keys = {
        let fly = &lock(&app.list).table.fly;
        [
            (&fly.forward, 0x57),
            (&fly.back, 0x53),
            (&fly.left, 0x41),
            (&fly.right, 0x44),
        ]
        .map(|(key, usual)| key.as_ref().map_or(usual, |k| k.vk))
    };
    let mut player = Player {
        app: app.clone(),
        process: process.clone(),
        keys,
    };
    say(
        "Click into the game; it starts 3 seconds later".into(),
        false,
        false,
    );
    if let Err(problem) = wait_for_game(&player) {
        return say(problem, true, false);
    }
    let (found, problem) = find(
        &process,
        &app.data_dir.join("scans"),
        &app.autofind.progress,
        &mut player,
        &mut |message| say(message.into(), false, false),
    );
    let saved = !found.is_empty();
    let saving = if saved {
        save(app, &process, &found)
    } else {
        Ok(())
    };
    let message = match (problem, saving) {
        (_, Err(e)) => e,
        (Some(problem), _) if saved => format!("{problem}. The camera angle was saved"),
        (Some(problem), _) => problem,
        (None, _) => "Done: position and camera angle saved".into(),
    };
    say(message, true, saved);
}

#[tauri::command]
pub fn auto_find_start(app: State<Arc<App>>, handle: AppHandle) -> Result<(), String> {
    let app = app.inner().clone();
    let process = app.process()?;
    if app.autofind.running.swap(true, SeqCst) {
        return Err("Auto find is already running".into());
    }
    // The keys it presses must not set off anything else.
    crate::keys::stop(&app);
    {
        let mut list = lock(&app.list);
        list.flyer.set_on(false);
        for id in list.runner.on() {
            list.runner.set_on(id, false);
        }
    }
    let _ = handle.emit("binds-on", Vec::<u64>::new());
    let _ = handle.emit("fly-on", false);
    app.autofind.stop.store(false, SeqCst);
    std::thread::spawn(move || {
        run(&app, &handle, process);
        app.autofind.running.store(false, SeqCst);
    });
    Ok(())
}

#[tauri::command]
pub fn auto_find_stop(app: State<Arc<App>>) {
    app.autofind.cancel();
}
