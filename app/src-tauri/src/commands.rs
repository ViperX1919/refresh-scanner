//! Commands called by the web front end. Addresses cross the boundary as hex text.

use crate::keys;
use crate::state::{lock, App, List};
use engine::table::{Entry, Location, Table};
use engine::{Compare, Module, Process, ProcessInfo, ScanOptions, Scanner, ValueType};
use serde::Serialize;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, TryLockError};
use tauri::State;

type Shared<'a> = State<'a, Arc<App>>;
type Result<T> = std::result::Result<T, String>;

/// Longest text or byte value shown or stored in the list.
const MAX_LENGTH: usize = 512;

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| format!("Background task failed: {e}"))?
}

#[tauri::command]
pub async fn list_processes() -> Result<Vec<ProcessInfo>> {
    blocking(engine::process::list_processes).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pid: u32,
    name: String,
    alive: bool,
    pointer_size: u8,
}

fn status_of(p: &Process) -> Status {
    Status {
        pid: p.pid,
        name: p.name.clone(),
        alive: p.is_alive(),
        pointer_size: p.pointer_size,
    }
}

#[tauri::command]
pub fn status(app: Shared) -> Option<Status> {
    lock(&app.process).as_deref().map(status_of)
}

/// Switches target. Scan results belong to the old process, so they are dropped.
fn switch_to(app: &App, process: Option<Process>) -> Result<()> {
    let list = match &process {
        Some(p) => {
            let path = Table::path(&app.data_dir, &p.name);
            List {
                table: Table::load(&path)?,
                path: Some(path),
                ..List::default()
            }
        }
        None => List::default(),
    };
    keys::stop(app);
    app.progress.cancel.store(true, Relaxed);
    let mut scanner = lock(&app.scanner);
    *scanner = None;
    let mut current = lock(&app.process);
    *lock(&app.list) = list;
    *current = process.map(Arc::new);
    Ok(())
}

#[tauri::command]
pub async fn attach(app: Shared<'_>, pid: u32) -> Result<Status> {
    let app = app.inner().clone();
    blocking(move || {
        let process = Process::open(pid)?;
        let status = status_of(&process);
        switch_to(&app, Some(process))?;
        Ok(status)
    })
    .await
}

#[tauri::command]
pub async fn detach(app: Shared<'_>) -> Result<()> {
    let app = app.inner().clone();
    blocking(move || switch_to(&app, None)).await
}

#[derive(Serialize)]
pub struct ScanState {
    count: u64,
}

#[tauri::command]
pub async fn first_scan(
    app: Shared<'_>,
    value_type: ValueType,
    compare: Compare,
    options: ScanOptions,
) -> Result<ScanState> {
    let app = app.inner().clone();
    blocking(move || {
        let mut scanner = lock(&app.scanner);
        let process = app.process()?;
        app.progress.reset();
        // Free the old results first so their disk space is available.
        *scanner = None;
        let new = Scanner::first(
            &process,
            value_type,
            &compare,
            options,
            &app.data_dir.join("scans"),
            &app.progress,
        )?;
        let count = new.count();
        *scanner = Some(new);
        Ok(ScanState { count })
    })
    .await
}

#[tauri::command]
pub async fn next_scan(app: Shared<'_>, compare: Compare) -> Result<ScanState> {
    let app = app.inner().clone();
    blocking(move || {
        let mut scanner = lock(&app.scanner);
        let process = app.process()?;
        if !process.is_alive() {
            return Err("The program has closed".into());
        }
        let scanner = scanner.as_mut().ok_or("Run a first scan")?;
        app.progress.reset();
        scanner.next(&process, &compare, &app.progress)?;
        Ok(ScanState {
            count: scanner.count(),
        })
    })
    .await
}

