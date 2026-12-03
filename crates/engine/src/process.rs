//! Process listing, attaching, memory regions and raw reads/writes.

use crate::Result;
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};

#[derive(Clone, Debug, Serialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    /// Title of a visible top-level window, if the process has one.
    pub title: Option<String>,
    /// Memory in use (the working set), in bytes. A virtual machine, which
    /// holds a game's memory, is the biggest process of its name. 0 if unknown.
    pub memory: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Module {
    pub name: String,
    pub base: u64,
    pub size: u64,
    /// The file it was loaded from.
    #[serde(skip)]
    pub path: String,
}

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub base: u64,
    pub size: u64,
    pub writable: bool,
    pub executable: bool,
    /// Memory-mapped file or shared section.
    pub mapped: bool,
}

struct Snapshot(HANDLE);

impl Snapshot {
    fn new(flags: u32, pid: u32) -> Result<Self> {
        // Module snapshots can fail transiently while a process is loading.
        for _ in 0..8 {
            let h = unsafe { CreateToolhelp32Snapshot(flags, pid) };
            if h != INVALID_HANDLE_VALUE {
                return Ok(Self(h));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err(format!(
            "snapshot failed: {}",
            std::io::Error::last_os_error()
        ))
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn wide_to_string(w: &[u16]) -> String {
    let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..len])
}

unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> i32 {
    let map = &mut *(lparam as *mut HashMap<u32, String>);
    if IsWindowVisible(hwnd) != 0 {
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            map.entry(pid)
                .or_insert_with(|| String::from_utf16_lossy(&buf[..n as usize]));
        }
    }
    1
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(
        class: u32,
        buffer: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> i32;
}

/// Memory in use (the working set) of every process, by pid. It is read from
/// one system-wide list, so no process is opened: some games take a handle on
/// themselves for an attack.
fn memory_in_use() -> HashMap<u32, u64> {
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const PID: usize = 80;
    const WORKING_SET: usize = 144;
    let mut buffer = vec![0u8; 1 << 20];
    for _ in 0..8 {
        let mut needed = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut needed,
            )
        };
        // STATUS_INFO_LENGTH_MISMATCH: the list grew; try with room to spare.
        if status as u32 == 0xC000_0004 {
            buffer.resize(needed as usize + (64 << 10), 0);
            continue;
        }
        if status < 0 {
            break;
        }
        let word = |at: usize| u64::from_le_bytes(buffer[at..at + 8].try_into().unwrap());
        let mut out = HashMap::new();
        let mut at = 0usize;
        while at + WORKING_SET + 8 <= buffer.len() {
            out.insert(word(at + PID) as u32, word(at + WORKING_SET));
            let next = u32::from_le_bytes(buffer[at..at + 4].try_into().unwrap()) as usize;
            if next == 0 {
                break;
            }
            at += next;
        }
        return out;
    }
    HashMap::new()
}

/// All processes, those with a visible window first.
pub fn list_processes() -> Result<Vec<ProcessInfo>> {
    let mut titles: HashMap<u32, String> = HashMap::new();
    unsafe { EnumWindows(Some(collect_window), &mut titles as *mut _ as LPARAM) };
    let memory = memory_in_use();

    let snap = Snapshot::new(TH32CS_SNAPPROCESS, 0)?;
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut out = Vec::new();
    let mut ok = unsafe { Process32FirstW(snap.0, &mut entry) };
    while ok != 0 {
        let pid = entry.th32ProcessID;
        if pid > 4 && pid != std::process::id() {
            out.push(ProcessInfo {
                pid,
                name: wide_to_string(&entry.szExeFile),
                title: titles.get(&pid).cloned(),
                memory: memory.get(&pid).copied().unwrap_or(0),
            });
        }
        ok = unsafe { Process32NextW(snap.0, &mut entry) };
    }
    out.sort_by_key(|p| (p.title.is_none(), p.name.to_lowercase(), p.pid));
    Ok(out)
}

