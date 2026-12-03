//! First scan / next scan.
//!
//! Memory is handled in blocks. A block with many candidates is "dense": a bitmap
//! plus the block's bytes (the "previous values"). Those bytes stay in RAM while
//! there is plenty free, and go to a scan file beyond that. A block with few
//! candidates is "sparse": offsets and values stay in RAM.

use crate::process::{Process, Region};
use crate::value::{float_tolerance, parse_float, Pattern, ValueType};
use crate::Result;
use rayon::prelude::*;
use serde::Deserialize;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const BLOCK: u64 = 256 * 1024;
const BATCH: usize = 128;
/// Longest string or byte pattern that can be searched for.
const MAX_PATTERN: usize = 4096;
pub const DEFAULT_DISK_CAP: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct ScanOptions {
    pub writable_only: bool,
    pub include_mapped: bool,
    /// Only look at naturally aligned addresses (much faster, nearly always right).
    pub aligned: bool,
    pub max_disk_bytes: u64,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            writable_only: true,
            include_mapped: false,
            aligned: true,
            max_disk_bytes: DEFAULT_DISK_CAP,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Compare {
    Exact {
        value: String,
    },
    /// Values in a range; a blank limit means none. Unlike an unknown-value
    /// scan it keeps only what fits, so memory full of zeros and junk does not
    /// fill the disk.
    Between {
        min: String,
        max: String,
        /// Also skip NaN, infinity and specks such as 1e-41.
        #[serde(default)]
        junk: bool,
        #[serde(default)]
        zeros: bool,
    },
    Unknown,
    Changed,
    Unchanged,
    Increased,
    Decreased,
    /// Keeps every readable result and only updates the "previous" values.
    Refresh,
    /// Drops values outside a range, judged on the values from the last scan.
    /// Nothing is re-read, so later comparisons are unaffected.
    Clean {
        /// Blank means no limit.
        min: String,
        max: String,
        /// Also drop NaN, infinity and specks such as 1e-41.
        junk: bool,
        zeros: bool,
    },
}

/// A float this close to zero, but not zero, is almost never a real game value.
const SPECK: f64 = 1e-6;
/// Most results that can be put in order.
pub const SORT_LIMIT: u64 = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortBy {
    Address,
    /// The value in the process right now.
    Value,
    /// The value at the last scan.
    Previous,
}

fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn reset(&self) {
        self.done.store(0, Relaxed);
        self.total.store(0, Relaxed);
        self.cancel.store(false, Relaxed);
    }
}

#[derive(Debug)]
pub struct Hit {
    pub address: u64,
    /// Bytes seen at the last scan.
    pub previous: Vec<u8>,
}

/// Where a dense block's previous bytes are.
enum Stored {
    Memory(Vec<u8>),
    Disk { offset: u64, len: u32 },
}

impl Stored {
    fn load<'a>(&'a self, file: &ScanFile) -> Result<Cow<'a, [u8]>> {
        Ok(match self {
            Self::Memory(bytes) => Cow::Borrowed(bytes),
            Self::Disk { offset, len } => Cow::Owned(file.read(*offset, *len as usize)?),
        })
    }
}

enum Data {
    Dense {
        mask: Vec<u64>,
        bytes: Stored,
        count: u32,
    },
    Sparse {
        offsets: Vec<u32>,
        values: Vec<u8>,
    },
}

struct Block {
    base: u64,
    /// Candidates start in `base..base + len`.
    len: u32,
    /// How far a read may extend (stays inside the region).
    read_len: u32,
    data: Data,
}

impl Block {
    fn count(&self) -> u64 {
        match &self.data {
            Data::Dense { count, .. } => *count as u64,
            Data::Sparse { offsets, .. } => offsets.len() as u64,
        }
    }
}

enum Output {
    Dense {
        mask: Vec<u64>,
        bytes: Vec<u8>,
        count: u32,
    },
    Sparse {
        offsets: Vec<u32>,
        values: Vec<u8>,
    },
}