#[tauri::command]
pub async fn new_scan(app: Shared<'_>) -> Result<()> {
    let app = app.inner().clone();
    blocking(move || {
        keys::stop(&app);
        *lock(&app.scanner) = None;
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn cancel_scan(app: Shared) {
    app.progress.cancel.store(true, Relaxed);
}

/// Fraction of the running scan that is done.
#[tauri::command]
pub fn scan_progress(app: Shared) -> f64 {
    let total = app.progress.total.load(Relaxed);
    if total == 0 {
        return 0.0;
    }
    (app.progress.done.load(Relaxed) as f64 / total as f64).min(1.0)
}

#[derive(Serialize)]
pub struct Row {
    address: String,
    /// `module+offset` for static addresses.
    module: Option<String>,
    value: String,
    previous: String,
}

fn module_text(address: u64, modules: &[Module]) -> Option<String> {
    modules
        .iter()
        .find(|m| address >= m.base && address - m.base < m.size)
        .map(|m| format!("{}+{:X}", m.name, address - m.base))
}

/// One page of scan results with live values. `None` while a scan is running.
#[tauri::command]
pub async fn results(app: Shared<'_>, offset: u64, limit: usize) -> Result<Option<Vec<Row>>> {
    let app = app.inner().clone();
    blocking(move || {
        let guard = match app.scanner.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(None),
        };
        let Some(scanner) = guard.as_ref() else {
            return Ok(Some(Vec::new()));
        };
        let process = app.process()?;
        let modules = process.modules().unwrap_or_default();
        let ty = scanner.value_type;
        let rows = scanner
            .hits(offset, limit.min(1000))?
            .into_iter()
            .map(|hit| Row {
                address: format!("{:X}", hit.address),
                module: module_text(hit.address, &modules),
                value: process
                    .read_bytes(hit.address, scanner.width())
                    .map_or_else(|| "??".into(), |b| ty.format(&b)),
                previous: ty.format(&hit.previous),
            })
            .collect();
        Ok(Some(rows))
    })
    .await
}

fn save(list: &List) -> Result<()> {
    match &list.path {
        Some(path) => list.table.save(path),
        None => Err("Attach to a process first".into()),
    }
}

/// Accepts `1A2B3C`, `0x1A2B3C` or `module.dll+1A2B`.
fn parse_location(text: &str, process: &Process, modules: &[Module]) -> Result<Location> {
    let hex = |t: &str| {
        let t = t.trim();
        let t = t
            .strip_prefix("0x")
            .or_else(|| t.strip_prefix("0X"))
            .unwrap_or(t);
        u64::from_str_radix(t, 16).map_err(|_| format!("'{t}' is not a hex number"))
    };
    match text.rsplit_once('+') {
        Some((name, offset)) => {
            let name = name.trim().trim_matches('"');
            let module = modules
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| format!("No module named '{name}' is loaded"))?;
            Ok(Location::Module {
                module: module.name.clone(),
                offset: hex(offset)?,
            })
        }
        None => Ok(Location::from_address(hex(text)?, process.session, modules)),
    }
}

fn value_length(ty: ValueType, length: usize) -> usize {
    ty.fixed_size().unwrap_or(length.clamp(1, MAX_LENGTH))
}

/// Adds scan results (by address) to the saved list.
#[tauri::command]
pub async fn list_add(app: Shared<'_>, addresses: Vec<String>) -> Result<()> {
    let app = app.inner().clone();
    // Waits for the scanner: the live result refresh holds it for a moment.
    blocking(move || {
        let (ty, width) = {
            let scanner = lock(&app.scanner);
            let s = scanner.as_ref().ok_or("Run a scan first")?;
            (s.value_type, s.width())
        };
        let process = app.process()?;
        let modules = process.modules()?;
        let mut list = lock(&app.list);
        for text in addresses {
            let location = parse_location(&text, &process, &modules)?;
            if list
                .table
                .entries
                .iter()
                .any(|e| e.location == location && e.value_type == ty)
            {
                continue;
            }
            list.table.add(Entry {
                id: 0,
                name: "New value".into(),
                group: String::new(),
                location,
                value_type: ty,
                length: width,
            });
        }
        save(&list)
    })
    .await
}

#[tauri::command]
pub fn list_add_manual(
    app: Shared,
    address: String,
    name: String,
    value_type: ValueType,
    length: usize,
) -> Result<()> {
    let process = app.process()?;
    let modules = process.modules()?;
    let location = parse_location(&address, &process, &modules)?;
    let mut list = lock(&app.list);
    list.table.add(Entry {
        id: 0,
        name,
        group: String::new(),
        location,
        value_type,
        length: value_length(value_type, length),
    });
    save(&list)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRow {
    id: u64,
    name: String,
    group: String,
    /// How the location is defined.
    location: String,
    /// Where it points right now, if it resolves.
    address: Option<String>,
    value_type: ValueType,
    value: String,
    frozen: bool,
    /// A raw address saved from an earlier run of the game.
    stale: bool,
}

#[tauri::command]
pub async fn list_entries(app: Shared<'_>) -> Result<Vec<ListRow>> {
    let app = app.inner().clone();
    blocking(move || {
        let Ok(process) = app.process() else {
            return Ok(Vec::new());
        };
        let modules = process.modules().unwrap_or_default();
        let list = lock(&app.list);
        Ok(list
            .table
            .entries
            .iter()
            .map(|e| {
                let address = e.location.resolve(&process, &modules);
                ListRow {
                    id: e.id,
                    name: e.name.clone(),
                    group: e.group.clone(),
                    location: e.location.describe(),
                    address: address.map(|a| format!("{a:X}")),
                    value_type: e.value_type,
                    value: address
                        .and_then(|a| process.read_bytes(a, e.length))
                        .map_or_else(|| "??".into(), |b| e.value_type.format(&b)),
                    frozen: list.frozen.contains_key(&e.id),
                    stale: matches!(e.location, Location::Absolute { session, .. } if session != process.session),
                }
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub fn list_edit(app: Shared, id: u64, name: String, group: String) -> Result<()> {
    let mut list = lock(&app.list);
    let entry = list.table.get_mut(id).ok_or("That entry is gone")?;
    entry.name = name;
    entry.group = group;
    save(&list)
}

#[tauri::command]
pub fn list_set_group(app: Shared, ids: Vec<u64>, group: String) -> Result<()> {
    let mut list = lock(&app.list);
    for id in ids {
        if let Some(entry) = list.table.get_mut(id) {
            entry.group.clone_from(&group);
        }
    }
    save(&list)
}

#[tauri::command]
pub fn list_remove(app: Shared, ids: Vec<u64>) -> Result<()> {
    let mut list = lock(&app.list);
    list.frozen.retain(|id, _| !ids.contains(id));
    list.table.entries.retain(|e| !ids.contains(&e.id));
    save(&list)
}

fn resolve_entry(process: &Process, list: &List, id: u64) -> Result<(u64, ValueType, usize)> {
    let entry = list.table.get(id).ok_or("That entry is gone")?;
    let address = entry
        .location
        .resolve(process, &process.modules()?)
        .ok_or("This address is not valid in the running game")?;
    Ok((address, entry.value_type, entry.length))
}

/// Runs `action` for every entry, carrying on past failures.
fn for_each(ids: &[u64], mut action: impl FnMut(u64) -> Result<()>) -> Result<()> {
    let errors: Vec<String> = ids.iter().filter_map(|&id| action(id).err()).collect();
    match errors.first() {
        None => Ok(()),
        Some(first) if ids.len() == 1 => Err(first.clone()),
        Some(first) => Err(format!(
            "{} of {} entries failed. {first}",
            errors.len(),
            ids.len()
        )),
    }
}

#[tauri::command]
pub fn list_set_value(app: Shared, ids: Vec<u64>, value: String) -> Result<()> {
    let process = app.process()?;
    let mut list = lock(&app.list);
    for_each(&ids, |id| {
        let (address, ty, length) = resolve_entry(&process, &list, id)?;
        let bytes = ty.encode(&value)?;
        if bytes.len() > length {
            return Err(format!("Too long: this entry holds {length} bytes"));
        }
        process.write(address, &bytes)?;
        if let Some(held) = list.frozen.get_mut(&id) {
            held.clone_from(&bytes);
        }
        Ok(())
    })
}

#[tauri::command]
pub fn list_freeze(app: Shared, ids: Vec<u64>, frozen: bool) -> Result<()> {
    let process = app.process()?;
    let mut list = lock(&app.list);
    for_each(&ids, |id| {
        if !frozen {
            list.frozen.remove(&id);
            return Ok(());
        }
        // Keep the value already being held.
        if list.frozen.contains_key(&id) {
            return Ok(());
        }
        let (address, _, length) = resolve_entry(&process, &list, id)?;
        let bytes = process
            .read_bytes(address, length)
            .ok_or("Cannot read that address")?;
        list.frozen.insert(id, bytes);
        Ok(())
    })
}