pub struct Process {
    handle: HANDLE,
    pub pid: u32,
    pub name: String,
    /// 8 for 64-bit targets, 4 for 32-bit (WOW64) targets.
    pub pointer_size: u8,
    /// Start time of the process. Identifies one run of a game, even if a pid is reused.
    pub session: u64,
    /// Whether it owns a visible window, and when that was last looked up.
    windowed: std::sync::Mutex<Option<(std::time::Instant, bool)>>,
}

// SAFETY: a process handle may be used from any thread.
unsafe impl Send for Process {}
unsafe impl Sync for Process {}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

impl Process {
    pub fn open(pid: u32) -> Result<Self> {
        let access = PROCESS_VM_READ
            | PROCESS_VM_WRITE
            | PROCESS_VM_OPERATION
            | PROCESS_QUERY_INFORMATION
            | PROCESS_SYNCHRONIZE;
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            return Err(format!(
                "Could not open process {pid}: {}. If the program runs as administrator, run this app as administrator too.",
                std::io::Error::last_os_error()
            ));
        }
        let mut wow64 = 0;
        unsafe { IsWow64Process(handle, &mut wow64) };
        let name = list_processes()?
            .into_iter()
            .find(|p| p.pid == pid)
            .map(|p| p.name)
            .unwrap_or_else(|| format!("pid {pid}"));
        let mut times: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [created, exited, kernel, user] = &mut times;
        unsafe { GetProcessTimes(handle, created, exited, kernel, user) };
        let session = (times[0].dwHighDateTime as u64) << 32 | times[0].dwLowDateTime as u64;
        Ok(Self {
            handle,
            pid,
            name,
            pointer_size: if wow64 != 0 { 4 } else { 8 },
            session,
            windowed: std::sync::Mutex::new(None),
        })
    }

    /// Whether the player is using this program: its window has focus. A game
    /// in an emulator or virtual machine has no window of its own (the window
    /// belongs to the program that runs it), so for such a process any other
    /// program in front counts.
    pub fn has_focus(&self) -> bool {
        let front = crate::input::foreground_pid();
        front == self.pid || (front != 0 && front != std::process::id() && !self.owns_window())
    }

    /// Looked up at most once a second, as enumerating windows is not free.
    fn owns_window(&self) -> bool {
        let mut cached = self.windowed.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, owns)) = *cached {
            if at.elapsed() < std::time::Duration::from_secs(1) {
                return owns;
            }
        }
        struct Search {
            pid: u32,
            found: bool,
        }
        unsafe extern "system" fn each(window: HWND, param: LPARAM) -> i32 {
            let search = &mut *(param as *mut Search);
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            if pid == search.pid && IsWindowVisible(window) != 0 {
                search.found = true;
                return 0;
            }
            1
        }
        let mut search = Search {
            pid: self.pid,
            found: false,
        };
        unsafe { EnumWindows(Some(each), &mut search as *mut Search as LPARAM) };
        *cached = Some((std::time::Instant::now(), search.found));
        search.found
    }

    pub fn is_alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle, 0) == WAIT_TIMEOUT }
    }

    pub fn modules(&self) -> Result<Vec<Module>> {
        let snap = Snapshot::new(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, self.pid)?;
        let mut entry: MODULEENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
        let mut out = Vec::new();
        let mut ok = unsafe { Module32FirstW(snap.0, &mut entry) };
        while ok != 0 {
            out.push(Module {
                name: wide_to_string(&entry.szModule),
                base: entry.modBaseAddr as u64,
                size: entry.modBaseSize as u64,
                path: wide_to_string(&entry.szExePath),
            });
            ok = unsafe { Module32NextW(snap.0, &mut entry) };
        }
        out.sort_by_key(|m| m.base);
        Ok(out)
    }

    /// Committed, readable regions. Guard pages are skipped so we never trip them.
    pub fn regions(&self) -> Vec<Region> {
        let mut out = Vec::new();
        let mut addr = 0usize;
        loop {
            let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            let n = unsafe {
                VirtualQueryEx(
                    self.handle,
                    addr as *const c_void,
                    &mut info,
                    std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if n == 0 {
                break;
            }
            let p = info.Protect;
            if info.State == MEM_COMMIT && p & (PAGE_GUARD | PAGE_NOACCESS) == 0 {
                let writable = p
                    & (PAGE_READWRITE
                        | PAGE_WRITECOPY
                        | PAGE_EXECUTE_READWRITE
                        | PAGE_EXECUTE_WRITECOPY)
                    != 0;
                let executable = p
                    & (PAGE_EXECUTE
                        | PAGE_EXECUTE_READ
                        | PAGE_EXECUTE_READWRITE
                        | PAGE_EXECUTE_WRITECOPY)
                    != 0;
                out.push(Region {
                    base: info.BaseAddress as u64,
                    size: info.RegionSize as u64,
                    writable,
                    executable,
                    mapped: info.Type == MEM_MAPPED,
                });
            }
            let next = (info.BaseAddress as usize).checked_add(info.RegionSize);
            match next {
                Some(n) if n > addr => addr = n,
                _ => break,
            }
        }
        out
    }

    /// Whether the memory at `addr` is a shared section, which is how a virtual
    /// machine's RAM is held.
    pub fn is_mapped(&self, addr: u64) -> bool {
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let n = unsafe {
            VirtualQueryEx(
                self.handle,
                addr as usize as *const c_void,
                &mut info,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        n != 0 && info.State == MEM_COMMIT && info.Type == MEM_MAPPED
    }

    /// Reads exactly `buf.len()` bytes or fails.
    pub fn read(&self, addr: u64, buf: &mut [u8]) -> bool {
        let mut got = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                self.handle,
                addr as usize as *const c_void,
                buf.as_mut_ptr() as *mut c_void,
                buf.len(),
                &mut got,
            )
        };
        ok != 0 && got == buf.len()
    }

    /// Reads as much as possible, page by page if a whole read fails.
    /// Returns the length of the readable prefix.
    pub fn read_prefix(&self, addr: u64, buf: &mut [u8]) -> usize {
        if self.read(addr, buf) {
            return buf.len();
        }
        let mut done = 0;
        while done < buf.len() {
            let at = addr + done as u64;
            let to_page_end = 0x1000 - (at & 0xfff) as usize;
            let n = to_page_end.min(buf.len() - done);
            if !self.read(at, &mut buf[done..done + n]) {
                break;
            }
            done += n;
        }
        done
    }

    pub fn read_bytes(&self, addr: u64, len: usize) -> Option<Vec<u8>> {
        let mut buf = vec![0; len];
        self.read(addr, &mut buf).then_some(buf)
    }

    pub fn read_pointer(&self, addr: u64) -> Option<u64> {
        let mut buf = [0u8; 8];
        self.read(addr, &mut buf[..self.pointer_size as usize])
            .then(|| u64::from_le_bytes(buf))
    }

    pub fn write(&self, addr: u64, data: &[u8]) -> Result<()> {
        let mut done = 0usize;
        let ok = unsafe {
            WriteProcessMemory(
                self.handle,
                addr as usize as *const c_void,
                data.as_ptr() as *const c_void,
                data.len(),
                &mut done,
            )
        };
        if ok != 0 && done == data.len() {
            Ok(())
        } else {
            Err(format!(
                "Could not write {addr:#x}: {}",
                std::io::Error::last_os_error()
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_use_is_read_without_opening_processes() {
        let sizes = memory_in_use();
        let mine = sizes[&std::process::id()];
        assert!(mine > (1 << 20) && mine < (64 << 30), "{mine}");
        let listed = list_processes().unwrap();
        // This test process is left out of the list; others carry a size.
        assert!(listed.iter().filter(|p| p.memory > 0).count() > 5);
    }
}
