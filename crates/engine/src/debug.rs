//! "What writes this" and "what accesses this".
//!
//! Works like a debugger's data breakpoint: the processor is told to stop the
//! thread right after anything touches the watched bytes, and the instruction
//! that did it is recorded. No game code is patched. The game only runs
//! slower while it is being watched, and goes back to normal on stop.
//!
//! This reaches ordinary Windows programs only. A game inside a virtual
//! machine is touched by the guest processor, not by a Windows thread, so
//! nothing is ever reported for it.

use crate::process::{Module, Process};
use crate::Result;
use iced_x86::{Decoder, DecoderOptions, Formatter, IntelFormatter, Register};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    ContinueDebugEvent, DebugActiveProcess, DebugActiveProcessStop, DebugSetProcessKillOnExit,
    GetThreadContext, SetThreadContext, WaitForDebugEvent, CONTEXT, DEBUG_EVENT,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::Threading::{
    OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SET_CONTEXT,
    THREAD_SUSPEND_RESUME,
};

// Debug event codes and statuses, written out so their types are plain.
const EXCEPTION_EVENT: u32 = 1;
const CREATE_THREAD_EVENT: u32 = 2;
const CREATE_PROCESS_EVENT: u32 = 3;
const EXIT_THREAD_EVENT: u32 = 4;
const EXIT_PROCESS_EVENT: u32 = 5;
const CONTINUE: i32 = 0x0001_0002;
const NOT_HANDLED: i32 = 0x8001_0001u32 as i32;
const SINGLE_STEP: i32 = 0x8000_0004u32 as i32;
/// Control, integer and debug registers of a 64-bit thread.
const CONTEXT_FLAGS: u32 = 0x0010_0013;
/// The enable, read/write and length fields of the first debug register.
const SLOT_0: u64 = 0x3 | (0xF << 16);
/// How many bytes before the stop are searched for the instruction that did it.
const LOOKBACK: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Watch {
    /// Stops when the bytes are written.
    Write,
    /// Stops when the bytes are read or written; the processor cannot tell them apart.
    Access,
}

/// One place in the program that touched the bytes.
#[derive(Clone, Serialize)]
pub struct Culprit {
    /// The instruction that did it.
    pub address: u64,
    /// `GameAssembly.dll+1A2B3C`, when it lies inside a module.
    pub place: Option<String>,
    pub count: u64,
    /// The instruction as text, e.g. `mov [rax+1Ch],ecx`.
    pub text: String,
    /// The registers when it last happened.
    pub registers: Vec<(String, u64)>,
    /// A register holding the start of the thing the value belongs to, its
    /// value, and how far into it the watched bytes are.
    pub base: Option<(String, u64, i64)>,
    /// The address is written into the code itself, so it never moves.
    pub fixed: bool,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    finished: AtomicBool,
    total: AtomicU64,
    error: Mutex<Option<String>>,
    hits: Mutex<HashMap<u64, Culprit>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A running watch. Dropping it detaches and puts everything back.
pub struct Watcher {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

pub struct State {
    pub running: bool,
    pub total: u64,
    pub error: Option<String>,
    /// Most often hit first.
    pub hits: Vec<Culprit>,
}

impl Watcher {
    /// Watches `size` bytes at `address`. The size is rounded down to what the
    /// processor can watch: 1, 2, 4 or 8 bytes, lined up.
    pub fn start(process: Arc<Process>, address: u64, size: usize, mode: Watch) -> Result<Self> {
        if process.pointer_size != 8 {
            return Err("Watching works on 64-bit programs only".into());
        }
        if !process.is_alive() {
            return Err("The program is not running".into());
        }
        let mut size = match size {
            0 | 1 => 1,
            2 | 3 => 2,
            4..=7 => 4,
            _ => 8,
        };
        while size > 1 && !address.is_multiple_of(size) {
            size /= 2;
        }
        let shared = Arc::new(Shared::default());
        let (ready, wait) = mpsc::channel();
        let thread = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("watch".into())
                .spawn(move || {
                    run(process, address, size, mode, &shared, ready);
                    shared.finished.store(true, Relaxed);
                })
                .map_err(|e| e.to_string())?
        };
        let attached = wait
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| Err("The program did not answer".into()));
        let watcher = Self {
            shared,
            thread: Some(thread),
        };
        attached.map(|()| watcher)
    }

