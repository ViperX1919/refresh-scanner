//! Finding a value again by what lies around it.
//!
//! A virtual machine's memory has no pointer chains the outside can follow, and
//! its addresses change when the game restarts. What stays is the neighbourhood:
//! the other fields of the same object. A [`Surround`] keeps those bytes, marks
//! the ones seen to change as unimportant, and searches memory for the best match.

use crate::process::Process;
use crate::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Bytes kept before the value, and after it.
const REACH: usize = 96;
/// Bytes that are stable and not zero needed to recognise a place.
const MIN_INFORMATIVE: usize = 12;
/// Share of those that must still match for the value to count as in place.
const HOLDS: f32 = 0.5;
/// Share a search accepts. One side alone counts for three quarters of this.
const ACCEPT: f32 = 0.6;
/// Memory is searched in pieces of this size.
const BLOCK: u64 = 4 << 20;
/// Anchors looked for in memory, and the most candidates kept for the score.
const ANCHORS: usize = 4;
const MAX_CANDIDATES: usize = 2_000_000;

/// The bytes around one saved value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Surround {
    /// `REACH` bytes, the value, then `REACH` more.
    bytes: Vec<u8>,
    /// Which of them have never been seen to differ. The value itself is not.
    stable: Vec<bool>,
    length: usize,
    /// Addresses of this value are a multiple of this.
    align: usize,
    /// The address is wrong when the surroundings no longer match. Only for
    /// memory of a virtual machine, where an address can quietly be reused.
    pub verify: bool,
}

/// A place the surroundings were found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Match {
    pub address: u64,
    /// 0 to 1: how much of what was kept is there.
    pub score: f32,
}

impl Surround {
    fn window(length: usize) -> usize {
        REACH + length + REACH
    }

    /// Reads the neighbourhood of the value at `address`.
    pub fn capture(process: &Process, address: u64, length: usize, align: usize) -> Option<Self> {
        let start = address.checked_sub(REACH as u64)?;
        let bytes = process.read_bytes(start, Self::window(length))?;
        let stable = (0..bytes.len())
            .map(|i| !(REACH..REACH + length).contains(&i))
            .collect();
        Some(Self {
            bytes,
            stable,
            length,
            align: align.clamp(1, 8),
            verify: process.is_mapped(address),
        })
    }

    fn informative(&self) -> usize {
        self.known(0..self.bytes.len())
    }

    fn known(&self, range: std::ops::Range<usize>) -> usize {
        range
            .filter(|&i| self.stable[i] && self.bytes[i] != 0)
            .count()
    }

    /// Enough to tell this place from others.
    pub fn usable(&self) -> bool {
        self.informative() >= MIN_INFORMATIVE
    }

    fn part_score(&self, window: &[u8], range: std::ops::Range<usize>) -> Option<f32> {
        let total = self.known(range.clone());
        if total < MIN_INFORMATIVE / 2 {
            return None;
        }
        let same = range
            .filter(|&i| self.stable[i] && self.bytes[i] != 0 && window[i] == self.bytes[i])
            .count();
        Some(same as f32 / total as f32)
    }

    /// How well `window` (laid out like the kept bytes) matches. Memory a page
    /// away can belong to something else, so one side matching well also counts.
    fn score(&self, window: &[u8]) -> f32 {
        let all = self.part_score(window, 0..self.bytes.len()).unwrap_or(0.0);
        let before = self.part_score(window, 0..REACH).unwrap_or(0.0);
        let after = self
            .part_score(window, REACH + self.length..self.bytes.len())
            .unwrap_or(0.0);
        all.max(before.max(after) * 0.75)
    }

    /// Whether the value at `address` still has its surroundings.
    pub fn holds(&self, process: &Process, address: u64) -> bool {
        if !self.usable() {
            return true;
        }
        let Some(start) = address.checked_sub(REACH as u64) else {
            return false;
        };
        process
            .read_bytes(start, self.bytes.len())
            .is_some_and(|window| self.score(&window) >= HOLDS)
    }

    /// Marks the bytes that differ from `window` as unimportant. Returns whether
    /// anything changed. Never narrows it to something that cannot be used.
    pub fn learn(&mut self, window: &[u8]) -> bool {
        if window.len() != self.bytes.len() {
            return false;
        }
        let stable: Vec<bool> = (0..self.bytes.len())
            .map(|i| self.stable[i] && self.bytes[i] == window[i])
            .collect();
        if stable == self.stable {
            return false;
        }
        let was = std::mem::replace(&mut self.stable, stable);
        if !self.usable() {
            self.stable = was;
            return false;
        }
        true
    }

    /// Reads the neighbourhood at `address`, as [`Surround::learn`] takes it.
    pub fn read(&self, process: &Process, address: u64) -> Option<Vec<u8>> {
        process.read_bytes(address.checked_sub(REACH as u64)?, self.bytes.len())
    }

