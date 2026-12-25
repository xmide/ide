//! What the processes of a plugin print, collected until they end.

use std::borrow::Cow;
use std::collections::BTreeMap;

/// The processes a plugin waits for to read all they printed, each with what it is for. Those
/// that it does not know, as they are for something else of the plugin, are left alone.
///
/// It is made to be in a `static`: `static ASKED: Mutex<Collector<Question>> =
/// Mutex::new(Collector::new());`
#[derive(Debug)]
pub struct Collector<T> {
    /// In the order they were started.
    processes: BTreeMap<u64, Ended<T>>,
}

/// A process that ended, and what it left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended<T> {
    /// What it was for.
    pub purpose: T,
    /// `None` if it was killed.
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl<T> Default for Collector<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Collector<T> {
    pub const fn new() -> Self {
        Self {
            processes: BTreeMap::new(),
        }
    }

    /// The process that `spawn` gave this id is waited for, for `purpose`. Nothing of it can have
    /// arrived before: the plugin is not called while it is in a call.
    pub fn started(&mut self, process: u64, purpose: T) {
        let ended = Ended {
            purpose,
            exit_code: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        self.processes.insert(process, ended);
    }

    /// A process printed these bytes on its standard output, or else on that for errors.
    pub(crate) fn add(&mut self, process: u64, is_stderr: bool, bytes: &[u8]) {
        if let Some(its) = self.processes.get_mut(&process) {
            let output = match is_stderr {
                true => &mut its.stderr,
                false => &mut its.stdout,
            };
            output.extend_from_slice(bytes);
        }
    }

    /// A process ended. `None` if it was not waited for.
    pub fn ended(&mut self, process: u64, exit_code: Option<i32>) -> Option<Ended<T>> {
        let ended = self.processes.remove(&process)?;
        Some(Ended { exit_code, ..ended })
    }

    /// Those that are waited for, with what each is for, from the first that was started.
    pub fn running(&self) -> impl Iterator<Item = (u64, &T)> {
        self.processes.iter().map(|(id, its)| (*id, &its.purpose))
    }

    /// The same, to change what one is for: as when more is wanted of the answer it is to give.
    pub fn running_mut(&mut self) -> impl Iterator<Item = (u64, &mut T)> {
        let processes = self.processes.iter_mut();
        processes.map(|(id, its)| (*id, &mut its.purpose))
    }

    /// Waits only for those whose purpose `stays`, and gives the others, for `process::kill`.
    pub fn retain(&mut self, mut stays: impl FnMut(&T) -> bool) -> Vec<u64> {
        let gone = self.running().filter(|(_, purpose)| !stays(purpose));
        let gone: Vec<u64> = gone.map(|(id, _)| id).collect();
        for process in &gone {
            self.processes.remove(process);
        }
        gone
    }
}

impl<T> Ended<T> {
    /// Whether it ended well, by its exit code.
    pub fn is_ok(&self) -> bool {
        self.exit_code == Some(0)
    }

    /// What it printed, with signs in place of what is not UTF-8.
    pub fn stdout_text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.stdout)
    }

    pub fn stderr_text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.stderr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_process_printed_is_given_when_it_ends() {
        let mut collector = Collector::new();
        collector.started(3, "status");
        collector.started(4, "log");
        // Split anywhere, also inside a letter, and one between the other.
        collector.add(3, false, b"caf\xc3");
        collector.add(4, false, b"one");
        collector.add(3, true, b"careful");
        collector.add(3, false, b"\xa9\n");
        // Of a process for something else.
        collector.add(9, false, b"loud");
        assert!(collector.ended(9, Some(0)).is_none());

        let status = collector.ended(3, Some(0)).unwrap();
        assert_eq!((status.purpose, status.is_ok()), ("status", true));
        assert_eq!(status.stdout_text(), "café\n");
        assert_eq!(status.stderr_text(), "careful");
        assert!(collector.ended(3, Some(0)).is_none());
        let log = collector.ended(4, None).unwrap();
        assert_eq!((log.exit_code, log.is_ok()), (None, false));
        assert_eq!(log.stdout, b"one");
    }

    #[test]
    fn those_that_are_not_wanted_any_more_are_given_to_be_killed() {
        let mut collector = Collector::default();
        for (process, root) in [(7, "/a"), (5, "/b"), (6, "/a")] {
            collector.started(process, root);
        }
        let running: Vec<_> = collector.running().collect();
        assert_eq!(running, [(5, &"/b"), (6, &"/a"), (7, &"/a")]);
        for (_, root) in collector.running_mut().filter(|(id, _)| *id == 5) {
            *root = "/c";
        }
        assert_eq!(collector.retain(|root| *root != "/a"), [6, 7]);
        collector.add(6, false, b"late");
        assert!(collector.ended(6, None).is_none());
        let running: Vec<_> = collector.running().collect();
        assert_eq!(running, [(5, &"/c")]);
    }

    /// `cargo test -p xm_plugin_api --features guest`.
    #[cfg(feature = "guest")]
    #[test]
    fn each_output_is_kept_in_its_place() {
        use crate::guest::process::OutputStream;
        let mut collector = Collector::new();
        collector.started(1, ());
        collector.printed(1, OutputStream::Stdout, b"out");
        collector.printed(1, OutputStream::Stderr, b"error");
        let ended = collector.ended(1, Some(0)).unwrap();
        assert_eq!(
            (ended.stdout_text(), ended.stderr_text()),
            ("out".into(), "error".into())
        );
    }
}
