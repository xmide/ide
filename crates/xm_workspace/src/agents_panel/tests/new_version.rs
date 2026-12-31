//! That a newer version of the agent is there: with a server of the test in place of npm, and a
//! program that says the version that is in a file.

use std::fs;
use std::sync::{Arc, Mutex};

use xm_agents::UpdateRules;
use xm_http::{Client, TestAnswer, TestServer};
use xm_settings::{Settings, SettingsRegistry, Value};

use super::*;
use crate::DismissNewAgentVersion;
use crate::agents::tests::{key, write_program};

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
fn a_newer_version_is_said_until_it_is_dismissed_and_then_only_a_newer_one(
    cx: &mut TestAppContext,
) {
    let (npm, folder) = (Npm::start("1.1.0"), program("dismiss", ""));
    let mut room = open_with("dismiss", updated_from(&folder), &npm, cx);
    assert_eq!(npm.asked(), 0, "before there is a chat");
    room.chat_anew();
    assert_eq!(room.new_version(), versions("1.0.0", "1.1.0"));
    let asked = npm.server.asked();
    assert!(asked[0].starts_with("GET /-/package/@acme/one/dist-tags "));
    // The chat can be used meanwhile, and is.
    room.run("say hello");
    assert!(room.new_version().is_some());
    // The next one says it without asking again, and the same one says it once.
    room.chat_anew();
    assert_eq!(room.new_version(), versions("1.0.0", "1.1.0"));
    // A click for what was there before is none.
    room.click("agent-new-version-dismiss");
    assert!(room.new_version().is_some());
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("agent-new-version-dismiss");
    assert_eq!(room.new_version(), None);
    // It has the keyboard as before.
    assert_eq!(room.keyboard(), Some(keyboard::At::Prompt));
    room.chat_anew();
    assert_eq!(room.new_version(), None);
    assert_eq!(npm.asked(), 1);

    // As on another day, in another run of the IDE: only what is written is known.
    let kept = xm_project::KeptAgentUpdates::new(&room.sessions.0);
    let next_day = |kept: &xm_project::KeptAgentUpdates| {
        let change = |it: &mut xm_project::AgentUpdate| {
            it.set_newest("", std::time::UNIX_EPOCH, None);
        };
        kept.change("acme", "fake", change).unwrap();
    };
    next_day(&kept);
    room.chat_anew();
    assert_eq!((npm.asked(), room.new_version()), (2, None));
    npm.set("1.2.0");
    next_day(&kept);
    room.chat_anew();
    assert_eq!(room.new_version(), versions("1.0.0", "1.2.0"));
    // With a command, at once.
    room.cx.dispatch_action(DismissNewAgentVersion);
    assert_eq!(room.new_version(), None);

    // It was updated outside of the IDE.
    npm.set("1.3.0");
    next_day(&kept);
    fs::write(folder.0.join("version"), "1.3.0").unwrap();
    room.chat_anew();
    assert_eq!((npm.asked(), room.new_version()), (4, None));
}

