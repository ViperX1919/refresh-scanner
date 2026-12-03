//! The saved address list, stored per game.

use crate::binds::Group;
use crate::fly::Fly;
use crate::process::{Module, Process};
use crate::surround::Surround;
use crate::value::ValueType;
use crate::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where a saved value lives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Location {
    /// A raw address. Only meaningful for the process run it was found in.
    Absolute { address: u64, session: u64 },
    /// `module + offset`: survives restarts.
    Module { module: String, offset: u64 },
    /// Start at `module + offset`, then for each entry: read the pointer, add it.
    Pointer {
        module: String,
        offset: u64,
        offsets: Vec<i64>,
    },
}

fn module_base(modules: &[Module], name: &str) -> Option<u64> {
    modules
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case(name))
        .map(|m| m.base)
}

impl Location {
    /// Prefers a module-relative form when the address is inside a module.
    pub fn from_address(address: u64, session: u64, modules: &[Module]) -> Self {
        match modules
            .iter()
            .find(|m| address >= m.base && address - m.base < m.size)
        {
            Some(m) => Self::Module {
                module: m.name.clone(),
                offset: address - m.base,
            },
            None => Self::Absolute { address, session },
        }
    }

    /// `None` when stale, the module is not loaded, or a pointer is broken.
    pub fn resolve(&self, process: &Process, modules: &[Module]) -> Option<u64> {
        match self {
            Self::Absolute { address, session } => {
                (*session == process.session).then_some(*address)
            }
            Self::Module { module, offset } => module_base(modules, module)?.checked_add(*offset),
            Self::Pointer {
                module,
                offset,
                offsets,
            } => {
                let mut at = module_base(modules, module)?.checked_add(*offset)?;
                for &step in offsets {
                    let target = process.read_pointer(at).filter(|&p| p != 0)?;
                    at = target.checked_add_signed(step)?;
                }
                Some(at)
            }
        }
    }

    /// The place `delta` bytes further along, reached the same way. This is
    /// how a pointer to Y also gives X, which sits just before it.
    pub fn shifted(&self, delta: i64) -> Self {
        let mut moved = self.clone();
        match &mut moved {
            Self::Absolute { address, .. } => *address = address.wrapping_add_signed(delta),
            Self::Module { offset, .. } => *offset = offset.wrapping_add_signed(delta),
            Self::Pointer {
                offset, offsets, ..
            } => match offsets.last_mut() {
                Some(last) => *last += delta,
                None => *offset = offset.wrapping_add_signed(delta),
            },
        }
        moved
    }

    pub fn describe(&self) -> String {
        let hex = |v: i64| {
            if v < 0 {
                format!("-{:X}", v.unsigned_abs())
            } else {
                format!("{v:X}")
            }
        };
        match self {
            Self::Absolute { address, .. } => format!("{address:X}"),
            Self::Module { module, offset } => format!("{module}+{offset:X}"),
            Self::Pointer {
                module,
                offset,
                offsets,
            } => format!(
                "[{module}+{offset:X}] {}",
                offsets
                    .iter()
                    .map(|&o| hex(o))
                    .collect::<Vec<_>>()
                    .join(" → ")
            ),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub group: String,
    pub location: Location,
    pub value_type: ValueType,
    /// Bytes to show for text and byte entries.
    pub length: usize,
    /// Other pointers to the same value, found by the pointer finder.
    #[serde(default)]
    pub backups: Vec<Location>,
    /// What lies around the value, to find it again once its address has changed.
    #[serde(default)]
    pub surround: Option<Surround>,
}

impl Entry {
    /// An unsaved entry for the value of the same type just after this one
    /// (`direction` 1) or just before it (-1). A name such as "Player Y"
    /// becomes "Player X".
    pub fn neighbour(&self, direction: i64) -> Self {
        let delta = direction * self.length as i64;
        let mut words: Vec<String> = self.name.split(' ').map(String::from).collect();
        let renamed = words.iter_mut().any(|word| {
            let next = match (word.as_str(), direction) {
                ("y", -1) => "x",
                ("Y", -1) => "X",
                ("x", 1) => "y",
                ("X", 1) => "Y",
                ("y", 1) => "z",
                ("Y", 1) => "Z",
                _ => return false,
            };
            *word = next.into();
            true
        });
        Self {
            id: 0,
            name: if renamed {
                words.join(" ")
            } else {
                format!("{} {delta:+}", self.name)
            },
            group: self.group.clone(),
            location: self.location.shifted(delta),
            value_type: self.value_type,
            length: self.length,
            backups: self.backups.iter().map(|l| l.shifted(delta)).collect(),
            surround: None,
        }
    }

    /// Where the value is now. With backups, the address most of them agree on
    /// wins, so one pointer going wrong does not matter.
    pub fn resolve(&self, process: &Process, modules: &[Module]) -> Option<u64> {
        let address = self.resolve_location(process, modules)?;
        // In a virtual machine an address can be reused by something else.
        match &self.surround {
            Some(s) if s.verify && !s.holds(process, address) => None,
            _ => Some(address),
        }
    }

    fn resolve_location(&self, process: &Process, modules: &[Module]) -> Option<u64> {
        if self.backups.is_empty() {
            return self.location.resolve(process, modules);
        }
        let found: Vec<u64> = std::iter::once(&self.location)
            .chain(&self.backups)
            .filter_map(|l| l.resolve(process, modules))
            .filter(|&a| process.read(a, &mut [0]))
            .collect();
        // `max_by_key` keeps the last of equals; reversed, that is the best ranked.
        found
            .iter()
            .rev()
            .max_by_key(|&&a| found.iter().filter(|&&b| b == a).count())
            .copied()
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct Table {
    next_id: u64,
    pub entries: Vec<Entry>,
    /// Keybinds that act on the entries.
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub fly: Fly,
}

impl Table {
    pub fn path(data_dir: &Path, process_name: &str) -> PathBuf {
        let safe: String = process_name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " ._-".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        data_dir.join("games").join(safe).join("table.json")
    }

    /// A missing file is an empty table. A damaged one is an error, so that
    /// saving does not silently overwrite it.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| format!("{} is damaged: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(&tmp, path)
        };
        write().map_err(|e| format!("Cannot save {}: {e}", path.display()))
    }

    pub fn add(&mut self, mut entry: Entry) -> u64 {
        self.next_id += 1;
        entry.id = self.next_id;
        self.entries.push(entry);
        self.next_id
    }

    /// Also takes the entries out of any keybinds and flying.
    pub fn remove(&mut self, ids: &[u64]) {
        self.entries.retain(|e| !ids.contains(&e.id));
        self.fly.forget(ids);
        for bind in self.groups.iter_mut().flat_map(|g| &mut g.binds) {
            bind.targets.retain(|id| !ids.contains(id));
        }
    }

    /// Replaces the keybind groups, numbering the new ones.
    pub fn set_groups(&mut self, mut groups: Vec<Group>) {
        for group in groups.iter_mut().filter(|g| g.id == 0) {
            self.next_id += 1;
            group.id = self.next_id;
        }
        self.groups = groups;
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }
}
