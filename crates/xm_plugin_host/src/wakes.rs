//! When a plugin wants to be called again (`wake-after`, decision-116).

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime},
};

/// Names one wake a plugin asked for, across all plugins.
pub type WakeId = u64;

/// The most wakes that a plugin may have waiting.
pub const MAX_WAKES: usize = 16;

/// How long the plugin thread waits at most before it looks at the clocks again. Its wait does
/// not go on while the computer sleeps, so this is how late a wake may come after that.
const LOOK_AGAIN: Duration = Duration::from_secs(10);

static NEXT_WAKE: AtomicU64 = AtomicU64::new(1);

/// The time by both clocks: `steady` may stand still while the computer sleeps, `wall` does not
/// but can be set to another time.
#[derive(Clone, Copy)]
pub(crate) struct Now {
    steady: Instant,
    wall: SystemTime,
}

impl Now {
    pub(crate) fn read() -> Self {
        Self {
            steady: Instant::now(),
            wall: SystemTime::now(),
        }
    }
}

/// The wakes of one plugin that wait, each with when it was asked for and for how long.
#[derive(Default)]
pub(crate) struct Wakes(BTreeMap<WakeId, (Now, Duration)>);

impl Wakes {
    pub(crate) fn add(&mut self, seconds: u32, now: Now) -> Result<WakeId, String> {
        if seconds == 0 {
            return Err("the least time to be woken after is 1 second".into());
        }
        if self.0.len() >= MAX_WAKES {
            return Err(format!("{MAX_WAKES} wakes are waiting, which is the most"));
        }
        let id = NEXT_WAKE.fetch_add(1, Ordering::Relaxed);
        self.0
            .insert(id, (now, Duration::from_secs(seconds.into())));
        Ok(id)
    }

    /// Whether it was waiting.
    pub(crate) fn remove(&mut self, id: WakeId) -> bool {
        self.0.remove(&id).is_some()
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// Those whose time has passed by either clock, in the order they were asked for.
    pub(crate) fn due(&self, now: Now) -> Vec<WakeId> {
        let due = self.0.iter().filter(|(_, wake)| left(wake, now).is_zero());
        due.map(|(id, _)| *id).collect()
    }

    /// How long to wait before looking for one that is due; `None` if none waits.
    pub(crate) fn wait(&self, now: Now) -> Option<Duration> {
        let next = self.0.values().map(|wake| left(wake, now)).min()?;
        Some(next.min(LOOK_AGAIN))
    }
}

/// What is left of a wake, by the clock that went further since it was asked for.
fn left((asked, after): &(Now, Duration), now: Now) -> Duration {
    let steady = now.steady.saturating_duration_since(asked.steady);
    // An error if the clock was set back.
    let wall = now.wall.duration_since(asked.wall).unwrap_or_default();
    after.saturating_sub(steady.max(wall))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `now`, after so many seconds by each clock.
    fn later(now: Now, steady: u64, wall: u64) -> Now {
        Now {
            steady: now.steady + Duration::from_secs(steady),
            wall: now.wall + Duration::from_secs(wall),
        }
    }

    #[test]
    fn a_wake_is_due_once_its_time_has_passed() {
        let now = Now::read();
        let mut wakes = Wakes::default();
        assert_eq!(wakes.wait(now), None);
        let long = wakes.add(60, now).unwrap();
        assert_eq!(wakes.wait(now), Some(LOOK_AGAIN));
        let short = wakes.add(5, now).unwrap();
        assert_eq!(wakes.wait(now), Some(Duration::from_secs(5)));
        assert!(wakes.due(later(now, 4, 4)).is_empty());
        assert_eq!(wakes.due(later(now, 5, 5)), [short]);
        assert_eq!(wakes.due(later(now, 60, 60)), [long, short]);
        assert!(wakes.remove(short));
        assert!(!wakes.remove(short));
        assert_eq!(wakes.due(later(now, 60, 60)), [long]);
    }

    #[test]
    fn one_whose_time_passed_while_the_computer_slept_is_due_after_it() {
        let now = Now::read();
        let mut wakes = Wakes::default();
        let id = wakes.add(60, now).unwrap();
        let after = later(now, 1, 8 * 60 * 60);
        assert_eq!(wakes.wait(after), Some(Duration::ZERO));
        assert_eq!(wakes.due(after), [id]);
        // A clock that was set back does not hold it up.
        let mut back = later(now, 60, 0);
        back.wall -= Duration::from_secs(60 * 60);
        assert_eq!(wakes.due(back), [id]);
    }

    #[test]
    fn a_wake_at_once_and_one_too_many_are_refused() {
        let now = Now::read();
        let mut wakes = Wakes::default();
        assert!(wakes.add(0, now).is_err());
        let ids: Vec<_> = (0..MAX_WAKES)
            .map(|_| wakes.add(u32::MAX, now).unwrap())
            .collect();
        assert!(wakes.add(1, now).unwrap_err().contains("16"));
        wakes.remove(ids[0]);
        assert!(wakes.add(1, now).is_ok());
    }
}
