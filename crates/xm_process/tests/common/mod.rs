//! What the tests of the crates that start programs share.
#![cfg(unix)]

use std::fmt::Display;
use std::process::Command;

/// Whether a process still runs. One that ended or was killed does not, though the system knows it:
/// until it has taken it away (`E`), and then until somebody has waited for it (`Z`).
pub fn runs(id: impl Display) -> bool {
    let id = id.to_string();
    let asked = Command::new("ps").args(["-o", "stat=", "-p", &id]).output();
    let asked = asked.unwrap();
    // Nothing is said of one that is gone. That it could not be asked is not that.
    assert!(asked.stderr.is_empty(), "{asked:?}");
    let state = String::from_utf8(asked.stdout).unwrap();
    !state.trim().is_empty() && !state.contains(['E', 'Z'])
}
