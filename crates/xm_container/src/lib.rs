//! Folders inside running containers (decision-54), by way of the `docker` command, or
//! one that takes the same arguments (`podman`).
//!
//! A container has no SFTP. Its files are read and written by small scripts that
//! `docker exec` runs in it with `sh`: each request is one command. A path or a name is
//! never part of a script: it is an argument of its own, which the shell does not read
//! again. Besides `sh`, a container needs the commands of [`NEEDED`].

mod asked;
#[cfg(all(test, unix))]
mod asked_tests;
mod files;
mod programs;
#[cfg(any(test, feature = "test-container"))]
pub mod test_container;

use std::io;
use std::path::PathBuf;
use std::process::{Command, Output};

use xm_process::Patience;

use asked::Times;
pub use files::ContainerFiles;
pub use programs::{ContainerPrograms, terminal_command};

/// The commands the scripts use besides `sh` and what it has built in.
pub const NEEDED: &[&str] = &["cat", "wc", "stat", "readlink", "mkdir", "mv", "rm"];

/// The command that containers are reached with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Docker {
    program: PathBuf,
    times: Times,
}

impl Default for Docker {
    fn default() -> Self {
        Self::new("docker")
    }
}

/// A container that is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    /// What the command knows it by, whatever its name becomes.
    pub id: String,
    pub name: String,
    pub image: String,
}

impl Docker {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            times: Times::default(),
        }
    }

    /// The containers that are running, by name. Or why they cannot be listed: the
    /// command is not installed, or what it talks to is not running.
    pub fn containers(&self) -> Result<Vec<Container>, String> {
        let mut list = Command::new(&self.program);
        list.args([
            "ps",
            "--no-trunc",
            "--format",
            "{{.ID}}\t{{.Names}}\t{{.Image}}",
        ]);
        let listed = self.ask(list, self.times.start);
        let listed = listed.map_err(|error| self.not_run(&error))?;
        if !listed.status.success() {
            return Err(said(&listed));
        }
        let text = String::from_utf8_lossy(&listed.stdout);
        let mut containers: Vec<_> = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.split('\t').map(str::to_owned);
                Some(Container {
                    id: parts.next()?,
                    name: parts.next()?,
                    image: parts.next()?,
                })
            })
            .collect();
        containers.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(containers)
    }

    /// Whether a container is running, as far as the command says: not if it says nothing.
    pub fn is_running(&self, container: &str) -> bool {
        let mut inspect = Command::new(&self.program);
        inspect.args(["inspect", "--format", "{{.State.Running}}", container]);
        let said = self.ask(inspect, self.times.answer);
        said.is_ok_and(|said| said.stdout.starts_with(b"true"))
    }

    /// The files of a container that is running. Refused, saying which, if it lacks
    /// commands that reading and writing them takes.
    pub fn files(&self, container: &str) -> Result<ContainerFiles, String> {
        let missing = self.missing(container, NEEDED)?;
        if !missing.is_empty() {
            let missing = missing.join(", ");
            return Err(format!("the container does not have: {missing}"));
        }
        Ok(ContainerFiles::new(self.clone(), container))
    }

    /// Which of `commands` a container does not have: `sh` alone if it has no shell to
    /// ask. Or why it cannot be asked.
    pub fn missing(&self, container: &str, commands: &[&str]) -> Result<Vec<String>, String> {
        let script =
            "for it in \"$@\"; do command -v \"$it\" >/dev/null 2>&1 || echo \"$it\"; done";
        let ask = self.script(container, script, commands, false);
        let asked = self.ask(ask, self.times.start);
        let asked = asked.map_err(|error| self.not_run(&error))?;
        match asked.status.code() {
            Some(0) => {
                let missing = String::from_utf8_lossy(&asked.stdout);
                Ok(missing.lines().map(str::to_owned).collect())
            }
            // What the command answers when it cannot start the program in the container.
            Some(126 | 127) => Ok(vec!["sh".into()]),
            _ => Err(said(&asked)),
        }
    }

    /// Runs `script` in a container with `sh`, with `arguments` as its `$1`, `$2`...,
    /// and `input` as what it reads. Waits for it to end, however long it works, as long as the
    /// command answers: see [`Times::silence`].
    pub fn exec(
        &self,
        container: &str,
        script: &str,
        arguments: &[&str],
        input: Option<Vec<u8>>,
    ) -> io::Result<Output> {
        let exec = self.script(container, script, arguments, input.is_some());
        let is_there = || self.is_running(container);
        let patience = Patience::Silence(self.times.silence, &is_there);
        self.run(exec, input, &patience)
    }

    /// The command of [`Self::exec`], also for [`Self::ask`]: `reads` if the script is given
    /// something.
    fn script(&self, container: &str, script: &str, arguments: &[&str], reads: bool) -> Command {
        let mut exec = Command::new(&self.program);
        exec.arg("exec").args(reads.then_some("-i"));
        // After the script comes the name the shell gives itself, then its arguments.
        exec.args([container, "sh", "-c", script, "sh"])
            .args(arguments);
        exec
    }

    fn not_run(&self, error: &io::Error) -> String {
        match error.kind() {
            io::ErrorKind::TimedOut => error.to_string(),
            _ => format!("{} could not be run: {error}", self.program.display()),
        }
    }
}

/// What a command that failed said, or how it ended if it said nothing.
pub(crate) fn said(output: &Output) -> String {
    let said = String::from_utf8_lossy(&output.stderr);
    match said.trim() {
        "" => format!("the command ended with {}", output.status),
        said => said.to_owned(),
    }
}

#[cfg(test)]
mod tests;
