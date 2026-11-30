//! Auto scan: picks "increased", "decreased" or "unchanged" from the movement
//! keys that are held.
//!
//! One badly timed pass would throw away the right address, so a comparison only
//! runs when it is certain what happened since the "previous" values were read:
//!
//! * standing still, compared with values read during the same period of
//!   standing still: unchanged;
//! * holding a key, compared with values read during the same press, or while
//!   standing still just before it: increased or decreased;
//! * standing still again after exactly one press, compared with values read
//!   while standing still before it: increased or decreased (so a short step
//!   counts even if no pass ran during it);
//! * anything else: only re-read the values.
//!
//! A pass is also thrown away if the keys changed while it ran, or if nothing
//! would be left.

use crate::process::Process;
use crate::scan::{Compare, Progress, Scanner};
use crate::Result;
use std::time::{Duration, Instant};

/// Time for the value to start changing after a key goes down.
const PRESS_SETTLE: Duration = Duration::from_millis(200);
/// Time for the character to come to rest after keys are released.
const RELEASE_SETTLE: Duration = Duration::from_millis(400);
/// A shorter press may not have moved anything.
const MIN_PRESS: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Idle,
    /// The key that makes the value go up is held.
    Up,
    Down,
    /// The game is not focused, or both keys are held.
    Paused,
}

/// What the keys are doing. `epoch` changes with every change of direction, so
/// even a quick tap between two passes is noticed.
#[derive(Clone, Copy, Debug)]
pub struct Movement {
    pub direction: Direction,
    pub epoch: u64,
    pub since: Instant,
    /// The direction that was just released, if standing still after a press.
    pub released: Option<Direction>,
}

impl Default for Movement {
    fn default() -> Self {
        Self {
            direction: Direction::Paused,
            epoch: 0,
            since: Instant::now(),
            released: None,
        }
    }
}

impl Movement {
    pub fn update(&mut self, direction: Direction) {
        if direction != self.direction {
            let pressed = matches!(self.direction, Direction::Up | Direction::Down)
                && self.since.elapsed() >= MIN_PRESS;
            self.released = (direction == Direction::Idle && pressed).then_some(self.direction);
            self.direction = direction;
            self.epoch += 1;
            self.since = Instant::now();
        }
    }
}

/// When the current "previous" values were read.
#[derive(Clone, Copy)]
struct Stamp {
    direction: Direction,
    epoch: u64,
}

/// The comparison that is safe to run now, if any.
fn plan(last: Option<Stamp>, now: &Movement) -> Option<Compare> {
    let (settle, compare) = match now.direction {
        Direction::Idle => (RELEASE_SETTLE, Compare::Unchanged),
        Direction::Up => (PRESS_SETTLE, Compare::Increased),
        Direction::Down => (PRESS_SETTLE, Compare::Decreased),
        Direction::Paused => return None,
    };
    if now.since.elapsed() < settle {
        return None;
    }
    // Standing -> one press -> standing, with nothing read in between.
    if let (Some(released), Some(l)) = (now.released, last) {
        if l.direction == Direction::Idle && l.epoch + 2 == now.epoch {
            return Some(if released == Direction::Up {
                Compare::Increased
            } else {
                Compare::Decreased
            });
        }
    }
    let usable = last.is_some_and(|l| {
        l.epoch == now.epoch
            || (now.direction != Direction::Idle
                && l.direction == Direction::Idle
                && l.epoch + 1 == now.epoch)
    });
    Some(if usable { compare } else { Compare::Refresh })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Nothing to do yet.
    Waiting,
    /// Values were re-read; nothing was filtered out.
    Refreshed,
    Narrowed(Compare),
    /// The keys changed during the pass, so it was thrown away.
    Interrupted,
    /// Nothing matched, so the previous list was kept.
    NothingMatched,
}

#[derive(Default)]
pub struct AutoScan {
    last: Option<Stamp>,
}