    pub fn state(&self) -> State {
        let mut hits: Vec<Culprit> = locked(&self.shared.hits).values().cloned().collect();
        hits.sort_by(|a, b| b.count.cmp(&a.count).then(a.address.cmp(&b.address)));
        State {
            running: !self.shared.finished.load(Relaxed),
            total: self.shared.total.load(Relaxed),
            error: locked(&self.shared.error).clone(),
            hits,
        }
    }

    pub fn stop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The processor needs a thread's saved state lined up on 16 bytes, which the
/// plain Windows type does not promise.
#[repr(C, align(16))]
struct Context(CONTEXT);

impl Context {
    fn new() -> Self {
        let mut context: CONTEXT = unsafe { std::mem::zeroed() };
        context.ContextFlags = CONTEXT_FLAGS;
        Self(context)
    }
}

/// The general registers, in the order the processor numbers them.
#[derive(Clone, Copy, Default)]
struct Regs {
    r: [u64; 16],
    rip: u64,
}

const NAMES: [&str; 16] = [
    "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13",
    "r14", "r15",
];

impl Regs {
    fn of(c: &CONTEXT) -> Self {
        Self {
            r: [
                c.Rax, c.Rcx, c.Rdx, c.Rbx, c.Rsp, c.Rbp, c.Rsi, c.Rdi, c.R8, c.R9, c.R10, c.R11,
                c.R12, c.R13, c.R14, c.R15,
            ],
            rip: c.Rip,
        }
    }

    fn get(&self, register: Register) -> Option<(usize, u64)> {
        register.is_gpr().then(|| {
            let n = register.full_register().number();
            (n, self.r[n])
        })
    }
}

/// What the instruction just before `rip` was, and how it reached `target`.
struct Decoded {
    start: u64,
    text: String,
    base: Option<(String, u64, i64)>,
    fixed: bool,
}

fn decode_before(process: &Process, regs: &Regs, target: u64) -> Option<Decoded> {
    let rip = regs.rip;
    let mut code = vec![0u8; LOOKBACK];
    let mut from = rip.checked_sub(LOOKBACK as u64)?;
    // The page before may not be readable; use what there is of this one.
    if !process.read(from, &mut code) {
        from = from.max(rip & !0xFFF);
        code.truncate((rip - from) as usize);
        if code.is_empty() || !process.read(from, &mut code) {
            return None;
        }
    }
    // Instructions are different lengths, so there is no telling where the
    // last one began. Sweep forward from every possible start and see which
    // lengths of last instruction come up most.
    let mut votes: HashMap<usize, u32> = HashMap::new();
    for back in 1..=code.len() {
        let begin = code.len() - back;
        let mut decoder =
            Decoder::with_ip(64, &code[begin..], rip - back as u64, DecoderOptions::NONE);
        let mut last = 0;
        let mut whole = true;
        while decoder.can_decode() {
            let instruction = decoder.decode();
            if instruction.is_invalid() {
                whole = false;
                break;
            }
            last = instruction.len();
        }
        if whole && last > 0 {
            *votes.entry(last).or_default() += 1;
        }
    }
    let (&length, _) = votes.iter().max_by_key(|&(&len, &count)| (count, len))?;
    let mut decoder = Decoder::with_ip(
        64,
        &code[code.len() - length..],
        rip - length as u64,
        DecoderOptions::NONE,
    );
    let instruction = decoder.decode();
    let mut text = String::new();
    IntelFormatter::new().format(&instruction, &mut text);

    let mut base = None;
    let fixed = instruction.is_ip_rel_memory_operand();
    if !fixed && instruction.memory_index() == Register::None {
        if let Some((n, value)) = regs.get(instruction.memory_base()) {
            let offset = target as i64 - value as i64;
            if offset.unsigned_abs() < 0x10_0000 {
                base = Some((NAMES[n].to_string(), value, offset));
            }
        }
    }
    Some(Decoded {
        start: rip - length as u64,
        text,
        base,
        fixed,
    })
}

struct Threads {
    handles: HashMap<u32, HANDLE>,
    address: u64,
    /// The read/write and length bits for the first debug register.
    bits: u64,
}

impl Threads {
    /// Points one thread's debug register at the watched bytes.
    fn arm(&mut self, id: u32) {
        if self.handles.contains_key(&id) {
            return;
        }
        let access = THREAD_GET_CONTEXT | THREAD_SET_CONTEXT | THREAD_SUSPEND_RESUME;
        let handle = unsafe { OpenThread(access, 0, id) };
        if handle.is_null() {
            return;
        }
        let mut aligned = Context::new();
        let context = &mut aligned.0;
        if unsafe { GetThreadContext(handle, context) } == 0 {
            unsafe { CloseHandle(handle) };
            return;
        }
        context.Dr0 = self.address;
        context.Dr6 = 0;
        context.Dr7 = (context.Dr7 & !SLOT_0) | 1 | self.bits;
        if unsafe { SetThreadContext(handle, context) } == 0 {
            unsafe { CloseHandle(handle) };
            return;
        }
        self.handles.insert(id, handle);
    }