/// Picks the smaller representation for the matches found in one block.
fn pack(offsets: Vec<u32>, bytes: Vec<u8>, width: usize, align: usize, len: u32) -> Option<Output> {
    if offsets.is_empty() {
        return None;
    }
    if offsets.len() * (4 + width) > bytes.len() {
        let mut mask = vec![0u64; (len as usize / align).div_ceil(64) + 1];
        for &o in &offsets {
            let slot = o as usize / align;
            mask[slot / 64] |= 1 << (slot % 64);
        }
        Some(Output::Dense {
            mask,
            count: offsets.len() as u32,
            bytes,
        })
    } else {
        let mut values = Vec::with_capacity(offsets.len() * width);
        for &o in &offsets {
            values.extend_from_slice(&bytes[o as usize..o as usize + width]);
        }
        Some(Output::Sparse { offsets, values })
    }
}

fn mask_offsets(mask: &[u64], align: usize) -> impl Iterator<Item = u32> + '_ {
    mask.iter().enumerate().flat_map(move |(w, &word)| {
        let mut bits = word;
        std::iter::from_fn(move || {
            (bits != 0).then(|| {
                let b = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                ((w * 64 + b) * align) as u32
            })
        })
    })
}

/// Test applied to the current bytes (and previous bytes on a next scan).
type Matcher = Box<dyn Fn(&[u8], &[u8]) -> bool + Send + Sync>;

fn exact_pattern(ty: ValueType, text: &str) -> Result<Pattern> {
    Ok(match ty {
        ValueType::Bytes => Pattern::parse(text)?,
        _ => Pattern::exact(ty.encode(text)?),
    })
}

fn matcher(ty: ValueType, compare: &Compare, width: usize) -> Result<Matcher> {
    let number = |t: &str| parse_float(t).ok_or_else(|| format!("'{t}' is not a number"));
    Ok(match compare {
        Compare::Exact { value } => match ty {
            ValueType::F32 | ValueType::F64 => {
                let target = number(value)?;
                // A little slack for f32 rounding of large values.
                let tolerance = float_tolerance(value) + target.abs() * 1e-7;
                Box::new(move |c, _| (ty.as_f64(c) - target).abs() <= tolerance)
            }
            _ => {
                let pattern = exact_pattern(ty, value)?;
                if pattern.len() != width {
                    return Err(
                        "Use text of the same length as the first scan, or start a new scan".into(),
                    );
                }
                Box::new(move |c, _| pattern.matches(c))
            }
        },
        Compare::Between {
            min,
            max,
            junk,
            zeros,
        } => {
            if !ty.is_numeric() {
                return Err("Range scans need a number type".into());
            }
            let (junk, zeros) = (*junk, *zeros);
            let blank = |t: &str| t.trim().is_empty();
            if matches!(ty, ValueType::F32 | ValueType::F64) || blank(min) || blank(max) {
                let limit = |t: &str, none: f64| if blank(t) { Ok(none) } else { number(t) };
                let (a, b) = (limit(min, f64::NEG_INFINITY)?, limit(max, f64::INFINITY)?);
                let (lo, hi) = (a.min(b), a.max(b));
                Box::new(move |c, _| {
                    let v = ty.number(c);
                    // NaN fails the range; infinity only passes an open one.
                    let speck = v != 0.0 && v.abs() < SPECK;
                    v >= lo
                        && v <= hi
                        && !(junk && (speck || v.is_infinite()))
                        && !(zeros && v == 0.0)
                })
            } else {
                let (mut lo, mut hi) = (ty.encode(min)?, ty.encode(max)?);
                if ty.order(&lo, &hi) == Some(Ordering::Greater) {
                    std::mem::swap(&mut lo, &mut hi);
                }
                Box::new(move |c, _| {
                    ty.order(c, &lo) != Some(Ordering::Less)
                        && ty.order(c, &hi) != Some(Ordering::Greater)
                        && !(zeros && ty.number(c) == 0.0)
                })
            }
        }
        Compare::Unknown | Compare::Refresh => Box::new(|_, _| true),
        Compare::Clean {
            min,
            max,
            junk,
            zeros,
        } => {
            if !ty.is_numeric() {
                return Err("Cleaning needs a number type".into());
            }
            let limit = |t: &str, none: f64| match t.trim() {
                "" => Ok(none),
                t => number(t),
            };
            let (a, b) = (limit(min, f64::NEG_INFINITY)?, limit(max, f64::INFINITY)?);
            let (lo, hi) = (a.min(b), a.max(b));
            let (junk, zeros) = (*junk, *zeros);
            Box::new(move |c, _| {
                let v = ty.number(c);
                if !v.is_finite() {
                    return !junk;
                }
                let speck = v != 0.0 && v.abs() < SPECK;
                v >= lo && v <= hi && !(junk && speck) && !(zeros && v == 0.0)
            })
        }
        Compare::Changed => Box::new(|c, p| c != p),
        Compare::Unchanged => Box::new(|c, p| c == p),
        Compare::Increased | Compare::Decreased => {
            if !ty.is_numeric() {
                return Err("Increased/decreased need a number type".into());
            }
            let want = if matches!(compare, Compare::Increased) {
                Ordering::Greater
            } else {
                Ordering::Less
            };
            Box::new(move |c, p| ty.order(c, p) == Some(want))
        }
    })
}

