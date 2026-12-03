//! The memory view and "what writes this".

use crate::state::{lock, App};
use engine::debug::{Culprit, Watch, Watcher};
use serde::Serialize;
use std::sync::Arc;
use tauri::State;

type Shared<'a> = State<'a, Arc<App>>;
type Result<T> = std::result::Result<T, String>;

/// Most bytes one view may ask for.
const MAX_VIEW: usize = 4096;

fn address_of(text: &str) -> Result<u64> {
    let t = text.trim();
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    u64::from_str_radix(t, 16).map_err(|_| format!("'{text}' is not an address"))
}

#[derive(Serialize)]
pub struct Dump {
    /// The bytes; unreadable ones are zero.
    bytes: Vec<u8>,
    /// Whether each byte could be read.
    readable: Vec<bool>,
}

/// Reads `length` bytes from `address`, a page at a time, so one unreadable
/// page leaves a gap instead of failing the whole view.
#[tauri::command]
pub fn memory_view(app: Shared, address: String, length: usize) -> Result<Dump> {
    let process = app.process()?;
    let start = address_of(&address)?;
    let length = length.clamp(1, MAX_VIEW);
    let mut bytes = vec![0u8; length];
    let mut readable = vec![false; length];
    let mut done = 0;
    while done < length {
        let at = start.wrapping_add(done as u64);
        let n = (0x1000 - (at & 0xFFF) as usize).min(length - done);
        if process.read(at, &mut bytes[done..done + n]) {
            readable[done..done + n].fill(true);
        }
        done += n;
    }
    if !readable.contains(&true) {
        return Err("That memory cannot be read".into());
    }
    Ok(Dump { bytes, readable })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Base {
    register: String,
    value: String,
    offset: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HitRow {
    address: String,
    place: Option<String>,
    count: u64,
    text: String,
    registers: Vec<(String, String)>,
    base: Option<Base>,
    fixed: bool,
}

fn row(c: Culprit) -> HitRow {
    HitRow {
        address: format!("{:X}", c.address),
        place: c.place,
        count: c.count,
        text: c.text,
        registers: c
            .registers
            .into_iter()
            .map(|(name, value)| (name, format!("{value:X}")))
            .collect(),
        base: c.base.map(|(register, value, offset)| Base {
            register,
            value: format!("{value:X}"),
            offset,
        }),
        fixed: c.fixed,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchState {
    running: bool,
    total: u64,
    error: Option<String>,
    hits: Vec<HitRow>,
}

/// Starts watching, replacing any watch already running.
#[tauri::command]
pub async fn watch_start(
    app: Shared<'_>,
    address: String,
    size: usize,
    access: bool,
) -> Result<()> {
    let process = app.process()?;
    let address = address_of(&address)?;
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // The old watch must end first: a program has one debugger at a time.
        *lock(&app.debugger) = None;
        let mode = if access { Watch::Access } else { Watch::Write };
        let watcher = Watcher::start(process, address, size, mode)?;
        *lock(&app.debugger) = Some(watcher);
        Ok(())
    })
    .await
    .map_err(|e| format!("Background task failed: {e}"))?
}

#[tauri::command]
pub fn watch_state(app: Shared) -> Option<WatchState> {
    lock(&app.debugger).as_ref().map(|w| {
        let state = w.state();
        WatchState {
            running: state.running,
            total: state.total,
            error: state.error,
            hits: state.hits.into_iter().map(row).collect(),
        }
    })
}

#[tauri::command]
pub async fn watch_stop(app: Shared<'_>) -> Result<()> {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        *lock(&app.debugger) = None;
        Ok(())
    })
    .await
    .map_err(|e| format!("Background task failed: {e}"))?
}
