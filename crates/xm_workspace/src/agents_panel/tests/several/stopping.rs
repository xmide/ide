//! Stop on a card of the tree, of the chat that is shown and of another (`agent_tree.rs`).

use super::tree::{CARDS, goes, some};
use super::*;
use crate::ShowAgentTree;
use crate::agent_tree::AgentTree;

const STOPS: [&str; 6] = [
    "agent-card-stop-0",
    "agent-card-stop-1",
    "agent-card-stop-2",
    "agent-card-stop-3",
    "agent-card-stop-4",
    "agent-card-stop-5",
];
const STOP: &str = "agent-card-stop-chat";
const SMALLER: &str = "agent-tree-smaller";

/// A line of a script, as [`goes`], of one that can be told to stop by itself.
pub(super) fn able(over: &str, id: &str, state: &str) -> String {
    let said = json!({"sessionUpdate": "subagent_update", "sessionId": id, "title": id,
        "capabilities": {"cancel": {}}, "state": {"state": state, "stopReason": "end_turn"}});
    format!("in {over} {said}\n")
}

impl Room<'_> {
    /// How the chat of this panel and its subagents go.
    pub(super) fn how(&mut self, panel: &Entity<AgentsPanel>) -> String {
        self.cx.run_until_parked();
        self.of(panel, |room| {
            room.chat(|it| {
                let its = it.subagents().iter().map(|it| it.state.0);
                let all = std::iter::once(it.own_state().0).chain(its);
                all.collect::<Vec<_>>().join(", ")
            })
            .unwrap()
        })
    }

    /// Whether that is drawn, and not only was (`is_drawn_now`): the cards grow with the window
    /// here, each as much as its column. They have come long ago then.
    fn has(&mut self, name: &'static str) -> bool {
        let mut right = |width: f32| {
            self.cx.simulate_resize(gpui::size(px(width), px(900.0)));
            self.cx.run_until_parked();
            self.cx.debug_bounds(name).map(|it| it.right())
        };
        let [first, second, _] = [1220.0, 1240.0, 1200.0].map(&mut right);
        self.go_by(HALF_SECOND);
        first != second
    }

    fn with_stop(&mut self) -> Vec<usize> {
        let all = 0..STOPS.len();
        all.filter(|at| self.has(STOPS[*at])).collect()
    }

    pub(super) fn works(&mut self, panel: &Entity<AgentsPanel>, script: &str) {
        self.of(panel, |room| {
            room.say_and_leave(&format!("{script}hold"));
            room.until(ChatState::Working);
        });
    }

    pub(super) fn until_there(&mut self, panel: &Entity<AgentsPanel>, count: usize) {
        let panel = panel.clone();
        wait_until(&self.workspace, "the subagents", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().unwrap().subagents().len()) == count
        });
        self.cx.run_until_parked();
    }

    /// What is said beside the pointer of Stop on the card at this place.
    fn how_to_stop(&mut self, tree: &Entity<AgentTree>, at: usize) -> Option<String> {
        self.cx.run_until_parked();
        tree.read_with(self.cx, |it, cx| it.how_to_stop(it.card_at_row(at), cx))
    }
}

#[gpui::test]
fn only_what_can_be_told_to_stop_has_stop_and_it_reaches_those_under_it(cx: &mut TestAppContext) {
    let mut room = open_chat("stop-one", &[], cx);
    let own = room.panel.clone();
    let script = able("fake-1", "a", "running")
        + &able("a", "b", "running")
        + &goes("a", "c", "running")
        + &able("c", "below", "running")
        + &able("a", "done", "idle")
        + &able("done", "deep", "running")
        + &goes("fake-1", "d", "running")
        + &able("fake-1", "e", "idle");
    room.does_in(&own, &script);
    let tree = room.open_the_tree();
    // Not one that cannot, nor one that has nothing to do. The chat has it for those that go on.
    assert_eq!(room.with_stop(), [0, 1, 3]);
    assert!(room.has(STOP));
    let how = "Stop this subagent. 4 under it may be at work: 3 can be told to stop too, and 1 may \
               go on. (Command .)";
    assert_eq!(room.how_to_stop(&tree, 0).as_deref(), Some(how));
    let how = "Stop this subagent. (Command .)";
    assert_eq!(room.how_to_stop(&tree, 1).as_deref(), Some(how));
    assert_eq!(room.how_to_stop(&tree, 2), None);
    // It is said why there is none, of one that would need it only.
    let why = |room: &mut Room, at: usize| {
        let whole = tree.read_with(room.cx, |it, cx| it.whole_of(at, cx));
        whole
            .state
            .contains("Its agent does not let it be stopped alone.")
    };
    let without: Vec<_> = (0..8).filter(|at| why(&mut room, *at)).collect();
    assert_eq!(without, [2, 6]);
    // The last of the column is out of view.
    assert_eq!(room.how_to_stop(&tree, 5).as_deref(), Some(how));
    // Told all the same, of one that is done or of a chat that was there before, it does nothing.
    let done = room.chat(|it| (it.number, it.subagents()[4].key));
    let (number, key) = done.unwrap();
    let chat = own.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.stop_of(number, Some(key), cx);
        it.stop_of(number + 1, None, cx);
    });
    let before = "Idle, Running, Running, Running, Running, Done, Running, Running, Done";
    assert_eq!(room.how(&own), before);
    room.click(STOPS[0]);
    let after = "Idle, Stopping, Stopping, Running, Stopping, Done, Stopping, Running, Done";
    assert_eq!(room.how(&own), after);
    // The card was not opened by that, and says nothing to stop it once more.
    assert!(room.with_stop().is_empty());
    let is_read = |it: &Workspace, cx: &App| it.is_subagent_read(cx);
    assert!(!room.workspace.read_with(room.cx, is_read));
    // Of the chat, what may go on still.
    room.click(STOP);
    assert_eq!(room.how(&own), after);
    assert!(room.has(STOP));
}