#[gpui::test]
fn it_is_said_in_one_chat_at_a_time(cx: &mut TestAppContext) {
    let (npm, folder) = (Npm::start("1.1.0"), program("once", ""));
    let mut room = open_with("once", updated_from(&folder), &npm, cx);
    room.chat_anew();
    assert!(room.new_version().is_some());
    let (first, agents) = (
        room.panel.clone(),
        room.cx.update(|_, cx| Agents::global(cx)),
    );
    let chat = first.read_with(room.cx, |it, _| it.chat.clone());
    let number = room.chat(|it| it.number).unwrap();
    let its = key("acme", "fake");
    // One of another window, which is started meanwhile.
    let other = room
        .cx
        .new(|cx| AgentChat::new(WeakEntity::new_invalid(), cx));
    agents.update(room.cx, |it, cx| {
        it.look_for_new_version(&its, (other.downgrade(), 1), cx);
    });
    room.cx.run_until_parked();
    let is_in = |room: &mut Room, id, number| {
        agents.read_with(room.cx, |it, _| it.new_version(&its, id, number).is_some())
    };
    assert!(is_in(&mut room, chat.entity_id(), number));
    assert!(!is_in(&mut room, other.entity_id(), 1));
    // It is dismissed while it is looked for again.
    let look_again = |room: &mut Room, number| {
        agents.update(room.cx, |it, cx| {
            it.look_for_new_version(&its, (other.downgrade(), number), cx);
        });
    };
    let kept = xm_project::KeptAgentUpdates::new(&room.sessions.0);
    look_again(&mut room, 1);
    agents.update(room.cx, |it, cx| it.dismiss_new_version(&its, false, cx));
    // As if what is kept was read just before that.
    kept.change("acme", "fake", |it| it.dismissed = None)
        .unwrap();
    room.cx.run_until_parked();
    assert!(!is_in(&mut room, chat.entity_id(), number));
    assert!(!is_in(&mut room, other.entity_id(), 1));
    let here = (chat.downgrade(), number);
    agents.update(room.cx, |it, cx| it.look_for_new_version(&its, here, cx));
    room.cx.run_until_parked();
    assert!(is_in(&mut room, chat.entity_id(), number));
    // It is updated outside of the IDE: the next chat finds that out for this one too.
    fs::write(folder.0.join("version"), "1.1.0").unwrap();
    look_again(&mut room, 1);
    room.cx.run_until_parked();
    assert!(!is_in(&mut room, chat.entity_id(), number));
    fs::write(folder.0.join("version"), "1.0.0").unwrap();
    let here = (chat.downgrade(), number);
    agents.update(room.cx, |it, cx| it.look_for_new_version(&its, here, cx));
    room.cx.run_until_parked();
    assert!(is_in(&mut room, chat.entity_id(), number));
    // The first is left, and the next one says it.
    room.leave_anyway();
    look_again(&mut room, 2);
    room.cx.run_until_parked();
    assert!(is_in(&mut room, other.entity_id(), 2));
    assert_eq!(npm.asked(), 1);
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

#[gpui::test]
fn nothing_is_asked_where_the_user_does_not_want_it(cx: &mut TestAppContext) {
    let home = TestFolder::new("new-version-settings", &["settings.toml"]);
    let mut registry = SettingsRegistry::default();
    crate::register_agent_settings(&mut registry).unwrap();
    let file = home.0.join("settings.toml");
    cx.update(|cx| crate::init_settings(registry, Some(file), cx));
    let (npm, folder) = (Npm::start("1.1.0"), program("off", ""));
    let mut room = open_with("off", updated_from(&folder), &npm, cx);
    let agents = room.cx.update(|_, cx| Agents::global(cx));
    let env = |room: &mut Room, value: &str| {
        let options = AgentOptions {
            env: Some([("NO_UPDATES".into(), value.into())].into()),
            given_to: Some(updated_from(&folder).0.speaker()),
            ..AgentOptions::default()
        };
        agents.update(room.cx, |it, _| {
            it.pretend_options(&key("acme", "fake"), Ok(options));
        });
    };
    env(&mut room, "1");
    room.chat_anew();
    assert_eq!((npm.asked(), room.new_version()), (0, None));
    room.leave_anyway();
    // Switched off in the settings.
    env(&mut room, "0");
    let settings = room.cx.update(|_, cx| Settings::global(cx).unwrap());
    let set = |room: &mut Room, on: bool| {
        settings.update(room.cx, |it, cx| {
            let on = Value::Bool(on);
            it.set("agents.check_for_updates", Some(&on), None, cx)
                .unwrap();
        });
    };
    set(&mut room, false);
    room.chat_anew();
    assert_eq!((npm.asked(), room.new_version()), (0, None));
    set(&mut room, true);
    room.chat_anew();
    assert_eq!((npm.asked(), room.new_version().is_some()), (1, true));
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
