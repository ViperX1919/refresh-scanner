//! Pointer finder.
//!
//! 1. Map every pointer in the game's writable memory.
//! 2. Walk backwards from an address until reaching a fixed place in a module.
//! 3. After the game changes (a restart is best), keep only the paths that still
//!    lead to the value. Repeat until what is left can be trusted.

use crate::process::{Module, Process};
use crate::scan::Progress;
use crate::table::{Entry, Location};
use crate::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

/// Memory is mapped in pieces of this size.
const BLOCK: u64 = 1024 * 1024;
/// 16 bytes each, so this is about 1.6 GB of RAM.
const MAX_POINTERS: usize = 100_000_000;
/// Different routes kept through one pointer.
const ROUTES_PER_SLOT: u8 = 3;
/// Pointers followed backwards from one place. A busy object has thousands of
/// references, and the one that matters can be any of them.
const PER_NODE: usize = 16_384;
/// Places looked at on one level.
const LEVEL_NODES: usize = 1_500_000;
const MAX_CANDIDATES: usize = 200_000;
/// Pointers saved with an address, so one going wrong is outvoted.
const BACKUPS: usize = 4;
/// `(depth, largest offset)`, each tried only if the one before found nothing.
const ATTEMPTS: [(usize, u32); 3] = [(6, 0x800), (8, 0x1000), (9, 0x2000)];

const CANCELLED: &str = "Pointer search cancelled";

/// Every pointer found, as `(value, address holding it)`, sorted by value.
pub struct PointerMap {
    entries: Vec<(u64, u64)>,
}

fn contains(ranges: &[(u64, u64)], value: u64) -> bool {
    let after = ranges.partition_point(|&(start, _)| start <= value);
    after > 0 && value < ranges[after - 1].1
}

impl PointerMap {
    pub fn build(process: &Process, progress: &Progress) -> Result<Self> {
        let regions: Vec<_> = process
            .regions()
            .into_iter()
            .filter(|r| r.writable && !r.mapped)
            .collect();
        // Only pointers into writable memory can lead to a value.
        let mut ranges: Vec<(u64, u64)> = Vec::new();
        for r in &regions {
            match ranges.last_mut() {
                Some(last) if last.1 == r.base => last.1 += r.size,
                _ => ranges.push((r.base, r.base + r.size)),
            }
        }
        let (Some(&(low, _)), Some(&(_, high))) = (ranges.first(), ranges.last()) else {
            return Err("The program has no memory to search".into());
        };

        let mut blocks = Vec::new();
        for r in &regions {
            let mut at = 0;
            while at < r.size {
                let len = BLOCK.min(r.size - at);
                blocks.push((r.base + at, len as usize));
                at += len;
            }
        }
        progress.done.store(0, Relaxed);
        progress
            .total
            .store(regions.iter().map(|r| r.size).sum(), Relaxed);

        let size = process.pointer_size as usize;
        let mut entries: Vec<(u64, u64)> = Vec::new();
        for batch in blocks.chunks(64) {
            if progress.cancel.load(Relaxed) {
                return Err(CANCELLED.into());
            }
            let found: Vec<Vec<(u64, u64)>> = batch
                .par_iter()
                .map(|&(base, len)| {
                    let mut bytes = vec![0; len];
                    let got = process.read_prefix(base, &mut bytes);
                    let mut found = Vec::new();
                    for (i, chunk) in bytes[..got].chunks_exact(size).enumerate() {
                        let mut value = [0; 8];
                        value[..size].copy_from_slice(chunk);
                        let value = u64::from_le_bytes(value);
                        if value >= low && value < high && contains(&ranges, value) {
                            found.push((value, base + (i * size) as u64));
                        }
                    }
                    progress.done.fetch_add(len as u64, Relaxed);
                    found
                })
                .collect();
            for part in found {
                entries.extend_from_slice(&part);
            }
            if entries.len() > MAX_POINTERS {
                return Err("This program has too many pointers to map".into());
            }
        }
        entries.par_sort_unstable();
        Ok(Self { entries })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Paths from `statics` (modules) to `target`, shortest first. `progress`
    /// counts levels.
    fn walk(
        &self,
        target: u64,
        statics: &[&Module],
        depth: usize,
        max_offset: u32,
        progress: &Progress,
    ) -> Result<Vec<Candidate>> {
        struct Node {
            address: u64,
            parent: usize,
            /// Added to the pointer read here to reach the parent.
            offset: u32,
        }
        let static_of = |slot: u64| {
            let after = statics.partition_point(|m| m.base <= slot);
            let i = after.checked_sub(1)?;
            (slot - statics[i].base < statics[i].size).then_some(i)
        };

        let mut nodes = vec![Node {
            address: target,
            parent: 0,
            offset: 0,
        }];
        let mut routes: HashMap<u64, u8> = HashMap::from([(target, ROUTES_PER_SLOT)]);
        let mut out = Vec::new();
        let mut level = 0..1;
        progress.done.store(0, Relaxed);
        progress.total.store(depth as u64, Relaxed);

        for step in 1..=depth {
            let start = nodes.len();
            for i in level {
                if i % 1024 == 0 && progress.cancel.load(Relaxed) {
                    return Err(CANCELLED.into());
                }
                let address = nodes[i].address;
                let lowest = address.saturating_sub(max_offset as u64);
                let from = self.entries.partition_point(|e| e.0 < lowest);
                let to = from + self.entries[from..].partition_point(|e| e.0 <= address);
                let mut taken = 0;
                // Closest first: small offsets are the likely ones.
                for &(value, slot) in self.entries[from..to].iter().rev() {
                    let offset = (address - value) as u32;
                    if let Some(module) = static_of(slot) {
                        let mut offsets = vec![offset];
                        let mut j = i;
                        while j != 0 {
                            offsets.push(nodes[j].offset);
                            j = nodes[j].parent;
                        }
                        out.push(Candidate(
                            module as u16,
                            slot - statics[module].base,
                            offsets,
                        ));
                        if out.len() >= MAX_CANDIDATES {
                            return Ok(out);
                        }
                        continue;
                    }
                    if step == depth || taken >= PER_NODE || nodes.len() - start >= LEVEL_NODES {
                        continue;
                    }
                    let used = routes.entry(slot).or_insert(0);
                    if *used >= ROUTES_PER_SLOT {
                        continue;
                    }
                    *used += 1;
                    taken += 1;
                    nodes.push(Node {
                        address: slot,
                        parent: i,
                        offset,
                    });
                }
            }
            progress.done.store(step as u64, Relaxed);
            level = start..nodes.len();
            if level.is_empty() {
                break;
            }
        }
        Ok(out)
    }
}

/// Module (index into the job's list), offset in it, then the offsets to follow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Candidate(u16, u64, Vec<u32>);

#[derive(Clone, Serialize, Deserialize)]
struct Round {
    /// The game run it was checked in.
    session: u64,
    /// What this round threw out, so it can be undone.
    removed: Vec<Candidate>,
}

/// An address several of the remaining pointers lead to right now.
pub struct Cluster {
    pub address: u64,
    pub pointers: usize,
}

/// The search for one saved address, kept on disk between runs of the game.
#[derive(Clone, Serialize, Deserialize)]
pub struct Job {
    /// Where the saved address was before any pointer replaced it.
    original: Location,
    exe: String,
    modules: Vec<String>,
    /// Best first.
    candidates: Vec<Candidate>,
    /// The game run the search was made in.
    session: u64,
    rounds: Vec<Round>,
}

/// Where Windows itself lives: its DLLs are never a game's own data.
fn is_system(module: &Module) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    module
        .path
        .to_lowercase()
        .starts_with(&format!("{}\\", root.to_lowercase()))
}