#[gpui::test]
fn stop_on_a_chat_is_for_that_chat_only(cx: &mut TestAppContext) {
    let mut room = open_chat("stop-chat", &[], cx);
    let all = room.chats(3);
    let a = able("fake-1", "a", "running");
    room.works(&all[0], &a);
    room.works(&all[1], &a);
    for panel in &all[..2] {
        room.until_there(panel, 1);
    }
    let tree = room.open_the_tree();
    // The third has nothing to stop.
    assert_eq!(room.with_stop(), [0, 1, 2, 3]);
    let how = "Stop this chat. 1 under it may be at work, and is told to stop too. (Command .)";
    assert_eq!(room.how_to_stop(&tree, 2).as_deref(), Some(how));
    room.click(STOPS[2]);
    assert_eq!(room.shown_of(&all), 0);
    assert_ne!(room.how(&all[1]), "Running, Running");
    room.of(&all[1], |room| room.until(ChatState::Ready));
    assert_eq!(room.how(&all[1]), "Idle, Stopping");
    assert_eq!(room.how(&all[0]), "Running, Running");
    // The same key of a subagent in the other.
    room.click(STOPS[1]);
    assert_eq!(room.how(&all[0]), "Running, Stopping");

    // One that asks: it is not asked any more.
    room.asks_in(&all[2]);
    room.go_by(HALF_SECOND);
    room.click(STOPS[4]);
    assert_eq!(room.asked_in(&all), [0, 0, 0]);
}

#[gpui::test]
fn stop_is_not_hit_by_mistake(cx: &mut TestAppContext) {
    let mut room = open_chat("stop-mistake", &[], cx);
    let own = room.panel.clone();
    room.does_in(&own, &able("fake-1", "a", "idle"));
    room.open_the_tree();
    // It just came, under the pointer.
    room.does_in(&own, &able("fake-1", "a", "running"));
    let position = room.cx.debug_bounds(STOPS[0]).unwrap().center();
    let none = Modifiers::default();
    room.cx.simulate_click(position, none);
    room.go_by(HALF_SECOND - Duration::from_millis(10));
    room.cx
        .simulate_mouse_down(position, MouseButton::Left, none);
    room.go_by(HALF_SECOND);
    room.cx.simulate_mouse_up(position, MouseButton::Left, none);
    assert_eq!(room.how(&own), "Idle, Running");
    // Nor by the second of two clicks.
    let twice = gpui::MouseDownEvent {
        position,
        click_count: 2,
        ..gpui::MouseDownEvent::default()
    };
    room.cx.simulate_event(twice);
    room.cx.simulate_event(gpui::MouseUpEvent {
        position,
        click_count: 2,
        ..gpui::MouseUpEvent::default()
    });
    assert_eq!(room.how(&own), "Idle, Running");
    // The cards moved: with more chats than one all are placed anew.
    let second = room.add_chat();
    room.start_in(&second, "fake");
    room.of(&second, |room| room.until(ChatState::Ready));
    let at = room.cx.debug_bounds(STOPS[1]).unwrap().center();
    room.cx.simulate_click(at, none);
    assert_eq!(room.how(&own), "Idle, Running");
    room.go_by(HALF_SECOND);
    // Away from what folds and from the name.
    let card = room.cx.debug_bounds(CARDS[0]).unwrap();
    let stop = room.cx.debug_bounds(STOPS[0]).unwrap();
    let fold = room.cx.debug_bounds("agent-card-fold-0").unwrap();
    assert!(stop.bottom() <= fold.top() && stop.left() > card.center().x);
    room.cx.simulate_click(at, none);
    assert_eq!(room.how(&own), "Idle, Stopping");
}

