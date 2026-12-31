//! Which agents this machine has, and in what version.
//!
//! [`look_for`] looks for the command of each agent, and for its adapter if it has one, where
//! the user's shell would find them (`xm_process::UserShell`). Those it finds are asked for
//! their version, if they are to be, by running them with `--version`: the protocol only tells
//! that of what is connected. Nothing is run but the user's shell and the programs of the agents
//! given, so who calls this decides when, and for which.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use regex::bytes::Regex;
use xm_process::{Ended, SearchPath, UserShell, find_program, run_briefly};

/// How long a program has to say its version ([`Search::version_time`]). One that has just been
/// installed may take seconds, as macOS looks at it first.
const VERSION_TIME: Duration = Duration::from_secs(10);

/// How much of what it prints is read.
const VERSION_PRINTS: usize = 16 * 1024;

/// How many programs are asked at the same time.
const AT_ONCE: usize = 4;

/// How long a version may be, in characters. A longer one is cut.
const VERSION_LENGTH: usize = 40;

/// How to look for agents.
#[derive(Clone, Debug)]
pub struct Search {
    /// Whose `PATH` it is.
    pub shell: UserShell,
    /// How long each program has to say its version.
    pub version_time: Duration,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            shell: UserShell::default(),
            version_time: VERSION_TIME,
        }
    }
}

/// The programs of an agent: each a path, or a name looked up in the `PATH` of the user's
/// shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentPrograms {
    pub command: PathBuf,
    /// The one that speaks the protocol for it, if its command does not.
    pub adapter: Option<PathBuf>,
    /// Whether those that are there are run to ask for their version. Without it none is run.
    pub ask_versions: bool,
}

/// Whether a program is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    NotFound,
    Found { path: PathBuf, version: Version },
}

/// The version of a program that is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Version {
    /// It is being asked.
    Asking,
    /// Nor is it to be: see [`AgentPrograms::ask_versions`].
    NotAsked,
    Known(String),
    /// It did not say one.
    Unknown,
}

/// What was found of an agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledAgent {
    pub command: Installed,
    /// `None` if it needs none.
    pub adapter: Option<Installed>,
}

/// What [`look_for`] tells as it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookNews {
    /// Where it looks. The first news.
    Path(SearchPath),
    /// What is known now of the agent at this place of those given: first of each whether it
    /// is there, and then again as its programs say their versions.
    Agent(usize, InstalledAgent),
}

impl Installed {
    /// Where the program is, if it is there.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::NotFound => None,
            Self::Found { path, .. } => Some(path),
        }
    }

    /// Its version, if it is there and said it.
    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Found {
                version: Version::Known(version),
                ..
            } => Some(version),
            _ => None,
        }
    }

    fn look(program: &Path, folders: &OsStr, is_asked: bool) -> Self {
        let version = match is_asked {
            true => Version::Asking,
            false => Version::NotAsked,
        };
        let found = find_program(program, folders);
        found.map_or(Self::NotFound, |path| Self::Found { path, version })
    }
}

impl InstalledAgent {
    /// Its programs, the command first.
    fn programs(&mut self) -> impl Iterator<Item = &mut Installed> {
        std::iter::once(&mut self.command).chain(&mut self.adapter)
    }
}

