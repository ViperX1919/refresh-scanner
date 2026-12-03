//! Auto find: moves the mouse and the character itself, scanning between moves,
//! to find the camera angle and the position.
//!
//! * Pitch: dragging the mouse far down or up leaves the camera at its limit,
//!   about 90 degrees, which can be scanned for.
//! * Yaw: has no known value, so it is whatever changes by the same amount for
//!   every equal turn and holds still otherwise.
//! * Position: in Unity (Mono) games the objects are followed from the angle to
//!   the physics body (see [`crate::unity`]). Otherwise the camera is turned to
//!   yaw 0, so walking forward and sideways each change one number of the three
//!   that sit together.
//!
//! The game is taken to be in degrees or radians, with the position stored as
//! three floats in a row, height in the middle.

use crate::fly::Fly;
use crate::process::{Module, Process};
use crate::scan::{Compare, Progress, ScanOptions, Scanner};
use crate::table::{Entry, Location, Table};
use crate::unity;
use crate::value::ValueType;
use crate::Result;
use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walk {
    Forward,
    Back,
    Left,
    Right,
}

/// Control of the game. Each call fails once the user wants to stop.
pub trait Hands {
    /// Moves the mouse; right and down are positive.
    fn look(&mut self, dx: i32, dy: i32) -> Result<()>;
    /// Holds a movement key for a moment and lets go.
    fn walk(&mut self, way: Walk) -> Result<()>;
    /// Waits for the game to come to rest.
    fn rest(&mut self) -> Result<()>;
}

/// Far enough to reach the camera's limit at any sensible sensitivity.
const TO_THE_LIMIT: i32 = 6000;
/// A turn used to measure how the yaw changes.
const TURN: i32 = 100;
/// A small tilt away from the limit.
const NUDGE: i32 = 60;
/// Most candidates checked one by one with the game moving.
const MAX_CHECKED: u64 = 100_000;
/// Most copies of the position tried by writing to them.
const MAX_COPIES: usize = 16;

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub pitch: Option<u64>,
    pub yaw: Option<u64>,
    /// Addresses of x, with height and z after it. The best comes first.
    pub position: Vec<u64>,
    /// Three floats of physics speed, which flying holds at zero.
    pub velocity: Option<u64>,
    pub radians: bool,
    /// How the game's angles relate to its axes, as flying needs them.
    pub turn: i32,
    pub reverse_turn: bool,
    pub reverse_pitch: bool,
    pub swap_sides: bool,
}

/// A position that walked: its x address, then forward and right as (x, z).
type Walked = (u64, [f64; 2], [f64; 2]);

struct Search<'a> {
    process: &'a Process,
    dir: &'a Path,
    progress: &'a Progress,
    hands: &'a mut dyn Hands,
    say: &'a mut dyn FnMut(&str),
}

/// What the pitch step learned.
struct Pitch {
    candidates: Vec<u64>,
    radians: bool,
    /// 1 when looking down is positive.
    down: f64,
}

struct Yaw {
    address: u64,
    /// Change in the value for one pixel of mouse movement to the right.
    per_pixel: f64,
}

