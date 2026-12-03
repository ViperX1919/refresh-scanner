//! Flying: held keys move a saved position in the direction the camera faces.
//!
//! While it is on, the position is held where the keys have taken it, so the
//! game's gravity and movement do not carry the player off.

use crate::binds::BoundKey;
use crate::process::{Module, Process};
use crate::table::Table;
use crate::value::{parse_float, ValueType};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// What to fly with, saved per game.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Fly {
    /// Ids of saved list entries. `y` is height.
    pub x: Option<u64>,
    pub y: Option<u64>,
    pub z: Option<u64>,
    /// Which way the camera faces, left and right.
    pub yaw: Option<u64>,
    /// How far it looks up or down. Without it, flight stays level.
    pub pitch: Option<u64>,
    /// The first of three floats of physics speed, held at zero while flying so
    /// gravity cannot build up and shake the view.
    pub velocity: Option<u64>,
    /// Distance per second, as typed.
    pub speed: String,
    /// The angles are radians rather than degrees.
    pub radians: bool,
    /// Degrees added to the yaw so that "forward" matches the camera.
    pub turn: i32,
    pub reverse_turn: bool,
    pub reverse_pitch: bool,
    pub swap_sides: bool,
    pub forward: Option<BoundKey>,
    pub back: Option<BoundKey>,
    pub left: Option<BoundKey>,
    pub right: Option<BoundKey>,
    pub up: Option<BoundKey>,
    pub down: Option<BoundKey>,
    /// Held to go three times as fast.
    pub boost: Option<BoundKey>,
    pub toggle: Option<BoundKey>,
}

const BOOST: f64 = 3.0;

fn key(vk: u16, label: &str) -> Option<BoundKey> {
    Some(BoundKey {
        vk,
        label: label.into(),
    })
}

impl Default for Fly {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            z: None,
            yaw: None,
            pitch: None,
            velocity: None,
            speed: "15".into(),
            radians: false,
            turn: 0,
            reverse_turn: false,
            reverse_pitch: false,
            swap_sides: false,
            forward: key(0x57, "W"),
            back: key(0x53, "S"),
            left: key(0x41, "A"),
            right: key(0x44, "D"),
            up: key(0x20, "Space"),
            down: key(0x11, "Ctrl"),
            boost: key(0x10, "Shift"),
            toggle: key(0x73, "F4"),
        }
    }
}

impl Fly {
    /// Enough is chosen to move with.
    pub fn ready(&self) -> bool {
        self.x.is_some() && self.y.is_some() && self.z.is_some() && self.yaw.is_some()
    }

    /// Takes removed entries out.
    pub fn forget(&mut self, ids: &[u64]) {
        for slot in [
            &mut self.x,
            &mut self.y,
            &mut self.z,
            &mut self.yaw,
            &mut self.pitch,
            &mut self.velocity,
        ] {
            if slot.is_some_and(|id| ids.contains(&id)) {
                *slot = None;
            }
        }
    }

    /// The step (x, height, z) for one unit of distance with these keys held.
    /// Angles are in degrees, laid out as Unity has them: yaw 0 faces +z, yaw
    /// 90 faces +x, and a positive pitch looks down.
    pub fn direction(&self, yaw: f64, pitch: f64, held: impl Fn(u16) -> bool) -> [f64; 3] {
        let down = |k: &Option<BoundKey>| k.as_ref().is_some_and(|k| held(k.vk));
        let axis = |plus: &Option<BoundKey>, minus: &Option<BoundKey>| {
            f64::from(down(plus)) - f64::from(down(minus))
        };
        let sign = |reverse: bool| if reverse { -1.0 } else { 1.0 };

        let heading = (yaw * sign(self.reverse_turn) + f64::from(self.turn)).to_radians();
        let tilt = (pitch * sign(self.reverse_pitch)).to_radians();
        let ahead = axis(&self.forward, &self.back);
        let side = axis(&self.right, &self.left) * sign(self.swap_sides);

        let step = [
            ahead * heading.sin() * tilt.cos() + side * heading.cos(),
            -ahead * tilt.sin() + axis(&self.up, &self.down),
            ahead * heading.cos() * tilt.cos() - side * heading.sin(),
        ];
        // Two keys together are no faster than one.
        let length = step.iter().map(|v| v * v).sum::<f64>().sqrt();
        if length > 1.0 {
            step.map(|v| v / length)
        } else {
            step
        }
    }
}

fn read(process: &Process, address: u64, ty: ValueType) -> Option<f64> {
    let bytes = process.read_bytes(address, ty.fixed_size()?)?;
    Some(ty.number(&bytes)).filter(|v| v.is_finite())
}

fn bytes_of(ty: ValueType, value: f64) -> Option<Vec<u8>> {
    match ty {
        ValueType::F32 => Some((value as f32).to_le_bytes().to_vec()),
        ValueType::F64 => Some(value.to_le_bytes().to_vec()),
        _ => ty.encode(&(value.round() as i64).to_string()).ok(),
    }
}

/// Whether flying is on, and where it is holding the player. Never saved.
#[derive(Default)]
pub struct Flyer {
    on: bool,
    toggle_was_down: bool,
    /// The addresses being written and the position they are held at.
    held_at: Option<([u64; 3], [f64; 3])>,
}

