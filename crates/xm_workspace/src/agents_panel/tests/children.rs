//! The subagents of a chat, in the line over the conversation and in its list.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::{Value, json};

use super::*;
use crate::ShowSubagents;

mod asking;
mod choosing;
mod edited;
mod filtering;
mod folding;
mod plans;
mod reading;
mod sizes;
mod stopping;
mod tree;

const LINE: &str = "agent-subagents";
const LIST: &str = "agent-subagent-list";

/// The line of a script with which the session `of` says something of the subagent `id`.
fn told(of: &str, id: &str, mut said: Value) -> String {
    said["sessionUpdate"] = "subagent_update".into();
    said["sessionId"] = id.into();
    format!("in {of} {said}\n")
}

fn named(id: &str, title: &str, state: &str) -> String {
    told(
        "fake-1",
        id,
        json!({"title": title, "state": {"state": state}}),
    )
}

/// The one with which a subagent asks for permission.
fn asks(id: &str) -> String {
    let ask = json!({"sessionId": id, "toolCallId": "t", "title": "Run it"});
    format!("also {ask}\n")
}

impl Room<'_> {
    /// Has the agent do what the lines say, without typing them.
    fn does(&mut self, script: &str) {
        self.start_doing(script);
        self.until(ChatState::Ready);
    }

    fn start_doing(&mut self, script: &str) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        let sent = chat.update(self.cx, |it, cx| {
            it.send(vec![Content::Text(script.trim_end().into())], cx)
        });
        self.cx.run_until_parked();
        drop(sent);
    }

    /// Those that are listed, with how each goes.
    fn subagents(&mut self) -> Vec<String> {
        let line = |it: &crate::agent_chat::Subagent| {
            let name = it.name();
            let nth = name.nth.map(|it| format!(" #{it}")).unwrap_or_default();
            let words = if name.is_its { "" } else { "~" };
            let (text, in_by, state) = (name.text, "  ".repeat(it.depth), it.state.0);
            format!("{in_by}{words}{text}{nth}: {state}")
        };
        let read = |it: &Chat| it.subagents().iter().map(line).collect();
        self.chat(read).unwrap()
    }

    /// The key comes again, as it is held.
    fn hold(&mut self, key: &str) {
        self.cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held: true,
        });
    }

    fn until_drawn(&mut self, name: &'static str) {
        for _ in 0..500 {
            if self.is_drawn(name) {
                return;
            }
            self.cx.executor().advance_clock(Duration::from_millis(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no {name}");
    }

    fn line(&mut self) -> String {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.read_with(self.cx, |it, _| {
            let words = super::super::children::in_words(&[it.chat().unwrap()]);
            words.into_iter().flatten().collect::<Vec<_>>().join(", ")
        })
    }

    /// The place of the one that is chosen in the list, if that is open.
    fn chosen_subagent(&mut self) -> Option<usize> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, cx| {
            let chosen = it.children.list.as_ref()?.chosen;
            it.rows(cx).iter().position(|it| Some(it.key) == chosen)
        })
    }

    /// Whether it is in the panel, and in nothing there.
    fn is_the_keyboard_loose(&mut self) -> bool {
        self.panel
            .update_in(self.cx, |it, window, _| it.focus_handle.is_focused(window))
    }

    fn has_prompt_the_keyboard(&mut self) -> bool {
        self.cx.run_until_parked();
        self.panel.update_in(self.cx, |it, window, cx| {
            it.prompt.focus_handle(cx).is_focused(window)
        })
    }
}

#[gpui::test]
fn two_whose_names_look_the_same_have_a_number(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-alike", &[], cx);
    let script = [
        named("a", "\u{2705} Explore", "running"),
        named("b", "\u{2705}\u{fe0f} Explore", "idle"),
        named("c", "\u{274c} Explore", "idle"),
    ];
    room.does(&script.concat());
    let expected = [
        "\u{2705} Explore #1: Running",
        "\u{2705}\u{fe0f} Explore #2: Idle",
        "\u{274c} Explore: Idle",
    ];
    assert_eq!(room.subagents(), expected);
}