/// Looks for `agents` in the `PATH` that the user's shell has now, asks those found for their
/// version unless they are not to be ([`AgentPrograms::ask_versions`]), and gives `tell` what it
/// learns, one news at a time, on several threads.
///
/// Returns when all is known. That takes as long as the shell and the slowest programs do,
/// each of which is ended when it takes too long: never call it on the UI thread.
pub fn look_for(search: &Search, agents: &[AgentPrograms], tell: impl Fn(LookNews) + Sync) {
    let path = search.shell.search_path();
    let folders = path.folders.clone();
    tell(LookNews::Path(path));

    let mut to_ask = Vec::new();
    let mut found = Vec::new();
    for (index, programs) in agents.iter().enumerate() {
        let look = |program: &PathBuf| Installed::look(program, &folders, programs.ask_versions);
        let mut agent = InstalledAgent {
            command: look(&programs.command),
            adapter: programs.adapter.as_ref().map(look),
        };
        for (which, program) in agent.programs().enumerate() {
            if let Some(path) = program.path().filter(|_| programs.ask_versions) {
                to_ask.push((index, which, path.to_path_buf()));
            }
        }
        tell(LookNews::Agent(index, agent.clone()));
        found.push(agent);
    }

    let (found, next) = (Mutex::new(found), AtomicUsize::new(0));
    let ask_next = || {
        while let Some((index, which, path)) = to_ask.get(next.fetch_add(1, Ordering::Relaxed)) {
            let said = version_of(path, &folders, search.version_time);
            let said = said.map_or(Version::Unknown, Version::Known);
            // Told under the lock, so that what is told last of an agent is all of it.
            let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
            let agent = &mut found[*index];
            if let Some(Installed::Found { version, .. }) = agent.programs().nth(*which) {
                *version = said;
            }
            tell(LookNews::Agent(*index, agent.clone()));
        }
    };
    thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(to_ask.len()) {
            scope.spawn(ask_next);
        }
    });
}

/// The version the program at `path` says it is, run with `--version`. In the home of the
/// user, not in the folder of a project, whose files it could read. `folders` is its `PATH`, and `time`
/// how long it has. It waits for that: never on the UI thread.
pub fn version_of(path: &Path, folders: &OsStr, time: Duration) -> Option<String> {
    let mut command = Command::new(path);
    command.arg("--version").env("PATH", folders);
    if let Some(home) = std::env::home_dir().filter(|home| home.is_dir()) {
        command.current_dir(home);
    }
    let printed = run_briefly(command, time, VERSION_PRINTS).ok()?;
    match printed.ended {
        // It failed: a number in what it says may be that of something else.
        Ended::Itself(code) if code != Some(0) => None,
        // One that says it and goes on has said it.
        _ => version_in(&printed.stdout),
    }
}

/// The first number like 1.2.3 in what a program printed, with what may follow it
/// (`-beta.1`).
fn version_in(printed: &[u8]) -> Option<String> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        let version = r"(?-u)\d+\.\d+\.\d+(?:[-+][0-9A-Za-z]+(?:[.+-][0-9A-Za-z]+)*)?";
        Regex::new(version).expect("it is a regular expression")
    });
    let version = VERSION.find(printed)?.as_bytes();
    let version = &version[..version.len().min(VERSION_LENGTH)];
    // Only the letters, digits and signs above.
    Some(String::from_utf8_lossy(version).into_owned())
}

#[cfg(test)]
mod tests {
    use super::version_in;

    #[test]
    fn a_version_is_the_first_number_of_three_parts() {
        for (printed, version) in [
            ("1.0.150\n", Some("1.0.150")),
            ("2.1.5 (Claude Code)\n", Some("2.1.5")),
            ("codex-cli 0.80.0-alpha.2\n", Some("0.80.0-alpha.2")),
            ("GitHub Copilot CLI 0.0.367.\nCommit: ab12", Some("0.0.367")),
            ("tool v3.4.5, node 22.1.0", Some("3.4.5")),
            ("2025.11.25-d5b3271", Some("2025.11.25-d5b3271")),
            ("\u{1b}[1m1.2.3\u{1b}[0m", Some("1.2.3")),
            ("1.2.3+build.5-x", Some("1.2.3+build.5-x")),
            ("1.2.3-", Some("1.2.3")),
            ("tool 1.2", None),
            ("Usage: tool [options]", None),
            ("", None),
        ] {
            let read = version_in(printed.as_bytes());
            assert_eq!(read.as_deref(), version, "{printed:?}");
        }
        assert_eq!(version_in(b"\xff\xfe 1.2.3\xff").as_deref(), Some("1.2.3"));
        let long = version_in(format!("1.2.3-{}", "a".repeat(5000)).as_bytes());
        assert_eq!(long.unwrap().len(), 40);
    }
}
