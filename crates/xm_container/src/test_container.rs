//! A real container for tests, where there is one to be had: the command, what it talks
//! to, and the image, which is never fetched.

use std::process::{Command, Stdio};

pub const IMAGE: &str = "alpine:3";

/// An image with other tools: dash, the GNU commands and bash.
pub const DEBIAN: &str = "debian:stable-slim";

/// The command the tests reach containers with: `docker`, or what `XMIDE_TEST_CONTAINERS`
/// names, to run them with another that takes the same arguments (`podman`).
pub fn program() -> String {
    std::env::var("XMIDE_TEST_CONTAINERS").unwrap_or_else(|_| "docker".into())
}

/// [`program`], as what the code under test is given.
pub fn command() -> crate::Docker {
    crate::Docker::new(program())
}

/// A container of the tests, removed with them.
pub struct Running(pub String);

impl Running {
    /// One that is gone when it stops.
    pub fn start(name: &str) -> Option<Self> {
        Self::start_as(name, true)
    }

    /// One that can be stopped and started again.
    pub fn start_kept(name: &str) -> Option<Self> {
        Self::start_as(name, false)
    }

    /// One of another image than [`IMAGE`], gone when it stops.
    pub fn start_on(name: &str, image: &str) -> Option<Self> {
        Self::start_of(name, image, &["--rm"])
    }

    /// One that is read only, of which the memory that programs share (`/dev/shm`) is all that can
    /// be written, or not even that. Gone when it stops.
    pub fn start_read_only(name: &str, image: &str, shares: bool) -> Option<Self> {
        let without: &[&str] = if shares { &[] } else { &["--ipc=none"] };
        Self::start_of(name, image, &[&["--rm", "--read-only"], without].concat())
    }

    fn start_as(name: &str, gone_when_stopped: bool) -> Option<Self> {
        let options: &[&str] = if gone_when_stopped { &["--rm"] } else { &[] };
        Self::start_of(name, IMAGE, options)
    }

    fn start_of(name: &str, image: &str, options: &[&str]) -> Option<Self> {
        // Of its image too: the same test runs on several at once.
        let of: String = image.chars().filter(char::is_ascii_alphanumeric).collect();
        let name = format!("xmide-test-{name}-{of}-{}", std::process::id());
        let mut run = Command::new(program());
        run.args(["run", "-d", "--pull=never", "--name", &name]);
        run.args(options).arg(image);
        run.args(["sleep", "600"]).stderr(Stdio::null());
        let started = run.output().is_ok_and(|run| run.status.success());
        if !started {
            let program = program();
            eprintln!("no container to test with: {program}, or the image {image}, is not here");
        }
        started.then_some(Self(name))
    }

    /// Runs the docker command `what` on it: `stop`, `start`...
    pub fn docker(&self, what: &str) {
        let mut command = Command::new(program());
        command.args([what, &self.0]).stdout(Stdio::null());
        let _ = command.stderr(Stdio::null()).status();
    }

    /// Has a command run in it by itself.
    pub fn leave_running(&self, command: &[&str]) {
        let mut exec = Command::new(program());
        exec.args(["exec", "-d", &self.0]).args(command);
        assert!(exec.stdout(Stdio::null()).status().unwrap().success());
    }

    /// What a command prints in it.
    pub fn run(&self, command: &[&str]) -> String {
        let mut exec = Command::new(program());
        let output = exec
            .arg("exec")
            .arg(&self.0)
            .args(command)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut remove = Command::new(program());
        remove.args(["rm", "-f", &self.0]).stdout(Stdio::null());
        let _ = remove.stderr(Stdio::null()).status();
    }
}