    /// Four-byte words worth looking for: stable, unusual and apart from each other.
    fn anchors(&self) -> Vec<(usize, u32)> {
        let word = |p: usize| -> Option<u32> {
            if !(p..p + 4).all(|i| self.stable[i]) {
                return None;
            }
            let b = &self.bytes[p..p + 4];
            Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let distinct = |w: u32| w.to_le_bytes().iter().collect::<HashSet<_>>().len();
        let centre = REACH + self.length / 2;
        let mut options: Vec<(usize, u32, usize)> = (0..self.bytes.len() - 3)
            .step_by(4)
            .filter_map(|p| Some((p, word(p)?, distinct(word(p)?))))
            .filter(|&(_, _, d)| d >= 3)
            .collect();
        // Fully distinct words first, then the nearest to the value.
        options.sort_by_key(|&(p, _, d)| (std::cmp::Reverse(d), p.abs_diff(centre)));
        let mut picked: Vec<(usize, u32)> = Vec::new();
        for (p, w, _) in options {
            if picked.len() == ANCHORS {
                break;
            }
            if picked.iter().all(|&(q, v)| q.abs_diff(p) >= 8 && v != w) {
                picked.push((p, w));
            }
        }
        picked
    }
}

/// Searches the process for each of the `targets`. The best matches come first.
pub fn find(
    process: &Process,
    targets: &[&Surround],
    cancel: &AtomicBool,
) -> Result<Vec<Vec<Match>>> {
    let mut by_word: HashMap<u32, Vec<(usize, usize)>> = HashMap::new();
    for (t, target) in targets.iter().enumerate() {
        for (p, w) in target.anchors() {
            by_word.entry(w).or_default().push((t, p));
        }
    }
    if by_word.is_empty() {
        return Err("There is too little around these values to find them again".into());
    }
    // Most words are not wanted; a bit table answers that quickly.
    let slot = |w: u32| ((w ^ (w >> 16)) & 0xFFFF) as usize;
    let mut table = vec![0u64; 1024];
    for &w in by_word.keys() {
        table[slot(w) / 64] |= 1 << (slot(w) % 64);
    }
    let step = targets.iter().map(|t| t.align).min().unwrap_or(1).min(4);

    let regions: Vec<_> = process
        .regions()
        .into_iter()
        .filter(|r| r.writable && !r.executable)
        .collect();
    let mut jobs = Vec::new();
    for r in &regions {
        let mut at = 0;
        while at < r.size {
            jobs.push((
                r.base + at,
                BLOCK.min(r.size - at),
                (r.size - at).min(BLOCK + 3),
            ));
            at += BLOCK;
        }
    }

    let search = |&(base, len, read_len): &(u64, u64, u64)| -> Result<Vec<(usize, u64)>> {
        if cancel.load(Relaxed) {
            return Err("Cancelled".into());
        }
        let mut bytes = vec![0; read_len as usize];
        let got = process.read_prefix(base, &mut bytes);
        let mut hits = Vec::new();
        let mut o = 0;
        while o < len as usize && o + 4 <= got {
            let w = u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
            if table[slot(w) / 64] & (1 << (slot(w) % 64)) != 0 {
                for &(t, p) in by_word.get(&w).into_iter().flatten() {
                    let value = (base + o as u64 + REACH as u64).checked_sub(p as u64);
                    if let Some(a) = value.filter(|a| a % targets[t].align as u64 == 0) {
                        hits.push((t, a));
                    }
                }
            }
            o += step;
        }
        Ok(hits)
    };
    let mut candidates: Vec<HashSet<u64>> = vec![HashSet::new(); targets.len()];
    for batch in jobs.chunks(64) {
        for hits in batch.par_iter().map(search).collect::<Vec<_>>() {
            for (t, a) in hits? {
                if candidates[t].len() < MAX_CANDIDATES {
                    candidates[t].insert(a);
                }
            }
        }
    }

    Ok(candidates
        .into_iter()
        .zip(targets)
        .map(|(found, target)| {
            let mut matches: Vec<Match> = found
                .into_par_iter()
                .filter_map(|address| {
                    let window = target.read(process, address)?;
                    let score = target.score(&window);
                    (score >= ACCEPT).then_some(Match { address, score })
                })
                .collect();
            matches.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.address.cmp(&b.address)));
            matches
        })
        .collect())
}

