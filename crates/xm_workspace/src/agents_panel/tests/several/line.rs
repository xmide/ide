//! New Chat, the line over the panel and leaving one of several.

use super::*;
use crate::ShowAgentTree;
const LINE: &str = "agent-line";
const NEW: &str = "agent-new-chat";
const LEAVE: &str = "agent-leave";
const FAKE: &str = "agent-acme-fake";
const CHATS: [&str; 10] = [
    "agent-chat-0",
    "agent-chat-1",
    "agent-chat-2",
    "agent-chat-3",
    "agent-chat-4",
    "agent-chat-5",
    "agent-chat-6",
    "agent-chat-7",
    "agent-chat-8",
    "agent-chat-9",
];

impl Room<'_> {
    pub(super) fn its_chats(&mut self) -> Entity<AgentChats> {
        self.cx.run_until_parked();
        self.workspace
            .read_with(self.cx, |it, _| it.agent_chats.clone().unwrap())
    }

    /// The panel of the chat that is shown.
    pub(super) fn shown_panel(&mut self) -> Entity<AgentsPanel> {
        let chats = self.its_chats();
        chats.read_with(self.cx, |it, _| it.panel().clone())
    }

    pub(super) fn names(&mut self) -> Vec<String> {
        let chats = self.its_chats();
        let all = chats.read_with(self.cx, |it, _| it.in_line());
        all.iter().map(|it| it.0.to_string()).collect()
    }

    pub(super) fn states(&mut self) -> Vec<&'static str> {
        let chats = self.its_chats();
        let all = chats.read_with(self.cx, |it, _| it.in_line());
        all.iter().map(|it| it.2).collect()
    }

    /// As the user does it: New Chat, and the agent in the list.
    fn start_beside(&mut self) -> Entity<AgentsPanel> {
        self.click(NEW);
        self.go_by(HALF_SECOND);
        self.click(FAKE);
        let panel = self.shown_panel();
        self.of(&panel, |room| room.until(ChatState::Ready));
        self.go_by(HALF_SECOND);
        panel
    }

    /// Has the dock so wide. With 600 pixels the line has room for four.
    fn as_wide_as(&mut self, width: Pixels) {
        self.workspace.update(self.cx, |it, cx| {
            it.secondary_dock.resize(width);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// Whether all of an item of the line is seen.
    fn is_seen_whole(&mut self, at: usize) -> bool {
        self.cx.run_until_parked();
        let line = self.cx.debug_bounds("agent-chats").unwrap();
        let its = self.cx.debug_bounds(CHATS[at]).unwrap();
        its.left() >= line.left() - px(1.0) && its.right() <= line.right() + px(1.0)
    }
}

#[gpui::test]
fn a_new_chat_leaves_the_others_at_work_and_the_line_has_each(cx: &mut TestAppContext) {
    let mut room = open_chat("line-new", &[], cx);
    let first = room.panel.clone();
    let top = room.cx.debug_bounds("agent-messages").unwrap().top();
    assert!(!room.is_drawn_now(LINE));
    room.say_and_leave("hold");
    room.click(NEW);
    assert_eq!(room.states(), ["Running", "No agent yet"]);
    assert_eq!(room.names(), ["hold", "New Chat"]);
    let second = room.shown_panel();
    assert_ne!(second, first);
    // Never a second one without an agent.
    room.click(NEW);
    room.click(CHATS[1]);
    room.click(NEW);
    assert_eq!(room.names().len(), 2);
    // Nor is it left behind, and with one chat there is no line.
    room.click(CHATS[0]);
    assert_eq!(room.names().len(), 1);
    assert!(!room.is_drawn_now(LINE));
    assert_eq!(room.cx.debug_bounds("agent-messages").unwrap().top(), top);

    // An agent that has just come under the pointer is not started, as in the first place.
    room.click(NEW);
    room.click(FAKE);
    assert_eq!(room.states()[1], "No agent yet");
    room.go_by(HALF_SECOND);
    room.click(FAKE);
    let second = room.shown_panel();
    room.of(&second, |room| room.until(ChatState::Ready));
    // Until something is said it has the name of its agent.
    assert_eq!(room.names(), ["hold", "The fake"]);
    assert_eq!(room.states(), ["Running", "Idle"]);
    assert_eq!(room.state(), Some(ChatState::Working));
    let processes = [&first, &second].map(|it| room.of(it, |room| room.process()));
    assert_ne!(processes[0], processes[1]);

    // One that asks says so by a word too, and one that ended stays until it is left.
    room.click(CHATS[0]);
    room.asks_in(&second);
    assert_eq!(room.states(), ["Running", "Needs you"]);
    room.of(&second, |room| {
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.read_with(room.cx, |it, _| it.end());
        room.until(ChatState::Over);
    });
    assert_eq!(room.states(), ["Running", "Ended"]);
}

#[gpui::test]
fn a_chat_is_told_from_another_by_its_title_or_what_was_said_first(cx: &mut TestAppContext) {
    let mut room = open_chat("line-names", &[], cx);
    let second = room.start_beside();
    let title = json!({"sessionUpdate": "session_info_update", "title": "The  title\nof it"});
    room.say(&format!("  look\nat   this\nupdate {title}"));
    room.of(&second, |room| room.say("say one\nsay two"));
    assert_eq!(room.names(), ["The title of it", "say one say two"]);
    // Neither is in the words of xmide.
    let chats = room.its_chats();
    let its = chats.read_with(room.cx, |it, _| it.in_line());
    assert!(its.iter().all(|it| it.1));
    room.click(NEW);
    let its = chats.read_with(room.cx, |it, _| it.in_line());
    assert!(!its[2].1);
    // A subagent at work is work of the chat.
    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "c",
        "title": "c", "state": {"state": "running"}});
    room.say(&format!("update {child}"));
    assert_eq!(room.states(), ["Running", "Idle", "No agent yet"]);
    // And what it asks is asked in the chat.
    let asks = json!({"sessionId": "c", "toolCallId": "t", "title": "Run it"});
    room.say(&format!("also {asks}"));
    room.until_needs_user(1);
    assert_eq!(room.states(), ["Needs you", "Idle", "No agent yet"]);
}