/// Owns the scan file that holds the bytes of dense blocks.
struct ScanFile {
    path: PathBuf,
    file: File,
}

impl Drop for ScanFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl ScanFile {
    fn create(dir: &Path) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        let path = dir.join(format!(
            "scan-{}-{}.bin",
            std::process::id(),
            NEXT.fetch_add(1, Relaxed)
        ));
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .map_err(|e| format!("Cannot create {}: {e}", path.display()))?;
        Ok(Self { path, file })
    }

    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0; len];
        let mut done = 0;
        while done < len {
            match self.file.seek_read(&mut buf[done..], offset + done as u64) {
                Ok(0) => return Err("Scan file is truncated".into()),
                Ok(n) => done += n,
                Err(e) => return Err(format!("Cannot read scan file: {e}")),
            }
        }
        Ok(buf)
    }
}

pub struct Scanner {
    pub value_type: ValueType,
    options: ScanOptions,
    dir: PathBuf,
    width: usize,
    align: usize,
    blocks: Vec<Block>,
    file: ScanFile,
    count: u64,
    revision: u64,
}

impl Scanner {
    /// Bytes per result.
    pub fn width(&self) -> usize {
        self.width
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    /// Changes whenever the results do.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Every result in order. Only for up to [`SORT_LIMIT`] results.
    pub fn sorted(&self, process: &Process, by: SortBy, descending: bool) -> Result<Vec<Hit>> {
        if self.count > SORT_LIMIT {
            return Err("Too many results to sort".into());
        }
        let ty = self.value_type;
        let hits = self.hits(0, self.count as usize)?;
        let mut keyed: Vec<(Option<Vec<u8>>, Hit)> = hits
            .into_iter()
            .map(|hit| {
                let key = match by {
                    SortBy::Address => None,
                    SortBy::Value => process.read_bytes(hit.address, self.width),
                    SortBy::Previous => Some(hit.previous.clone()),
                };
                (key, hit)
            })
            .collect();
        let directed = |o: Ordering| if descending { o.reverse() } else { o };
        keyed.sort_by(|(a, x), (b, y)| {
            if by == SortBy::Address {
                return directed(x.address.cmp(&y.address));
            }
            // Unreadable and NaN values go last either way.
            let usable = |k: &Option<Vec<u8>>| {
                k.as_ref()
                    .is_some_and(|k| !ty.is_numeric() || !ty.number(k).is_nan())
            };
            match (usable(a), usable(b)) {
                (true, true) => {
                    let (a, b) = (a.as_deref().unwrap(), b.as_deref().unwrap());
                    directed(if ty.is_numeric() {
                        ty.order(a, b).unwrap_or(Ordering::Equal)
                    } else {
                        a.cmp(b)
                    })
                }
                (a, b) => b.cmp(&a),
            }
            .then(x.address.cmp(&y.address))
        });
        Ok(keyed.into_iter().map(|(_, hit)| hit).collect())
    }

    pub fn first(
        process: &Process,
        value_type: ValueType,
        compare: &Compare,
        options: ScanOptions,
        dir: &Path,
        progress: &Progress,
    ) -> Result<Self> {
        let width = match (value_type.fixed_size(), compare) {
            (Some(size), Compare::Exact { .. } | Compare::Between { .. } | Compare::Unknown) => {
                size
            }
            (None, Compare::Exact { value }) => exact_pattern(value_type, value)?.len(),
            (None, _) => return Err("Text and byte scans start with an exact value".into()),
            _ => return Err("A first scan is exact, between or unknown".into()),
        };
        if width == 0 || width > MAX_PATTERN {
            return Err("That value is too long".into());
        }
        let test = matcher(value_type, compare, width)?;
        let align = if options.aligned {
            value_type.alignment()
        } else {
            1
        };

        let regions: Vec<Region> = process
            .regions()
            .into_iter()
            .filter(|r| !options.writable_only || r.writable)
            .filter(|r| options.include_mapped || !r.mapped)
            .collect();
        let total: u64 = regions.iter().map(|r| r.size).sum();
        if matches!(compare, Compare::Unknown) && total > options.max_disk_bytes {
            return Err(format!(
                "An unknown-value scan would need {} MB of disk, above the {} MB limit. A Between scan keeps only values in a range (leave a side blank for no limit), so it needs far less",
                total >> 20,
                options.max_disk_bytes >> 20
            ));
        }
        progress.total.store(total, Relaxed);

        let mut jobs = Vec::new();
        for r in &regions {
            let mut at = 0;
            while at < r.size {
                let len = BLOCK.min(r.size - at);
                let read_len = (len + width as u64 - 1).min(r.size - at);
                jobs.push((r.base + at, len as u32, read_len as u32));
                at += len;
            }
        }

        let mut scanner = Self {
            value_type,
            options,
            dir: dir.to_path_buf(),
            width,
            align,
            blocks: Vec::new(),
            file: ScanFile::create(dir)?,
            count: 0,
            revision: next_revision(),
        };

        let run =
            |&(base, len, read_len): &(u64, u32, u32)| -> Result<(u64, u32, u32, Option<Output>)> {
                if progress.cancel.load(Relaxed) {
                    return Err("Scan cancelled".into());
                }
                let mut bytes = vec![0; read_len as usize];
                let got = process.read_prefix(base, &mut bytes);
                bytes.truncate(got);
                let mut offsets = Vec::new();
                let mut o = 0;
                while o < len as usize && o + width <= bytes.len() {
                    if test(&bytes[o..o + width], &[]) {
                        offsets.push(o as u32);
                    }
                    o += align;
                }
                progress.done.fetch_add(len as u64, Relaxed);
                Ok((base, len, read_len, pack(offsets, bytes, width, align, len)))
            };

        let mut writer = BlockWriter::new(&scanner.file, scanner.options.max_disk_bytes);
        let mut blocks = Vec::new();
        for batch in jobs.chunks(BATCH) {
            for result in batch.par_iter().map(run).collect::<Vec<_>>() {
                let (base, len, read_len, out) = result?;
                if let Some(out) = out {
                    blocks.push(Block {
                        base,
                        len,
                        read_len,
                        data: writer.store(out)?,
                    });
                }
            }
        }
        writer.finish()?;
        drop(writer);
        scanner.count = blocks.iter().map(Block::count).sum();
        scanner.blocks = blocks;
        Ok(scanner)
    }

    /// Narrows the current results. On error or cancel the old results are kept.
    pub fn next(
        &mut self,
        process: &Process,
        compare: &Compare,
        progress: &Progress,
    ) -> Result<()> {
        self.next_if(process, compare, progress, |_| true)
            .map(|_| ())
    }

    /// Like [`Self::next`], but `accept` sees the new result count once the pass
    /// is done and may reject it. Returns false, with nothing changed, if so.
    pub fn next_if(
        &mut self,
        process: &Process,
        compare: &Compare,
        progress: &Progress,
        accept: impl FnOnce(u64) -> bool,
    ) -> Result<bool> {
        if matches!(compare, Compare::Unknown) {
            return Err("Unknown is only for a first scan".into());
        }
        let test = matcher(self.value_type, compare, self.width)?;
        let (width, align) = (self.width, self.align);
        progress
            .total
            .store(self.blocks.iter().map(|b| b.len as u64).sum(), Relaxed);

        let old = &self.file;
        let stored_only = matches!(compare, Compare::Clean { .. });
        let run = |block: &Block| -> Result<Option<Output>> {
            if progress.cancel.load(Relaxed) {
                return Err("Scan cancelled".into());
            }
            progress.done.fetch_add(block.len as u64, Relaxed);
            let mut now = vec![0; block.read_len as usize];
            match &block.data {
                Data::Dense { mask, bytes, .. } => {
                    let before = bytes.load(old)?;
                    if stored_only {
                        now = before.to_vec();
                    } else {
                        let got = process.read_prefix(block.base, &mut now);
                        now.truncate(got);
                    }
                    let offsets: Vec<u32> = mask_offsets(mask, align)
                        .filter(|&o| {
                            let r = o as usize..o as usize + width;
                            r.end <= now.len()
                                && r.end <= before.len()
                                && test(&now[r.clone()], &before[r])
                        })
                        .collect();
                    Ok(pack(offsets, now, width, align, block.len))
                }
                Data::Sparse { offsets, values } => {
                    // One big read is fastest; if the block has holes, read each hit.
                    let whole =
                        !stored_only && offsets.len() > 8 && process.read(block.base, &mut now);
                    let mut kept = Vec::new();
                    let mut kept_values = Vec::new();
                    let mut one = vec![0; width];
                    for (&o, before) in offsets.iter().zip(values.chunks_exact(width)) {
                        let current: &[u8] = if stored_only {
                            before
                        } else if whole {
                            &now[o as usize..o as usize + width]
                        } else if process.read(block.base + o as u64, &mut one) {
                            &one
                        } else {
                            continue;
                        };
                        if test(current, before) {
                            kept.push(o);
                            kept_values.extend_from_slice(current);
                        }
                    }
                    Ok((!kept.is_empty()).then_some(Output::Sparse {
                        offsets: kept,
                        values: kept_values,
                    }))
                }
            }
        };

        let file = ScanFile::create(&self.dir)?;
        let mut writer = BlockWriter::new(&file, self.options.max_disk_bytes);
        let mut blocks = Vec::new();
        for batch in self.blocks.chunks(BATCH) {
            let outputs: Vec<_> = batch.par_iter().map(run).collect();
            for (block, out) in batch.iter().zip(outputs) {
                if let Some(out) = out? {
                    blocks.push(Block {
                        base: block.base,
                        len: block.len,
                        read_len: block.read_len,
                        data: writer.store(out)?,
                    });
                }
            }
        }
        writer.finish()?;
        drop(writer);
        let count = blocks.iter().map(Block::count).sum();
        if !accept(count) {
            return Ok(false);
        }
        self.count = count;
        self.revision = next_revision();
        self.blocks = blocks;
        self.file = file;
        Ok(true)
    }

    /// Throws out the results at these addresses until the next new scan.
    pub fn remove(&mut self, addresses: &[u64]) {
        let (width, align) = (self.width, self.align);
        let mut removed = 0;
        for &address in addresses {
            let after = self.blocks.partition_point(|b| b.base <= address);
            let Some(block) = after.checked_sub(1).map(|i| &mut self.blocks[i]) else {
                continue;
            };
            let offset = address - block.base;
            if offset >= block.len as u64 {
                continue;
            }
            match &mut block.data {
                Data::Dense { mask, count, .. } => {
                    let slot = offset as usize / align;
                    let bit = 1u64 << (slot % 64);
                    if (offset as usize).is_multiple_of(align) && mask[slot / 64] & bit != 0 {
                        mask[slot / 64] &= !bit;
                        *count -= 1;
                        removed += 1;
                    }
                }
                Data::Sparse { offsets, values } => {
                    if let Ok(i) = offsets.binary_search(&(offset as u32)) {
                        offsets.remove(i);
                        values.drain(i * width..(i + 1) * width);
                        removed += 1;
                    }
                }
            }
        }
        if removed > 0 {
            self.blocks.retain(|b| b.count() > 0);
            self.count -= removed;
            self.revision = next_revision();
        }
    }

    /// A window of the results, in address order.
    pub fn hits(&self, start: u64, limit: usize) -> Result<Vec<Hit>> {
        let mut out = Vec::new();
        let mut skip = start;
        for block in &self.blocks {
            if out.len() >= limit {
                break;
            }
            let count = block.count();
            if skip >= count {
                skip -= count;
                continue;
            }
            let take = limit - out.len();
            match &block.data {
                Data::Dense { mask, bytes, .. } => {
                    let bytes = bytes.load(&self.file)?;
                    for o in mask_offsets(mask, self.align)
                        .skip(skip as usize)
                        .take(take)
                    {
                        out.push(Hit {
                            address: block.base + o as u64,
                            previous: bytes[o as usize..o as usize + self.width].to_vec(),
                        });
                    }
                }
                Data::Sparse { offsets, values } => {
                    for (&o, v) in offsets
                        .iter()
                        .zip(values.chunks_exact(self.width))
                        .skip(skip as usize)
                        .take(take)
                    {
                        out.push(Hit {
                            address: block.base + o as u64,
                            previous: v.to_vec(),
                        });
                    }
                }
            }
            skip = 0;
        }
        Ok(out)
    }
}

/// How much of one result set may be held in RAM. A next scan briefly holds
/// two, so this is a third of what is free, and never more than 4 GB.
fn memory_budget() -> u64 {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return 0;
    }
    (status.ullAvailPhys / 3).min(4 << 30)
}

