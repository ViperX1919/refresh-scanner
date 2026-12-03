//! Scanner tests against the real testbed process.

use engine::auto::{AutoScan, Direction, Movement, Outcome};
use engine::pointer::Job;
use engine::table::{Entry, Location, Table};
use engine::{Compare, Process, Progress, ScanOptions, Scanner, SortBy, ValueType};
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
        Self::with_ballast(0)
    }

    /// A testbed carrying this many MB of linked objects.
    fn with_ballast(megabytes: usize) -> Self {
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
            .arg(megabytes.to_string())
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

/// Looks through every result, however many there are.
fn addresses_contain(scanner: &Scanner, address: u64) -> bool {
    scanner
        .hits(0, scanner.count() as usize)
        .unwrap()
        .iter()
        .any(|h| h.address == address)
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
            junk: false,
            zeros: false,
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
        released: None,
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
fn auto_scan_counts_a_short_step_once_released() {
    let mut bed = Testbed::start();
    let process = bed.attach();
    let x = bed.address("player") + 0x20;
    let mut scan = first(&process, ValueType::F32, Compare::Unknown);
    let mut auto = AutoScan::default();
    let progress = Progress::default();
    let mut step =
        |scan: &mut Scanner, m: Movement| auto.step(scan, &process, &progress, || m).unwrap();

    assert_eq!(
        step(&mut scan, settled(Direction::Idle, 1)),
        Outcome::Refreshed
    );
    // Pressed and released between two passes.
    bed.send("move 1 0");
    let mut after = settled(Direction::Idle, 3);
    after.released = Some(Direction::Up);
    assert_eq!(
        step(&mut scan, after),
        Outcome::Narrowed(Compare::Increased)
    );
    assert!(addresses_contain(&scan, x));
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

fn clean(min: &str, max: &str, zeros: bool) -> Compare {
    Compare::Clean {
        min: min.into(),
        max: max.into(),
        junk: true,
        zeros,
    }
}

#[test]
fn clean_drops_junk_without_moving_the_baseline() {
    let mut bed = Testbed::start();
    let process = bed.attach();
    let x = bed.address("player") + 0x20;
    let mut scan = first(&process, ValueType::F32, Compare::Unknown);
    let everything = scan.count();

    // The value changes before cleaning; cleaning must not notice.
    bed.send("move 5 0");
    next(&mut scan, &process, clean("-1000", "1000", true));
    assert!(scan.count() < everything / 2);
    assert!(addresses_contain(&scan, x));
    // Still compared with the value from before the move.
    next(&mut scan, &process, Compare::Increased);
    assert!(addresses_contain(&scan, x));

    // One-sided limits work too.
    next(&mut scan, &process, clean("", "17", false));
    assert!(!addresses_contain(&scan, x), "17.5 is above the limit");
}

#[test]
fn results_sort_by_value() {
    let mut bed = Testbed::start();
    let process = bed.attach();
    bed.send("health 600");
    let between = Compare::Between {
        min: "500".into(),
        max: "6000".into(),
        junk: false,
        zeros: false,
    };
    let scan = first(&process, ValueType::I32, between);
    for descending in [false, true] {
        let hits = scan.sorted(&process, SortBy::Previous, descending).unwrap();
        assert_eq!(hits.len() as u64, scan.count());
        let values: Vec<i32> = hits
            .iter()
            .map(|h| i32::from_le_bytes(h.previous[..4].try_into().unwrap()))
            .collect();
        assert!(values.windows(2).all(|w| if descending {
            w[0] >= w[1]
        } else {
            w[0] <= w[1]
        }));
    }
}

#[test]
fn keybinds_move_saved_values_while_held() {
    use engine::binds::{Action, Bind, BoundKey, Group, Runner};
    use std::collections::HashMap;

    let game = Testbed::start();
    let process = Process::open(game.child.id()).unwrap();
    let modules = process.modules().unwrap();
    let player = game.address("player");

    let mut table = Table::default();
    let mut add = |address, value_type, length| {
        table.add(Entry {
            id: 0,
            name: String::new(),
            group: String::new(),
            location: Location::Absolute {
                address,
                session: process.session,
            },
            value_type,
            length,
            backups: Vec::new(),
            surround: None,
        })
    };
    let x = add(player + 0x20, ValueType::F32, 4);
    let health = add(player + 0x28, ValueType::I32, 4);

    const A: u16 = 0x41;
    const D: u16 = 0x44;
    const E: u16 = 0x45;
    const F: u16 = 0x46;
    let key = |vk| {
        Some(BoundKey {
            vk,
            label: String::new(),
        })
    };
    let bind = |vk, action, amount: &str, target| Bind {
        key: key(vk),
        action,
        amount: amount.into(),
        targets: vec![target],
    };
    table.set_groups(vec![Group {
        id: 0,
        name: "Fly".into(),
        toggle: key(E),
        binds: vec![
            bind(D, Action::Increase, "10", x),
            bind(A, Action::Decrease, "10", x),
            bind(D, Action::Increase, "3", health),
            bind(F, Action::Set, "500", health),
        ],
    }]);
    let group = table.groups[0].id;
    assert!(group > health);

    let mut runner = Runner::default();
    let mut frozen = HashMap::new();
    let read_x = || {
        f32::from_le_bytes(
            process
                .read_bytes(player + 0x20, 4)
                .unwrap()
                .try_into()
                .unwrap(),
        )
    };
    let read_health = || {
        i32::from_le_bytes(
            process
                .read_bytes(player + 0x28, 4)
                .unwrap()
                .try_into()
                .unwrap(),
        )
    };
    let tick = |runner: &mut Runner, frozen: &mut HashMap<u64, Vec<u8>>, down: &[u16]| {
        runner.tick(&process, &modules, &table, frozen, 0.1, |vk| {
            down.contains(&vk)
        })
    };
    let (start_x, start_health) = (read_x(), read_health());

    // Off: keys do nothing.
    assert!(!tick(&mut runner, &mut frozen, &[D]));
    assert_eq!(read_x(), start_x);

    // The toggle flips once per press, not for as long as it is held.
    assert!(tick(&mut runner, &mut frozen, &[E]));
    assert!(!tick(&mut runner, &mut frozen, &[E]));
    assert_eq!(runner.on(), vec![group]);

    // 10 per second for 1 second, and 3 per second on a whole number.
    for _ in 0..10 {
        tick(&mut runner, &mut frozen, &[D]);
    }
    assert!((read_x() - start_x - 10.0).abs() < 0.01);
    assert!((read_health() - start_health - 3).abs() <= 1);
    for _ in 0..10 {
        tick(&mut runner, &mut frozen, &[A]);
    }
    assert!((read_x() - start_x).abs() < 0.01);

    // Set happens on the press only.
    tick(&mut runner, &mut frozen, &[F]);
    assert_eq!(read_health(), 500);
    process.write(player + 0x28, &7i32.to_le_bytes()).unwrap();
    tick(&mut runner, &mut frozen, &[F]);
    assert_eq!(read_health(), 7);

    // A frozen value moves the point it is held at.
    frozen.insert(x, start_x.to_le_bytes().to_vec());
    process.write(player + 0x20, &999f32.to_le_bytes()).unwrap();
    tick(&mut runner, &mut frozen, &[D]);
    assert!((read_x() - start_x - 1.0).abs() < 0.01);
    assert_eq!(frozen[&x], read_x().to_le_bytes());

    // Switched off again.
    assert!(tick(&mut runner, &mut frozen, &[E]));
    assert!(runner.on().is_empty());
    let still = read_x();
    tick(&mut runner, &mut frozen, &[D]);
    assert_eq!(read_x(), still);

    // Removing an entry takes it out of the keybinds.
    table.remove(&[x]);
    assert!(table.groups[0].binds[0].targets.is_empty());
    assert_eq!(table.groups[0].binds[2].targets, vec![health]);
}

fn module_base(process: &Process, name: &str) -> u64 {
    process
        .modules()
        .unwrap()
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case(name))
        .unwrap()
        .base
}

/// The chain the testbed really has: static -> world +0x18 -> player +0x20.
fn real_chain(game: &Testbed, process: &Process) -> Location {
    Location::Pointer {
        module: "testbed.exe".into(),
        offset: game.address("static") - module_base(process, "testbed.exe"),
        offsets: vec![0x18, 0x20],
    }
}

#[test]
fn pointer_finder_survives_restarts() {
    let first_run = Testbed::start();
    let process = first_run.attach();
    let target = first_run.address("player") + 0x20;
    let original = Location::Absolute {
        address: target,
        session: process.session,
    };
    let mut table = Table::default();
    let id = table.add(Entry {
        id: 0,
        name: "Player X".into(),
        group: String::new(),
        location: original.clone(),
        value_type: ValueType::F32,
        length: 4,
        backups: Vec::new(),
        surround: None,
    });

    let started = std::time::Instant::now();
    let mut job = Job::search(
        &process,
        original.clone(),
        target,
        &Progress::default(),
        |_| {},
    )
    .unwrap();
    println!(
        "{} pointers in {:.1}s",
        job.len(),
        started.elapsed().as_secs_f32()
    );
    let real = real_chain(&first_run, &process);
    assert!(!job.best().is_empty());
    // Nothing is proven yet, so the saved address is left alone.
    job.apply(table.get_mut(id).unwrap());
    assert_eq!(table.get(id).unwrap().location, original);
    // Every candidate leads to the target before anything changes.
    let now = job.clusters(&process, 4, 10).unwrap();
    assert_eq!(now.len(), 1);
    assert_eq!((now[0].address, now[0].pointers), (target, job.len()));
    drop(first_run);

    let mut sizes = vec![job.len()];
    for run in 1..=2 {
        let game = Testbed::start();
        let process = game.attach();
        assert!(job.is_new_run(&process));
        let target = game.address("player") + 0x20;
        let clusters = job.clusters(&process, 4, 50).unwrap();
        assert!(
            clusters.iter().any(|c| c.address == target),
            "the value is offered"
        );
        let before = job.len();
        assert!(job.confirm(&process, 0x10).is_err());
        assert_eq!(job.len(), before, "a wrong address drops nothing");
        job.confirm(&process, target).unwrap();
        assert!(!job.is_new_run(&process));
        assert_eq!((job.checks(), job.restarts()), (run, run));
        sizes.push(job.len());
        job.apply(table.get_mut(id).unwrap());
        let entry = table.get(id).unwrap();
        let modules = process.modules().unwrap();
        assert_eq!(entry.resolve(&process, &modules), Some(target));
        if run == 2 {
            let mut game = game;
            // The player object moves; the pointers follow it.
            game.send("respawn");
            let moved = game.address("player") + 0x20;
            assert_ne!(moved, target);
            assert_eq!(entry.resolve(&process, &modules), Some(moved));
            let real = real_chain(&game, &process);
            assert_eq!(real.resolve(&process, &modules), Some(moved));
            assert_eq!(entry.location.resolve(&process, &modules), Some(moved));
        }
    }
    println!(
        "candidates per round: {sizes:?}, best {}",
        job.best()[0].describe()
    );
    assert!(sizes[1] < sizes[0] || sizes[0] < 5);
    assert!(
        job.best().contains(&real) || job.len() > 5,
        "the real chain is among the best"
    );

    let path = scan_dir().join(format!("pointer-{}.json", std::process::id()));
    job.save(&path).unwrap();
    let mut loaded = Job::load(&path).unwrap().unwrap();
    assert_eq!((loaded.len(), loaded.restarts()), (job.len(), 2));
    std::fs::remove_file(&path).unwrap();
    assert!(Job::load(&path).unwrap().is_none());

    assert!(loaded.undo());
    assert_eq!((loaded.len(), loaded.checks()), (sizes[1], 1));
    assert!(loaded.undo());
    assert_eq!(loaded.len(), sizes[0]);
    assert!(!loaded.undo());
    loaded.apply(table.get_mut(id).unwrap());
    assert_eq!(table.get(id).unwrap().location, original);
    assert!(table.get(id).unwrap().backups.is_empty());
}

#[test]
fn a_neighbour_reaches_the_value_beside() {
    let game = Testbed::start();
    let process = game.attach();
    let modules = process.modules().unwrap();
    let x = Entry {
        id: 1,
        name: "Player X".into(),
        group: "pos".into(),
        location: real_chain(&game, &process),
        value_type: ValueType::F32,
        length: 4,
        backups: vec![real_chain(&game, &process)],
        surround: None,
    };
    let y = x.neighbour(1);
    assert_eq!((y.name.as_str(), y.group.as_str()), ("Player Y", "pos"));
    let player = game.address("player");
    assert_eq!(y.resolve(&process, &modules), Some(player + 0x24));
    let back = y.neighbour(-1);
    assert_eq!(back.name, "Player X");
    assert_eq!(back.location, x.location);
    assert_eq!(back.backups, x.backups);
    assert_eq!(x.neighbour(-1).name, "Player X -4");
}

#[test]
fn backups_outvote_a_broken_pointer() {
    let game = Testbed::start();
    let process = game.attach();
    let modules = process.modules().unwrap();
    let right = real_chain(&game, &process);
    let wrong = Location::Module {
        module: "testbed.exe".into(),
        offset: 0,
    };
    let target = game.address("player") + 0x20;
    let mut entry = Entry {
        id: 1,
        name: String::new(),
        group: String::new(),
        location: wrong.clone(),
        value_type: ValueType::F32,
        length: 4,
        backups: vec![right.clone(), right.clone()],
        surround: None,
    };
    assert_eq!(entry.resolve(&process, &modules), Some(target));
    // A tie goes to the best ranked.
    entry.backups = vec![right];
    assert_eq!(
        entry.resolve(&process, &modules),
        wrong.resolve(&process, &modules)
    );
}

/// `cargo test --release -p engine --test testbed -- --ignored --nocapture`
#[test]
#[ignore = "uses about 1.5 GB of RAM"]
fn pointer_finder_at_game_size() {
    const MB: usize = 1100;
    let timed = |label: &str, started: std::time::Instant| {
        println!("{label}: {:.2}s", started.elapsed().as_secs_f32());
    };
    let game = Testbed::with_ballast(MB);
    let process = game.attach();
    let target = game.address("player") + 0x20;
    let original = Location::Absolute {
        address: target,
        session: process.session,
    };
    let clock = std::time::Instant::now();
    let started = std::cell::Cell::new(clock);
    let mut job = Job::search(&process, original, target, &Progress::default(), |phase| {
        println!("{phase} at {:.2}s", clock.elapsed().as_secs_f32());
        started.set(std::time::Instant::now());
    })
    .unwrap();
    timed("search", clock);
    println!("{} candidates", job.len());
    let real = real_chain(&game, &process);
    assert!(job.best().contains(&real), "{:?}", job.best());
    let path = scan_dir().join("big-pointer.json");
    let started = std::time::Instant::now();
    job.save(&path).unwrap();
    timed("save", started);
    println!(
        "{} KB on disk",
        std::fs::metadata(&path).unwrap().len() / 1024
    );
    std::fs::remove_file(path).unwrap();
    drop(game);

    for run in 1..=2 {
        let game = Testbed::with_ballast(MB);
        let process = game.attach();
        let target = game.address("player") + 0x20;
        let started = std::time::Instant::now();
        let clusters = job.clusters(&process, 4, 30).unwrap();
        timed("check", started);
        let place = clusters.iter().position(|c| c.address == target);
        println!("run {run}: value is number {place:?} of {}", clusters.len());
        for c in clusters.iter().take(4) {
            println!("   {:X}: {} pointers", c.address, c.pointers);
        }
        job.confirm(&process, target).unwrap();
        println!(
            "run {run}: {} left, best {}",
            job.len(),
            job.best()[0].describe()
        );
        assert!(job.best().contains(&real_chain(&game, &process)));
    }
}

#[test]
fn ignored_results_stay_gone() {
    let game = Testbed::start();
    let process = game.attach();
    let health = game.address("player") + 0x28;
    // An unknown scan is stored densely, an exact one sparsely: cover both.
    for compare in [
        Compare::Unknown,
        Compare::Exact {
            value: "100".into(),
        },
    ] {
        let mut scanner = first(&process, ValueType::I32, compare);
        let before = scanner.count();
        let mut gone: Vec<u64> = scanner
            .hits(0, 100)
            .unwrap()
            .iter()
            .map(|h| h.address)
            .filter(|&a| a != health)
            .take(3)
            .collect();
        gone.push(health);
        let revision = scanner.revision();
        // Repeats and addresses that are not results are skipped.
        scanner.remove(&[gone.clone(), gone.clone(), vec![1, u64::MAX]].concat());
        assert_eq!(scanner.count(), before - gone.len() as u64);
        assert_ne!(scanner.revision(), revision);
        assert!(!addresses_contain(&scanner, health));
        next(&mut scanner, &process, Compare::Unchanged);
        assert!(!addresses_contain(&scanner, health));
    }
}

#[test]
fn flying_moves_the_position_the_way_the_camera_faces() {
    use engine::fly::Flyer;
    use std::collections::HashMap;

    let game = Testbed::start();
    let process = Process::open(game.child.id()).unwrap();
    let modules = process.modules().unwrap();
    let player = game.address("player");
    // x and y are the testbed's own; the 16 spare bytes at +0x60 hold the rest.
    let (x, y, z, yaw) = (player + 0x20, player + 0x24, player + 0x60, player + 0x64);
    let write = |at, v: f32| process.write(at, &v.to_le_bytes()).unwrap();
    let read = |at| f32::from_le_bytes(process.read_bytes(at, 4).unwrap().try_into().unwrap());
    for (at, v) in [(x, 1.0), (y, 2.0), (z, 3.0), (yaw, 90.0)] {
        write(at, v);
    }

    let mut table = Table::default();
    let [ix, iy, iz, iyaw] = [x, y, z, yaw].map(|address| {
        table.add(Entry {
            id: 0,
            name: String::new(),
            group: String::new(),
            location: Location::Absolute {
                address,
                session: process.session,
            },
            value_type: ValueType::F32,
            length: 4,
            backups: Vec::new(),
            surround: None,
        })
    });
    (table.fly.x, table.fly.y, table.fly.z) = (Some(ix), Some(iy), Some(iz));
    table.fly.yaw = Some(iyaw);
    // Three floats of "speed", in the spare bytes of the name.
    let speed = player + 0x40;
    for i in 0..3 {
        write(speed + 4 * i, -14.0);
    }
    table.fly.velocity = Some(table.add(Entry {
        id: 0,
        name: String::new(),
        group: String::new(),
        location: Location::Absolute {
            address: speed,
            session: process.session,
        },
        value_type: ValueType::F32,
        length: 4,
        backups: Vec::new(),
        surround: None,
    }));
    table.fly.speed = "10".into();

    const W: u16 = 0x57;
    const SHIFT: u16 = 0x10;
    const SPACE: u16 = 0x20;
    const F4: u16 = 0x73;
    let mut flyer = Flyer::default();
    let mut frozen = HashMap::new();
    let mut tick = |flyer: &mut Flyer, down: &[u16]| {
        flyer.tick(&process, &modules, &table, &mut frozen, 0.1, |vk| {
            down.contains(&vk)
        })
    };

    // Off: nothing moves.
    tick(&mut flyer, &[W]);
    assert_eq!(read(x), 1.0);
    assert_eq!(read(speed + 4), -14.0);

    assert!(tick(&mut flyer, &[F4]));
    assert!(flyer.on());
    assert!((0..3).all(|i| read(speed + 4 * i) == 0.0));
    // Facing +x for one second at 10 per second.
    for _ in 0..10 {
        tick(&mut flyer, &[W]);
    }
    assert!((read(x) - 11.0).abs() < 0.001 && (read(z) - 3.0).abs() < 0.001);
    tick(&mut flyer, &[SPACE, SHIFT]);
    assert!((read(y) - 5.0).abs() < 0.001);

    // What the game writes in between (gravity) is undone.
    write(y, -50.0);
    tick(&mut flyer, &[]);
    assert!((read(y) - 5.0).abs() < 0.001);

    // After losing focus it carries on from where the game has put the player.
    flyer.release();
    write(y, 20.0);
    tick(&mut flyer, &[]);
    assert_eq!(read(y), 20.0);

    assert!(tick(&mut flyer, &[F4]));
    write(y, 1.0);
    tick(&mut flyer, &[]);
    assert_eq!(read(y), 1.0);

    // Removing an entry takes it out of flying, which then cannot switch on.
    table.remove(&[iz]);
    assert_eq!(table.fly.z, None);
    assert!(!table.fly.ready());
}
