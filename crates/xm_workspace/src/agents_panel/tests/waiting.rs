//! What is said while the agent works, which waits until it is done (`agent_waiting.rs`).

use serde_json::json;
use xm_agents::{Content, EntryKind};
use xm_settings::{Settings, SettingsRegistry};

use super::*;

const HALF_SECOND: Duration = Duration::from_millis(500);
/// The agent asks something, and is done when that is answered.
const WORK: &str = "ask {\"toolCallId\": \"t\", \"title\": \"Run it\"}";
const BACK: &str = "What waited was not sent: it is in the box again.";

impl Room<'_> {
    /// Has the agent do what `script` says, which is not typed, until it asks or holds.
    fn set_to_work(&mut self, script: &str) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        let content = vec![Content::Text(script.into())];
        let sent = chat.update(self.cx, |it, cx| it.send(content, cx));
        self.cx.run_until_parked();
        drop(sent);
        self.until(ChatState::Working);
        if script.contains("ask {") {
            let panel = self.panel.clone();
            wait_until(&self.workspace, "what is asked", self.cx, &|cx| {
                let chat = panel.read_with(cx, |it, _| it.chat.clone());
                chat.read_with(cx, |it, _| it.chat().unwrap().waiting() == 1)
            });
        }
    }

    /// Answers the agent, which does the rest of its script.
    fn let_it_end(&mut self) {
        self.panel.update(self.cx, |it, cx| {
            it.chat.update(cx, |it, cx| {
                let id = it.chat().unwrap().asked()[0].id;
                it.answer(id, 0, cx);
            });
        });
    }

    /// Enter goes down and up.
    fn enter_once(&mut self) {
        self.cx.simulate_keystrokes("enter");
        self.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        self.cx.run_until_parked();
    }

    pub(super) fn say_meanwhile(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.enter_once();
    }

    /// What waits, and what is in the box.
    pub(super) fn kept(&mut self) -> (String, String) {
        self.cx.run_until_parked();
        let waits = self.panel.read_with(self.cx, |it, _| {
            let message = it.waiting.message.as_ref();
            message.map(|it| it.text.clone()).unwrap_or_default()
        });
        (waits, self.written())
    }

    /// The text of each prompt that was sent, and how many files went with it.
    fn told_agent(&mut self) -> Vec<(String, usize)> {
        let sent = self.chat(|it| {
            let entries = it.session().unwrap().conversation().entries().iter();
            let sent = entries.filter_map(|it| match it.kind() {
                EntryKind::Message(it) if it.sent => match &it.content[..] {
                    [Content::Text(text), links @ ..] => Some((text.clone(), links.len())),
                    _ => None,
                },
                _ => None,
            });
            sent.collect()
        });
        sent.unwrap()
    }

    fn until_told(&mut self, count: usize) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, "the prompts", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| {
                let chat = it.chat().unwrap();
                let entries = chat.session().unwrap().conversation().entries().iter();
                let sent = entries.filter(|it| match it.kind() {
                    EntryKind::Message(it) => it.sent,
                    _ => false,
                });
                sent.count() == count && chat.state() == ChatState::Ready
            })
        });
        self.cx.run_until_parked();
    }

    fn says_why(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        self.panel
            .read_with(self.cx, |it, cx| it.unsaved_shown(cx).1)
    }

    fn later_by(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    /// Types in a file of the folder, which is not saved.
    fn leave_unsaved(&mut self, name: &str) {
        let path = self.work().join(name);
        self.workspace
            .update_in(self.cx, |it, window, cx| it.open_file(&path, window, cx));
        // The disk can be slow.
        self.later_by(HALF_SECOND * 10);
        let document = self
            .workspace
            .read_with(self.cx, |it, cx| it.document_of(&path, cx).unwrap());
        document.update(self.cx, |it, cx| it.replace(&[(0..0, "mine ")], cx));
        self.cx.run_until_parked();
    }

    fn asked_of_unsaved(&mut self) -> usize {
        self.cx.run_until_parked();
        self.panel
            .read_with(self.cx, |it, cx| it.unsaved_shown(cx).0.len())
    }

    /// The count on the tab of the panel.
    fn badge(&mut self) -> Option<usize> {
        self.workspace
            .read_with(self.cx, |it, cx| it.panel_badge(AgentsPanel::ID, None, cx))
    }
}

fn pair(waits: &str, written: &str) -> (String, String) {
    (waits.into(), written.into())
}

