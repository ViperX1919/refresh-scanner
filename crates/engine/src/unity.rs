//! Unity (Mono) games: follows the game's own objects from the script that holds
//! the camera angle to the player's physics body. Nothing is scanned for.
//!
//! Angle field → the object holding it → … → `Rigidbody` → its PhysX body,
//! which keeps the position the game moves, with the velocity just after it.

use crate::process::Process;
use std::collections::HashSet;

/// The player's physics body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Body {
    /// Three floats: x, height, z.
    pub position: u64,
    /// Three floats: the speed the physics gives it.
    pub velocity: u64,
}

/// Where a Mono class keeps its name; it differs a little between versions.
const NAME_OFFSETS: [u64; 4] = [0x48, 0x40, 0x50, 0x58];
/// How far behind a field its object may start.
const OBJECT_REACH: u64 = 0x200;
/// How far into an object references are looked for.
const FIELDS: u64 = 0x140;
/// Scripts between the one with the angle and the one with the body.
const DEPTH: usize = 2;
/// A Unity object keeps its native half here.
const NATIVE: u64 = 0x10;

fn pointer(process: &Process, at: u64) -> Option<u64> {
    process
        .read_pointer(at)
        .filter(|&p| p > 0x1_0000 && p < 0x7FFF_FFFF_FFFF && p % 4 == 0)
}

fn name_at(process: &Process, at: u64) -> Option<String> {
    let bytes = process.read_bytes(at, 64)?;
    let end = bytes.iter().position(|&b| b == 0)?;
    let name = std::str::from_utf8(&bytes[..end]).ok()?;
    let usual = |c: char| c.is_ascii_alphanumeric() || "_`<>".contains(c);
    (name.len() > 1 && name.chars().all(usual)).then(|| name.to_string())
}

/// The class name, if this looks like a managed object.
fn class_of(process: &Process, object: u64) -> Option<String> {
    // object → vtable → class → name
    let class = pointer(process, pointer(process, object)?)?;
    NAME_OFFSETS.iter().find_map(|&o| {
        name_at(
            process,
            process.read_pointer(class + o).filter(|&p| p != 0)?,
        )
    })
}

/// The native Rigidbody reachable from `start` through object references.
fn rigidbody(process: &Process, start: u64) -> Option<u64> {
    let mut level = vec![start];
    let mut seen = HashSet::from([start]);
    for depth in 0..=DEPTH {
        let mut next = Vec::new();
        for object in level {
            for offset in (0x10..FIELDS).step_by(8) {
                let Some(target) = pointer(process, object + offset) else {
                    continue;
                };
                if !seen.insert(target) {
                    continue;
                }
                match class_of(process, target).as_deref() {
                    Some("Rigidbody") => return pointer(process, target + NATIVE),
                    Some(_) if depth < DEPTH => next.push(target),
                    _ => {}
                }
            }
        }
        level = next;
    }
    None
}

/// A rotation followed by a position, as PhysX stores where something is.
fn pose(bytes: &[u8], at: usize) -> Option<[u32; 3]> {
    let float = |o: usize| f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let length: f32 = (0..4).map(|i| float(at + 4 * i).powi(2)).sum();
    let position = [0, 1, 2].map(|i| float(at + 16 + 4 * i));
    let velocity = [0, 1, 2].map(|i| float(at + 28 + 4 * i));
    let sane = (length - 1.0).abs() < 0.001
        && position.iter().all(|v| v.is_finite() && v.abs() < 1e6)
        && velocity.iter().all(|v| v.is_finite() && v.abs() < 1e4)
        // Scales such as 1, 1, 1 look alike but are not places.
        && !(position[0] == position[1] && position[1] == position[2]);
    sane.then(|| position.map(f32::to_bits))
}

/// The position inside the PhysX body behind a native Rigidbody. The body holds
/// the same pose twice; writing the later one moves the player.
fn physics_body(process: &Process, native: u64) -> Option<Body> {
    const SIZE: usize = 0x200;
    for offset in (0..0x100).step_by(8) {
        let Some(actor) = pointer(process, native + offset) else {
            continue;
        };
        let Some(bytes) = process.read_bytes(actor, SIZE) else {
            continue;
        };
        let poses: Vec<(usize, [u32; 3])> = (0x40..SIZE - 40)
            .step_by(4)
            .filter_map(|at| Some((at, pose(&bytes, at)?)))
            .collect();
        let twice = poses.iter().rev().find(|(at, position)| {
            poses
                .iter()
                .any(|(other, p)| *other + 16 <= *at && p == position)
        });
        if let Some(&(at, _)) = twice {
            let position = actor + at as u64 + 16;
            return Some(Body {
                position,
                velocity: position + 12,
            });
        }
    }
    None
}

/// The physics body belonging to the object that holds `field`.
pub fn player_body(process: &Process, field: u64) -> Option<Body> {
    // Walk back to where the object starts; a wrong guess leads nowhere.
    let first = (field & !7).checked_sub(0x10)?;
    (0..OBJECT_REACH / 8)
        .filter_map(|i| first.checked_sub(8 * i))
        .filter(|&object| class_of(process, object).is_some())
        .find_map(|object| physics_body(process, rigidbody(process, object)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight-byte slots, laid out like the real things.
    fn block() -> Box<[u64; 96]> {
        Box::new([0; 96])
    }

    fn at(b: &[u64; 96]) -> u64 {
        b.as_ptr() as u64
    }

    #[test]
    fn follows_objects_to_the_physics_body() {
        let names = [
            c"PlayerInput".as_ptr(),
            c"PlayerMovement".as_ptr(),
            c"Rigidbody".as_ptr(),
        ];
        // One class and vtable for each name.
        let classes: Vec<_> = names
            .iter()
            .map(|&name| {
                let mut class = block();
                class[0x48 / 8] = name as u64;
                let mut vtable = block();
                vtable[0] = at(&class);
                (class, vtable)
            })
            .collect();

        let mut actor = block();
        let floats = actor.as_mut_ptr().cast::<f32>();
        let put = |offset: usize, values: &[f32]| {
            for (i, &v) in values.iter().enumerate() {
                unsafe { floats.add(offset / 4 + i).write(v) };
            }
        };
        let pose = [0.0, 0.0, 0.0, 1.0, 702.5, 17.6, 749.4, 0.0, -14.0, 0.0];
        put(0x90, &pose);
        put(0x140, &pose);
        let mut native = block();
        native[0x60 / 8] = at(&actor);

        let mut body = block();
        body[0] = at(&classes[2].1);
        body[2] = at(&native);
        let mut movement = block();
        movement[0] = at(&classes[1].1);
        movement[0x38 / 8] = at(&body);
        let mut input = block();
        input[0] = at(&classes[0].1);
        input[0x28 / 8] = at(&movement);
        // The camera angle sits among the first script's fields.
        input[0x58 / 8] = u64::from(64.0f32.to_bits()) | u64::from(185.5f32.to_bits()) << 32;

        let process = Process::open(std::process::id()).unwrap();
        let found = player_body(&process, at(&input) + 0x58);
        let position = at(&actor) + 0x150;
        assert_eq!(
            found,
            Some(Body {
                position,
                velocity: position + 12
            })
        );
        // Nothing to follow from ordinary memory.
        let plain = block();
        assert_eq!(player_body(&process, at(&plain) + 0x100), None);
        std::hint::black_box((&actor, &native, &body, &movement, &input, &classes));
    }
}