impl Job {
    /// Finds the paths to `target`. `phase` is told what is being done;
    /// `progress` counts bytes while mapping and levels while searching.
    pub fn search(
        process: &Process,
        original: Location,
        target: u64,
        progress: &Progress,
        phase: impl Fn(&str),
    ) -> Result<Self> {
        let modules = process.modules()?;
        let statics: Vec<&Module> = modules.iter().filter(|m| !is_system(m)).collect();
        phase("Mapping every pointer in the game");
        let map = PointerMap::build(process, progress)?;
        for (depth, max_offset) in ATTEMPTS {
            phase(if depth == ATTEMPTS[0].0 {
                "Tracing back to the game's fixed data"
            } else {
                "Nothing yet, so looking further"
            });
            let candidates = map.walk(target, &statics, depth, max_offset, progress)?;
            if !candidates.is_empty() {
                let mut job = Self {
                    original,
                    exe: process.name.clone(),
                    modules: statics.iter().map(|m| m.name.clone()).collect(),
                    candidates,
                    session: process.session,
                    rounds: Vec::new(),
                };
                job.sort();
                return Ok(job);
            }
        }
        Err("No pointer leads to this address. It may be a temporary copy: try another address holding the same value.".into())
    }

    /// Game code beats engine code, then shorter paths and smaller offsets.
    fn sort(&mut self) {
        let exe = self.exe.to_lowercase();
        let ranks: Vec<u8> = self
            .modules
            .iter()
            .map(|m| match m.to_lowercase() {
                m if m == "gameassembly.dll" => 0,
                m if m == exe => 1,
                m if m == "unityplayer.dll" => 2,
                _ => 3,
            })
            .collect();
        self.candidates.sort_by_cached_key(|c| {
            (
                ranks.get(c.0 as usize).copied().unwrap_or(u8::MAX),
                c.2.len(),
                c.2.iter().map(|&o| o as u64).sum::<u64>(),
                c.0,
                c.1,
            )
        });
    }

    pub fn len(&self) -> usize {
        self.candidates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }

    /// Checks passed so far.
    pub fn checks(&self) -> usize {
        self.rounds.len()
    }