#[gpui::test]
fn each_chat_keeps_what_is_its_own_after_many_changes(cx: &mut TestAppContext) {
    let mut room = open_chat("line-keeps", &["--pictures"], cx);
    room.as_wide_as(px(600.0));
    let thought = json!({"sessionUpdate": "agent_thought_chunk",
        "content": {"type": "text", "text": "A line of a thought.\n\n".repeat(9)}});
    let messages: Vec<_> = (0..60)
        .map(|at| piece(&format!("m{at}"), "Message"))
        .collect();
    let messages = messages.join("\n");
    room.say(&format!("{messages}\nupdate {thought}\nsay after"));
    room.click("agent-thought-61");
    // At work, with a message that waits, a picture, a draft, an open fold and scrolled up.
    room.asks_in(&room.panel.clone());
    room.click("agent-prompt");
    room.say_meanwhile("say later");
    room.paste_png(7);
    room.cx.simulate_input("of the first");
    room.scroll(100.0);
    room.scroll(-5.0);
    let second = room.start_beside();
    room.of(&second, |room| {
        room.say(&messages);
        room.scroll(10.0);
        room.click("agent-prompt");
        room.paste_png(9);
        room.cx.simulate_input("of the second");
    });
    let third = room.start_beside();
    room.of(&third, |room| room.say(&messages));
    let all = [room.panel.clone(), second, third];
    let kept = |room: &mut Room| {
        [0, 1, 2].map(|at| room.of(&all[at], |room| (room.kept(), room.widths(), room.top())))
    };
    let before = kept(&mut room);
    assert_eq!(before[0].0, ("say later".into(), "of the first".into()));
    assert_eq!(before[0].1, [vec![7], vec![]]);
    assert_eq!(before[1].0, (String::new(), "of the second".into()));
    assert_eq!(before[1].1, [vec![9], vec![]]);
    assert_eq!(before[2].0, (String::new(), String::new()));
    assert!(before[0].2 != before[1].2 && before[1].2 != before[2].2);

    for round in 0..12 {
        let at = [0, 1, 2, 1, 0, 2][round % 6];
        room.click(CHATS[at]);
        assert_eq!(room.shown_of(&all), at, "{round}");
        if at == 0 {
            // Its question has the keyboard first.
            room.click("agent-prompt");
        }
        // What is written goes there, and only there.
        room.cx.simulate_input("+");
        let written = |at: usize, room: &mut Room| room.of(&all[at], |room| room.written());
        assert!(written(at, &mut room).ends_with('+'), "{round}");
        room.cx.simulate_keystrokes("backspace");
        assert_eq!(kept(&mut room), before, "{round}");
        // The prompt has it nine times, and the thought too while it is open.
        let copied = room.copy_all();
        assert_eq!(copied.matches("A line of a thought.").count(), 18);
        // The end is still followed there.
        assert!(room.of(&all[2], |room| at != 2 || room.is_at_end()));
    }
    // And the question of the first is still there.
    assert_eq!(room.asked_in(&all), [1, 0, 0]);
}