#[gpui::test]
fn subagents_are_listed_under_who_started_them_with_how_they_go(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-states", &[], cx);
    room.does("nothing");
    assert!(!room.is_drawn(LINE) && room.line().is_empty());
    let ended = |reason: &str| json!({"state": {"state": "idle", "stopReason": reason}});
    let failed = json!({"state": {"state": "idle", "stopReason": "error",
        "error": {"code": 1, "message": "no"}}});
    let script = [
        named("a", "Explore", "running"),
        named("b", "Explore ", "idle"),
        told("fake-1", "c", ended("end_turn")),
        named("d", "\u{2705}\u{fe0f} Tester\n\u{202e}x", "requires_action"),
        told(
            "a",
            "e",
            json!({"title": "Explore", "state": {"state": "running"}}),
        ),
        told("fake-1", "f", failed),
        told("fake-1", "g", ended("cancelled")),
        told("fake-1", "h", ended("max_tokens")),
        named("i", "Lost", "unknown"),
        told("fake-1", "j", json!({"title": " \u{200b}"})),
        asks("j"),
    ];
    room.does(&script.concat());
    let expected = [
        "Explore #1: Running",
        "  Explore #3: Running",
        "Explore #2: Idle",
        "~Without a name #1: Done",
        "\u{2705}\u{fe0f} Tester\u{fffd}\u{fffd}x: Needs you",
        "~Without a name #2: Failed",
        "~Without a name #3: Stopped",
        "~Without a name #4: Stopped",
        "Lost: Not known",
        "\u{fffd}: Needs you",
    ];
    assert_eq!(room.subagents(), expected);
    assert_eq!(room.line(), "10 subagents, 2 need you, 2 running");
    assert!(room.is_drawn("agent-subagents-waiting"));
    // The chat takes a prompt meanwhile. And its own work is said first.
    assert_eq!(room.state(), Some(ChatState::Ready));
    assert_eq!(room.chat(Chat::has_subagents_at_work), Some(true));

    // Who says so, of those that need the user: the agent, or what it asked.
    let why = |it: &Chat| [4, 9].map(|at| it.subagents()[at].why);
    let expected = ["The agent says so.", "It asked for something."];
    assert_eq!(room.chat(why), Some(expected));

    // A state follows, and a name; and the numbers of the others stay.
    room.does(&[named("d", "Tester", "idle"), named("a", "Writer", "idle")].concat());
    let listed = room.subagents();
    assert_eq!(
        listed[..3],
        ["Writer: Idle", "  Explore #2: Running", "Explore #1: Idle"]
    );
    assert_eq!(room.line(), "10 subagents, 1 needs you, 1 running");

    // One that waits is at work too.
    room.does(&told("a", "e", json!({"state": {"state": "idle"}})));
    assert_eq!(room.line(), "10 subagents, 1 needs you");
    assert_eq!(room.chat(Chat::has_subagents_at_work), Some(true));

    // All end with the agent.
    room.start_doing("exit");
    room.until(ChatState::Over);
    let listed = room.subagents();
    assert!(
        listed.iter().all(|it| it.ends_with(": Ended")),
        "{listed:?}"
    );
    assert_eq!(room.line(), "10 subagents");
    assert_eq!(room.chat(Chat::has_subagents_at_work), Some(false));

    // Another chat has none.
    room.click("agent-start-again");
    room.until(ChatState::Ready);
    assert!(room.subagents().is_empty() && room.line().is_empty());
}

