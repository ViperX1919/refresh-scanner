//! A tiny fake "game" for testing the scanner and pointer finder.
//!
//! Layout: static `GAME` -> World { +0x18: *Player } -> Player { +0x20: x, +0x24: y, ... }
//! Every launch allocates a different amount of junk first, so heap addresses move.
//!
//! Commands on stdin (one per line, each answered with one JSON line):
//!   info | move <dx> <dy> | health <n> | gold <n> | respawn | exit
//!
//! `testbed <MB>` also fills that much memory with objects pointing at each
//! other, to try the pointer finder at the size of a real game.

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

#[repr(C)]
struct Player {
    _header: [u64; 4],
    x: f32,          // +0x20
    y: f32,          // +0x24
    health: i32,     // +0x28
    _pad: i32,       // +0x2c
    gold: i64,       // +0x30
    speed: f64,      // +0x38
    name: [u16; 16], // +0x40, UTF-16 like Unity strings
    tag: [u8; 16],   // +0x60
}

#[repr(C)]
struct World {
    _header: [u64; 3],
    player: *mut Player, // +0x18
}

static GAME: AtomicPtr<World> = AtomicPtr::new(std::ptr::null_mut());

/// Fixed pointers into the ballast, as a game's many managers would be.
static ROOTS: [AtomicUsize; 4096] = [const { AtomicUsize::new(0) }; 4096];

type Filler = Box<[u64; 64]>;

/// About one slot in eight points at another object; a few point at the game.
fn ballast(megabytes: usize, seed: u64, game: [u64; 2]) -> Vec<Filler> {
    let mut state = seed | 1;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut objects: Vec<Filler> = (0..megabytes * 2048).map(|_| Box::new([0; 64])).collect();
    let addresses: Vec<u64> = objects.iter().map(|o| o.as_ptr() as u64).collect();
    let count = addresses.len().max(1) as u64;
    for (i, object) in objects.iter_mut().enumerate() {
        for slot in object.iter_mut().skip(2).step_by(8) {
            *slot = addresses[(random() % count) as usize];
        }
        if i % 500 == 0 {
            object[3] = game[i / 500 % 2];
        }
    }
    for root in ROOTS.iter().take(addresses.len()) {
        root.store(
            addresses[(random() % count) as usize] as usize,
            Ordering::SeqCst,
        );
    }
    objects
}

fn new_player(x: f32, y: f32, health: i32, gold: i64) -> *mut Player {
    let mut name = [0u16; 16];
    for (slot, c) in name.iter_mut().zip("Crewmate".encode_utf16()) {
        *slot = c;
    }
    Box::into_raw(Box::new(Player {
        _header: [0; 4],
        x,
        y,
        health,
        _pad: 0,
        gold,
        speed: 2.5,
        name,
        tag: *b"TESTBED-PLAYER\0\0",
    }))
}

fn main() {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0)
        ^ std::process::id() as usize;
    let junk: Vec<Vec<u8>> = (0..(seed % 200 + 20))
        .map(|i| vec![0u8; (seed.wrapping_mul(i + 7) % 4000) + 64])
        .collect();

    let world = Box::into_raw(Box::new(World {
        _header: [0; 3],
        player: new_player(12.5, -3.25, 100, 5000),
    }));
    GAME.store(world, Ordering::SeqCst);

    let megabytes = std::env::args().nth(1).and_then(|a| a.parse().ok());
    // SAFETY: `world` was just made from a live box.
    let game = [world as u64, unsafe { (*world).player } as u64];
    let filler = ballast(megabytes.unwrap_or(0), seed as u64, game);

    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    report(&mut out);
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let mut parts = line.split_whitespace();
        let cmd = parts.next().unwrap_or("");
        let mut num = || {
            parts
                .next()
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        // SAFETY: single-threaded; the pointers are only replaced here.
        unsafe {
            let world = GAME.load(Ordering::SeqCst);
            let player = std::ptr::read_volatile(&(*world).player);
            match cmd {
                "move" => {
                    let (dx, dy) = (num() as f32, num() as f32);
                    let x = std::ptr::read_volatile(&(*player).x);
                    let y = std::ptr::read_volatile(&(*player).y);
                    std::ptr::write_volatile(&mut (*player).x, x + dx);
                    std::ptr::write_volatile(&mut (*player).y, y + dy);
                }
                "health" => std::ptr::write_volatile(&mut (*player).health, num() as i32),
                "gold" => std::ptr::write_volatile(&mut (*player).gold, num() as i64),
                "respawn" => {
                    // New player object, same values: heap address changes, chain stays.
                    let old = &*player;
                    let fresh = new_player(old.x, old.y, old.health, old.gold);
                    std::ptr::write_volatile(&mut (*world).player, fresh);
                }
                "exit" => break,
                _ => {}
            }
        }
        report(&mut out);
    }
    std::hint::black_box((&junk, &filler, &ROOTS[0]));
}

fn report(out: &mut impl Write) {
    // SAFETY: pointers were created from live boxes that are never freed.
    unsafe {
        let world = GAME.load(Ordering::SeqCst);
        let player = std::ptr::read_volatile(&(*world).player);
        let p = &*player;
        let _ = writeln!(
            out,
            "{{\"pid\":{},\"static\":{},\"world\":{},\"player\":{},\"x\":{},\"y\":{},\"health\":{},\"gold\":{}}}",
            std::process::id(),
            &GAME as *const _ as usize,
            world as usize,
            player as usize,
            std::ptr::read_volatile(&p.x),
            std::ptr::read_volatile(&p.y),
            std::ptr::read_volatile(&p.health),
            std::ptr::read_volatile(&p.gold),
        );
        let _ = out.flush();
    }
}
