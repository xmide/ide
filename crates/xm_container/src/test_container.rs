//! A real container for tests, where there is one to be had: the command, what it talks
//! to, and the image, which is never fetched.

use std::process::{Command, Stdio};

pub const IMAGE: &str = "alpine:3";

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

    fn start_as(name: &str, gone_when_stopped: bool) -> Option<Self> {
        let name = format!("xmide-test-{name}-{}", std::process::id());
        let mut run = Command::new("docker");
        run.args(["run", "-d", "--pull=never", "--name", &name]);
        run.args(gone_when_stopped.then_some("--rm")).arg(IMAGE);
        run.args(["sleep", "600"]).stderr(Stdio::null());
        let started = run.output().is_ok_and(|run| run.status.success());
        if !started {
            eprintln!("no container to test with: docker, or the image {IMAGE}, is not here");
        }
        started.then_some(Self(name))
    }

    /// Runs the docker command `what` on it: `stop`, `start`...
    pub fn docker(&self, what: &str) {
        let mut command = Command::new("docker");
        command.args([what, &self.0]).stdout(Stdio::null());
        let _ = command.stderr(Stdio::null()).status();
    }

    /// What a command prints in it.
    pub fn run(&self, command: &[&str]) -> String {
        let mut exec = Command::new("docker");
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
        let mut remove = Command::new("docker");
        remove.args(["rm", "-f", &self.0]).stdout(Stdio::null());
        let _ = remove.stderr(Stdio::null()).status();
    }
}
