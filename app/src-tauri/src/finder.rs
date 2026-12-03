//! The pointer finder. One search per saved address, kept beside that game's
//! saved list as `pointer-<id>.json`, so there is nothing to name or save.

use crate::state::{lock, App, List};
use engine::pointer::Job;
use engine::table::{Entry, Location};
use engine::{Process, Progress};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use tauri::State;

type Shared<'a> = State<'a, Arc<App>>;
type Result<T> = std::result::Result<T, String>;

/// Addresses offered to the user in one check.
const SHOWN: usize = 100;

#[derive(Default)]
pub struct Finder {
    pub progress: Progress,
    /// The entry being searched for, and what the search is doing.
    running: Mutex<Option<(u64, String)>>,
    /// Searches already read from disk, by file. Shared out, so that a slow
    /// check holds no lock.
    jobs: Mutex<HashMap<PathBuf, Arc<Job>>>,
}

fn job_file(table: &Path, id: u64) -> PathBuf {
    table.with_file_name(format!("pointer-{id}.json"))
}

/// Where the current game's table is, and a copy of one of its entries.
fn entry_of(list: &List, id: u64) -> Result<(PathBuf, Entry)> {
    let table = list.path.clone().ok_or("Attach to a process first")?;
    let entry = list.table.get(id).ok_or("That entry is gone")?.clone();
    Ok((table, entry))
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    id: u64,
    name: String,
    /// Pointers still possible.
    candidates: usize,
    /// Checks passed, and restarts of the game among them.
    checks: usize,
    restarts: usize,
    /// The game has been restarted since the last check.
    new_run: bool,
    /// The best pointer so far.
    best: String,
    backups: usize,
}

fn view(job: &Job, entry: &Entry, process: &Process) -> View {
    let best = job.best();
    View {
        id: entry.id,
        name: entry.name.clone(),
        candidates: job.len(),
        checks: job.checks(),
        restarts: job.restarts(),
        new_run: job.is_new_run(process),
        best: best.first().map(|l| l.describe()).unwrap_or_default(),
        backups: best.len().saturating_sub(1),
    }
}

impl Finder {
    /// The saved search at `path`, if there is one.
    fn get(&self, path: &Path) -> Result<Option<Arc<Job>>> {
        let mut jobs = lock(&self.jobs);
        if !jobs.contains_key(path) {
            let Some(job) = Job::load(path)? else {
                return Ok(None);
            };
            jobs.insert(path.to_path_buf(), Arc::new(job));
        }
        Ok(jobs.get(path).cloned())
    }

