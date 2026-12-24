//! The commands of a language server that are for its client to run, which the plugin that
//! declared the server runs (decision-84): running a test, showing where something is used.
//!
//! The plugin says which they are, and what the server is told the client can do under
//! `experimental`: how a server learns that its commands are run is its own convention.
//! When a code lens or a code action names one, the plugin is given it, and answers with
//! what is done next here, in this window: tests are run, a run configuration is started,
//! places are listed. Any other command is the server's, as before.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, Window};
use serde_json::Value;
use xm_lsp::{PositionEncoding, ServerCommand, reference_places};

use crate::{LanguageServerRegistry, Notification, NotificationLevel, Workspace, notify};

/// A command given to the owner of a server to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GivenCommand {
    /// The server, by the id its owner declared it with.
    pub server: Arc<str>,
    /// The folder the server runs in.
    pub root: PathBuf,
    pub command: String,
    /// What the server gave with it: a JSON array as text.
    pub arguments: String,
}

/// What is done for a command its owner ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandOutcome {
    Done,
    /// Tests of the root are run, by the ids their provider gave them.
    RunTests(Vec<String>),
    /// One test of the root is debugged.
    DebugTest(String),
    /// A run configuration of the root is started, by its id.
    Run(String),
    /// And debugged.
    Debug(String),
    /// Places are listed where references are: what they are of, and a JSON array of the
    /// protocol's `Location` as the server wrote them.
    ShowLocations {
        title: String,
        places: String,
    },
}

/// Where the owner's answer goes: what to do, or a message for the user.
pub type CommandAnswer = Box<dyn FnOnce(Result<CommandOutcome, String>, &mut App)>;

/// How an owner is given a command. It answers once, now or later, or never if it is gone.
pub type CommandRunner = Rc<dyn Fn(GivenCommand, CommandAnswer, &mut App)>;

/// What an owner runs of one of its servers.
pub struct ClientCommands {
    /// The names of the commands, as the server writes them.
    pub commands: Vec<String>,
    /// What the server is told the client can do under `experimental`, when it starts.
    pub experimental: Option<Value>,
    pub run: CommandRunner,
}

impl Workspace {
    /// Gives `command`, which the server started as `serial` named, to the owner of the
    /// server, if it is one of those the owner runs. Whether it was.
    pub(crate) fn give_command_to_owner(
        &mut self,
        serial: u64,
        command: &ServerCommand,
        cx: &mut Context<Self>,
    ) -> bool {
        let running = self.language_servers.iter().find(|it| it.serial == serial);
        let Some(running) = running else {
            return false;
        };
        let (owner, server) = (running.declared.owner.clone(), running.declared.id.clone());
        let registry = cx.try_global::<LanguageServerRegistry>();
        let client = registry.and_then(|registry| registry.client_commands(&owner, &server));
        let Some(client) = client.filter(|it| it.commands.contains(&command.name)) else {
            return false;
        };
        let (run, root) = (client.run.clone(), running.folder.clone());
        let source = running.declared.owner_name.clone();
        let given = GivenCommand {
            server,
            root: root.clone(),
            command: command.name.clone(),
            arguments: Value::from(command.arguments.clone()).to_string(),
        };
        // Done in this window, if it is still there when the owner answers.
        let (this, window) = (cx.weak_entity(), self.main_window);
        let answer = move |answer: Result<CommandOutcome, String>, cx: &mut App| {
            let outcome = match answer {
                Ok(outcome) => outcome,
                Err(error) => {
                    let level = NotificationLevel::Error;
                    return notify(Notification::new(level, source, error), cx);
                }
            };
            // After whatever is going on now: the answer may come while the window is busy.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.do_command_outcome(&owner, &root, serial, outcome, window, cx);
                    });
                });
            });
        };
        run(given, Box::new(answer), cx);
        true
    }

    /// Does what `owner` answered for a command of its server started as `serial`, which
    /// runs in `root`. Where it cannot be done, the user is told.
    fn do_command_outcome(
        &mut self,
        owner: &str,
        root: &Path,
        serial: u64,
        outcome: CommandOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let running = self.language_servers.iter().find(|it| it.serial == serial);
        let source = running.map(|it| it.declared.owner_name.clone());
        let source = source.unwrap_or_else(|| owner.to_owned().into());
        let tell = |text: &str, cx: &mut App| {
            notify(
                Notification::new(NotificationLevel::Warning, source, text.to_owned()),
                cx,
            );
        };
        match outcome {
            CommandOutcome::Done => {}
            CommandOutcome::RunTests(tests) => {
                if crate::run_tests(owner, root, tests, cx).is_none() {
                    tell("The tests of this project are not known yet.", cx);
                }
            }
            CommandOutcome::DebugTest(test) => {
                if crate::debug_test(owner, root, &test, cx).is_none() {
                    tell("This test cannot be debugged.", cx);
                }
            }
            CommandOutcome::Run(id) => {
                if !self.start_run(owner, root, &id, cx) {
                    tell(
                        "It is running already, or is no longer something to run.",
                        cx,
                    );
                }
            }
            CommandOutcome::Debug(id) => self.debug_run(owner, root, &id, window, cx),
            CommandOutcome::ShowLocations { title, places } => {
                let capabilities = running.and_then(|it| it.server.as_ref()?.capabilities());
                let Some(encoding) = capabilities.map(PositionEncoding::chosen) else {
                    return;
                };
                // Each by itself: one that is no place is left out, and the rest stay.
                let places: Vec<Value> = serde_json::from_str(&places).unwrap_or_default();
                let place = |place: Value| reference_places(Value::Array(vec![place]));
                let places: Vec<_> = places.into_iter().flat_map(place).collect();
                if places.is_empty() {
                    return tell("There is no place to show.", cx);
                }
                self.show_places(title, places, encoding, window, cx);
            }
        }
    }
}