#[gpui::test]
fn an_enter_that_is_still_down_sends_nothing_of_the_next_chat(cx: &mut TestAppContext) {
    let mut room = open_chat("line-enter", &[], cx);
    let second = room.start_beside();
    room.cx.simulate_input("a draft");
    room.click(CHATS[0]);
    room.cx.simulate_input("say first");
    room.cx.simulate_keystrokes("enter");
    room.click(CHATS[1]);
    // It comes again and again.
    room.cx.simulate_keystrokes("enter enter");
    assert_eq!(room.of(&second, |room| room.written()), "a draft");
    let enter = gpui::Keystroke::parse("enter").unwrap();
    let up = gpui::KeyUpEvent { keystroke: enter };
    room.cx.simulate_event(up.clone());
    // Once it was up it is for what is there now.
    room.click(CHATS[0]);
    room.cx.simulate_keystrokes("enter");
    room.cx.simulate_event(up);
    room.click(CHATS[1]);
    room.cx.simulate_keystrokes("enter");
    room.cx.run_until_parked();
    assert_eq!(room.of(&second, |room| room.written()), "");
}

#[gpui::test]
fn leaving_one_ends_only_that(cx: &mut TestAppContext) {
    let mut room = open_chat("line-leave", &["--stay"], cx);
    room.as_wide_as(px(600.0));
    let mut all = vec![room.panel.clone()];
    for _ in 0..3 {
        all.push(room.start_beside());
    }
    let processes = all.iter().map(|it| room.of(it, |room| room.process()));
    let processes = Processes(processes.collect());
    // One at work in the middle: the one after it is shown.
    room.of(&all[1], |room| room.say_and_leave("hold"));
    room.click(CHATS[1]);
    // It was not there until now.
    room.click(LEAVE);
    assert_eq!(room.names().len(), 4);
    room.go_by(HALF_SECOND);
    room.click(LEAVE);
    room.answer("ssh-yes");
    assert_eq!(room.names().len(), 3);
    assert_eq!(room.shown_of(&all), 2);
    // The keyboard is in the one that is shown.
    room.cx.simulate_input("x");
    assert_eq!(room.of(&all[2], |room| room.written()), "x");
    room.cx.simulate_keystrokes("backspace");
    // The rest of a double click is not for the next one.
    room.click(LEAVE);
    assert_eq!(room.names().len(), 3);
    // The last one: the one before it is shown.
    room.click(CHATS[2]);
    room.go_by(HALF_SECOND);
    room.click(LEAVE);
    assert_eq!(room.shown_of(&all), 2);
    for (at, is_left) in [false, true, false, true].into_iter().enumerate() {
        if is_left {
            room.until_gone(processes.0[at]);
        } else {
            assert!(is_there(processes.0[at]), "{at}");
            assert_eq!(
                room.of(&all[at], |room| room.state()),
                Some(ChatState::Ready)
            );
        }
    }
}