    fn arm_all(&mut self, pid: u32) {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot.is_null() || snapshot as isize == -1 {
            return;
        }
        let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut ok = unsafe { Thread32First(snapshot, &mut entry) };
        while ok != 0 {
            if entry.th32OwnerProcessID == pid {
                self.arm(entry.th32ThreadID);
            }
            ok = unsafe { Thread32Next(snapshot, &mut entry) };
        }
        unsafe { CloseHandle(snapshot) };
    }

    /// Takes the watch off every thread.
    fn disarm_all(&mut self) {
        for (_, handle) in self.handles.drain() {
            unsafe {
                // Threads that are running have to be paused to change them.
                SuspendThread(handle);
                let mut aligned = Context::new();
                let context = &mut aligned.0;
                if GetThreadContext(handle, context) != 0 {
                    context.Dr0 = 0;
                    context.Dr6 = 0;
                    context.Dr7 &= !SLOT_0;
                    SetThreadContext(handle, context);
                }
                ResumeThread(handle);
                CloseHandle(handle);
            }
        }
    }
}

/// Looks the place up in the modules, listing them again at most once a second.
struct Places {
    modules: Vec<Module>,
    listed: Option<Instant>,
}

impl Places {
    fn name(&mut self, process: &Process, address: u64) -> Option<String> {
        let find = |modules: &[Module]| {
            modules
                .iter()
                .find(|m| address >= m.base && address < m.base + m.size)
                .map(|m| format!("{}+{:X}", m.name, address - m.base))
        };
        if let found @ Some(_) = find(&self.modules) {
            return found;
        }
        if self
            .listed
            .is_none_or(|at| at.elapsed() > Duration::from_secs(1))
        {
            self.listed = Some(Instant::now());
            self.modules = process.modules().unwrap_or_default();
        }
        find(&self.modules)
    }
}

fn run(
    process: Arc<Process>,
    address: u64,
    size: u64,
    mode: Watch,
    shared: &Shared,
    ready: mpsc::Sender<Result<()>>,
) {
    let pid = process.pid;
    if unsafe { DebugActiveProcess(pid) } == 0 {
        let _ = ready.send(Err(format!(
            "Could not attach the watcher: {}. Another debugger may already be attached, or the game may block it.",
            std::io::Error::last_os_error()
        )));
        return;
    }
    // Closing this app must never take the game with it.
    unsafe { DebugSetProcessKillOnExit(0) };
    let _ = ready.send(Ok(()));

    let length_bits = match size {
        1 => 0b00,
        2 => 0b01,
        4 => 0b11,
        _ => 0b10,
    };
    let access_bits = if mode == Watch::Write { 0b01 } else { 0b11 };
    let mut threads = Threads {
        handles: HashMap::new(),
        address,
        bits: (access_bits << 16) | (length_bits << 18),
    };
    let mut places = Places {
        modules: Vec::new(),
        listed: None,
    };
    let mut gone = false;
    while !shared.stop.load(Relaxed) {
        let mut event: DEBUG_EVENT = unsafe { std::mem::zeroed() };
        if unsafe { WaitForDebugEvent(&mut event, 100) } == 0 {
            if !process.is_alive() {
                gone = true;
                break;
            }
            continue;
        }
        let thread = event.dwThreadId;
        let mut status = CONTINUE;
        match event.dwDebugEventCode {
            CREATE_PROCESS_EVENT => threads.arm_all(pid),
            CREATE_THREAD_EVENT => threads.arm(thread),
            EXIT_THREAD_EVENT => {
                if let Some(handle) = threads.handles.remove(&thread) {
                    unsafe { CloseHandle(handle) };
                }
            }
            EXIT_PROCESS_EVENT => gone = true,
            EXCEPTION_EVENT => {
                let code = unsafe { event.u.Exception.ExceptionRecord.ExceptionCode };
                // The break-in thread the attach itself starts is ours to swallow.
                let injected = code == 0x8000_0003u32 as i32;
                let ours = code == SINGLE_STEP && threads.handles.contains_key(&thread);
                if ours {
                    on_stop(&process, &mut threads, thread, address, shared, &mut places);
                } else if !injected {
                    status = NOT_HANDLED;
                }
            }
            _ => {}
        }
        unsafe { ContinueDebugEvent(event.dwProcessId, thread, status) };
        if gone {
            break;
        }
    }
    threads.disarm_all();
    if !gone {
        unsafe { DebugActiveProcessStop(pid) };
    }
}

/// A watched access happened on `thread`, which is stopped right after it.
fn on_stop(
    process: &Process,
    threads: &mut Threads,
    thread: u32,
    target: u64,
    shared: &Shared,
    places: &mut Places,
) {
    let handle = threads.handles[&thread];
    let mut aligned = Context::new();
    let context = &mut aligned.0;
    if unsafe { GetThreadContext(handle, context) } == 0 {
        return;
    }
    // Only a stop caused by our register counts; the status says which.
    if context.Dr6 & 1 == 0 {
        return;
    }
    context.Dr6 = 0;
    unsafe { SetThreadContext(handle, context) };
    shared.total.fetch_add(1, Relaxed);

    let regs = Regs::of(context);
    let registers: Vec<(String, u64)> = NAMES
        .iter()
        .zip(regs.r)
        .map(|(name, value)| (name.to_string(), value))
        .chain([("rip".to_string(), regs.rip)])
        .collect();
    // Hits are keyed by where the thread stopped, which is the next instruction.
    if let Some(culprit) = locked(&shared.hits).get_mut(&regs.rip) {
        culprit.count += 1;
        culprit.registers = registers;
        if let Some(base) = decode_base(culprit, &regs, target) {
            culprit.base = base;
        }
        return;
    }
    let decoded = decode_before(process, &regs, target);
    let address = decoded.as_ref().map_or(regs.rip, |d| d.start);
    let culprit = Culprit {
        address,
        place: places.name(process, address),
        count: 1,
        text: decoded.as_ref().map_or_else(
            || "(could not read the instruction)".into(),
            |d| d.text.clone(),
        ),
        registers,
        base: decoded.as_ref().and_then(|d| d.base.clone()),
        fixed: decoded.as_ref().is_some_and(|d| d.fixed),
    };
    locked(&shared.hits).insert(regs.rip, culprit);
}

/// Works out the base again from the registers of a repeat hit.
fn decode_base(culprit: &Culprit, regs: &Regs, target: u64) -> Option<Option<(String, u64, i64)>> {
    let (name, _, _) = culprit.base.as_ref()?;
    let n = NAMES.iter().position(|r| r == name)?;
    let value = regs.r[n];
    let offset = target as i64 - value as i64;
    Some((offset.unsigned_abs() < 0x10_0000).then(|| (name.clone(), value, offset)))
}
