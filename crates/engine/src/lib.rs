//! Memory scanning engine. User mode only: it reads and writes through the normal
//! Windows APIs and never injects code into the target.

pub mod auto;
pub mod autofind;
pub mod binds;
pub mod debug;
pub mod fly;
pub mod input;
pub mod pointer;
pub mod process;
pub mod scan;
pub mod surround;
pub mod table;
pub mod unity;
pub mod value;

pub use process::{Module, Process, ProcessInfo, Region};
pub use scan::{Compare, Hit, Progress, ScanOptions, Scanner, SortBy};
pub use value::{Pattern, ValueType};

pub type Result<T> = std::result::Result<T, String>;