/// One that was left, and is still ending when its window closes or the application quits.
fn one_without_a_place_ends(is_quit: bool, cx: &mut TestAppContext) {
    let mut room = open_chat(&format!("line-quit-{is_quit}"), &["--stay"], cx);
    let second = room.start_beside();
    let process = room.of(&second, |room| room.process());
    let _processes = Processes(vec![process]);
    room.click(LEAVE);
    assert_eq!(room.names().len(), 1);
    drop(second);
    // What was drawn last keeps it too.
    room.is_drawn_now("agent-prompt");
    assert!(is_there(process));
    match is_quit {
        true => TestAppContext::update(room.cx, |cx| cx.shutdown()),
        false => assert!(room.cx.simulate_close()),
    }
    assert!(!is_there(process));
}

#[gpui::test]
fn one_that_has_no_place_any_more_ends_with_the_application(cx: &mut TestAppContext) {
    one_without_a_place_ends(true, cx);
}

#[gpui::test]
fn one_that_has_no_place_any_more_ends_with_the_window(cx: &mut TestAppContext) {
    one_without_a_place_ends(false, cx);
}

#[gpui::test]
fn a_place_with_a_draft_stays_when_its_chat_is_left_with_the_cross_or_with_the_folder(
    cx: &mut TestAppContext,
) {
    let mut room = open_chat("line-draft", &["--stay"], cx);
    room.as_wide_as(px(600.0));
    let mut all = vec![room.panel.clone()];
    for _ in 0..3 {
        all.push(room.start_beside());
    }
    let its = all.iter().map(|it| room.of(it, |room| room.process()));
    let processes = Processes(its.collect());
    room.click("agent-prompt");
    room.cx.simulate_input("a draft");
    room.click(LEAVE);
    assert_eq!(room.states(), ["Idle", "Idle", "Idle", "Draft"]);
    assert_eq!(room.shown_of(&all), 3);
    // It stays also when it is not shown, and New Chat goes to it.
    room.click(CHATS[1]);
    assert_eq!(room.names().len(), 4);
    room.click(NEW);
    assert_eq!(room.shown_of(&all), 3);
    // What waited is a draft too.
    room.click(CHATS[0]);
    room.asks_in(&all[0]);
    room.click("agent-prompt");
    room.say_meanwhile("say later");
    room.click(CHATS[2]);

    room.workspace.update_in(room.cx, |it, window, cx| {
        it.close_folder(window, cx);
    });
    room.answer("ssh-yes");
    // That of the one that was shown stays, as there is always one.
    assert_eq!(room.states(), ["Draft", "No agent yet", "Draft"]);
    // New Chat stays there, though there are others without an agent.
    room.workspace
        .update_in(room.cx, |it, window, cx| it.new_agent_chat(window, cx));
    assert_eq!(room.shown_of(&all), 2);
    for process in &processes.0 {
        room.until_gone(*process);
    }
    let project = room.folder.0.join("work");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_folder(project, window, cx).unwrap();
        it.show_agents(window, cx);
    });
    room.click(CHATS[0]);
    assert_eq!(room.names().len(), 2);
    room.go_by(HALF_SECOND);
    room.click(FAKE);
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "say later");
}

#[gpui::test]
fn a_hidden_chat_at_work_does_not_have_the_window_drawn(cx: &mut TestAppContext) {
    let mut room = open_chat("line-draws", &[], cx);
    let all = room.chats(6);
    for it in &all[1..] {
        room.of(it, |room| {
            room.say_and_leave("hold");
            room.until(ChatState::Working);
        });
    }
    let chats = room.its_chats();
    let draws = |room: &mut Room| {
        room.cx.run_until_parked();
        chats.read_with(room.cx, |it, _| it.draws)
    };
    let news = |room: &mut Room, at: usize| {
        let chat = all[at].read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |_, cx| cx.notify());
    };
    let before = draws(&mut room);
    for at in (1..6).cycle().take(50) {
        news(&mut room, at);
        assert_eq!(draws(&mut room), before);
    }
    // As the one that is shown has it, and one whose state is another.
    news(&mut room, 0);
    let after = draws(&mut room);
    assert!(after > before);
    room.of(&all[3], |room| {
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| it.stop(cx));
        room.until(ChatState::Ready);
    });
    assert!(draws(&mut room) > after);
    assert_eq!(room.states()[2..5], ["Running", "Idle", "Running"]);
}