    /// Drops the searches belonging to removed entries.
    pub fn remove(&self, table: &Path, ids: &[u64]) {
        let mut jobs = lock(&self.jobs);
        for &id in ids {
            let path = job_file(table, id);
            jobs.remove(&path);
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Changes a saved entry, as long as the same game is still attached.
fn update_entry(app: &App, table: &Path, id: u64, change: impl FnOnce(&mut Entry)) -> Result<()> {
    let mut list = lock(&app.list);
    if list.path.as_deref() != Some(table) {
        return Ok(());
    }
    if let Some(entry) = list.table.get_mut(id) {
        change(entry);
        list.table.save(table)?;
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    app: Shared<'_>,
    work: impl FnOnce(&App) -> Result<T> + Send + 'static,
) -> Result<T> {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || work(&app))
        .await
        .map_err(|e| format!("Background task failed: {e}"))?
}

/// Searches for pointers to a saved address, replacing any earlier search.
#[tauri::command]
pub async fn pointer_start(app: Shared<'_>, id: u64) -> Result<()> {
    blocking(app, move |app| {
        let process = app.process()?;
        let (table, entry) = entry_of(&lock(&app.list), id)?;
        if matches!(entry.location, Location::Module { .. }) {
            return Err(
                "This address is part of the game's fixed data: it already survives restarts."
                    .into(),
            );
        }
        let target = entry
            .resolve(&process, &process.modules()?)
            .filter(|&a| process.read_bytes(a, entry.length).is_some())
            .ok_or("This address is not valid in the running game. Find the value again first.")?;
        {
            let mut running = lock(&app.finder.running);
            if running.is_some() {
                return Err("A pointer search is already running".into());
            }
            app.finder.progress.reset();
            *running = Some((id, String::new()));
        }
        // Searching again must not forget where the entry started out.
        let path = job_file(&table, id);
        let original = app
            .finder
            .get(&path)
            .ok()
            .flatten()
            .map_or_else(|| entry.location.clone(), |job| job.original().clone());
        let found = Job::search(&process, original, target, &app.finder.progress, |phase| {
            if let Some(running) = lock(&app.finder.running).as_mut() {
                running.1 = phase.into();
            }
        });
        let result = found.and_then(|job| {
            // Removed while searching: nothing to keep.
            let gone = {
                let list = lock(&app.list);
                list.path.as_deref() == Some(table.as_path()) && list.table.get(id).is_none()
            };
            if gone {
                return Ok(());
            }
            job.save(&path)?;
            // Until the first check the entry keeps pointing where it did.
            update_entry(app, &table, id, |e| job.apply(e))?;
            lock(&app.finder.jobs).insert(path.clone(), Arc::new(job));
            Ok(())
        });
        *lock(&app.finder.running) = None;
        result
    })
    .await
}

#[derive(Serialize)]
pub struct Running {
    id: u64,
    phase: String,
    /// Of the current phase, 0 to 1.
    fraction: f64,
}

#[tauri::command]
pub fn pointer_running(app: Shared) -> Option<Running> {
    let (id, phase) = lock(&app.finder.running).clone()?;
    let progress = &app.finder.progress;
    let total = progress.total.load(Relaxed).max(1);
    Some(Running {
        id,
        phase,
        fraction: (progress.done.load(Relaxed) as f64 / total as f64).min(1.0),
    })
}

#[tauri::command]
pub fn pointer_cancel(app: Shared) {
    app.finder.progress.cancel.store(true, Relaxed);
}

/// Every search saved for the attached game.
#[tauri::command]
pub async fn pointer_jobs(app: Shared<'_>) -> Result<Vec<View>> {
    blocking(app, |app| {
        let Ok(process) = app.process() else {
            return Ok(Vec::new());
        };
        let (table, entries) = {
            let list = lock(&app.list);
            let Some(table) = list.path.clone() else {
                return Ok(Vec::new());
            };
            (table, list.table.entries.clone())
        };
        let mut views = Vec::new();
        for entry in &entries {
            if let Some(job) = app.finder.get(&job_file(&table, entry.id))? {
                views.push(view(&job, entry, &process));
            }
        }
        Ok(views)
    })
    .await
}

#[derive(Serialize)]
pub struct Choice {
    address: String,
    /// How many of the remaining pointers lead here.
    pointers: usize,
    value: String,
}

/// Where the remaining pointers lead right now, most agreed on first.
#[tauri::command]
pub async fn pointer_check(app: Shared<'_>, id: u64) -> Result<Vec<Choice>> {
    blocking(app, move |app| {
        let process = app.process()?;
        if !process.is_alive() {
            return Err("The program has closed".into());
        }
        let (table, entry) = entry_of(&lock(&app.list), id)?;
        let clusters = app
            .finder
            .get(&job_file(&table, id))?
            .ok_or("There is no pointer search for this address")?
            .clusters(&process, entry.length, SHOWN)?;
        Ok(clusters
            .into_iter()
            .map(|c| Choice {
                address: format!("{:X}", c.address),
                pointers: c.pointers,
                value: process
                    .read_bytes(c.address, entry.length)
                    .map_or_else(|| "??".into(), |b| entry.value_type.format(&b)),
            })
            .collect())
    })
    .await
}

#[derive(Serialize)]
pub struct PointerRow {
    location: Location,
    text: String,
    /// Pointers followed to reach the value.
    jumps: usize,
    value: String,
    /// Leads where most of this page does.
    agrees: bool,
}

#[derive(Serialize)]
pub struct PointerPage {
    total: usize,
    rows: Vec<PointerRow>,
}

/// The remaining pointers themselves, best first, to choose from.
#[tauri::command]
pub async fn pointer_list(
    app: Shared<'_>,
    id: u64,
    offset: usize,
    limit: usize,
) -> Result<PointerPage> {
    blocking(app, move |app| {
        let process = app.process()?;
        let (table, entry) = entry_of(&lock(&app.list), id)?;
        let job = app
            .finder
            .get(&job_file(&table, id))?
            .ok_or("There is no pointer search for this address")?;
        let modules = process.modules()?;
        let found: Vec<_> = job
            .locations(offset, limit.min(500))
            .into_iter()
            .map(|location| {
                let address = location.resolve(&process, &modules);
                (location, address)
            })
            .collect();
        let mut counts = HashMap::new();
        for address in found.iter().filter_map(|f| f.1) {
            *counts.entry(address).or_insert(0usize) += 1;
        }
        let usual = counts.into_iter().max_by_key(|c| c.1).map(|c| c.0);
        let rows = found
            .into_iter()
            .map(|(location, address)| PointerRow {
                text: location.describe(),
                jumps: match &location {
                    Location::Pointer { offsets, .. } => offsets.len(),
                    _ => 0,
                },
                value: address
                    .and_then(|a| process.read_bytes(a, entry.length))
                    .map_or_else(|| "??".into(), |b| entry.value_type.format(&b)),
                agrees: address.is_some() && address == usual,
                location,
            })
            .collect();
        Ok(PointerPage {
            total: job.len(),
            rows,
        })
    })
    .await
}

/// Adds chosen pointers to the saved list as values of their own, named after
/// the one searched for. Returns their ids.
#[tauri::command]
pub async fn pointer_add(app: Shared<'_>, id: u64, locations: Vec<Location>) -> Result<Vec<u64>> {
    blocking(app, move |app| {
        let mut list = lock(&app.list);
        let (table, source) = entry_of(&list, id)?;
        let ids = locations
            .into_iter()
            .map(|location| {
                list.table.add(Entry {
                    id: 0,
                    name: format!("{} pointer", source.name),
                    location,
                    backups: Vec::new(),
                    surround: None,
                    ..source.clone()
                })
            })
            .collect();
        list.table.save(&table)?;
        Ok(ids)
    })
    .await
}

/// Changes a search, saves it, and points the entry through what is left.
fn change_job(app: &App, id: u64, change: impl FnOnce(&mut Job) -> Result<()>) -> Result<()> {
    let (table, mut entry) = entry_of(&lock(&app.list), id)?;
    let path = job_file(&table, id);
    let mut job = app
        .finder
        .get(&path)?
        .ok_or("There is no pointer search for this address")?;
    // A copy is changed, if a check is still reading the old one.
    let changed = Arc::make_mut(&mut job);
    change(changed)?;
    changed.save(&path)?;
    changed.apply(&mut entry);
    lock(&app.finder.jobs).insert(path, job);
    update_entry(app, &table, id, |e| {
        e.location = entry.location;
        e.backups = entry.backups;
    })
}

/// The value really is at `address`: keep only the pointers leading there.
#[tauri::command]
pub async fn pointer_confirm(app: Shared<'_>, id: u64, address: String) -> Result<()> {
    blocking(app, move |app| {
        let process = app.process()?;
        if !process.is_alive() {
            return Err("The program has closed".into());
        }
        let text = address
            .trim()
            .trim_start_matches("0x")
            .trim_start_matches("0X");
        let address =
            u64::from_str_radix(text, 16).map_err(|_| format!("'{text}' is not a hex address"))?;
        change_job(app, id, |job| job.confirm(&process, address))
    })
    .await
}

#[tauri::command]
pub async fn pointer_undo(app: Shared<'_>, id: u64) -> Result<()> {
    blocking(app, move |app| {
        change_job(app, id, |job| {
            if job.undo() {
                Ok(())
            } else {
                Err("There is nothing to undo".into())
            }
        })
    })
    .await
}
