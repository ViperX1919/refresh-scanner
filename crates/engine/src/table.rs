//! The saved address list, stored per game.

use crate::process::{Module, Process};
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
}

#[derive(Default, Serialize, Deserialize)]
pub struct Table {
    next_id: u64,
    pub entries: Vec<Entry>,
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

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }
}
