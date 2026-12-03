//! "What writes this" against the testbed: it must name the store that changes
//! the health, and the game must carry on normally after the watch ends.

use engine::debug::{Watch, Watcher};
use engine::Process;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Testbed {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    player: u64,
}

impl Testbed {
    fn start() -> Self {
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
        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let info: serde_json::Value = serde_json::from_str(&line).unwrap();
        let player = info["player"].as_u64().unwrap();
        Self {
            child,
            stdin,
            stdout,
            player,
        }
    }

    /// Sends a command and returns the game's answer.
    fn say(&mut self, command: &str) -> serde_json::Value {
        writeln!(self.stdin, "{command}").unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
}

impl Drop for Testbed {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn names_the_instruction_that_writes_the_health() {
    let mut game = Testbed::start();
    let pid = game.child.id();
    let process = Arc::new(Process::open(pid).unwrap());
    let health = game.player + 0x28;

    let mut watcher = Watcher::start(process.clone(), health, 4, Watch::Write).unwrap();
    // Reads of the health are not writes, and must not be reported.
    game.say("info");
    assert!(watcher.state().hits.is_empty());

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut n = 7;
    while watcher.state().hits.is_empty() && Instant::now() < deadline {
        n += 1;
        let answer = game.say(&format!("health {n}"));
        assert_eq!(answer["health"], n);
    }
    let state = watcher.state();
    assert!(state.running, "{:?}", state.error);
    let hit = state.hits.first().expect("a write was reported");
    assert!(hit.text.contains("mov"), "{}", hit.text);
    let (register, value, offset) = hit.base.clone().expect("the object was named");
    // The compiler may hold the object, or the field itself, in the register.
    assert_eq!(value.wrapping_add_signed(offset), health, "via {register}");

    // After the watch ends the game runs on, and nothing more is recorded.
    watcher.stop();
    let seen = watcher.state().total;
    let answer = game.say("health 3");
    assert_eq!(answer["health"], 3);
    assert_eq!(watcher.state().total, seen);
    assert!(process.is_alive());
}

#[test]
fn a_sloppy_address_is_made_to_fit() {
    let mut game = Testbed::start();
    let process = Arc::new(Process::open(game.child.id()).unwrap());
    // Four bytes were asked for, but this address only lines up for two.
    let mut watcher = Watcher::start(process, game.player + 0x2a, 4, Watch::Access).unwrap();
    game.say("info");
    watcher.stop();
}