#[gpui::test]
fn what_subagents_write_draws_nothing_again(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-write", &[], cx);
    let ids: Vec<_> = (0..30).map(|it| format!("s{it}")).collect();
    let made = ids.iter().map(|it| named(it, it, "running"));
    room.does(&made.collect::<String>());
    let drawn = Rc::new(Cell::new(0));
    let count = drawn.clone();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    room.cx.update(|_, cx| {
        cx.observe(&chat, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    let text = json!({"sessionUpdate": "agent_message_chunk", "messageId": "m",
        "content": {"type": "text", "text": "x"}});
    let pieces: String = ids.iter().map(|it| format!("in {it} {text}\n")).collect();
    // The chat holds, so that nothing of its own changes until it goes on.
    room.start_doing(&format!("say start\n{}hold", pieces.repeat(20)));
    let lengths = move |chat: &AgentChat| {
        let chat = chat.chat().unwrap();
        chat.length_of_subagents()
    };
    wait_until(&room.workspace, "all pieces", room.cx, &|cx| {
        chat.read_with(cx, |it, _| lengths(it)) == 600
    });
    // It was sent, it answered, and that came in one turn or two.
    assert!((1..=4).contains(&drawn.get()), "{}", drawn.get());
    // How one goes is drawn.
    let before = drawn.get();
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::stop));
    room.until(ChatState::Ready);
    room.does(&named("s0", "s0", "idle"));
    assert!(drawn.get() > before);
    assert_eq!(room.line(), "30 subagents, 29 running");
    assert_eq!(room.chat(Chat::has_subagents_at_work), Some(true));
    // So the checks of the language servers still have their pause.
    assert!(room.workspace.update(room.cx, |it, cx| {
        it.ask_checks_again(cx);
        it.is_agent_at_work
    }));
}

#[gpui::test]
fn the_list_goes_with_the_keyboard_and_gives_it_back(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-keys", &[], cx);
    // Nothing to list.
    room.cx.dispatch_action(ShowSubagents);
    assert_eq!(room.chosen_subagent(), None);
    let rows = (0..40).map(|it| named(&format!("s{it}"), "One", "running"));
    room.does(&(rows.collect::<String>() + &asks("s20")));
    room.click("agent-prompt");
    room.cx.simulate_input("a draft");
    room.cx.dispatch_action(ShowSubagents);
    // At the one that needs the user, which is in view.
    assert_eq!(room.chosen_subagent(), Some(20));
    let list = room.cx.debug_bounds(LIST).unwrap();
    let row = room.cx.debug_bounds("agent-subagent-20").unwrap();
    assert!(list.contains(&row.center()) && !room.is_drawn("agent-subagent-0"));
    for (key, at) in [
        ("down", 21),
        ("up", 20),
        ("end", 39),
        ("down", 39),
        ("home", 0),
        ("up", 0),
    ] {
        room.cx.simulate_keystrokes(key);
        assert_eq!(room.chosen_subagent(), Some(at), "{key}");
    }
    let row = room.cx.debug_bounds("agent-subagent-0").unwrap();
    assert!(list.contains(&row.center()));

    // Nothing there sends what is written.
    room.cx.simulate_keystrokes("enter escape");
    assert_eq!(room.chosen_subagent(), None);
    assert!(room.has_prompt_the_keyboard());
    assert_eq!(room.written(), "a draft");

    // By the pointer: one press opens it, and one outside closes it and does nothing else.
    room.click(LINE);
    assert!(room.chosen_subagent().is_some() && !room.has_prompt_the_keyboard());
    room.click("agent-leave");
    assert_eq!(room.state(), Some(ChatState::Ready));
    assert!(room.chosen_subagent().is_none() && room.has_prompt_the_keyboard());
    room.click(LINE);
    room.click(LINE);
    assert!(room.chosen_subagent().is_none() && room.has_prompt_the_keyboard());

    // It closes when the keyboard goes elsewhere, and stays there: only a window in front knows.
    room.cx.update(|window, _| window.activate_window());
    room.click(LINE);
    let prompt = room
        .panel
        .read_with(room.cx, |it, cx| it.prompt.focus_handle(cx));
    room.cx.update(|window, _| window.focus(&prompt));
    assert_eq!(room.chosen_subagent(), None);
    assert!(room.has_prompt_the_keyboard());

    // To another window and back: it is in the panel, where the shortcuts work.
    room.click(LINE);
    room.cx.deactivate_window();
    assert_eq!(room.chosen_subagent(), None);
    assert!(room.is_the_keyboard_loose());
    room.cx.update(|window, _| window.activate_window());
    room.cx.dispatch_action(ShowSubagents);
    assert!(room.chosen_subagent().is_some());
    room.cx.simulate_keystrokes("escape");

    // With the chat it goes too, and what is typed is for nobody.
    room.click(LINE);
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::leave));
    assert_eq!(room.chosen_subagent(), None);
    assert!(room.is_the_keyboard_loose());
}

#[gpui::test]
fn the_keyboard_does_not_go_back_to_a_question_that_is_gone(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-question", &[], cx);
    room.does(&named("a", "One", "running"));
    let ask = json!({"toolCallId": "t", "title": "Run it"});
    let script = format!("also {ask}\nhold\nwithdraw\nhold");
    room.say_until_waiting(&script, 1);
    room.cx.dispatch_action(ShowAgents);
    room.click(LINE);
    assert!(room.chosen_subagent().is_some());
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::stop));
    room.until(ChatState::Ready);
    assert!(room.chosen_subagent().is_some());
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_prompt_the_keyboard());
}