struct BlockWriter<'a> {
    out: BufWriter<&'a File>,
    offset: u64,
    cap: u64,
    memory_left: u64,
}

impl<'a> BlockWriter<'a> {
    fn new(file: &'a ScanFile, cap: u64) -> Self {
        Self {
            out: BufWriter::with_capacity(1 << 20, &file.file),
            offset: 0,
            cap,
            memory_left: memory_budget(),
        }
    }

    fn store(&mut self, output: Output) -> Result<Data> {
        Ok(match output {
            Output::Sparse { offsets, values } => Data::Sparse { offsets, values },
            Output::Dense { mask, bytes, count } => {
                if let Some(left) = self.memory_left.checked_sub(bytes.len() as u64) {
                    self.memory_left = left;
                    return Ok(Data::Dense {
                        mask,
                        bytes: Stored::Memory(bytes),
                        count,
                    });
                }
                let file_offset = self.offset;
                self.offset += bytes.len() as u64;
                if self.offset > self.cap {
                    return Err("The scan results are above the disk limit".into());
                }
                self.out
                    .write_all(&bytes)
                    .map_err(|e| format!("Cannot write scan file: {e}"))?;
                Data::Dense {
                    mask,
                    bytes: Stored::Disk {
                        offset: file_offset,
                        len: bytes.len() as u32,
                    },
                    count,
                }
            }
        })
    }

