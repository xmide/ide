//! What is being ended while the IDE goes on, and what becomes of it when the IDE quits.
//!
//! A program of another machine is ended by asking there, and one that was told to stop has a
//! moment to: both by a thread of their own, which would be gone with the IDE. So they are
//! counted, and [`finish_ending`] waits for all of them at once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// How long the IDE waits, when it quits, for all that is being ended: as long as a program
/// that was told to stop has to do it.
pub const QUIT_TIMEOUT: Duration = crate::STOP_TIMEOUT;

/// How long those that are ended by force then may take to go: more than any does.
const FORCED: Duration = Duration::from_secs(1);

/// How many of each [`Ending`] there are.
static COUNTS: Mutex<[usize; 2]> = Mutex::new([0; 2]);
static FEWER: Condvar = Condvar::new();
static IS_OVER: AtomicBool = AtomicBool::new(false);

/// Something that must not outlive the IDE, for as long as this is held.
#[derive(Clone, Copy)]
pub(crate) enum Ending {
    /// A program is being ended: that is waited for.
    Program,
    /// A program that is run for what it says: nobody waits for that any more.
    Brief,
}

pub(crate) struct Held(Ending);

impl Ending {
    pub(crate) fn hold(self) -> Held {
        COUNTS.lock().unwrap_or_else(PoisonError::into_inner)[self as usize] += 1;
        Held(self)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        COUNTS.lock().unwrap_or_else(PoisonError::into_inner)[self.0 as usize] -= 1;
        FEWER.notify_all();
    }
}

/// For who ends a program of its own, as the one in a terminal: [`finish_ending`] waits until what
/// is returned is dropped.
pub fn hold_ending() -> impl Send + 'static {
    Ending::Program.hold()
}

/// Whether nothing is waited for any more, as the IDE quits.
pub(crate) fn is_over() -> bool {
    IS_OVER.load(Ordering::Acquire)
}

/// For when the IDE quits, as the last thing: waits until all that was to end has ended, for
/// `time` at most, and then ends by force what is left of it on this machine, also what is asked
/// of another. Whether all ended in time: if not, something may go on on another machine.
pub fn finish_ending(time: Duration) -> bool {
    let counts = COUNTS.lock().unwrap_or_else(PoisonError::into_inner);
    let waited = FEWER.wait_timeout_while(counts, time, |it| it[Ending::Program as usize] > 0);
    let (counts, _) = waited.unwrap_or_else(PoisonError::into_inner);
    let all = counts[Ending::Program as usize] == 0;
    IS_OVER.store(true, Ordering::Release);
    drop(FEWER.wait_timeout_while(counts, FORCED, |it| *it != [0; 2]));
    all
}
