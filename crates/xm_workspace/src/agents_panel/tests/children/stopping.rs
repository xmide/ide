//! Stop reaches the subagents, and says no more than is known.

use super::*;

const STOP: &str = "agent-stop";
const STOP_ONE: &str = "agent-read-stop";

/// One that is at work and can be told to stop by itself.
fn stoppable(of: &str, id: &str) -> String {
    let said = json!({"title": id, "capabilities": {"cancel": {}},
        "state": {"state": "running"}});
    told(of, id, said)
}

fn stopped(id: &str) -> String {
    let state = json!({"state": {"state": "idle", "stopReason": "cancelled"}});
    told("fake-1", id, state)
}

impl Room<'_> {
    fn until_subagents(&mut self, expected: &[&str]) {
        for _ in 0..500 {
            self.cx.run_until_parked();
            if self.chat(|it| it.session().is_some()) == Some(true) && self.subagents() == expected
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{:?}", self.subagents());
    }

    fn can_stop_subagents(&mut self) -> bool {
        self.panel
            .read_with(self.cx, |it, cx| it.can_stop_subagents(cx))
    }

    fn can_stop_read(&mut self) -> bool {
        self.chat(Chat::can_stop_read).unwrap()
    }

    fn says(&mut self) -> Option<String> {
        self.chat(Chat::problem).flatten().map(|it| it.text)
    }
}

#[gpui::test]
fn stop_is_for_the_subagents_too_and_says_which_may_go_on(cx: &mut TestAppContext) {
    let mut room = open_chat("stopping-all", &[], cx);
    let script = [
        stoppable("fake-1", "a"),
        named("b", "b", "running"),
        told("fake-1", "c", json!({"title": "c"})),
        "stubborn\nhold\n".into(),
        // After the first Stop: what one still asks is not put before the user.
        "answer\n".into(),
        asks("b") + "hold\n",
        stopped("a") + "hold\n",
        stopped("b") + &stopped("c"),
    ];
    room.start_doing(&script.concat());
    room.until_subagents(&["a: Running", "b: Running", "c: Not known"]);
    assert!(!room.can_stop_subagents());
    // Not that it stopped before it did.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.stop(cx);
        let chat = it.chat().unwrap();
        assert!(chat.state() == ChatState::Stopping && chat.problem().is_none());
    });
    room.until(ChatState::Ready);
    room.until_subagents(&["a: Stopping", "b: Running", "c: Not known"]);
    let says = |who: &str, asks: &str| {
        let rest = format!("What {asks} is refused until you write again.");
        Some(format!("Stopped. {who} may still be at work. {rest}"))
    };
    assert_eq!(room.says(), says("3 subagents", "they ask"));
    assert!(room.can_stop_subagents() && room.waiting() == 0);
    room.click(STOP);
    room.until_subagents(&["a: Stopped", "b: Running", "c: Not known"]);
    assert_eq!(room.says(), says("2 subagents", "they ask"));
    assert_eq!(room.waiting(), 0);
    room.click(STOP);
    room.until_subagents(&["a: Stopped", "b: Stopped", "c: Stopped"]);
    assert_eq!(room.says().unwrap(), "Stopped.");
    assert!(!room.can_stop_subagents());

    // They are told to stop after the prompt was answered, and that is said then too.
    room.does(&stoppable("fake-1", "a"));
    assert_eq!(room.says(), None);
    assert!(room.can_stop_subagents());
    room.click(STOP);
    room.until_subagents(&["a: Stopping", "b: Stopped", "c: Stopped"]);
    assert_eq!(room.says(), says("1 subagent", "it asks"));
    // The user goes on.
    room.does(&asks("b"));
    assert_eq!((room.says(), room.waiting()), (None, 1));
}

#[gpui::test]
fn who_leaves_or_trusts_no_more_stops_the_subagents(cx: &mut TestAppContext) {
    let mut room = open_chat("stopping-left", &[], cx);
    room.does(&(stoppable("fake-1", "a") + &asks("a")));
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.leave(cx);
        assert!(it.left_nobody_at_work());
        it.start(room_agent(), Aim::New, cx);
    });
    room.until(ChatState::Ready);
    room.does(&(stoppable("fake-1", "a") + &asks("a")));
    assert_eq!(room.waiting(), 1);
    chat.update(room.cx, |it, cx| {
        let number = it.chat().unwrap().number;
        it.keep_if_trusted(number, &crate::AgentTrust::No, cx);
        let chat = it.chat().unwrap();
        assert!(chat.session().unwrap().was_stopped() && chat.waiting() == 0);
    });
}

fn room_agent() -> AgentKey {
    AgentKey {
        owner: "acme".into(),
        id: "fake".into(),
    }
}

#[gpui::test]
fn one_is_stopped_where_it_is_read_if_the_agent_allows_it(cx: &mut TestAppContext) {
    let mut room = open_chat("stopping-one", &[], cx);
    let script = [
        named("b", "b", "running"),
        stoppable("fake-1", "a"),
        stoppable("a", "c"),
    ];
    room.does(&script.concat());
    assert!(!room.can_stop_read());
    room.open_row(0);
    assert!(!room.can_stop_read() && !room.is_drawn(STOP_ONE));
    room.open_row(1);
    assert!(room.can_stop_read());
    room.click(STOP_ONE);
    let now = ["b: Running", "a: Stopping", "  c: Stopping"];
    assert_eq!(room.subagents(), now);
    assert!(!room.can_stop_read());
    // Nothing was said to the agent of the chat.
    assert_eq!((room.says(), room.can_stop_subagents()), (None, true));
    // One that has nothing to do has nothing to stop.
    room.cx.simulate_keystrokes("escape");
    room.does(&stopped("a"));
    room.open_row(1);
    assert!(!room.can_stop_read());
}