#[gpui::test]
fn the_key_stops_the_chosen_one_that_is_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("stop-key", &[], cx);
    let own = room.panel.clone();
    let ones: String = (0..9)
        .map(|at| able("fake-1", &format!("s{at}"), "running"))
        .collect();
    room.does_in(&own, &ones);
    let tree = room.open_the_tree();
    room.cx.dispatch_action(ShowAgentTree);
    room.go_by(HALF_SECOND);
    let stopping = |room: &mut Room| {
        let how = room.how(&own);
        let all = how.split(", ").skip(1).enumerate();
        all.filter(|it| it.1 == "Stopping")
            .map(|it| it.0)
            .collect::<Vec<_>>()
    };
    let key = |room: &mut Room, keys: &str| {
        room.cx.simulate_keystrokes(keys);
        room.cx.run_until_parked();
    };
    // In the smallest size, where no card has the button, it says so beside the pointer.
    let has_one = |room: &mut Room| {
        room.go_by(HALF_SECOND);
        !room.with_stop().is_empty() || room.has(STOP)
    };
    assert!(has_one(&mut room));
    room.click(SMALLER);
    assert!(!has_one(&mut room));
    room.click(SMALLER);
    assert!(!has_one(&mut room));
    let whole = tree.read_with(room.cx, |it, cx| it.whole_of(0, cx)).state;
    assert!(
        whole.ends_with("Stop this subagent. (Command .)"),
        "{whole}"
    );
    key(&mut room, "down .");
    assert!(stopping(&mut room).is_empty());
    key(&mut room, "cmd-.");
    assert_eq!(stopping(&mut room), [0]);
    // One that is held stops no other.
    let held = |room: &mut Room| {
        let keystroke = gpui::Keystroke::parse("cmd-.").unwrap();
        room.cx.simulate_event(KeyDownEvent {
            keystroke,
            is_held: true,
        });
    };
    key(&mut room, "right");
    held(&mut room);
    assert_eq!(stopping(&mut room), [0]);

    // Scrolled out of view it comes there first.
    key(&mut room, "cmd-0 cmd-= cmd-= home down down");
    room.go_by(HALF_SECOND);
    let chosen = tree.read_with(room.cx, |it, _| it.chosen.unwrap());
    let is_there = |room: &mut Room| tree.read_with(room.cx, |it, _| it.is_in_view(chosen));
    let place = room.cx.debug_bounds("agent-card-chat").unwrap().center();
    let far = gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-900.0)));
    room.cx.simulate_event(gpui::ScrollWheelEvent {
        position: place,
        delta: far,
        ..gpui::ScrollWheelEvent::default()
    });
    room.cx.run_until_parked();
    assert!(!is_there(&mut room));
    key(&mut room, "cmd-.");
    assert!(is_there(&mut room));
    assert_eq!(stopping(&mut room), [0]);
    key(&mut room, "cmd-.");
    assert_eq!(stopping(&mut room).len(), 2);
}

#[gpui::test]
fn what_is_chosen_by_itself_is_not_stopped_at_once(cx: &mut TestAppContext) {
    let mut room = open_chat("stop-led", &[], cx);
    let all = room.chats(2);
    for panel in &all {
        room.works(panel, "");
    }
    let tree = room.open_the_tree();
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("home");
    room.go_by(HALF_SECOND);
    // Another chat is shown, as by a click in the line or an agent that asks.
    room.show(1);
    assert_eq!(room.chosen_in(&tree), "1");
    // The cards can have been scrolled by that, under the pointer.
    let at = room.cx.debug_bounds(STOPS[0]).unwrap().center();
    room.cx.simulate_click(at, Modifiers::default());
    assert_eq!(room.how(&all[0]), "Running");
    tree.update(room.cx, |it, cx| it.press_stop(cx));
    assert_eq!(room.how(&all[1]), "Running");
    room.go_by(HALF_SECOND);
    tree.update(room.cx, |it, cx| it.press_stop(cx));
    room.of(&all[1], |room| room.until(ChatState::Ready));
    assert_eq!(room.how(&all[0]), "Running");
    // In place of one that is gone.
    room.show(0);
    room.go_by(HALF_SECOND);
    assert_eq!(room.chosen_in(&tree), "0");
    room.works(&all[1], &some());
    room.go_by(HALF_SECOND);
    let left = all[0].read_with(room.cx, |it, _| it.chat.clone());
    let chosen = |room: &mut Room| tree.read_with(room.cx, |it, _| it.chosen.unwrap());
    let before = chosen(&mut room);
    left.update(room.cx, |it, cx| it.leave(cx));
    room.cx.run_until_parked();
    assert!(chosen(&mut room) != before);
    tree.update(room.cx, |it, cx| it.press_stop(cx));
    assert!(room.how(&all[1]).starts_with("Running"));
    room.go_by(HALF_SECOND);
    tree.update(room.cx, |it, cx| it.press_stop(cx));
    assert!(!room.how(&all[1]).starts_with("Running"));
}

