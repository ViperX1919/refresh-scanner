//! Auto find against a pretend game: the test moves values inside the testbed
//! the way a game would answer the mouse and keys.

use engine::autofind::{find, Hands, Walk};
use engine::fly::Fly;
use engine::table::Table;
use engine::{Process, Progress, Result};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

struct Testbed {
    child: Child,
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
        let mut line = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let info: serde_json::Value = serde_json::from_str(&line).unwrap();
        let player = info["player"].as_u64().unwrap();
        Self { child, player }
    }
}

impl Drop for Testbed {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How a pretend game lays out its world.
#[derive(Clone, Copy)]
struct Rules {
    /// Value of the pitch when looking down: 90 or -90.
    down: f32,
    /// 1 when turning right raises the yaw.
    turning: f32,
    /// Degrees from yaw 0 to the +z axis.
    offset: f32,
    /// 1 for a world where right of +z is +x.
    hand: f32,
}

const UNITY: Rules = Rules {
    down: 90.0,
    turning: 1.0,
    offset: 0.0,
    hand: 1.0,
};

struct Game<'a> {
    process: &'a Process,
    rules: Rules,
    yaw: f32,
    pitch: f32,
    // Inside the testbed's player object.
    yaw_at: u64,
    pitch_at: u64,
    /// The position the game really uses.
    position_at: u64,
    /// A copy refreshed from it, as a camera would be.
    copy_at: u64,
    /// Half of a quaternion: changes with yaw, but not evenly.
    quaternion_at: u64,
}

impl<'a> Game<'a> {
    fn new(process: &'a Process, player: u64, rules: Rules) -> Self {
        let game = Game {
            process,
            rules,
            yaw: 47.0,
            pitch: 12.0,
            yaw_at: player + 0x20,
            pitch_at: player + 0x24,
            position_at: player + 0x60,
            copy_at: player + 0x40,
            quaternion_at: player + 0x4c,
        };
        for (i, v) in [100.0, 20.0, -40.0].into_iter().enumerate() {
            game.write(game.position_at + 4 * i as u64, v);
        }
        game.sync();
        game
    }

    fn write(&self, at: u64, v: f32) {
        self.process.write(at, &v.to_le_bytes()).unwrap();
    }

    fn read(&self, at: u64) -> f32 {
        f32::from_le_bytes(self.process.read_bytes(at, 4).unwrap().try_into().unwrap())
    }

    fn sync(&self) {
        self.write(self.yaw_at, self.yaw);
        self.write(self.pitch_at, self.pitch);
        self.write(self.quaternion_at, (self.yaw.to_radians() / 2.0).sin());
        for i in 0..3 {
            self.write(self.copy_at + 4 * i, self.read(self.position_at + 4 * i));
        }
    }

    /// Where (x, z) forward and right point.
    fn axes(&self, yaw: f32) -> ([f32; 2], [f32; 2]) {
        let heading = (yaw * self.rules.turning * self.rules.hand + self.rules.offset).to_radians();
        let forward = [heading.sin(), heading.cos()];
        let right = [
            heading.cos() * self.rules.hand,
            -heading.sin() * self.rules.hand,
        ];
        (forward, right)
    }
}

impl Hands for Game<'_> {
    fn look(&mut self, dx: i32, dy: i32) -> Result<()> {
        self.yaw += dx as f32 * 0.1 * self.rules.turning;
        let limit = self.rules.down.abs();
        self.pitch = (self.pitch + dy as f32 * 0.1 * self.rules.down.signum()).clamp(-limit, limit);
        self.sync();
        Ok(())
    }

    fn walk(&mut self, way: Walk) -> Result<()> {
        let (forward, right) = self.axes(self.yaw);
        let step = match way {
            Walk::Forward => forward,
            Walk::Back => forward.map(|v| -v),
            Walk::Right => right,
            Walk::Left => right.map(|v| -v),
        };
        for (i, d) in [(0, step[0]), (2, step[1])] {
            let at = self.position_at + 4 * i;
            self.write(at, self.read(at) + d * 1.5);
        }
        self.sync();
        Ok(())
    }

    fn rest(&mut self) -> Result<()> {
        self.sync();
        Ok(())
    }
}

fn check(rules: Rules, name: &str) {
    let bed = Testbed::start();
    let process = Process::open(bed.child.id()).unwrap();
    let mut game = Game::new(&process, bed.player, rules);
    let (yaw_at, pitch_at, position_at, copy_at) =
        (game.yaw_at, game.pitch_at, game.position_at, game.copy_at);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("autofind-{name}"));
    let mut said = Vec::new();
    let (found, problem) = find(&process, &dir, &Progress::default(), &mut game, &mut |s| {
        said.push(s.to_string())
    });
    assert_eq!(problem, None, "{said:#?}");
    assert_eq!(found.pitch, Some(pitch_at), "{said:#?}");
    assert_eq!(found.yaw, Some(yaw_at), "{said:#?}");
    // The real position first, not the copy that only follows it.
    assert_eq!(found.position.first(), Some(&position_at), "{found:?}");
    assert!(found.position.contains(&copy_at), "{found:?}");
    assert!(!found.radians);
    assert!(game.pitch.abs() < 1.0, "left looking level: {}", game.pitch);

    // Flying with these settings goes the way the pretend game walks.
    let mut table = Table::default();
    found.apply(&mut table, process.session, &process.modules().unwrap());
    assert!(table.fly.ready());
    let fly: &Fly = &table.fly;
    for yaw in [0.0f32, 30.0, 135.0, -100.0] {
        let (forward, right) = game.axes(yaw);
        for (key, want) in [(&fly.forward, forward), (&fly.right, right)] {
            let vk = key.as_ref().unwrap().vk;
            let got = fly.direction(f64::from(yaw), 0.0, |k| k == vk);
            assert!(
                (got[0] - f64::from(want[0])).abs() < 0.01
                    && (got[2] - f64::from(want[1])).abs() < 0.01,
                "{name}: yaw {yaw}: {got:?} instead of {want:?} ({found:?})"
            );
        }
    }
    // Looking down flies down.
    let vk = fly.forward.as_ref().unwrap().vk;
    let got = fly.direction(0.0, f64::from(rules.down) / 2.0, |k| k == vk);
    assert!(got[1] < -0.5, "{got:?}");

    // Running it again reuses the same entries.
    let count = table.entries.len();
    found.apply(&mut table, process.session, &process.modules().unwrap());
    assert_eq!(table.entries.len(), count);
}

#[test]
fn finds_angles_and_position_in_a_unity_layout() {
    check(UNITY, "unity");
}

#[test]
fn works_out_a_differently_laid_out_world() {
    check(
        Rules {
            down: -90.0,
            turning: -1.0,
            offset: 90.0,
            hand: -1.0,
        },
        "mirrored",
    );
}

#[test]
fn stops_when_asked() {
    struct Stop;
    impl Hands for Stop {
        fn look(&mut self, _: i32, _: i32) -> Result<()> {
            Err("Stopped".into())
        }
        fn walk(&mut self, _: Walk) -> Result<()> {
            Err("Stopped".into())
        }
        fn rest(&mut self) -> Result<()> {
            Err("Stopped".into())
        }
    }
    let bed = Testbed::start();
    let process = Process::open(bed.child.id()).unwrap();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("autofind-stop");
    let (found, problem) = find(&process, &dir, &Progress::default(), &mut Stop, &mut |_| {});
    assert_eq!(problem.as_deref(), Some("Stopped"));
    assert!(found.is_empty());
}