/// A click, the first or the second of two.
fn click_again(room: &mut Room, position: gpui::Point<Pixels>, click_count: usize) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    room.cx.simulate_event(gpui::MouseDownEvent {
        position,
        button,
        modifiers,
        click_count,
        first_mouse: false,
    });
    room.cx.simulate_event(gpui::MouseUpEvent {
        position,
        button,
        modifiers,
        click_count,
    });
    room.cx.run_until_parked();
}

#[gpui::test]
fn one_that_needed_the_user_does_not_after_stop(cx: &mut TestAppContext) {
    let mut room = open_chat("stopping-refused", &[], cx);
    let able = json!({"title": "a", "capabilities": {"cancel": {}},
        "state": {"state": "requires_action"}});
    let script = [
        told("fake-1", "a", able),
        named("b", "b", "requires_action"),
        asks("a"),
        asks("b"),
    ];
    room.does(&script.concat());
    assert_eq!(room.line(), "2 subagents, 2 need you");
    room.click(STOP);
    assert_eq!(room.subagents(), ["a: Stopping", "b: Refused"]);
    assert_eq!(room.line(), "2 subagents, 1 refused, 1 stopping");
    // Of a narrow panel's line nothing is cut off.
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(180.0));
        cx.notify();
    });
    let (line, states) = ("agent-subagents", "agent-subagents-running");
    assert!(room.card(states).right() < room.card(line).right());
    // The user goes on: that is so before the agent says anything.
    room.start_doing("hold");
    assert_eq!(room.subagents(), ["a: Needs you", "b: Needs you"]);
    room.click(STOP);
    room.until(ChatState::Ready);
    room.does(&(asks("a") + &asks("b")));
    assert_eq!(room.waiting(), 2);
}

#[gpui::test]
fn the_second_of_two_clicks_in_the_list_stops_nothing(cx: &mut TestAppContext) {
    let mut room = open_chat("stopping-twice", &[], cx);
    room.does(&stoppable("fake-1", "a"));
    room.open_row(0);
    let stop = room.cx.debug_bounds(STOP_ONE).unwrap();
    room.cx.simulate_keystrokes("escape");
    room.click(LINE);
    // The button comes where the row is.
    let row = room.cx.debug_bounds("agent-subagent-0").unwrap();
    let both = row.intersect(&stop);
    assert!(both.size.height > px(4.0) && both.size.width > px(4.0));
    click_again(&mut room, both.center(), 1);
    assert!(room.can_stop_read());
    click_again(&mut room, both.center(), 2);
    assert!(room.can_stop_read());
}

#[gpui::test]
fn another_click_for_stop_sends_nothing(cx: &mut TestAppContext) {
    let mut room = open_chat("stopping-send", &[], cx);
    room.start_doing(&(named("a", "a", "running") + "hold"));
    room.until_subagents(&["a: Running"]);
    room.click("agent-prompt");
    room.cx.simulate_input("a draft");
    room.cx.run_until_parked();
    let stop = room.cx.debug_bounds(STOP).unwrap().center();
    click_again(&mut room, stop, 1);
    room.until(ChatState::Ready);
    // Send is there now.
    assert!(room.cx.debug_bounds("agent-send").unwrap().contains(&stop));
    click_again(&mut room, stop, 1);
    assert_eq!(room.written(), "a draft");
    room.let_pass(Duration::from_millis(500));
    click_again(&mut room, stop, 1);
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "");
}

#[gpui::test]
fn what_the_agent_does_after_its_answer_can_be_stopped(cx: &mut TestAppContext) {
    let mut room = open_chat("stopping-after", &[], cx);
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "e", "title": "Write it",
        "status": "in_progress"});
    let more = format!("answer\nupdate {call}\n");
    // Without subagents it is only late.
    room.does(&more);
    assert!(!room.can_stop_subagents());
    let until = |room: &mut Room, is_so: &dyn Fn(&mut Room) -> bool| {
        for _ in 0..500 {
            room.cx.run_until_parked();
            if is_so(room) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("it does not come");
    };
    let done = named("a", "a", "idle");
    room.start_doing(&(done + "stubborn\n" + &more + "hold\nmore words\n"));
    until(&mut room, &|room| room.can_stop_subagents());
    assert_eq!(room.state(), Some(ChatState::Ready));
    assert_eq!(room.subagents(), ["a: Idle"]);
    room.click(STOP);
    assert!(!room.can_stop_subagents());
    // What it still says of that is not more of it.
    until(&mut room, &|room| {
        let entries = |it: &Chat| it.session().unwrap().conversation().entries().len();
        room.chat(entries) == Some(4)
    });
    assert!(!room.can_stop_subagents());
    // Nor is it so any more when the user goes on.
    room.start_doing(&more);
    until(&mut room, &|room| room.can_stop_subagents());
    room.does("nothing");
    assert!(!room.can_stop_subagents());
}

#[gpui::test]
fn what_is_asked_is_only_said_to_be_refused_if_it_is(cx: &mut TestAppContext) {
    let mut room = open_chat("stopping-itself", &[], cx);
    // The agent stops by itself, and its subagent goes on.
    room.does(&(named("b", "b", "running") + &asks("b") + "stop cancelled\n"));
    let says = "Stopped. 1 subagent may still be at work.";
    assert_eq!((room.says().as_deref(), room.waiting()), (Some(says), 1));
}