#[gpui::test]
fn stop_takes_no_click_as_the_cards_move_under_the_pointer(cx: &mut TestAppContext) {
    let mut room = open_chat("stop-moved", &[], cx);
    let all = room.chats(2);
    let own = &all[0];
    let script = able("fake-1", "a", "running")
        + &able("a", "b", "running")
        + &able("fake-1", "c", "running");
    room.works(own, &script);
    room.until_there(own, 3);
    room.works(&all[1], "");
    room.open_the_tree();
    room.go_by(HALF_SECOND);
    // A click where this is now. It is for it only after the half second.
    let tries = |room: &mut Room, stop: &'static str, how: &str| {
        let hit = |room: &mut Room| {
            room.cx.run_until_parked();
            let at = room.cx.debug_bounds(stop).unwrap().center();
            room.cx.simulate_click(at, Modifiers::default());
            room.how(own)
        };
        let before = room.how(own);
        assert_eq!(hit(room), before, "{stop}");
        room.go_by(HALF_SECOND);
        assert_eq!(hit(room), how, "{stop}");
    };
    // Zoom.
    room.click("agent-tree-larger");
    tries(&mut room, STOPS[2], "Running, Running, Stopping, Running");
    // What is under one is folded, and the next one comes up.
    room.go_by(HALF_SECOND);
    let below = room.cx.debug_bounds(STOPS[3]).unwrap();
    room.click("agent-card-fold-1");
    assert!(room.cx.debug_bounds(STOPS[3]).unwrap().top() < below.top());
    tries(&mut room, STOPS[3], "Running, Running, Stopping, Stopping");
    // The other chat goes, and this one is the only one.
    let other = all[1].read_with(room.cx, |it, _| it.chat.clone());
    other.update(room.cx, |it, cx| it.leave(cx));
    tries(&mut room, STOPS[0], "Running, Stopping, Stopping, Stopping");
}

#[gpui::test]
fn a_card_without_room_for_stop_has_its_name_and_the_key(cx: &mut TestAppContext) {
    let mut room = open_chat("stop-room", &[], cx);
    let own = room.panel.clone();
    let ids = ["a", "b", "c", "d", "e"];
    let over = std::iter::once("fake-1").chain(ids);
    let ones: String = over
        .zip(ids)
        .map(|it| able(it.0, it.1, "running"))
        .collect();
    room.does_in(&own, &ones);
    room.cx.simulate_resize(gpui::size(px(900.0), px(1400.0)));
    let tree = room.open_the_tree();
    for (at, card) in CARDS.iter().enumerate().take(5) {
        let card = room.cx.debug_bounds(card).unwrap();
        let states = [
            "agent-card-state-0",
            "agent-card-state-1",
            "agent-card-state-2",
            "agent-card-state-3",
            "agent-card-state-4",
        ];
        let state = room.cx.debug_bounds(states[at]).unwrap();
        let stop = room.cx.debug_bounds(STOPS[at]);
        // Before the state there is the name, on each.
        let end = stop.map_or(state.left(), |it| it.left());
        assert!(end - card.left() > px(50.0) && state.right() < card.right());
        let whole = tree.read_with(room.cx, |it, cx| it.whole_of(at, cx)).state;
        assert_eq!(whole.contains("(Command .)"), stop.is_none());
    }
    assert!(room.cx.debug_bounds(STOPS[0]).is_some());
    assert!(room.cx.debug_bounds(STOPS[4]).is_none());
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("end cmd-.");
    let after = "Idle, Running, Running, Running, Running, Stopping";
    assert_eq!(room.how(&own), after);
}

#[gpui::test]
fn the_key_is_not_for_the_tree_while_something_is_over_it(cx: &mut TestAppContext) {
    let mut room = open_chat("stop-over", &[], cx);
    let own = room.panel.clone();
    room.does_in(&own, &able("fake-1", "a", "running"));
    room.open_the_tree();
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("down");
    room.go_by(HALF_SECOND);
    room.cx.dispatch_action(crate::ToggleCommandPalette);
    room.cx.run_until_parked();
    let at = room.cx.debug_bounds(STOPS[0]).unwrap().center();
    room.cx.simulate_keystrokes("cmd-.");
    room.cx.simulate_click(at, Modifiers::default());
    assert_eq!(room.how(&own), "Idle, Running");
    // Closed by that click, the tree has the keyboard again.
    room.go_by(HALF_SECOND);
    room.cx.simulate_keystrokes("cmd-.");
    assert_eq!(room.how(&own), "Idle, Stopping");
}