#[gpui::test]
fn what_is_said_while_the_agent_works_goes_once_when_it_is_done(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-goes", &[], cx);
    room.set_to_work(WORK);
    assert!(room.cx.debug_bounds("agent-waiting").is_none());
    room.say_meanwhile("say two");
    assert_eq!(room.kept(), pair("say two", ""));
    assert!(room.cx.debug_bounds("agent-waiting").is_some());
    // Nothing of nothing, and more is added to it.
    room.say_meanwhile("  ");
    assert_eq!(room.kept(), pair("say two", "  "));
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.say_meanwhile("say three");
    let both = "say two\n\nsay three";
    assert_eq!(room.kept(), pair(both, ""));
    // The next is being written.
    room.cx.simulate_input("a draft");
    assert_eq!(room.told_agent().len(), 1);
    room.let_it_end();
    room.until_told(2);
    assert_eq!(room.told_agent()[1], (both.into(), 0));
    assert_eq!(room.kept(), pair("", "a draft"));
    // And never again.
    room.later_by(HALF_SECOND * 10);
    assert_eq!((room.told_agent().len(), room.says_why()), (2, None));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_waits_is_in_the_box_again_when_the_agent_did_not_end_well(cx: &mut TestAppContext) {
    let ends = [
        "stop refusal",
        "stop max_tokens",
        "stop max_turn_requests",
        "stop who_knows",
        "stop cancelled",
        "fail no",
    ];
    let mut room = open_chat("waiting-ends", &[], cx);
    for end in ends {
        room.set_to_work(&format!("{WORK}\n{end}"));
        let sent = room.told_agent().len();
        room.say_meanwhile("say two");
        room.cx.simulate_input("mine");
        room.let_it_end();
        room.until(ChatState::Ready);
        assert_eq!(room.kept(), pair("", "say two\n\nmine"), "{end}");
        assert_eq!(room.says_why().as_deref(), Some(BACK), "{end}");
        // The cursor is where the user writes on.
        room.cx.simulate_input("!");
        assert_eq!(room.written(), "say two\n\nmine!");
        assert_eq!(room.told_agent().len(), sent, "{end}");
        room.later_by(HALF_SECOND);
        room.cx.simulate_keystrokes("cmd-a backspace");
    }

    // The user stops it: at once, whatever the agent says then.
    room.set_to_work("stubborn\nhold\nstop end_turn");
    room.say_meanwhile("say two");
    let sent = room.told_agent().len();
    let stop = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    stop.update(room.cx, AgentChat::stop);
    assert_eq!(room.kept(), pair("", "say two"));
    room.until(ChatState::Ready);
    assert!(room.chat(|it| it.problem().is_none()).unwrap());
    room.later_by(HALF_SECOND * 4);
    assert_eq!(room.told_agent().len(), sent);
    room.cx.simulate_input("!");
    assert_eq!(room.kept(), pair("", "say two!"));

    // It ends.
    room.later_by(HALF_SECOND);
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.set_to_work(&format!("{WORK}\nexit"));
    room.say_meanwhile("say two");
    room.let_it_end();
    room.until(ChatState::Over);
    assert_eq!(room.kept(), pair("", "say two"));
    assert_eq!(room.says_why().as_deref(), Some(BACK));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_waits_does_not_go_to_another_chat(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-another", &[], cx);
    room.set_to_work("hold");
    // With the mouse.
    room.cx.simulate_input("say two");
    room.click("agent-state");
    assert_eq!(room.kept(), pair("say two", ""));
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.later_by(HALF_SECOND * 4);
    assert_eq!(room.kept(), pair("", "say two"));
    assert_eq!(room.told_agent().len(), 0);

    // Whatever brings the panel before one that takes a prompt.
    room.later_by(HALF_SECOND);
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.set_to_work(WORK);
    room.say_meanwhile("say of another");
    room.panel.update(room.cx, |it, cx| {
        it.waiting.message.as_mut().unwrap().chat = 0;
        it.follow_waiting(cx);
    });
    assert_eq!(room.kept(), pair("", "say of another"));
    room.click("agent-stop");
    room.until(ChatState::Ready);

    // Nor while its files are looked at, which the disk takes long for.
    crate::tests::use_slow_files(&room.workspace, &[], room.cx);
    room.leave_unsaved("a.txt");
    room.click("agent-prompt");
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.set_to_work(WORK);
    room.say_meanwhile("say three");
    room.let_it_end();
    room.until(ChatState::Ready);
    assert_eq!(room.kept(), pair("say three", ""));
    // Nothing is at work and nothing is asked, but it was to go in a moment.
    room.click("agent-leave");
    let (_, asked) = room.asked_over().expect("it is asked");
    assert!(asked.contains("goes back to the box"), "{asked}");
    room.answer("ssh-yes");
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.later_by(HALF_SECOND * 10);
    assert_eq!(room.kept(), pair("", "say three"));
    assert_eq!((room.told_agent().len(), room.asked_of_unsaved()), (0, 0));

    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_waits_is_not_sent_where_agents_may_not_work_any_more(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-trust", &[], cx);
    room.set_to_work("hold");
    room.say_meanwhile("say four");
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    room.cx.update(|_, cx| {
        cx.default_global::<crate::agent_trust::AgentsAsked>();
    });
    room.until(ChatState::Over);
    assert_eq!(room.kept(), pair("", "say four"));

    // The same, and only the file says it: seen when it is sent.
    room.trust();
    room.click("agent-start-again");
    room.until(ChatState::Ready);
    room.later_by(HALF_SECOND);
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.set_to_work(WORK);
    room.say_meanwhile("say five");
    trusted.forget(&room.work()).unwrap();
    room.let_it_end();
    room.until(ChatState::Over);
    assert_eq!(room.kept(), pair("", "say five"));
    assert_eq!(room.says_why().as_deref(), Some(BACK));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_waits_can_be_edited_and_removed(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-edit", &[], cx);
    room.set_to_work(WORK);
    room.say_meanwhile("say two");
    room.click("agent-waiting-edit");
    assert_eq!((room.kept(), room.says_why()), (pair("", "say two"), None));
    // The keyboard is at its end. It waits again once the click is not just now.
    room.cx.simulate_input("!");
    room.enter_once();
    assert_eq!(room.kept(), pair("", "say two!"));
    room.later_by(HALF_SECOND);
    room.enter_once();
    assert_eq!(room.kept(), pair("say two!", ""));
    // What is written stays, also if it starts as that.
    room.cx.simulate_input("say two! and more");
    room.click("agent-waiting-edit");
    assert_eq!(room.kept(), pair("", "say two!\n\nsay two! and more"));
    room.later_by(HALF_SECOND);
    room.enter_once();
    room.cx.simulate_input("mine");
    room.click("agent-waiting-remove");
    // It does not take the keyboard from the box.
    room.cx.simulate_input("!");
    assert_eq!(room.kept(), pair("", "mine!"));
    room.let_it_end();
    room.until(ChatState::Ready);
    room.later_by(HALF_SECOND * 4);
    assert_eq!(room.told_agent().len(), 1);
    // Nor does the box go in its place if it is removed just then.
    room.set_to_work(WORK);
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.say_meanwhile("say three");
    room.cx.simulate_input("mine");
    room.let_it_end();
    let panel = room.panel.clone();
    let chat = panel.read_with(room.cx, |it, _| it.chat.clone());
    // When the panel hears of the end, before what it does then.
    let removes = room.cx.update(|_, cx| {
        cx.observe(&chat, move |chat, cx| {
            if chat.read(cx).chat().map(Chat::state) != Some(ChatState::Ready) {
                return;
            }
            panel.update(cx, |it, _| it.waiting.message = None);
        })
    });
    room.until(ChatState::Ready);
    room.later_by(HALF_SECOND * 4);
    drop(removes);
    assert_eq!(room.kept(), pair("", "mine"));
    assert_eq!(room.told_agent().len(), 2);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn a_command_goes_alone(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-command", &[], cx);
    let why = Some("Not added to what waits: a command goes alone.");
    room.set_to_work(WORK);
    for (first, second) in [("say two", "/compact"), ("/compact", "say two")] {
        room.say_meanwhile(first);
        room.say_meanwhile(second);
        assert_eq!(room.kept(), pair(first, second));
        assert_eq!(room.says_why().as_deref(), why);
        assert!(room.cx.debug_bounds("agent-not-sent").is_some());
        room.click("agent-waiting-remove");
        room.enter_once();
        assert_eq!((room.kept(), room.says_why()), (pair(second, ""), None));
        room.click("agent-waiting-remove");
    }
    room.say_meanwhile("/compact");
    room.let_it_end();
    room.until_told(2);
    assert_eq!(room.told_agent()[1], ("/compact".into(), 0));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn its_files_are_looked_at_when_it_is_sent(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-files", &[], cx);
    let workspace = room.workspace.clone();
    let until_listed = |room: &mut Room, name: &str, is_there: bool| {
        wait_until(&workspace, "the index", room.cx, &|cx| {
            let all = workspace.read_with(cx, |it, _| it.file_index.as_ref().unwrap().files());
            all.iter().any(|it| it == name) == is_there
        });
        room.later_by(HALF_SECOND);
    };
    // One that comes to be there while it waits goes too.
    until_listed(&mut room, "a.txt", true);
    room.set_to_work(WORK);
    room.say_meanwhile("see @a.txt and @new.txt ");
    std::fs::write(room.work().join("new.txt"), "").unwrap();
    until_listed(&mut room, "new.txt", true);
    room.let_it_end();
    room.until_told(2);
    assert_eq!(room.told_agent()[1].1, 2);

    // One that is gone: it is not sent without it, also if more was added since.
    room.set_to_work(WORK);
    room.say_meanwhile("see @a.txt ");
    std::fs::remove_file(room.work().join("a.txt")).unwrap();
    until_listed(&mut room, "a.txt", false);
    room.say_meanwhile("say more");
    room.let_it_end();
    room.until(ChatState::Ready);
    let written = "see @a.txt \n\nsay more";
    assert_eq!(room.kept(), pair("", written));
    let why = "Not sent: a.txt is not there any more.";
    assert_eq!(room.says_why().as_deref(), Some(why));
    assert_eq!(room.told_agent().len(), 3);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn unsaved_files_are_asked_about_when_it_is_sent_and_it_waits_for_that(cx: &mut TestAppContext) {
    let home = TestFolder::new("agents-waiting-unsaved-settings", &["settings.toml"]);
    let mut registry = SettingsRegistry::default();
    crate::register_agent_settings(&mut registry).unwrap();
    let file = home.0.join("settings.toml");
    std::fs::write(&file, "").unwrap();
    cx.update(|cx| crate::init_settings(registry, Some(file), cx));
    let mut room = open_chat("waiting-unsaved", &[], cx);
    room.set_to_work(WORK);
    room.say_meanwhile("say two");
    // The user is in the file by the time the agent is done.
    room.leave_unsaved("a.txt");
    assert_eq!((room.asked_of_unsaved(), room.badge()), (0, Some(1)));
    room.let_it_end();
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_unsaved(), 1);
    assert_eq!(room.kept(), pair("say two", ""));
    // It is said where they are, and what else is said of the chat does not ask again.
    assert_eq!(room.badge(), Some(1));
    let status =
        |it: &mut Workspace, cx: &mut Context<Workspace>| it.render_agent_status(cx).is_some();
    assert!(room.workspace.update(room.cx, status));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let looked = |room: &mut Room| room.panel.read_with(room.cx, |it, _| it.unsaved.prompts);
    let before = looked(&mut room);
    chat.update(room.cx, |_, cx| cx.notify());
    room.cx.run_until_parked();
    assert_eq!((looked(&mut room), room.asked_of_unsaved()), (before, 1));

    // Enter in the box is no answer: that is added to it, and asked about with it.
    room.click("agent-prompt");
    room.say_meanwhile("say three");
    assert_eq!(room.kept(), pair("say two\n\nsay three", ""));
    assert_eq!((room.asked_of_unsaved(), room.told_agent().len()), (1, 1));
    room.click("agent-unsaved-save");
    room.until_told(2);
    assert_eq!(room.told_agent()[1].0, "say two\n\nsay three");
    let saved = std::fs::read_to_string(room.work().join("a.txt")).unwrap();
    assert!(saved.starts_with("mine "), "{saved}");
    assert_eq!((room.badge(), room.says_why()), (None, None));

    // Not sent after all: in the box.
    room.leave_unsaved("a.txt");
    room.click("agent-prompt");
    room.set_to_work(WORK);
    room.say_meanwhile("say four");
    room.let_it_end();
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_unsaved(), 1);
    room.click("agent-unsaved-cancel");
    assert_eq!(room.kept(), pair("", "say four"));
    assert_eq!((room.badge(), room.asked_of_unsaved()), (None, 0));

    // Removed while it is asked about: there is nothing to ask.
    room.later_by(HALF_SECOND);
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.set_to_work(WORK);
    room.say_meanwhile("say five");
    room.let_it_end();
    room.until(ChatState::Ready);
    assert_eq!((room.asked_of_unsaved(), room.badge()), (1, Some(1)));
    room.click("agent-waiting-remove");
    assert_eq!((room.asked_of_unsaved(), room.badge()), (0, None));

    // The setting answers it.
    room.cx.update(|_, cx| {
        let settings = Settings::global(cx).unwrap();
        let value = xm_settings::Value::Text("send".into());
        let set = |it: &mut Settings, cx: &mut Context<Settings>| {
            it.set("agents.unsaved_files", Some(&value), None, cx)
        };
        settings.update(cx, set).unwrap();
    });
    room.set_to_work(WORK);
    room.say_meanwhile("say six");
    room.let_it_end();
    room.until_told(6);
    assert_eq!(room.told_agent()[5].0, "say six");
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_is_done_with_it_while_its_files_are_looked_at_counts(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-slow", &[], cx);
    let names = ["b.rs", "c.rs", "d.rs", "e.rs", "f.rs"];
    for name in names {
        std::fs::write(room.work().join(name), "").unwrap();
    }
    let workspace = room.workspace.clone();
    wait_until(&workspace, "the index", room.cx, &|cx| {
        let all = workspace.read_with(cx, |it, _| it.file_index.as_ref().unwrap().files());
        names.iter().all(|name| all.iter().any(|it| it == name))
    });
    room.later_by(HALF_SECOND);
    crate::tests::use_slow_files(&room.workspace, &[], room.cx);
    let text = names.map(|it| format!("@{it} ")).concat();
    let start = |room: &mut Room| {
        room.set_to_work(WORK);
        room.say_meanwhile(&text);
        room.let_it_end();
        room.until(ChatState::Ready);
        room.later_by(Duration::from_millis(310));
        assert!(
            room.panel
                .read_with(room.cx, |it, cx| it.is_looking_long(cx))
        );
        assert_eq!(room.kept(), pair(&text, ""));
    };
    // More is added: it goes with that, once.
    start(&mut room);
    room.say_meanwhile("see @a.txt ");
    room.later_by(HALF_SECOND * 10);
    room.until_told(2);
    let both = format!("{text}\n\nsee @a.txt ");
    assert_eq!(room.told_agent()[1], (both, names.len() + 1));
    let count = room.told_agent().len();

    // Edited, removed, or stopped: nothing goes, and it is not looked at again.
    for button in [
        "agent-waiting-edit",
        "agent-waiting-remove",
        "agent-stop-looking",
    ] {
        start(&mut room);
        room.click(button);
        let is_looking = |it: &AgentsPanel, cx: &App| it.is_looking_long(cx);
        assert!(!room.panel.read_with(room.cx, is_looking), "{button}");
        let written = match button {
            "agent-waiting-remove" => "",
            _ => &text,
        };
        room.later_by(HALF_SECOND * 10);
        assert_eq!(room.kept(), pair("", written), "{button}");
        room.cx.simulate_keystrokes("cmd-a backspace");
    }
    assert_eq!(room.told_agent().len(), count + 3);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn an_enter_that_was_for_waiting_sends_nothing_that_came_back(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-held", &[], cx);
    let refused = format!("{WORK}\nstop refusal");
    room.set_to_work(&refused);
    room.cx.simulate_input("say two");
    room.cx.simulate_keystrokes("enter");
    room.let_it_end();
    room.until(ChatState::Ready);
    assert_eq!(room.kept(), pair("", "say two"));
    // Held since.
    for _ in 0..4 {
        room.later_by(HALF_SECOND + Duration::from_millis(1));
        room.cx.simulate_keystrokes("enter");
    }
    assert_eq!(
        (room.kept(), room.told_agent().len()),
        (pair("", "say two"), 1)
    );
    // Pressed again, for what the agent did a moment ago.
    room.enter_once();
    room.cx.simulate_keystrokes("cmd-a backspace");
    room.set_to_work(&refused);
    room.say_meanwhile("say three");
    room.let_it_end();
    room.until(ChatState::Ready);
    room.enter_once();
    assert_eq!(room.kept(), pair("", "say three"));
    room.later_by(HALF_SECOND);
    room.enter_once();
    room.until_told(3);
    assert_eq!(room.kept(), pair("", ""));
    remove_machine(&room.folder.0);
}

/// Between two steps of what is done on this thread, as when a key comes then.
#[gpui::test]
fn enter_at_any_moment_sends_a_prompt_once(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-twice", &[], cx);
    room.cx.simulate_input("hold");
    let panel = room.panel.clone();
    let press = |cx: &mut VisualTestContext| {
        panel.update_in(cx, |it, window, cx| it.send(window, cx));
    };
    press(room.cx);
    let mut steps = 0;
    while room.cx.executor().tick() {
        press(room.cx);
        steps += 1;
    }
    assert!(steps > 4, "{steps}");
    room.until(ChatState::Working);
    assert_eq!(room.kept(), pair("", ""));
    assert_eq!(room.told_agent().len(), 1);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn nothing_waits_for_the_subagents(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-children", &[], cx);
    let child = "in fake-1 {\"sessionUpdate\": \"subagent_update\", \"sessionId\": \"c-1\", \
                 \"title\": \"One\", \"state\": {\"state\": \"running\"}}";
    room.set_to_work(&format!("{child}\n{WORK}"));
    room.say_meanwhile("say two");
    room.let_it_end();
    // The agent answered the prompt, and its subagent goes on.
    room.until_told(2);
    let at_work = |room: &mut Room| room.chat(Chat::has_subagents_at_work).unwrap();
    assert!(at_work(&mut room));
    room.say_meanwhile("say three");
    room.until_told(3);
    assert!(at_work(&mut room));
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn stop_is_in_view_with_much_that_waits(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-low", &[], cx);
    room.set_to_work(WORK);
    let long = "say much of it all \n".repeat(200);
    let most = [px(50.0), px(110.0)];
    room.panel.update(room.cx, |it, cx| {
        let document = it.prompt.read(cx).document().clone();
        document.update(cx, |it, cx| it.reload(&long, cx));
    });
    room.enter_once();
    room.cx.simulate_input("mine");
    for (height, most) in [420.0, 900.0].into_iter().zip(most) {
        room.cx.simulate_resize(gpui::size(px(900.0), px(height)));
        room.cx.run_until_parked();
        let waits = room.cx.debug_bounds("agent-waiting").unwrap();
        let stop = room.cx.debug_bounds("agent-stop").unwrap();
        assert!(waits.size.height < most, "{waits:?}");
        assert!(stop.bottom() <= px(height - 30.0), "{stop:?}");
        assert!(waits.top() > px(60.0) && waits.bottom() < stop.top());
    }
    remove_machine(&room.folder.0);
}

/// Send comes to where Stop was, under the pointer of who is about to stop the agent.
#[gpui::test]
fn a_click_that_was_for_stop_sends_nothing(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-click", &[], cx);
    // It is not sent at once, as the user is asked.
    room.leave_unsaved("a.txt");
    room.click("agent-prompt");
    room.set_to_work(WORK);
    room.say_meanwhile("say two");
    room.cx.simulate_input("mine");
    room.let_it_end();
    room.until(ChatState::Ready);
    room.click("agent-send");
    assert_eq!(room.kept(), pair("", "say two\n\nmine"));
    room.later_by(HALF_SECOND * 4);
    assert_eq!((room.told_agent().len(), room.asked_of_unsaved()), (1, 0));
    room.click("agent-send");
    assert_eq!(room.asked_of_unsaved(), 1);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn it_is_said_where_a_subagent_is_read_that_the_user_is_asked(cx: &mut TestAppContext) {
    let mut room = open_chat("waiting-read", &[], cx);
    let child = "in fake-1 {\"sessionUpdate\": \"subagent_update\", \"sessionId\": \"c-1\", \
                 \"title\": \"One\", \"state\": {\"state\": \"running\"}}";
    room.leave_unsaved("a.txt");
    room.click("agent-prompt");
    room.set_to_work(&format!("{child}\n{WORK}"));
    room.say_meanwhile("say two");
    room.let_it_end();
    let read = room.chat(|it| it.subagents()[0].key);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.open_subagent(read, cx));
    room.until(ChatState::Ready);
    assert_eq!(room.asked_of_unsaved(), 1);
    // It goes back to the chat, where the question is.
    room.click("agent-chat-asks");
    room.click("agent-unsaved-send");
    room.until_told(2);
    remove_machine(&room.folder.0);
}

#[gpui::test]
fn what_waits_goes_when_the_agent_is_done_also_if_its_subagents_are_not(cx: &mut TestAppContext) {
    let mut room = open_chat("waits-subagents", &[], cx);
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "a",
        "state": {"state": "running"}});
    room.set_to_work(&format!("update {child}\n{WORK}"));
    room.click("agent-prompt");
    room.say_meanwhile("next");
    assert_eq!(room.kept().0, "next");
    assert!(room.is_drawn("agent-waiting-alone"));
    room.let_it_end();
    room.until_told(2);
    assert_eq!(room.told_agent()[1].0, "next");
    assert_eq!(room.chat(Chat::has_subagents_at_work), Some(true));
}
