//! How long the command is waited for. What it talks to may be there and never answer, and then
//! the command does not end by itself either.

use std::borrow::Cow;
use std::io;
use std::process::{Command, Output};
use std::time::Duration;

use xm_process::{Patience, run_whole};

use crate::Docker;

/// How long which command is waited for. A short one takes about a tenth of a second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Times {
    /// For what may be the first command of all: Docker may just be starting, and a machine
    /// for its containers takes long to. One that sleeps wakes in 3 to 10 seconds, it says.
    pub start: Duration,
    /// For a short question about a container that was running, so all is up: as long as the
    /// answer of a machine reached with ssh is waited for.
    pub answer: Duration,
    /// For what may take any time: as long as nothing comes and nothing is taken. Then it is
    /// asked whether the container is there, and waited on if so: a large folder is
    /// deleted, or looked through, without a word.
    pub silence: Duration,
    /// For what ends a terminal once it is closed and xmide is gone: nothing of it is to stay
    /// for longer than it takes to quit. While xmide is there it has as long as `answer`.
    pub hang_up: Duration,
}

impl Default for Times {
    fn default() -> Self {
        Self {
            start: Duration::from_secs(60),
            answer: Duration::from_secs(15),
            silence: Duration::from_secs(30),
            hang_up: xm_process::QUIT_TIMEOUT,
        }
    }
}

impl Docker {
    /// The command, as the user knows it.
    pub(crate) fn name(&self) -> Cow<'_, str> {
        let name = self.program.file_name();
        name.unwrap_or(self.program.as_os_str()).to_string_lossy()
    }

    /// Runs a command that reads nothing for at most `time`.
    pub(crate) fn ask(&self, command: Command, time: Duration) -> io::Result<Output> {
        self.run(command, None, &Patience::Time(time))
    }

    /// Runs a command. One that is ended as nothing came is an error that says so, for the user:
    /// what it runs in a container may go on there.
    pub(crate) fn run(
        &self,
        command: Command,
        input: Option<Vec<u8>>,
        patience: &Patience,
    ) -> io::Result<Output> {
        run_whole(command, input, patience).map_err(|error| match error.kind() {
            io::ErrorKind::TimedOut => {
                let text = format!("{} does not answer", self.name());
                io::Error::new(io::ErrorKind::TimedOut, text)
            }
            _ => error,
        })
    }
}
