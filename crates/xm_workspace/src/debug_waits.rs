//! Debugging a program that waits for the debugger (decision-87): a debugger can say by
//! which line such a program says that it waits, and a run configuration that is debugged
//! with an attach of it has its own program started first.
//!
//! The program is the run of its configuration (see `running.rs`), listed and stopped as
//! any other, printing where the user reads it. A program is often told to wait with
//! arguments it is not run with: then the command of the debug part, which otherwise
//! builds what is debugged, is what is started in its place. When a line of what it prints is the one
//! the debugger names, the session is started, with what the line's named groups found in
//! the texts of the arguments. From then on the two end together.

use std::path::{Path, PathBuf};

use gpui::{Context, Window};
use regex::Regex;
use serde_json::Value;
use xm_project::DebugSessionId;
use xm_run::RunEvent;

use crate::running::Whose;
use crate::{
    BuildStep, Notification, NotificationLevel, RunConfiguration, RunDebug, RunStatus, Workspace,
    notify,
};

/// The run whose program a session debugs: who found its configuration, the root it is
/// of, and its id there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WaitingRun {
    pub owner: String,
    pub root: PathBuf,
    pub id: String,
}

/// Finds, in what a program prints, the line by which it says that it waits.
pub(crate) struct ReadyReader {
    line: Regex,
    /// The end of what it printed, which is not a whole line yet.
    pending: Vec<u8>,
}

impl ReadyReader {
    pub fn new(line: Regex) -> Self {
        let pending = Vec::new();
        Self { line, pending }
    }

    /// Takes what the program printed next. If one of the lines that are whole now is the
    /// one, what its named groups found, by name.
    pub fn read(&mut self, bytes: &[u8]) -> Option<Vec<(String, String)>> {
        self.pending.extend(bytes);
        let whole = self.pending.iter().rposition(|byte| *byte == b'\n')? + 1;
        let lines: Vec<u8> = self.pending.drain(..whole).collect();
        let lines = String::from_utf8_lossy(&lines);
        let found = lines.lines().find_map(|text| self.line.captures(text))?;
        let names = self.line.capture_names().flatten();
        let named = names.filter_map(|name| {
            let text = found.name(name)?.as_str();
            Some((name.to_owned(), text.to_owned()))
        });
        Some(named.collect())
    }
}

