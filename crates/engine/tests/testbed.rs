//! Scanner tests against the real testbed process.

use engine::auto::{AutoScan, Direction, Movement, Outcome};
use engine::table::{Location, Table};
use engine::{Compare, Process, Progress, ScanOptions, Scanner, ValueType};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Testbed {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    info: Value,
}

impl Testbed {
    fn start() -> Self {
        // CARGO_TARGET_TMPDIR is target/tmp.
        let profile = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .unwrap()
            .join(profile)
            .join("testbed.exe");
        assert!(path.exists(), "build it first: cargo build -p testbed");
        let mut child = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let info = read_line(&mut output);
        Self {
            child,
            input,
            output,
            info,
        }
    }

    fn send(&mut self, command: &str) {
        writeln!(self.input, "{command}").unwrap();
        self.info = read_line(&mut self.output);
    }

    fn address(&self, key: &str) -> u64 {
        self.info[key].as_u64().unwrap()
    }

    fn attach(&self) -> Process {
        Process::open(self.child.id()).unwrap()
    }
}

impl Drop for Testbed {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_line(output: &mut BufReader<ChildStdout>) -> Value {
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

fn scan_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("scans")
}

fn first(process: &Process, ty: ValueType, compare: Compare) -> Scanner {
    Scanner::first(
        process,
        ty,
        &compare,
        ScanOptions::default(),
        &scan_dir(),
        &Progress::default(),
    )
    .unwrap()
}

fn next(scanner: &mut Scanner, process: &Process, compare: Compare) {
    scanner
        .next(process, &compare, &Progress::default())
        .unwrap();
}

fn addresses(scanner: &Scanner) -> Vec<u64> {
    scanner
        .hits(0, 100_000)
        .unwrap()
        .iter()
        .map(|h| h.address)
        .collect()
}

fn exact(v: &str) -> Compare {
    Compare::Exact { value: v.into() }
}

#[test]
fn exact_scan_narrows_to_health() {
    let mut bed = Testbed::start();
    let process = bed.attach();
    let health = bed.address("player") + 0x28;

    bed.send("health 31337");
    let mut scan = first(&process, ValueType::I32, exact("31337"));
    assert!(addresses(&scan).contains(&health));

    bed.send("health 31338");
    next(&mut scan, &process, exact("31338"));
    assert!(addresses(&scan).contains(&health));
    assert!(scan.count() < 20);
}

#[test]
fn unknown_value_scan_finds_a_float_position() {
    let mut bed = Testbed::start();
    let process = bed.attach();
    let x = bed.address("player") + 0x20;

    let mut scan = first(&process, ValueType::F32, Compare::Unknown);
    let everything = scan.count();
    assert!(everything > 1000);

    bed.send("move 5 0");
    next(&mut scan, &process, Compare::Increased);
    assert!(addresses(&scan).contains(&x), "x missing after increase");
    assert!(scan.count() < everything);

    next(&mut scan, &process, Compare::Unchanged);
    bed.send("move -2 0");
    next(&mut scan, &process, Compare::Decreased);
    assert!(addresses(&scan).contains(&x), "x missing after decrease");

    // 12.5 + 5 - 2
    next(&mut scan, &process, exact("15.5"));
    assert!(addresses(&scan).contains(&x));
}

#[test]
fn unaligned_text_and_pattern_scans() {
    let bed = Testbed::start();
    let process = bed.attach();
    let player = bed.address("player");

    let name = first(&process, ValueType::Utf16, exact("Crewmate"));
    assert!(addresses(&name).contains(&(player + 0x40)));

    let tag = first(&process, ValueType::Text, exact("TESTBED-PLAYER"));
    assert!(addresses(&tag).contains(&(player + 0x60)));

    let bytes = first(&process, ValueType::Bytes, exact("54 45 53 54 ?? 45 44"));
    assert!(addresses(&bytes).contains(&(player + 0x60)));
}

#[test]
fn between_scan_and_paging() {
    let mut bed = Testbed::start();
    let process = bed.attach();
    bed.send("gold 777000111");
    let scan = first(
        &process,
        ValueType::I64,
        Compare::Between {
            min: "777000112".into(),
            max: "777000110".into(),
        },
    );
    assert!(addresses(&scan).contains(&(bed.address("player") + 0x30)));

    let many = first(&process, ValueType::I32, exact("0"));
    let page = many.hits(1000, 50).unwrap();
    let from_start = many.hits(0, 1050).unwrap();
    assert_eq!(page.len(), 50);
    assert_eq!(page[0].address, from_start[1000].address);
}

#[test]
fn write_and_pointer_location_survive_respawn() {
    let mut bed = Testbed::start();
    let process = bed.attach();
    let modules = process.modules().unwrap();
    let exe = modules.iter().find(|m| m.name == "testbed.exe").unwrap();

    // The testbed's known chain: static -> World +0x18 -> Player +0x28.
    let location = Location::Pointer {
        module: exe.name.clone(),
        offset: bed.address("static") - exe.base,
        offsets: vec![0x18, 0x28],
    };
    let health = location.resolve(&process, &modules).unwrap();
    assert_eq!(health, bed.address("player") + 0x28);

    process
        .write(health, &ValueType::I32.encode("42").unwrap())
        .unwrap();
    bed.send("info");
    assert_eq!(bed.info["health"], 42);

    let before = bed.address("player");
    bed.send("respawn");
    assert_ne!(before, bed.address("player"));
    assert_eq!(
        location.resolve(&process, &modules),
        Some(bed.address("player") + 0x28)
    );
}

#[test]
fn stale_absolute_address_does_not_resolve() {
    let bed = Testbed::start();
    let process = bed.attach();
    let old = Location::Absolute {
        address: bed.address("player"),
        session: process.session - 1,
    };
    assert_eq!(old.resolve(&process, &[]), None);
    assert!(Table::path(&scan_dir(), "a<b>.exe").ends_with("games/a_b_.exe/table.json"));
}

#[test]
fn cancel_keeps_previous_results() {
    let bed = Testbed::start();
    let process = bed.attach();
    let mut scan = first(&process, ValueType::I32, exact("0"));
    let count = scan.count();
    let progress = Progress::default();
    progress
        .cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(scan.next(&process, &Compare::Unchanged, &progress).is_err());
    assert_eq!(scan.count(), count);
    assert!(!scan.hits(0, 10).unwrap().is_empty());
}

fn settled(direction: Direction, epoch: u64) -> Movement {
    Movement {
        direction,
        epoch,
        since: std::time::Instant::now() - std::time::Duration::from_secs(1),
    }
}

#[test]
fn auto_scan_follows_movement_and_keeps_the_real_address() {
    let mut bed = Testbed::start();
    let process = bed.attach();
    let x = bed.address("player") + 0x20;
    let mut scan = first(&process, ValueType::F32, Compare::Unknown);
    let everything = scan.count();
    let mut auto = AutoScan::default();
    let progress = Progress::default();
    let mut step =
        |scan: &mut Scanner, m: Movement| auto.step(scan, &process, &progress, || m).unwrap();

    let idle = settled(Direction::Idle, 1);
    assert_eq!(step(&mut scan, idle), Outcome::Refreshed);
    assert_eq!(step(&mut scan, idle), Outcome::Narrowed(Compare::Unchanged));

    let up = settled(Direction::Up, 2);
    for _ in 0..3 {
        bed.send("move 1 0");
        assert_eq!(step(&mut scan, up), Outcome::Narrowed(Compare::Increased));
    }
    // Moved a bit more after the last pass, then stopped.
    bed.send("move 1 0");
    let idle = settled(Direction::Idle, 3);
    assert_eq!(step(&mut scan, idle), Outcome::Refreshed);
    assert_eq!(step(&mut scan, idle), Outcome::Narrowed(Compare::Unchanged));

    bed.send("move -2 0");
    let down = settled(Direction::Down, 4);
    assert_eq!(step(&mut scan, down), Outcome::Narrowed(Compare::Decreased));

    assert!(
        addresses(&scan).contains(&x),
        "auto scan dropped the real address"
    );
    assert!(scan.count() < everything);
}

#[test]
fn auto_scan_throws_away_interrupted_passes() {
    let bed = Testbed::start();
    let process = bed.attach();
    let mut scan = first(&process, ValueType::F32, Compare::Unknown);
    let count = scan.count();
    let calls = std::cell::Cell::new(0);
    // The key state changes between the start and the end of the pass.
    let outcome = AutoScan::default()
        .step(&mut scan, &process, &Progress::default(), || {
            calls.set(calls.get() + 1);
            settled(Direction::Idle, calls.get())
        })
        .unwrap();
    assert_eq!(outcome, Outcome::Interrupted);
    assert_eq!(scan.count(), count);
}