impl Search<'_> {
    fn first(&mut self, compare: &Compare) -> Result<Scanner> {
        self.progress.reset();
        Scanner::first(
            self.process,
            ValueType::F32,
            compare,
            ScanOptions::default(),
            self.dir,
            self.progress,
        )
    }

    /// Narrows, unless nothing at all would be left.
    fn next(&mut self, scanner: &mut Scanner, compare: &Compare) -> Result<bool> {
        self.progress.reset();
        scanner.next_if(self.process, compare, self.progress, |count| count > 0)
    }

    fn float(&self, address: u64) -> f64 {
        self.process
            .read_bytes(address, 4)
            .map_or(f64::NAN, |b| ValueType::F32.number(&b))
    }

    fn floats(&self, addresses: &[u64]) -> Vec<f64> {
        addresses.iter().map(|&a| self.float(a)).collect()
    }

    fn pitch(&mut self) -> Result<Option<Pitch>> {
        let range = |lo: f64, hi: f64, sign: f64| Compare::Between {
            min: (lo * sign).to_string(),
            max: (hi * sign).to_string(),
            junk: false,
            zeros: false,
        };
        // Degrees first; some cameras stop short of straight up and down.
        for (radians, lo, hi) in [(false, 60.0, 91.0), (true, 1.05, 1.6)] {
            for down in [1.0, -1.0] {
                self.hands.look(0, TO_THE_LIMIT)?;
                self.hands.rest()?;
                let mut scanner = self.first(&range(lo, hi, down))?;
                if scanner.count() == 0 {
                    continue;
                }
                self.hands.look(0, -TO_THE_LIMIT)?;
                self.hands.rest()?;
                if !self.next(&mut scanner, &range(lo, hi, -down))? {
                    continue;
                }
                self.hands.look(0, TO_THE_LIMIT)?;
                self.hands.rest()?;
                self.next(&mut scanner, &range(lo, hi, down))?;
                (self.say)(&format!("Pitch: {} possible", scanner.count()));

                // Away from the limit it must move with the mouse, then hold.
                let (rising, falling) = (Compare::Increased, Compare::Decreased);
                let (up_tilt, down_tilt) = if down > 0.0 {
                    (falling, rising)
                } else {
                    (rising, falling)
                };
                for (pixels, change) in [
                    (-NUDGE, &up_tilt),
                    (-NUDGE, &up_tilt),
                    (NUDGE, &down_tilt),
                    (-NUDGE, &up_tilt),
                ] {
                    self.hands.look(0, pixels)?;
                    self.hands.rest()?;
                    self.next(&mut scanner, change)?;
                    self.next(&mut scanner, &Compare::Unchanged)?;
                }
                if scanner.count() > MAX_CHECKED {
                    return Ok(None);
                }
                let candidates: Vec<u64> = scanner
                    .hits(0, scanner.count() as usize)?
                    .into_iter()
                    .map(|h| h.address)
                    .collect();
                (self.say)(&format!("Pitch found ({} copies)", scanner.count()));
                self.level(candidates[0])?;
                return Ok(Some(Pitch {
                    candidates,
                    radians,
                    down,
                }));
            }
        }
        Ok(None)
    }

    /// Tilts the camera back to look straight ahead.
    fn level(&mut self, pitch: u64) -> Result<()> {
        let before = self.float(pitch);
        // Upwards is towards level, as the moves before end up looking down.
        self.hands.look(0, -NUDGE)?;
        self.hands.rest()?;
        let now = self.float(pitch);
        let per_pixel = (now - before) / f64::from(-NUDGE);
        let pixels = (-now / per_pixel).round();
        if pixels.is_finite() {
            self.hands.look(0, pixels.clamp(-20000.0, 20000.0) as i32)?;
            self.hands.rest()?;
        }
        Ok(())
    }

    /// Narrows an unknown scan to what changes with `act` and holds otherwise.
    fn follow_moves(
        &mut self,
        what: &str,
        rounds: usize,
        mut act: impl FnMut(&mut dyn Hands, usize) -> Result<()>,
    ) -> Result<Vec<u64>> {
        self.hands.rest()?;
        (self.say)(&format!("{what}: reading memory"));
        let mut scanner = self.first(&Compare::Unknown)?;
        for round in 0..rounds {
            self.hands.rest()?;
            self.next(&mut scanner, &Compare::Unchanged)?;
            act(self.hands, round)?;
            self.hands.rest()?;
            self.next(&mut scanner, &Compare::Changed)?;
            self.next(&mut scanner, &Compare::Unchanged)?;
            (self.say)(&format!("{what}: {} possible", scanner.count()));
        }
        if scanner.count() > MAX_CHECKED {
            return Err(format!(
                "{what}: still {} possible. Stand somewhere quieter and try again",
                scanner.count()
            ));
        }
        Ok(scanner
            .hits(0, scanner.count() as usize)?
            .into_iter()
            .map(|h| h.address)
            .collect())
    }

    fn yaw(&mut self, radians: bool, pitches: &[u64]) -> Result<Yaw> {
        // Unequal turns, so it does not simply flip between two values.
        let candidates = self.follow_moves("Yaw", 6, |hands, round| {
            hands.look([TURN, TURN, -TURN, 2 * TURN, -TURN, -TURN][round % 6], 0)
        })?;

        // Equal turns must change it equally, which rules out rotation matrices
        // and quaternions.
        (self.say)("Yaw: checking each one");
        let start = self.floats(&candidates);
        self.hands.look(TURN, 0)?;
        self.hands.rest()?;
        let once = self.floats(&candidates);
        self.hands.look(TURN, 0)?;
        self.hands.rest()?;
        let twice = self.floats(&candidates);
        self.hands.look(-2 * TURN, 0)?;
        self.hands.rest()?;
        let back = self.floats(&candidates);

        let smallest = if radians { 0.002 } else { 0.1 };
        let mut linear = Vec::new();
        for (i, &address) in candidates.iter().enumerate() {
            let (a, b) = (once[i] - start[i], twice[i] - once[i]);
            let slack = a.abs() * 0.03 + smallest / 10.0;
            let real = start[i].abs() < 1e7 && a.abs() >= smallest;
            if real && (a - b).abs() <= slack && (back[i] - start[i]).abs() <= slack * 2.0 {
                linear.push((address, a / f64::from(TURN)));
            }
        }
        if linear.is_empty() {
            return Err("Yaw was not found. Check the game turns when the mouse moves".into());
        }

        // The look script usually keeps both angles side by side.
        let apart = |a: u64| {
            pitches
                .iter()
                .map(|&p| p.abs_diff(a))
                .min()
                .unwrap_or(u64::MAX)
        };
        let &(address, per_pixel) = linear.iter().min_by_key(|(a, _)| apart(*a)).unwrap();
        (self.say)(&format!("Yaw found ({} copies)", linear.len()));
        Ok(Yaw { address, per_pixel })
    }

    /// Turns the camera until the yaw reads a whole number of turns.
    fn face_zero(&mut self, yaw: &Yaw, radians: bool) -> Result<()> {
        let degrees = |v: f64| if radians { v.to_degrees() } else { v };
        for _ in 0..5 {
            let now = degrees(self.float(yaw.address));
            let off = (now + 180.0).rem_euclid(360.0) - 180.0;
            if !off.is_finite() || off.abs() < 0.5 {
                break;
            }
            let pixels = (-off / degrees(yaw.per_pixel)).round();
            self.hands.look(pixels.clamp(-20000.0, 20000.0) as i32, 0)?;
            self.hands.rest()?;
        }
        let now = degrees(self.float(yaw.address));
        let off = (now + 180.0).rem_euclid(360.0) - 180.0;
        if off.abs() < 3.0 {
            Ok(())
        } else {
            Err("The camera could not be turned to face straight along an axis".into())
        }
    }

    /// Positions that moved the way walking says they should.
    fn walked(&mut self) -> Result<Vec<Walked>> {
        let candidates = self.follow_moves("Position", 6, |hands, round| {
            hands.walk(if round % 2 == 0 {
                Walk::Forward
            } else {
                Walk::Back
            })
        })?;

        (self.say)("Position: checking each one");
        // A value that changed is either the first or the last of the three.
        let mut bases: Vec<u64> = candidates
            .iter()
            .flat_map(|&a| [Some(a), a.checked_sub(8)])
            .flatten()
            .collect();
        bases.sort_unstable();
        bases.dedup();
        let read = |search: &Self| -> Vec<[f64; 3]> {
            bases
                .iter()
                .map(|&b| [0, 4, 8].map(|o| search.float(b + o)))
                .collect()
        };
        let before_forward = read(self);
        self.hands.walk(Walk::Forward)?;
        self.hands.rest()?;
        let after_forward = read(self);
        self.hands.walk(Walk::Back)?;
        self.hands.rest()?;
        let before_right = read(self);
        self.hands.walk(Walk::Right)?;
        self.hands.rest()?;
        let after_right = read(self);
        self.hands.walk(Walk::Left)?;
        self.hands.rest()?;

        // The one horizontal axis that moved, if height and the other held.
        let along = |from: [f64; 3], to: [f64; 3]| -> Option<[f64; 2]> {
            let d = [0, 1, 2].map(|i| to[i] - from[i]);
            let sane = from.iter().chain(&to).all(|v| v.abs() < 1e7);
            let (main, other) = if d[0].abs() > d[2].abs() {
                (0, 2)
            } else {
                (2, 0)
            };
            let size = d[main].abs();
            (sane && size > 0.05 && d[other].abs() <= size * 0.15 && d[1].abs() <= size * 0.2).then(
                || {
                    if main == 0 {
                        [d[0].signum(), 0.0]
                    } else {
                        [0.0, d[2].signum()]
                    }
                },
            )
        };
        let mut moved = Vec::new();
        for (i, &base) in bases.iter().enumerate() {
            let forward = along(before_forward[i], after_forward[i]);
            let right = along(before_right[i], after_right[i]);
            if let (Some(forward), Some(right)) = (forward, right) {
                // At right angles to each other.
                if forward[0] * right[0] + forward[1] * right[1] == 0.0 {
                    moved.push((base, forward, right));
                }
            }
        }
        if moved.is_empty() {
            return Err("Position was not found. Stand on flat, open ground and try again".into());
        }
        Ok(moved)
    }

    /// Orders copies of the position by how many others follow a write to each:
    /// the copies follow the real one, never the other way round.
    fn rank(&mut self, bases: &[u64]) -> Result<Vec<u64>> {
        if bases.len() < 2 {
            return Ok(bases.to_vec());
        }
        (self.say)("Position: seeing which copy the game really uses");
        let tried = &bases[..bases.len().min(MAX_COPIES)];
        let mut scored = Vec::new();
        for (i, &base) in tried.iter().enumerate() {
            self.hands.rest()?;
            let before = self.floats(tried);
            let moved = before[i] as f32 + 1.0;
            if self.process.write(base, &moved.to_le_bytes()).is_err() {
                scored.push(((0, false), base));
                continue;
            }
            self.hands.rest()?;
            let after = self.floats(tried);
            let followers = (0..tried.len())
                .filter(|&j| j != i && (after[j] - before[j] - 1.0).abs() < 0.5)
                .count();
            let stayed = (after[i] - f64::from(moved)).abs() < 0.3;
            scored.push(((followers, stayed), base));
            let _ = self.process.write(base, &(before[i] as f32).to_le_bytes());
        }
        // Stable, so equals keep their order.
        scored.sort_by_key(|s| std::cmp::Reverse(s.0));
        Ok(scored.into_iter().map(|(_, base)| base).collect())
    }

    fn run(&mut self, found: &mut Found) -> Result<()> {
        (self.say)("Pitch: looking down and up");
        let pitch = self.pitch()?;
        let (radians, down, pitches) = match &pitch {
            Some(p) => (p.radians, p.down, p.candidates.as_slice()),
            None => {
                (self.say)("Pitch was not found; flying will stay level");
                (false, 1.0, &[][..])
            }
        };
        found.radians = radians;
        found.reverse_pitch = down < 0.0;

        let yaw = self.yaw(radians, pitches)?;
        found.yaw = Some(yaw.address);
        found.pitch = pitches
            .iter()
            .copied()
            .min_by_key(|p| p.abs_diff(yaw.address));

        // Unity's axes are known, so nothing needs walking out.
        let body = [Some(yaw.address), found.pitch]
            .into_iter()
            .flatten()
            .find_map(|angle| unity::player_body(self.process, angle));
        if let Some(body) = body {
            (self.say)("Position: found through the game's objects");
            found.position = vec![body.position];
            found.velocity = Some(body.velocity);
            found.reverse_turn = yaw.per_pixel < 0.0;
            return Ok(());
        }

        self.face_zero(&yaw, radians)?;
        let moved = self.walked()?;
        let bases: Vec<u64> = moved.iter().map(|m| m.0).collect();
        // Checked again, as walking may have nudged the camera.
        self.face_zero(&yaw, radians)?;
        found.position = self.rank(&bases)?;

        let &(_, forward, right) = moved.iter().find(|m| m.0 == found.position[0]).unwrap();
        let heading = forward[0].atan2(forward[1]);
        found.turn = (heading.to_degrees().round() as i32).rem_euclid(360);
        let expected_right = [heading.cos(), -heading.sin()];
        found.swap_sides = expected_right[0] * right[0] + expected_right[1] * right[1] < 0.0;
        // Turning right swings forward towards the right-hand side.
        found.reverse_turn = (yaw.per_pixel < 0.0) != found.swap_sides;
        Ok(())
    }
}