/// Puts what the line said in the texts of `arguments`, at any depth: `${name}` is what
/// the group `name` found.
pub(crate) fn fill_found(arguments: &mut Value, found: &[(String, String)]) {
    match arguments {
        Value::String(text) => {
            for (name, value) in found {
                *text = text.replace(&format!("${{{name}}}"), value);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|it| fill_found(it, found)),
        Value::Object(fields) => fields.values_mut().for_each(|it| fill_found(it, found)),
        _ => {}
    }
}

impl Workspace {
    /// Debugs `run`, of `owner` in `root`, whose program waits for the debugger: starts
    /// the program, and the session with its debug part once a line of what it prints is
    /// `line`.
    ///
    /// # Errors
    /// Why not, for the user: it runs or is debugged already, or the program could not be
    /// started. One that ends without saying that it waits is told later.
    pub(crate) fn debug_when_ready(
        &mut self,
        owner: &str,
        root: &Path,
        run: RunConfiguration,
        line: Regex,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (label, id) = (run.label.clone(), run.id.clone());
        let Some(mut debug) = run.debug.clone() else {
            return Err(format!("{label} does not say how it is debugged."));
        };
        // What waits is the command of the debug part, where it has one: nothing is built
        // before the adapter, since the program is started already.
        let run = match debug.build.take() {
            Some(BuildStep {
                program,
                args,
                cwd,
                env,
            }) => RunConfiguration {
                program,
                args,
                cwd,
                env,
                ..run
            },
            None => run,
        };
        if self.debug_session_of(root, &label).is_some() {
            return Err(format!("{label} is being debugged already: stop it first."));
        }
        let status = self.run_status_alone(owner, root, &id);
        if status.is_some_and(RunStatus::is_going) {
            return Err(format!("{label} is running: stop it first."));
        }
        self.forget_run(owner, root, &id, cx);
        let Some((serial, news)) = self.launch(owner, root, run, Whose::User, cx) else {
            let reason = match self.run_status_alone(owner, root, &id) {
                Some(RunStatus::Failed(reason)) => reason.clone(),
                _ => "it could not be started".into(),
            };
            return Err(format!("{label} was not started: {reason}."));
        };
        let waiting = WaitingRun {
            owner: owner.into(),
            root: root.into(),
            id,
        };
        let news = cx.spawn_in(window, async move |workspace, cx| {
            let mut reader = Some(ReadyReader::new(line));
            let mut debug = Some(debug);
            let mut session = None;
            let mut ended = false;
            while let Ok(event) = news.recv().await {
                let found = match (&event, &mut reader) {
                    (RunEvent::Output(bytes), Some(reader)) => reader.read(bytes),
                    _ => None,
                };
                ended = matches!(event, RunEvent::Exited(_));
                let debug = found.as_ref().and_then(|_| debug.take());
                let told = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.run_event(serial, event, cx);
                    let (found, debug) = (found?, debug?);
                    workspace.debug_ready(&waiting, &label, debug, &found, window, cx)
                });
                match told {
                    Ok(started) => session = session.or(started),
                    Err(_) => return,
                }
                if ended {
                    break;
                }
            }
            if !ended {
                return;
            }
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.waiting_run_ended(&waiting, &label, session, debug.is_some(), window, cx);
            });
        });
        self.follow_run(serial, news);
        Ok(())
    }

    /// The program of `waiting` said that it waits, with `found` in its line: the session
    /// is started. Which, or none if it was not, which the user is told; the program is
    /// stopped then, since nothing will come for it.
    fn debug_ready(
        &mut self,
        waiting: &WaitingRun,
        label: &str,
        mut debug: RunDebug,
        found: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DebugSessionId> {
        fill_found(&mut debug.arguments, found);
        let (owner, root) = (&waiting.owner, &waiting.root);
        self.debug_as(owner, root, label.to_owned(), debug, window, cx);
        let started = self.debug_session_of(root, label);
        match started {
            Some(session) => self.waits_for(session, waiting.clone()),
            None => drop(self.stop_run(owner, root, &waiting.id)),
        }
        started
    }

    /// The program of `waiting` ended. Its session is stopped; without one, if it ended by
    /// itself before saying that it waits (`unsaid`), the user is told. Where its session
    /// was to be started again, the whole is.
    fn waiting_run_ended(
        &mut self,
        waiting: &WaitingRun,
        label: &str,
        session: Option<DebugSessionId>,
        unsaid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (owner, root, id) = (&waiting.owner, &waiting.root, &waiting.id);
        if let Some(session) = session {
            self.stop_debug_session(session);
        }
        let by_itself = matches!(
            self.run_status_alone(owner, root, id),
            Some(RunStatus::Exited(_))
        );
        if unsaid && by_itself {
            let text = format!(
                "{label} ended before it said that it waits for the debugger, so it is not \
                 debugged. \u{201c}Run: {label}\u{201d} in the Output panel has what it printed."
            );
            notify(
                Notification::new(NotificationLevel::Error, "Debug", text),
                cx,
            );
        }
        let again = self.debugged_again.iter().position(|it| it == waiting);
        if let Some(at) = again {
            self.debugged_again.remove(at);
            self.debug_run_alone(owner, root, id, window, cx);
        }
    }

    /// The session of the program of `waiting` ended: the program is stopped, and both are
    /// started again if the session was to be (`again`).
    pub(crate) fn waited_session_ended(
        &mut self,
        waiting: WaitingRun,
        again: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stopped = self.stop_run(&waiting.owner, &waiting.root, &waiting.id);
        match (again, stopped) {
            // Once the program has ended: see `waiting_run_ended`.
            (true, true) => self.debugged_again.push(waiting),
            (true, false) => {
                self.debug_run_alone(&waiting.owner, &waiting.root, &waiting.id, window, cx);
            }
            (false, _) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_found_in_what_is_printed_however_it_is_split() {
        let line = Regex::new(r"listening on (?<host>[\d.]+):(?<port>\d+)$").unwrap();
        let mut reader = ReadyReader::new(line);
        assert_eq!(reader.read(b"starting\nDebugger: listening on 127."), None);
        let found = reader.read(b"0.0.1:4711\r\nmore").unwrap();
        let expected = [("host", "127.0.0.1"), ("port", "4711")];
        assert_eq!(
            found,
            expected.map(|(name, text)| (name.into(), text.into()))
        );
        // A line without groups says only that it waits.
        let mut reader = ReadyReader::new(Regex::new("^ready$").unwrap());
        assert_eq!(reader.read(b"not ready\n"), None);
        assert_eq!(reader.read(b"ready\n"), Some(Vec::new()));
    }

    #[test]
    fn what_the_line_said_fills_the_texts_of_the_arguments_at_any_depth() {
        let mut arguments = serde_json::json!({
            "attachCommands": ["connect://${host}:${port}", "${other}"],
            "to": { "port": "${port}", "number": 3 },
        });
        let found = [("host", "::1"), ("port", "9")].map(|(a, b)| (a.into(), b.into()));
        fill_found(&mut arguments, &found);
        let expected = serde_json::json!({
            "attachCommands": ["connect://::1:9", "${other}"],
            "to": { "port": "9", "number": 3 },
        });
        assert_eq!(arguments, expected);
    }
}