    /// Different runs of the game, after the first, that a check was passed in.
    pub fn restarts(&self) -> usize {
        self.rounds
            .iter()
            .map(|r| r.session)
            .filter(|&s| s != self.session)
            .collect::<HashSet<_>>()
            .len()
    }

    /// Whether the game has been restarted since the last check (or search).
    pub fn is_new_run(&self, process: &Process) -> bool {
        self.rounds.last().map_or(self.session, |r| r.session) != process.session
    }

    /// Where every candidate leads in the running game.
    fn resolve_all(&self, process: &Process) -> Result<Vec<Option<u64>>> {
        let loaded = process.modules()?;
        let bases: Vec<Option<u64>> = self
            .modules
            .iter()
            .map(|name| {
                loaded
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(name))
                    .map(|m| m.base)
            })
            .collect();
        Ok(self
            .candidates
            .par_iter()
            .map(|c| {
                let mut at = bases.get(c.0 as usize).copied().flatten()? + c.1;
                for &offset in &c.2 {
                    let target = process.read_pointer(at).filter(|&p| p != 0)?;
                    at = target.checked_add(offset as u64)?;
                }
                Some(at)
            })
            .collect())
    }

    /// The readable addresses most pointers agree on. `length` bytes must be
    /// readable there.
    pub fn clusters(&self, process: &Process, length: usize, limit: usize) -> Result<Vec<Cluster>> {
        // Count, and the best candidate leading there.
        let mut found: HashMap<u64, (usize, usize)> = HashMap::new();
        for (i, address) in self.resolve_all(process)?.into_iter().enumerate() {
            if let Some(address) = address {
                found.entry(address).or_insert((0, i)).0 += 1;
            }
        }
        let mut all: Vec<_> = found.into_iter().collect();
        all.sort_by_key(|&(_, (count, best))| (usize::MAX - count, best));
        Ok(all
            .into_iter()
            .filter(|&(address, _)| process.read_bytes(address, length).is_some())
            .take(limit)
            .map(|(address, (pointers, _))| Cluster { address, pointers })
            .collect())
    }

    /// Keeps only the pointers leading to `address`. Nothing changes if none do.
    pub fn confirm(&mut self, process: &Process, address: u64) -> Result<()> {
        let leads = self.resolve_all(process)?;
        if !leads.contains(&Some(address)) {
            return Err(
                "None of the pointers lead to that address, so all were kept. Check it is the right value."
                    .into(),
            );
        }
        let mut removed = Vec::new();
        let mut kept = Vec::new();
        for (candidate, leads) in std::mem::take(&mut self.candidates).into_iter().zip(leads) {
            if leads == Some(address) {
                kept.push(candidate);
            } else {
                removed.push(candidate);
            }
        }
        self.candidates = kept;
        self.rounds.push(Round {
            session: process.session,
            removed,
        });
        Ok(())
    }

    /// Takes back the last check.
    pub fn undo(&mut self) -> bool {
        let Some(round) = self.rounds.pop() else {
            return false;
        };
        self.candidates.extend(round.removed);
        self.sort();
        true
    }

    fn location(&self, c: &Candidate) -> Location {
        Location::Pointer {
            module: self.modules[c.0 as usize].clone(),
            offset: c.1,
            offsets: c.2.iter().map(|&o| o as i64).collect(),
        }
    }

    /// Remaining pointers, best first.
    pub fn locations(&self, start: usize, limit: usize) -> Vec<Location> {
        self.candidates
            .iter()
            .skip(start)
            .take(limit)
            .map(|c| self.location(c))
            .collect()
    }

    /// The best pointer, then backups that start from different places if they can.
    pub fn best(&self) -> Vec<Location> {
        let mut roots = HashSet::new();
        let mut chosen: Vec<&Candidate> = self
            .candidates
            .iter()
            .filter(|c| roots.insert((c.0, c.1)))
            .take(BACKUPS + 1)
            .collect();
        for c in &self.candidates {
            if chosen.len() > BACKUPS {
                break;
            }
            if !chosen.contains(&c) {
                chosen.push(c);
            }
        }
        chosen.into_iter().map(|c| self.location(c)).collect()
    }

    /// Points the saved address through the best pointers. Before the first check
    /// nothing is proven, so it keeps its original location.
    pub fn apply(&self, entry: &mut Entry) {
        let mut best = self.best().into_iter();
        match best.next() {
            Some(first) if !self.rounds.is_empty() => {
                entry.location = first;
                entry.backups = best.collect();
            }
            _ => self.restore(entry),
        }
    }

    pub fn restore(&self, entry: &mut Entry) {
        entry.location = self.original.clone();
        entry.backups.clear();
    }

    pub fn original(&self) -> &Location {
        &self.original
    }

    /// `None` if there is no search saved.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| format!("{} is damaged: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, serde_json::to_vec(self)?)?;
            std::fs::rename(&tmp, path)
        };
        write().map_err(|e| format!("Cannot save {}: {e}", path.display()))
    }
}