    fn finish(&mut self) -> Result<()> {
        self.out
            .flush()
            .map_err(|e| format!("Cannot write scan file: {e}"))
    }
}

/// Removes scan files left behind by a previous run that did not exit cleanly.
pub fn clean_scan_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("scan-") && name.ends_with(".bin") {
            // Another running instance keeps working: its open handle stays valid.
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_round_trip() {
        let offsets: Vec<u32> = (0..1000).map(|i| i * 4).collect();
        let Some(Output::Dense { mask, .. }) = pack(offsets.clone(), vec![0; 4000], 4, 4, 4000)
        else {
            panic!("expected dense");
        };
        assert_eq!(mask_offsets(&mask, 4).collect::<Vec<_>>(), offsets);
    }

    fn range(ty: ValueType, min: &str, max: &str, junk: bool, zeros: bool) -> Matcher {
        let compare = Compare::Between {
            min: min.into(),
            max: max.into(),
            junk,
            zeros,
        };
        matcher(ty, &compare, 4).unwrap()
    }

    #[test]
    fn a_range_can_leave_out_zeros_junk_and_a_side() {
        let f = |v: f32| v.to_le_bytes();
        let all = range(ValueType::F32, "-100", "100", false, false);
        assert!(all(&f(0.0), &[]) && all(&f(50.0), &[]) && !all(&f(500.0), &[]));
        assert!(!all(&f(f32::NAN), &[]));
        let clean = range(ValueType::F32, "", "100", true, true);
        assert!(!clean(&f(0.0), &[]) && !clean(&f(1e-41), &[]) && !clean(&f(f32::NAN), &[]));
        assert!(!clean(&f(f32::INFINITY), &[]));
        assert!(clean(&f(-5000.0), &[]) && clean(&f(7.5), &[]) && !clean(&f(101.0), &[]));
        // Whole numbers: one blank side, and zeros.
        let ints = range(ValueType::I32, "10", "", false, true);
        assert!(ints(&20i32.to_le_bytes(), &[]) && !ints(&5i32.to_le_bytes(), &[]));
        let fixed = range(ValueType::I32, "-5", "5", false, true);
        assert!(fixed(&3i32.to_le_bytes(), &[]) && !fixed(&0i32.to_le_bytes(), &[]));
    }
}