#[gpui::test]
fn the_one_that_is_shown_is_in_view_in_a_narrow_line(cx: &mut TestAppContext) {
    let mut room = open_chat("line-narrow", &[], cx);
    let all = room.chats(10);
    room.as_wide_as(px(220.0));
    for at in [9, 0, 5, 4, 9] {
        room.show(at);
        assert!(room.is_seen_whole(at), "{at}");
    }
    // New Chat stays where it is.
    let new = room.cx.debug_bounds(NEW).unwrap();
    let line = room.cx.debug_bounds(LINE).unwrap();
    assert!(line.size.width <= px(220.0) && new.right() <= line.right());
    // It is not in the head of the panel too.
    assert!(new.bottom() <= line.bottom());
    // The others are scrolled to, and the line stays there.
    let place = room.cx.debug_bounds("agent-chats").unwrap().center();
    room.cx.simulate_event(ScrollWheelEvent {
        position: place,
        delta: ScrollDelta::Lines(point(0.0, 200.0)),
        ..ScrollWheelEvent::default()
    });
    assert!(room.is_seen_whole(0) && !room.is_seen_whole(9));
    room.click(CHATS[0]);
    assert_eq!(room.shown_of(&all), 0);
    // Also when it gets less room.
    room.as_wide_as(px(600.0));
    room.show(3);
    assert!(room.is_seen_whole(3));
    room.as_wide_as(px(220.0));
    assert!(room.is_seen_whole(3));
}

#[gpui::test]
fn the_tree_keeps_what_is_folded_when_no_other_chat_was_shown(cx: &mut TestAppContext) {
    let mut room = open_chat("line-tree", &[], cx);
    let child = |id: &str| {
        json!({"sessionUpdate": "subagent_update", "sessionId": id, "title": id,
            "state": {"state": "running"}})
    };
    room.say(&format!("update {}\nin a {}", child("a"), child("b")));
    room.cx.dispatch_action(ShowAgentTree);
    room.go_by(HALF_SECOND);
    let tree = room.workspace.read_with(room.cx, |it, _| {
        it.agent_tree.as_ref().unwrap().upgrade().unwrap()
    });
    let placed = |room: &mut Room| {
        room.cx.run_until_parked();
        tree.read_with(room.cx, |it, _| it.placed().len())
    };
    assert_eq!(placed(&mut room), 2);
    room.click("agent-card-fold-0");
    assert_eq!(placed(&mut room), 1);
    // To the choice of an agent and back.
    room.click(NEW);
    room.click(CHATS[0]);
    assert_eq!(placed(&mut room), 1);
    room.click(NEW);
    room.show(0);
    room.show(0);
    assert_eq!(placed(&mut room), 1);
}

#[gpui::test]
fn nothing_is_left_of_a_chat_that_was_left(cx: &mut TestAppContext) {
    let mut room = open_chat("line-gone", &[], cx);
    let second = room.start_beside();
    let process = room.of(&second, |room| room.process());
    let chat = second.read_with(room.cx, |it, _| it.chat.downgrade());
    let panel = second.downgrade();
    drop(second);
    room.click(LEAVE);
    room.until_gone(process);
    // It is kept until its end is heard.
    let chats = room.its_chats();
    wait_until(&room.workspace, "its end", room.cx, &|cx| {
        chats.read_with(cx, |it, _| it.chats().count() == 1)
    });
    // What was drawn last keeps it too.
    room.is_drawn_now("agent-prompt");
    assert!(panel.upgrade().is_none() && chat.upgrade().is_none());
}
