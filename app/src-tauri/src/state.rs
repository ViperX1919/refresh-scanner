//! Shared application state.
//!
//! Lock order, to avoid deadlocks: scanner, then process, then table.

use crate::autofind::AutoFind;
use crate::finder::Finder;
use crate::keys::Controls;
use engine::binds::Runner;
use engine::fly::Flyer;
use engine::table::{Entry, Table};
use engine::{Hit, Process, Progress, Scanner, SortBy};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A mutex that stays usable if a thread panicked while holding it.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Default)]
pub struct List {
    pub table: Table,
    /// Where the table is saved; `None` until a process is attached.
    pub path: Option<PathBuf>,
    /// Entry id to the bytes being held. Never saved to disk, and cleared on
    /// attach, so nothing is written into a new process without being asked.
    pub frozen: HashMap<u64, Vec<u8>>,
    /// Which keybind groups are on. Cleared on attach too.
    pub runner: Runner,
    /// Whether flying is on. Cleared on attach too.
    pub flyer: Flyer,
    /// When the surroundings of the saved values were last looked at.
    pub watched: Option<std::time::Instant>,
    /// Entries copied with Ctrl+C, ready to paste.
    pub copied: Vec<Entry>,
}

/// The results in the order last asked for, so pages stay put while values move.
pub struct Sorted {
    pub key: (u64, SortBy, bool),
    pub hits: Vec<Hit>,
}

pub struct App {
    pub data_dir: PathBuf,
    pub process: Mutex<Option<Arc<Process>>>,
    pub scanner: Mutex<Option<Scanner>>,
    pub sorted: Mutex<Option<Sorted>>,
    pub progress: Progress,
    pub list: Mutex<List>,
    pub controls: Controls,
    pub finder: Finder,
    pub autofind: AutoFind,
    /// The "what writes this" watch, if one is running.
    pub debugger: Mutex<Option<engine::debug::Watcher>>,
}

/// `data/` at the project root when run from the build folder, else next to the exe.
fn data_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let root = exe.ancestors().skip(1).find(|dir| {
        std::fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|t| t.contains("[workspace]"))
    });
    root.or_else(|| exe.parent())
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("data")
}

impl App {
    pub fn new() -> Self {
        let data_dir = data_dir();
        engine::scan::clean_scan_files(&data_dir.join("scans"));
        Self {
            data_dir,
            process: Mutex::new(None),
            scanner: Mutex::new(None),
            sorted: Mutex::new(None),
            progress: Progress::default(),
            list: Mutex::new(List::default()),
            controls: Controls::default(),
            finder: Finder::default(),
            autofind: AutoFind::default(),
            debugger: Mutex::new(None),
        }
    }

    pub fn process(&self) -> Result<Arc<Process>, String> {
        lock(&self.process)
            .clone()
            .ok_or_else(|| "Attach to a process first".into())
    }
}

/// Rewrites frozen values about 20 times a second.
pub fn spawn_freezer(app: Arc<App>) {
    std::thread::spawn(move || {
        // Listing modules is slow in big games, so refresh it once a second.
        let mut modules = Vec::new();
        let mut listed: Option<(u64, Instant)> = None;
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let Ok(process) = app.process() else { continue };
            let list = lock(&app.list);
            if list.frozen.is_empty() || !process.is_alive() {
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
            for (id, bytes) in &list.frozen {
                let address = list
                    .table
                    .get(*id)
                    .and_then(|e| e.resolve(&process, &modules));
                if let Some(address) = address {
                    // A failed write shows up as a changing value in the list.
                    let _ = process.write(address, bytes);
                }
            }
        }
    });
}