impl Flyer {
    pub fn on(&self) -> bool {
        self.on
    }

    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        self.held_at = None;
    }

    /// For when the game is not focused: on return, fly from wherever it is.
    pub fn release(&mut self) {
        self.toggle_was_down = false;
        self.held_at = None;
    }

    /// Moves according to the keys held now; `seconds` is the time since the
    /// last call. Returns true when the toggle key switched flying.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        process: &Process,
        modules: &[Module],
        table: &Table,
        frozen: &mut HashMap<u64, Vec<u8>>,
        seconds: f64,
        held: impl Fn(u16) -> bool,
    ) -> bool {
        let fly = &table.fly;
        let toggle_down = fly.toggle.as_ref().is_some_and(|k| held(k.vk));
        let flipped = toggle_down && !self.toggle_was_down && fly.ready();
        self.toggle_was_down = toggle_down;
        if flipped {
            self.set_on(!self.on);
        }
        if self.on
            && self
                .step(process, modules, table, frozen, seconds, held)
                .is_none()
        {
            // Between levels the values come and go; start again when back.
            self.held_at = None;
        }
        flipped
    }

    fn step(
        &mut self,
        process: &Process,
        modules: &[Module],
        table: &Table,
        frozen: &mut HashMap<u64, Vec<u8>>,
        seconds: f64,
        held: impl Fn(u16) -> bool,
    ) -> Option<()> {
        let fly = &table.fly;
        let place = |id: Option<u64>| {
            let entry = table.get(id?)?;
            let ty = entry.value_type;
            Some((entry.id, entry.resolve(process, modules)?, ty))
        };
        let axes = [place(fly.x)?, place(fly.y)?, place(fly.z)?];
        let angle = |id: Option<u64>| {
            let (_, address, ty) = place(id)?;
            let value = read(process, address, ty)?;
            Some(if fly.radians {
                value.to_degrees()
            } else {
                value
            })
        };
        let yaw = angle(fly.yaw)?;
        let pitch = angle(fly.pitch).unwrap_or(0.0);

        let addresses = axes.map(|a| a.1);
        let mut position = match self.held_at {
            // A new address means a new level or a respawn: do not drag it back.
            Some((at, position)) if at == addresses => position,
            _ => {
                let mut now = [0.0; 3];
                for (value, (_, address, ty)) in now.iter_mut().zip(axes) {
                    *value = read(process, address, ty)?;
                }
                now
            }
        };

        let boosted = fly.boost.as_ref().is_some_and(|k| held(k.vk));
        let distance = parse_float(&fly.speed)? * seconds * if boosted { BOOST } else { 1.0 };
        let step = fly.direction(yaw, pitch, held);
        for (value, step) in position.iter_mut().zip(step) {
            *value += step * distance;
        }
        self.held_at = Some((addresses, position));
        if let Some((_, address, ValueType::F32)) = place(fly.velocity) {
            let _ = process.write(address, &[0; 12]);
        }

        let mut written = HashSet::new();
        for ((id, address, ty), value) in axes.into_iter().zip(position) {
            // The same entry chosen twice would only fight itself.
            if !written.insert(address) {
                continue;
            }
            let bytes = bytes_of(ty, value)?;
            // A failed write shows up as an unchanged value in the list.
            let _ = process.write(address, &bytes);
            if let Some(kept) = frozen.get_mut(&id) {
                *kept = bytes;
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u16 = 0x57;
    const D: u16 = 0x44;
    const SPACE: u16 = 0x20;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn forward_follows_the_camera() {
        let fly = Fly::default();
        let go = |yaw, pitch, keys: &[u16]| fly.direction(yaw, pitch, |vk| keys.contains(&vk));
        assert!(close(go(0.0, 0.0, &[W]), [0.0, 0.0, 1.0]));
        assert!(close(go(90.0, 0.0, &[W]), [1.0, 0.0, 0.0]));
        // Angles that keep counting past a full turn are fine.
        assert!(close(go(450.0, 0.0, &[W]), [1.0, 0.0, 0.0]));
        // Right of +z is +x.
        assert!(close(go(0.0, 0.0, &[D]), [1.0, 0.0, 0.0]));
        // Looking straight up (negative pitch) climbs.
        assert!(close(go(0.0, -90.0, &[W]), [0.0, 1.0, 0.0]));
        assert!(close(go(0.0, 0.0, &[SPACE]), [0.0, 1.0, 0.0]));
        let both = go(0.0, 0.0, &[W, D]);
        assert!((both.iter().map(|v| v * v).sum::<f64>() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn the_corrections_flip_directions() {
        let fly = Fly {
            turn: 90,
            reverse_pitch: true,
            swap_sides: true,
            ..Fly::default()
        };
        let go = |pitch, keys: &[u16]| fly.direction(0.0, pitch, |vk| keys.contains(&vk));
        assert!(close(go(0.0, &[W]), [1.0, 0.0, 0.0]));
        assert!(close(go(90.0, &[W]), [0.0, 1.0, 0.0]));
        assert!(close(go(0.0, &[D]), [0.0, 0.0, 1.0]));
    }
}