/// Runs every step. What was found before a problem is still returned.
pub fn find(
    process: &Process,
    scan_dir: &Path,
    progress: &Progress,
    hands: &mut dyn Hands,
    say: &mut dyn FnMut(&str),
) -> (Found, Option<String>) {
    let mut found = Found::default();
    let mut search = Search {
        process,
        dir: scan_dir,
        progress,
        hands,
        say,
    };
    let problem = search.run(&mut found).err();
    (found, problem)
}

const GROUP: &str = "Auto find";
const SPARES: &str = "Auto find spares";
/// Other copies of the position kept in case the first does not move you.
const SPARE_COPIES: usize = 3;

impl Found {
    pub fn is_empty(&self) -> bool {
        self.yaw.is_none() && self.pitch.is_none() && self.position.is_empty()
    }

    /// Saves what was found and sets flying up to use it. Entries from an
    /// earlier run are reused. Returns the ids whose address changed.
    pub fn apply(&self, table: &mut Table, session: u64, modules: &[Module]) -> Vec<u64> {
        let mut changed = Vec::new();
        let mut put = |table: &mut Table, group: &str, name: String, address: u64| {
            let location = Location::from_address(address, session, modules);
            let old = table
                .entries
                .iter_mut()
                .find(|e| e.group == group && e.name == name);
            let id = match old {
                Some(entry) => {
                    entry.location = location;
                    entry.value_type = ValueType::F32;
                    entry.length = 4;
                    entry.backups.clear();
                    entry.id
                }
                None => table.add(Entry {
                    id: 0,
                    name,
                    group: group.into(),
                    location,
                    value_type: ValueType::F32,
                    length: 4,
                    backups: Vec::new(),
                    surround: None,
                }),
            };
            changed.push(id);
            id
        };

        let mut fly: Fly = table.fly.clone();
        if let Some(&base) = self.position.first() {
            let [x, y, z] = [("X", 0), ("Y", 4), ("Z", 8)]
                .map(|(name, o)| put(table, GROUP, name.into(), base + o));
            (fly.x, fly.y, fly.z) = (Some(x), Some(y), Some(z));
        }
        let mut spares = HashSet::new();
        for (n, &base) in self.position.iter().skip(1).take(SPARE_COPIES).enumerate() {
            for (name, o) in [("X", 0), ("Y", 4), ("Z", 8)] {
                let name = format!("{name} copy {}", n + 2);
                spares.insert(put(table, SPARES, name, base + o));
            }
        }
        if !self.position.is_empty() {
            let gone: Vec<u64> = table
                .entries
                .iter()
                .filter(|e| e.group == SPARES && !spares.contains(&e.id))
                .map(|e| e.id)
                .collect();
            table.remove(&gone);
        }
        if let Some(address) = self.yaw {
            fly.yaw = Some(put(table, GROUP, "Yaw".into(), address));
            fly.pitch = self.pitch.map(|a| put(table, GROUP, "Pitch".into(), a));
            fly.radians = self.radians;
            fly.reverse_pitch = self.reverse_pitch;
        }
        // The axes are only known once walking has shown them.
        if !self.position.is_empty() {
            fly.turn = self.turn;
            fly.reverse_turn = self.reverse_turn;
            fly.swap_sides = self.swap_sides;
            fly.velocity = self
                .velocity
                .map(|a| put(table, GROUP, "Velocity".into(), a));
        }
        table.fly = fly;
        changed
    }
}
