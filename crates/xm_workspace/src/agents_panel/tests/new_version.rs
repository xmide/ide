//! That a newer version of the agent is there: with a server of the test in place of npm, and a
//! program that says the version that is in a file.

use std::fs;
use std::sync::{Arc, Mutex};

use xm_agents::UpdateRules;
use xm_http::{Client, TestAnswer, TestServer};

use super::*;
use crate::agents::tests::write_program;

const NOTE: &str = "agent-new-version";

/// What npm says is the newest, and who asked it.
pub(super) struct Npm {
    newest: Arc<Mutex<String>>,
    pub server: TestServer,
}

impl Npm {
    fn start(newest: &str) -> Self {
        let newest = Arc::new(Mutex::new(newest.to_owned()));
        let said = Arc::clone(&newest);
        let server = TestServer::start(move |_| match &**said.lock().unwrap() {
            "" => TestAnswer::Status(500),
            newest => TestAnswer::Body(format!("{{\"latest\": \"{newest}\"}}")),
        });
        Self { newest, server }
    }

    fn set(&self, newest: &str) {
        *self.newest.lock().unwrap() = newest.into();
    }

    fn asked(&self) -> usize {
        self.server.asked().len()
    }
}

/// An agent that is in version 1.0.0, and its folder. With `update` it does what `updating` says.
pub(super) fn program(name: &str, updating: &str) -> TestFolder {
    let folder = TestFolder::new(&format!("new-version-{name}"), &["version"]);
    let here = folder.0.display();
    fs::write(folder.0.join("version"), "1.0.0").unwrap();
    let script = format!(
        "case \"$1\" in --version) echo \"$1\" >> {here}/ran; cat {here}/version; exit;;\n\
         update) {updating}\nexit;; esac\nexec {} \"$@\"",
        fake_agent().display()
    );
    write_program(&folder.0.join("one"), &script);
    folder
}

pub(super) fn updated_from(folder: &TestFolder) -> (DeclaredAgent, InstalledAgent) {
    let mut agent = agent("fake", &[]);
    agent.updates = Some(UpdateRules {
        package: "@acme/one".into(),
        channel: "latest".into(),
        run: Vec::new(),
        blocked_by: Some("NO_UPDATES".into()),
    });
    let mut found = found();
    let Installed::Found { path, .. } = &mut found.command else {
        unreachable!();
    };
    *path = folder.0.join("one");
    (agent, found)
}

/// A panel with that agent, trusted, and `npm`. The user knows what it does without asking.
pub(super) fn open_with<'a>(
    name: &str,
    (agent, found): (DeclaredAgent, InstalledAgent),
    npm: &Npm,
    cx: &'a mut TestAppContext,
) -> Room<'a> {
    let path = std::env::var("PATH").unwrap();
    let client = Client::of_tests(&npm.server);
    let room = open_with_agents(&format!("new-version-{name}"), cx, |it, cx| {
        it.pretend(agent, found, &path, cx);
        it.ask_for_updates(client);
    });
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.trust();
    let known = xm_project::KnownUnasked::new(&room.sessions.0);
    known.write("acme", "fake", "").unwrap();
    room
}

impl Room<'_> {
    /// Starts a chat, and waits until it is known whether there is a newer version.
    pub(super) fn chat_anew(&mut self) {
        if self.state().is_some() {
            self.leave_anyway();
            self.cx.executor().advance_clock(Duration::from_millis(500));
        }
        self.click("agent-acme-fake");
        self.until(ChatState::Ready);
    }

    /// What is said of a newer version.
    pub(super) fn new_version(&mut self) -> Option<(String, String)> {
        self.cx.run_until_parked();
        let said = self.panel.read_with(self.cx, |it, cx| {
            it.new_version(|_, new| (new.installed.clone(), new.newest.clone()), cx)
        });
        // What was drawn once is known for ever in a test: the other way round says nothing.
        assert!(said.is_none() || self.cx.debug_bounds(NOTE).is_some());
        said
    }
}

fn versions(installed: &str, newest: &str) -> Option<(String, String)> {
    Some((installed.into(), newest.into()))
}

#[gpui::test]
fn a_newer_version_is_said_while_the_chat_goes_on(cx: &mut TestAppContext) {
    let (npm, folder) = (Npm::start("1.1.0"), program("said", ""));
    let mut room = open_with("said", updated_from(&folder), &npm, cx);
    assert_eq!(npm.asked(), 0, "before there is a chat");
    room.chat_anew();
    assert_eq!(room.new_version(), versions("1.0.0", "1.1.0"));
    room.run("say hello");
    assert!(room.new_version().is_some());
}

#[gpui::test]
fn nothing_is_said_or_waited_for_without_an_answer(cx: &mut TestAppContext) {
    let (npm, folder) = (Npm::start(""), program("none", ""));
    let mut room = open_with("none", updated_from(&folder), &npm, cx);
    // Refused: it is asked again the next day only.
    for _ in 0..2 {
        room.chat_anew();
        assert_eq!((npm.asked(), room.new_version()), (1, None));
    }
    assert!(crate::tests::told(room.cx).is_empty());
    // Nobody was there: that was not asking.
    let kept = xm_project::KeptAgentUpdates::new(&room.sessions.0);
    kept.change("acme", "fake", |it| *it = Default::default())
        .unwrap();
    let gone = Client::of_tests(&TestServer::start(|_| TestAnswer::Silence));
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    agents.update(room.cx, |it, _| it.ask_for_updates(gone));
    room.chat_anew();
    assert_eq!(room.new_version(), None);
    npm.set("1.1.0");
    let client = Client::of_tests(&npm.server);
    agents.update(room.cx, |it, _| it.ask_for_updates(client));
    room.chat_anew();
    assert!(room.new_version().is_some());
}

/// Nor is a program run for its version where nobody says what the newest is.
#[gpui::test]
fn an_agent_whose_plugin_says_nothing_is_not_looked_for(cx: &mut TestAppContext) {
    let (npm, folder) = (Npm::start("1.1.0"), program("unsaid", ""));
    let (mut agent, found) = updated_from(&folder);
    agent.updates = None;
    let mut room = open_with("unsaid", (agent, found), &npm, cx);
    room.chat_anew();
    assert_eq!((npm.asked(), room.new_version()), (0, None));
    assert!(!folder.0.join("ran").exists());
}

/// Both are over the box, and what the user has to have seen goes first.
#[gpui::test]
fn it_waits_until_the_user_was_told_what_the_agent_does_unasked(cx: &mut TestAppContext) {
    let (npm, folder) = (Npm::start("1.1.0"), program("unasked", ""));
    let (mut agent, found) = updated_from(&folder);
    agent.unasked = Some("Runs commands.".into());
    let mut room = open_with("unasked", (agent, found), &npm, cx);
    room.chat_anew();
    assert!(room.is_drawn_now("agent-unasked"));
    assert_eq!((npm.asked(), room.new_version()), (1, None));
    assert!(!room.is_drawn_now(NOTE));
    room.run("say hello");
    assert!(!room.is_drawn_now("agent-unasked"));
    assert!(room.new_version().is_some());
    room.chat_anew();
    assert!(room.new_version().is_some());
    // It is not under more than there is room for either.
    room.cx.simulate_resize(gpui::size(px(1200.0), px(300.0)));
    let (note, prompt) = (
        room.cx.debug_bounds(NOTE),
        room.cx.debug_bounds("agent-prompt"),
    );
    assert!(note.unwrap().bottom() <= prompt.unwrap().top());
}