impl AutoScan {
    /// Runs at most one pass. `movement` must report the live key state.
    pub fn step(
        &mut self,
        scanner: &mut Scanner,
        process: &Process,
        progress: &Progress,
        movement: impl Fn() -> Movement,
    ) -> Result<Outcome> {
        let start = movement();
        let Some(compare) = plan(self.last, &start) else {
            return Ok(Outcome::Waiting);
        };
        let refresh = compare == Compare::Refresh;
        let mut interrupted = false;
        let kept = scanner.next_if(process, &compare, progress, |count| {
            interrupted = movement().epoch != start.epoch;
            !interrupted && (refresh || count > 0)
        })?;
        if kept {
            self.last = Some(Stamp {
                direction: start.direction,
                epoch: start.epoch,
            });
            Ok(if refresh {
                Outcome::Refreshed
            } else {
                Outcome::Narrowed(compare)
            })
        } else if interrupted {
            Ok(Outcome::Interrupted)
        } else {
            // Start over from fresh values rather than repeating the same miss.
            self.last = None;
            Ok(Outcome::NothingMatched)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(direction: Direction, epoch: u64) -> Movement {
        Movement {
            direction,
            epoch,
            since: Instant::now() - Duration::from_secs(1),
            released: None,
        }
    }

    fn stamp(direction: Direction, epoch: u64) -> Option<Stamp> {
        Some(Stamp { direction, epoch })
    }

    #[test]
    fn only_compares_when_history_is_known() {
        use Direction::*;
        assert_eq!(plan(None, &at(Idle, 1)), Some(Compare::Refresh));
        assert_eq!(plan(stamp(Idle, 1), &at(Idle, 1)), Some(Compare::Unchanged));
        // Pressed right after standing still.
        assert_eq!(plan(stamp(Idle, 1), &at(Up, 2)), Some(Compare::Increased));
        assert_eq!(plan(stamp(Up, 2), &at(Up, 2)), Some(Compare::Increased));
        // Released: the values were read mid-move, so only re-read.
        assert_eq!(plan(stamp(Up, 2), &at(Idle, 3)), Some(Compare::Refresh));
        // A tap happened between two idle passes.
        assert_eq!(plan(stamp(Idle, 1), &at(Idle, 3)), Some(Compare::Refresh));
        // Switched straight from one direction to the other.
        assert_eq!(plan(stamp(Up, 2), &at(Down, 3)), Some(Compare::Refresh));
        // A whole press went by unseen.
        assert_eq!(plan(stamp(Idle, 1), &at(Down, 4)), Some(Compare::Refresh));
        assert_eq!(plan(stamp(Idle, 1), &at(Paused, 2)), None);
    }

    #[test]
    fn judges_a_whole_press_after_release() {
        use Direction::*;
        let after = |released, epoch| Movement {
            released: Some(released),
            ..at(Idle, epoch)
        };
        assert_eq!(
            plan(stamp(Idle, 1), &after(Up, 3)),
            Some(Compare::Increased)
        );
        assert_eq!(
            plan(stamp(Idle, 1), &after(Down, 3)),
            Some(Compare::Decreased)
        );
        // Two presses went by: the result could be anything.
        assert_eq!(plan(stamp(Idle, 1), &after(Up, 5)), Some(Compare::Refresh));
        // Values were read during the press, not before it.
        assert_eq!(plan(stamp(Up, 2), &after(Up, 3)), Some(Compare::Refresh));
        // Once judged, standing still goes on as usual.
        assert_eq!(
            plan(stamp(Idle, 3), &after(Up, 3)),
            Some(Compare::Unchanged)
        );
    }

    #[test]
    fn remembers_only_a_real_press() {
        let mut movement = Movement::default();
        movement.update(Direction::Up);
        movement.update(Direction::Idle);
        assert_eq!(movement.released, None, "too short to have moved");
        movement.update(Direction::Up);
        movement.since -= Duration::from_secs(1);
        movement.update(Direction::Idle);
        assert_eq!(movement.released, Some(Direction::Up));
        movement.update(Direction::Paused);
        assert_eq!(movement.released, None);
    }

    #[test]
    fn waits_for_movement_to_settle() {
        let mut movement = Movement::default();
        movement.update(Direction::Up);
        assert_eq!(plan(None, &movement), None);
        assert_eq!(movement.epoch, 1);
        movement.update(Direction::Up);
        assert_eq!(movement.epoch, 1);
    }
}
