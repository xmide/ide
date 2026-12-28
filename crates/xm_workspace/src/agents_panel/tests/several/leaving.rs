//! What the user is asked before a chat is left that is at work or needs them, and what answers it.

use super::super::keyboard::At;
use super::*;

const LEAVE: &str = "agent-leave";
const YES: &str = "ssh-yes";
const NO: &str = "ssh-no";
const CHATS: [&str; 2] = ["agent-chat-0", "agent-chat-1"];

/// A subagent that the agent tells of.
fn child(state: &str) -> String {
    let said = json!({"sessionUpdate": "subagent_update", "sessionId": state, "title": state,
        "state": {"state": state, "stopReason": "end_turn"}});
    format!("update {said}\n")
}

impl Room<'_> {
    /// The cross, and what is asked then: about which chat, and in which words.
    fn asks_to_leave(&mut self) -> Option<(String, String)> {
        self.click(LEAVE);
        self.asked_over()
    }

    fn goes_down(&mut self, key: &str, is_held: bool) {
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        self.cx
            .simulate_event(gpui::KeyDownEvent { keystroke, is_held });
        self.cx.run_until_parked();
    }

    fn is_done(&mut self) {
        let chat = self.panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| it.stop(cx));
        self.until(ChatState::Ready);
    }

    /// Has the chat work, and asks whether to leave it.
    fn is_asked_at_work(&mut self) {
        self.go_by(HALF_SECOND);
        self.say_and_leave("hold");
        self.until(ChatState::Working);
        assert!(self.asks_to_leave().is_some());
    }
}

#[gpui::test]
fn only_one_that_is_at_work_or_needs_the_user_asks(cx: &mut TestAppContext) {
    let mut room = open_chat("leaving-which", &[], cx);
    let is_asked = |room: &mut Room, words: &[&str]| {
        let (which, asked) = room.asks_to_leave().expect("it is asked");
        for it in words {
            assert!(asked.contains(it), "{it}: {asked}");
        }
        room.answer(NO);
        assert!(room.asked_over().is_none() && room.state().is_some());
        (which, asked)
    };
    room.say_and_leave("hold");
    room.until(ChatState::Working);
    let (which, asked) = is_asked(&mut room, &["The fake is at work.", "ends The fake."]);
    assert_eq!(which, "hold");
    assert!(asked.contains("opened again"), "{asked}");
    assert!(
        !asked.contains("subagent") && !asked.contains("message"),
        "{asked}"
    );
    room.is_done();

    // What it asks, and a message that waits.
    room.asks_in(&room.panel.clone());
    is_asked(&mut room, &["waits for your answer"]);
    room.click("agent-prompt");
    room.say_meanwhile("say later");
    is_asked(
        &mut room,
        &["waits for your answer", "goes back to the box"],
    );
    room.is_done();

    // The prompt was answered, and subagents go on.
    room.say(&child("running"));
    is_asked(&mut room, &["1 subagent may be at work", "all under it"]);
    room.say(&child("running").replace("sessionId\":\"running", "sessionId\":\"other"));
    is_asked(&mut room, &["2 subagents may be at work"]);
    room.say(&(child("idle").replace("\"idle\",\"state", "\"running\",\"state")));
    let process = room.process();
    room.asks_to_leave().expect("one is left");
    room.answer(YES);
    assert_eq!((room.state(), room.asked_over()), (None, None));
    room.until_gone(process);

    // Idle, with a draft too, or over: at once.
    for is_over in [false, true] {
        room.go_by(HALF_SECOND);
        room.click("agent-acme-fake");
        room.until(ChatState::Ready);
        room.click("agent-prompt");
        room.cx.simulate_input("a draft");
        if is_over {
            room.say_and_leave("hold");
            let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
            chat.read_with(room.cx, |it, _| it.end());
            room.until(ChatState::Over);
        }
        assert_eq!(room.asks_to_leave(), None);
        assert_eq!(room.state(), None);
    }
}

#[gpui::test]
fn it_is_not_said_that_a_chat_can_be_opened_again_if_its_agent_does_not_say_so(
    cx: &mut TestAppContext,
) {
    let mut room = open_chat("leaving-no-past", &["--no-past"], cx);
    room.say_and_leave("hold");
    let (_, asked) = room.asks_to_leave().unwrap();
    assert!(!asked.contains("again"), "{asked}");
}

#[gpui::test]
fn nothing_that_was_for_something_else_answers(cx: &mut TestAppContext) {
    let mut room = open_chat("leaving-guards", &["--stay"], cx);
    let _processes = Processes(vec![room.process()]);
    // It asks for a permission too: none of its keys are for that either.
    room.asks_in(&room.panel.clone());
    assert!(room.asks_to_leave().is_some());
    // At once, and the second of two.
    room.click(YES);
    let yes = room.cx.debug_bounds(YES).unwrap().center();
    room.go_by(HALF_SECOND);
    for (is_down, click_count) in [(true, 2), (false, 2)] {
        let (button, position) = (MouseButton::Left, yes);
        let modifiers = Modifiers::default();
        match is_down {
            true => room.cx.simulate_event(gpui::MouseDownEvent {
                button,
                position,
                modifiers,
                click_count,
                first_mouse: false,
            }),
            false => room.cx.simulate_event(gpui::MouseUpEvent {
                button,
                position,
                modifiers,
                click_count,
            }),
        }
    }
    // Nor does any key say yes, held or not. What is under it is not reached.
    for key in ["enter", "space", "y", "down", "1", "left", "backspace"] {
        room.goes_down(key, false);
        room.goes_down(key, true);
    }
    room.goes_down("escape", true);
    room.cx.simulate_keystrokes("ctrl-tab");
    room.click("agent-answer-0");
    assert!(room.asked_over().is_some());
    assert_eq!((room.waiting(), room.written()), (1, String::new()));
    // Escape is a no, and the chat is as it was, with the keyboard at what it asks.
    room.goes_down("escape", false);
    assert_eq!(room.asked_over(), None);
    assert_eq!((room.waiting(), room.keyboard()), (1, Some(At::Question)));
    // The rest of a double click on the cross is behind the question.
    room.click(LEAVE);
    room.click(LEAVE);
    assert!(room.asked_over().is_some());
    room.answer(NO);
    assert_eq!((room.asked_over(), room.waiting()), (None, 1));
    // Who writes goes on in the text, where Enter is for the text.
    room.click("agent-prompt");
    room.cx.simulate_input("some");
    room.click(LEAVE);
    room.cx.simulate_input("thing");
    assert!(room.asked_over().is_some() && room.state().is_some());
    let written = room.written();
    assert!(
        ["some", "something"].contains(&written.as_str()),
        "{written}"
    );
}