/// The match to use for a value last seen at `old`: the best score, and among
/// near equals the one closest to where it was. The second is how many other
/// places matched about as well.
pub fn choose(matches: &[Match], old: Option<u64>) -> Option<(Match, usize)> {
    let best = matches.first()?;
    let close: Vec<&Match> = matches
        .iter()
        .take_while(|m| m.score >= best.score - 0.05)
        .collect();
    let pick = close
        .iter()
        .min_by_key(|m| old.map_or(m.address, |o| m.address.abs_diff(o)))?;
    Some((**pick, close.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surround(bytes: Vec<u8>, length: usize) -> Surround {
        let stable = (0..bytes.len())
            .map(|i| !(REACH..REACH + length).contains(&i))
            .collect();
        Surround {
            bytes,
            stable,
            length,
            align: 4,
            verify: false,
        }
    }

    #[test]
    fn a_place_matches_itself_and_not_noise() {
        let bytes: Vec<u8> = (0..Surround::window(4))
            .map(|i| (i * 7 + 3) as u8)
            .collect();
        let s = surround(bytes.clone(), 4);
        assert!(s.usable());
        assert_eq!(s.score(&bytes), 1.0);
        assert!(s.score(&vec![0x55; bytes.len()]) < 0.2);
        // The value itself may be anything.
        let mut other = bytes.clone();
        other[REACH..REACH + 4].copy_from_slice(&[9, 9, 9, 9]);
        assert_eq!(s.score(&other), 1.0);
    }

    #[test]
    fn changing_bytes_are_given_up_but_not_too_many() {
        let bytes: Vec<u8> = (0..Surround::window(4))
            .map(|i| (i * 7 + 3) as u8)
            .collect();
        let mut s = surround(bytes.clone(), 4);
        let mut later = bytes.clone();
        later[4] ^= 0xFF;
        later[5] ^= 0xFF;
        assert!(s.learn(&later));
        assert!(!s.stable[4] && !s.stable[5]);
        assert_eq!(s.score(&later), 1.0);
        // Everything differing would leave nothing to go by, so it is refused.
        let before = s.clone();
        assert!(!s.learn(&vec![1; bytes.len()]));
        assert_eq!(s, before);
    }

    #[test]
    fn one_side_is_enough_when_the_other_moved() {
        let bytes: Vec<u8> = (0..Surround::window(4))
            .map(|i| (i * 7 + 3) as u8)
            .collect();
        let s = surround(bytes.clone(), 4);
        let mut moved = bytes.clone();
        for b in &mut moved[REACH + 4..] {
            *b = 0x11;
        }
        assert!(s.score(&moved) >= ACCEPT);
    }

    /// Pseudo-random bytes, the same every time.
    fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed;
        (0..len)
            .map(|_| {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (x >> 33) as u8
            })
            .collect()
    }

    #[test]
    fn a_moved_object_is_found_in_memory_around_it() {
        let process = Process::open(std::process::id()).unwrap();
        let object = noise(256, 7);
        let place = |memory: &mut Vec<u8>, at: usize, coins: u32, pointer: u64| {
            memory[at..at + 256].copy_from_slice(&object);
            memory[at + REACH..at + REACH + 4].copy_from_slice(&coins.to_le_bytes());
            // A field that is different every run.
            memory[at + 40..at + 48].copy_from_slice(&pointer.to_le_bytes());
        };

        let mut before = noise(6 << 20, 1);
        place(&mut before, 0x123400, 150, 0x7000_1111);
        let address = before.as_ptr() as u64 + 0x123400 + REACH as u64;
        let mut remembered = Surround::capture(&process, address, 4, 4).unwrap();
        assert!(remembered.usable());
        assert!(!remembered.verify);
        drop(before);

        // Another run: the object is elsewhere, with more coins.
        let mut after = noise(6 << 20, 2);
        place(&mut after, 0x2A8000, 9999, 0x7000_5555);
        let moved = after.as_ptr() as u64 + 0x2A8000 + REACH as u64;
        let found = find(&process, &[&remembered], &AtomicBool::new(false)).unwrap();
        // The template above is a copy too, so it may match as well.
        let here = found[0].iter().find(|m| m.address == moved).unwrap();
        assert!(here.score > 0.9);

        // The changed pointer is given up on meeting it.
        let window = remembered.read(&process, moved).unwrap();
        assert!(remembered.learn(&window));
        let again = find(&process, &[&remembered], &AtomicBool::new(false)).unwrap();
        assert_eq!(
            again[0].iter().find(|m| m.address == moved).unwrap().score,
            1.0
        );
        assert!(remembered.holds(&process, moved));
        assert!(!remembered.holds(&process, moved + 0x1000));
        std::hint::black_box((&after, &object));
    }

    #[test]
    fn the_closest_of_equal_matches_is_chosen() {
        let m = |address, score| Match { address, score };
        let list = [m(0x5000, 1.0), m(0x1100, 0.98), m(0x9000, 0.7)];
        assert_eq!(choose(&list, Some(0x1000)), Some((m(0x1100, 0.98), 1)));
        assert_eq!(choose(&[], None), None);
    }
}