#[gpui::test]
fn in_a_narrow_panel_it_is_seen_who_needs_the_user(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-narrow", &[], cx);
    let long = "A very long name of a subagent that goes on and on".repeat(3);
    let rows = (0..30).map(|it| named(&format!("s{it}"), &long, "running"));
    room.does(&(rows.collect::<String>() + &asks("s0")));
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.cx.run_until_parked();
    let panel = room.cx.debug_bounds("agent-messages").unwrap();
    let line = room.cx.debug_bounds(LINE).unwrap();
    let waiting = room.cx.debug_bounds("agent-subagents-waiting").unwrap();
    assert!(panel.size.width <= px(220.0));
    assert!(waiting.right() <= line.right() && waiting.bottom() <= line.bottom());
    // What has no room beside the others goes under them, in one piece.
    let running = room.cx.debug_bounds("agent-subagents-running").unwrap();
    assert!(running.right() <= line.right() && running.bottom() <= line.bottom());
    assert!(running.size.height <= waiting.size.height);
    // How it goes is in view beside a long name.
    room.click(LINE);
    let list = room.cx.debug_bounds(LIST).unwrap();
    let state = room.cx.debug_bounds("agent-subagent-state-0").unwrap();
    assert!(list.left() >= px(0.0) && state.right() <= list.right());
    assert!(!room.is_drawn("agent-subagents-left-out"));
}

#[gpui::test]
fn it_is_said_when_there_are_more_than_are_followed(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-many", &[], cx);
    let rows = (0..1001).map(|it| told("fake-1", &format!("s{it}"), json!({})));
    room.does(&rows.collect::<String>());
    assert_eq!(room.line(), "More than 1000 subagents");
    room.click(LINE);
    assert!(room.is_drawn("agent-subagents-left-out"));
    // Of those nobody knows what they do.
    let idle = (0..1000).map(|it| named(&format!("s{it}"), "One", "idle"));
    room.does(&idle.collect::<String>());
    assert_eq!(room.chat(Chat::may_subagents_go_on), Some(true));
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::stop));
    let says = room.chat(Chat::problem).flatten().unwrap().text;
    assert!(says.starts_with("Stopped. Some subagents may"), "{says}");
}

#[gpui::test]
fn it_is_said_how_many_made_room_for_others(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-let-go", &[], cx);
    let some = |numbers: std::ops::Range<usize>| -> String {
        numbers
            .map(|it| named(&format!("s{it}"), "One", "idle"))
            .collect()
    };
    room.does(&some(0..1000));
    assert_eq!(room.line(), "1000 subagents");
    room.click(LINE);
    assert!(!room.is_drawn("agent-subagents-let-go"));
    room.does(&some(1000..1003));
    assert_eq!(room.line(), "1003 subagents");
    assert_eq!(room.subagents().len(), 1000);
    assert!(room.is_drawn("agent-subagents-let-go"));
    assert!(!room.is_drawn("agent-subagents-left-out"));
}

#[gpui::test]
fn a_question_that_comes_meanwhile_does_not_get_the_keyboard(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-meanwhile", &[], cx);
    room.does(&named("a", "One", "running"));
    // From where nothing takes text, as from another part of the window.
    room.panel
        .update_in(room.cx, |it, window, _| window.focus(&it.focus_handle));
    room.click(LINE);
    let ask = json!({"toolCallId": "t", "title": "Run it"});
    room.start_doing(&format!("also {ask}\nhold\nwithdraw\nhold"));
    let panel = room.panel.clone();
    wait_until(&room.workspace, "a question", room.cx, &|cx| {
        let chat = panel.read_with(cx, |it, _| it.chat.clone());
        chat.read_with(cx, |it, _| it.chat().unwrap().asked_first().is_some())
    });
    room.cx.simulate_keystrokes("escape");
    assert!(room.is_the_keyboard_loose());

    // Opened from the question, and once more when that is gone.
    room.cx.dispatch_action(ShowAgents);
    room.click(LINE);
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::stop));
    room.until(ChatState::Ready);
    room.cx.dispatch_action(ShowSubagents);
    assert!(room.chosen_subagent().is_some());
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_prompt_the_keyboard());
}

#[gpui::test]
fn the_list_opens_in_the_window_of_the_panel(cx: &mut TestAppContext) {
    let mut room = open_chat("subagents-window", &[], cx);
    room.does(&named("a", "One", "running"));
    // One that is open does not come along.
    room.cx.update(|window, _| window.activate_window());
    room.click(LINE);
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    assert_eq!(room.chosen_subagent(), None);
    room.cx.dispatch_action(ShowSubagents);
    assert_eq!(room.chosen_subagent(), Some(0));
    let own = room
        .workspace
        .read_with(room.cx, |it, _| it.dock_window(PanelDock::Secondary));
    let mut own = gpui::VisualTestContext::from_window(own.unwrap(), room.cx);
    own.run_until_parked();
    assert!(own.debug_bounds(LIST).is_some());
    own.simulate_keystrokes("escape");
    assert_eq!(room.chosen_subagent(), None);
    own.dispatch_action(ShowSubagents);
    assert_eq!(room.chosen_subagent(), Some(0));
}