#[gpui::test]
fn it_goes_when_what_it_says_is_not_so_any_more(cx: &mut TestAppContext) {
    let mut room = open_chat("leaving-meanwhile", &[], cx);
    room.click("agent-prompt");
    room.cx.simulate_input("a draft");
    room.is_asked_at_work();
    // The agent is done: the chat stays, and what is typed on is for nothing.
    room.is_done();
    assert_eq!(room.asked_over(), None);
    room.go_by(HALF_SECOND);
    room.cx.simulate_keystrokes("x enter");
    let kept = (room.state(), room.written());
    assert_eq!(kept, (Some(ChatState::Ready), "a draft".into()));
    // It ends.
    room.is_asked_at_work();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.read_with(room.cx, |it, _| it.end());
    room.until(ChatState::Over);
    assert_eq!(room.asked_over(), None);
    // The folder is left.
    chat.update(room.cx, AgentChat::start_again);
    room.until(ChatState::Ready);
    room.is_asked_at_work();
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.close_folder(window, cx);
    });
    // What is asked now is about the folder.
    room.answer(YES);
    assert_eq!((room.asked_over(), room.state()), (None, None));
}

#[gpui::test]
fn a_yes_is_for_the_chat_that_was_asked_about(cx: &mut TestAppContext) {
    let mut room = open_chat("leaving-other", &[], cx);
    let all = room.chats(2);
    room.is_asked_at_work();
    // Another is shown meanwhile, and says something.
    room.show(1);
    room.of(&all[1], |room| room.say("say one"));
    room.answer(YES);
    assert_eq!(room.names(), ["say one"]);
    assert_eq!(
        room.of(&all[1], |room| room.state()),
        Some(ChatState::Ready)
    );
    assert_eq!(room.shown_of(&all[1..]), 0);
}

#[gpui::test]
fn with_several_the_next_is_shown_after_a_yes(cx: &mut TestAppContext) {
    let mut room = open_chat("leaving-several", &[], cx);
    let all = room.chats(2);
    room.is_asked_at_work();
    room.answer(NO);
    // One goes on writing.
    room.cx.simulate_input("y");
    assert_eq!(room.written(), "y");
    room.cx.dispatch_action(xm_editor::DeleteBackward);
    room.click(CHATS[1]);
    room.click(CHATS[0]);
    // A cross where another was a moment ago does not ask either.
    assert_eq!(room.asks_to_leave(), None);
    room.go_by(HALF_SECOND);
    assert!(room.asks_to_leave().is_some());
    room.answer(YES);
    assert_eq!((room.names().len(), room.shown_of(&all)), (1, 1));
    // The keyboard is there.
    room.cx.simulate_input("x");
    assert_eq!(room.of(&all[1], |room| room.written()), "x");
}

#[gpui::test]
fn the_window_closes_over_the_question(cx: &mut TestAppContext) {
    let mut room = open_chat("leaving-window", &["--stay"], cx);
    let process = room.process();
    let _processes = Processes(vec![process]);
    room.is_asked_at_work();
    assert!(!room.cx.simulate_close());
    // What is asked now is about the window.
    room.answer(YES);
    assert!(!is_there(process));
}

#[gpui::test]
fn a_panel_in_a_window_of_its_own_asks_over_the_main_one_and_once(cx: &mut TestAppContext) {
    let mut room = open_chat("leaving-own-window", &["--stay"], cx);
    let process = room.process();
    let _processes = Processes(vec![process]);
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    let own = room
        .workspace
        .read_with(room.cx, |it, _| it.dock_window(PanelDock::Secondary));
    let mut own = gpui::VisualTestContext::from_window(own.unwrap(), room.cx);
    room.say_and_leave("hold");
    room.until(ChatState::Working);
    // There the cross is not behind the question.
    let leave = |own: &mut gpui::VisualTestContext| {
        own.update(|window, _| window.activate_window());
        own.run_until_parked();
        let cross = own.debug_bounds(LEAVE).unwrap().center();
        own.simulate_click(cross, Modifiers::default());
        own.run_until_parked();
    };
    leave(&mut own);
    assert!(room.asked_over().is_some());
    leave(&mut own);
    room.answer(NO);
    assert_eq!(room.asked_over(), None);
    assert!(room.state().is_some());
    leave(&mut own);
    room.answer(YES);
    assert_eq!((room.state(), room.asked_over()), (None, None));
    room.until_gone(process);
}
