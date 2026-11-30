//! Keys that change saved values: hold one to raise or lower them, or press one
//! to set them. Keys come in groups that can be switched on and off.

use crate::process::{Module, Process};
use crate::table::Table;
use crate::value::parse_float;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Rises by `amount` each second while the key is held.
    #[default]
    Increase,
    /// Falls by `amount` each second while the key is held.
    Decrease,
    /// Becomes `amount` when the key is pressed.
    Set,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoundKey {
    /// Windows virtual-key code.
    pub vk: u16,
    pub label: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Bind {
    pub key: Option<BoundKey>,
    pub action: Action,
    /// As typed: a speed per second, or the value to set.
    pub amount: String,
    /// Ids of saved list entries.
    pub targets: Vec<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub id: u64,
    pub name: String,
    /// Switches the group on and off.
    pub toggle: Option<BoundKey>,
    pub binds: Vec<Bind>,
}

/// What is going on right now. Never saved, so every group starts off.
#[derive(Default)]
pub struct Runner {
    on: HashSet<u64>,
    was_down: HashSet<u16>,
    /// Parts of a whole step still owed to integer values.
    carry: HashMap<(u64, usize, u64), f64>,
}

impl Runner {
    pub fn on(&self) -> Vec<u64> {
        let mut on: Vec<u64> = self.on.iter().copied().collect();
        on.sort_unstable();
        on
    }

    pub fn set_on(&mut self, group: u64, on: bool) {
        if on {
            self.on.insert(group);
        } else {
            self.on.remove(&group);
        }
        self.carry.retain(|(g, _, _), _| *g != group);
    }

    /// Forgets held keys, for when the game is not focused.
    pub fn release(&mut self) {
        self.was_down.clear();
    }

    /// Acts on the keys held now; `seconds` is the time since the last call.
    /// Returns true when a toggle key switched a group.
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
        let down: HashSet<u16> = table
            .groups
            .iter()
            .flat_map(|g| {
                g.toggle
                    .iter()
                    .chain(g.binds.iter().filter_map(|b| b.key.as_ref()))
            })
            .map(|k| k.vk)
            .filter(|&vk| held(vk))
            .collect();
        let pressed = |vk: u16| down.contains(&vk) && !self.was_down.contains(&vk);

        let flips: Vec<u64> = table
            .groups
            .iter()
            .filter(|g| g.toggle.as_ref().is_some_and(|k| pressed(k.vk)))
            .map(|g| g.id)
            .collect();
        let fresh: HashSet<u16> = down.iter().copied().filter(|&vk| pressed(vk)).collect();
        for &id in &flips {
            self.set_on(id, !self.on.contains(&id));
        }

        for group in table.groups.iter().filter(|g| self.on.contains(&g.id)) {
            for (index, bind) in group.binds.iter().enumerate() {
                let Some(vk) = bind.key.as_ref().map(|k| k.vk) else {
                    continue;
                };
                let due = match bind.action {
                    Action::Set => fresh.contains(&vk),
                    Action::Increase | Action::Decrease => down.contains(&vk),
                };
                if !due {
                    continue;
                }
                for &id in &bind.targets {
                    let Some(entry) = table.get(id) else { continue };
                    let ty = entry.value_type;
                    let Some(address) = entry.resolve(process, modules) else {
                        continue;
                    };
                    let bytes = if bind.action == Action::Set {
                        ty.encode(&bind.amount)
                            .ok()
                            .filter(|b| b.len() <= entry.length)
                    } else {
                        let Some(rate) = parse_float(&bind.amount).filter(|_| ty.is_numeric())
                        else {
                            continue;
                        };
                        let sign = if bind.action == Action::Increase {
                            1.0
                        } else {
                            -1.0
                        };
                        let mut step = sign * rate * seconds;
                        if ty.is_integer() {
                            let owed = self.carry.entry((group.id, index, id)).or_default();
                            *owed += step;
                            step = owed.trunc();
                            *owed -= step;
                            if step == 0.0 {
                                continue;
                            }
                        }
                        // A frozen value moves the point it is held at.
                        frozen
                            .get(&id)
                            .cloned()
                            .or_else(|| process.read_bytes(address, entry.length))
                            .map(|now| ty.nudge(&now, step))
                    };
                    let Some(bytes) = bytes else { continue };
                    // A failed write shows up as an unchanged value in the list.
                    let _ = process.write(address, &bytes);
                    if let Some(kept) = frozen.get_mut(&id) {
                        *kept = bytes;
                    }
                }
            }
        }
        self.was_down = down;
        !flips.is_empty()
    }
}
