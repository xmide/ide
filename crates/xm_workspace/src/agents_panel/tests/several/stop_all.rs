//! New Chat and Stop All over the tree (`agent_tree/stop_all.rs`).

use super::stopping::able;
use super::tree::goes;
use super::*;
use crate::agent_tree::AgentTree;
use crate::{StopAllAgents, ToggleSecondarySideDock, ToggleSideDock};

const STOP_ALL: &str = "agent-tree-stop-all";
const NEW: &str = "agent-tree-new-chat";
const FAKE: &str = "agent-acme-fake";
const BACK: &str = "What waited was not sent: it is in the box again.";

impl Room<'_> {
    /// What is said beside the pointer of Stop All. It is there only with that.
    fn how_to_stop_all(&mut self, tree: &Entity<AgentTree>) -> Option<String> {
        self.cx.run_until_parked();
        tree.read_with(self.cx, |it, cx| it.how_to_stop_all(cx))
    }

    fn middle_of(&mut self, name: &'static str) -> gpui::Point<gpui::Pixels> {
        self.cx.run_until_parked();
        self.cx.debug_bounds(name).unwrap().center()
    }

    fn hits(&mut self, at: gpui::Point<gpui::Pixels>, click_count: usize) {
        self.cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            click_count,
            ..gpui::MouseDownEvent::default()
        });
        self.cx.simulate_event(gpui::MouseUpEvent {
            position: at,
            click_count,
            ..gpui::MouseUpEvent::default()
        });
        self.cx.run_until_parked();
    }

    fn all_go(&mut self, all: &[Entity<AgentsPanel>]) -> Vec<String> {
        all.iter().map(|it| self.how(it)).collect()
    }

    /// Seen at once, and not by waiting for an answer that does not come.
    fn assert_none_was_left_out(&mut self, all: &[Entity<AgentsPanel>]) {
        let how = self.all_go(all);
        let is_left = |it: &String| it.starts_with("Running") || it.starts_with("Needs you");
        assert!(!how.iter().any(is_left), "{how:?}");
    }

    fn until_answered(&mut self, panel: &Entity<AgentsPanel>) {
        self.of(panel, |room| room.until(ChatState::Ready));
    }
}

#[gpui::test]
fn stop_all_stops_each_chat_with_its_subagents(cx: &mut TestAppContext) {
    let mut room = open_chat("all-stop", &[], cx);
    let all = room.chats(4);
    let tree = room.open_the_tree();
    // Nothing is at work, and a click in its place does nothing. New Chat has its place already.
    assert_eq!(room.how_to_stop_all(&tree), None);
    assert!(room.cx.debug_bounds(STOP_ALL).is_none());
    let new = room.middle_of(NEW);

    let script = able("fake-1", "a", "running") + &goes("a", "b", "running");
    room.works(&all[0], &script);
    room.until_there(&all[0], 2);
    let how = "Stop 1 chat and 1 subagent. 1 other cannot be told to stop, and may go on.";
    assert_eq!(room.how_to_stop_all(&tree).as_deref(), Some(how));
    // Its prompt was answered, and its subagent goes on.
    room.does_in(&all[1], &able("fake-1", "a", "running"));
    // One that asks is at work too.
    room.asks_in(&all[2]);
    let how = "Stop 3 chats and 2 subagents. 1 other cannot be told to stop, and may go on.";
    assert_eq!(room.how_to_stop_all(&tree).as_deref(), Some(how));
    assert_eq!(room.middle_of(NEW), new);
    let before = [
        "Running, Running, Running",
        "Idle, Running",
        "Needs you",
        "Idle",
    ];
    assert_eq!(room.all_go(&all), before);
    room.go_by(HALF_SECOND);
    room.click(STOP_ALL);
    room.assert_none_was_left_out(&all);
    room.until_answered(&all[0]);
    room.until_answered(&all[2]);
    assert_eq!(room.asked_in(&all), [0; 4]);
    let after = ["Idle, Stopping, Running", "Idle, Stopping", "Idle", "Idle"];
    assert_eq!(room.all_go(&all), after);
    // As each chat says it itself, those that may go on have it there still, and no others.
    let says = |it: &Chat| it.problem().map(|it| it.text.to_string());
    let said: Vec<_> = all
        .iter()
        .map(|it| room.of(it, |room| room.chat(says).unwrap()))
        .collect();
    assert!(
        said[0]
            .as_ref()
            .unwrap()
            .starts_with("Stopped. 2 subagents may")
    );
    assert_eq!(said[2].as_deref(), Some("Stopped."));
    let how = room.how_to_stop_all(&tree).unwrap();
    assert!(how.starts_with("Stop 2 chats and "), "{how}");
    // Nothing was opened or shown by that.
    assert_eq!(room.shown_of(&all), 0);
    assert_eq!(room.middle_of(NEW), new);
}

#[gpui::test]
fn stop_all_is_for_what_was_at_work_when_it_was_hit(cx: &mut TestAppContext) {
    let mut room = open_chat("all-mistake", &[], cx);
    let all = room.chats(3);
    let tree = room.open_the_tree();
    room.works(&all[0], "");
    let mut at = room.middle_of(STOP_ALL);
    // It just came, also if it is let go of later.
    room.hits(at, 1);
    room.go_by(HALF_SECOND - Duration::from_millis(10));
    let none = Modifiers::default();
    room.cx.simulate_mouse_down(at, MouseButton::Left, none);
    room.go_by(HALF_SECOND);
    room.cx.simulate_mouse_up(at, MouseButton::Left, none);
    assert_eq!(room.how(&all[0]), "Running");
    // Nor by the second of two clicks.
    room.hits(at, 2);
    assert_eq!(room.how(&all[0]), "Running");
    // It comes to another place, under the pointer.
    room.cx.dispatch_action(ToggleSideDock);
    let before = std::mem::replace(&mut at, room.middle_of(STOP_ALL));
    assert_ne!(before, at);
    room.hits(at, 1);
    assert_eq!(room.how(&all[0]), "Running");
    room.go_by(HALF_SECOND);

    // Another begins as it is hit, and again a little later: a click that was for the first.
    room.works(&all[1], "");
    assert_eq!(room.all_go(&all), ["Running", "Running", "Idle"]);
    room.hits(at, 1);
    room.until_answered(&all[0]);
    room.hits(at, 1);
    assert_eq!(room.all_go(&all), ["Idle", "Running", "Idle"]);
    assert!(room.how_to_stop_all(&tree).is_some());
    room.go_by(HALF_SECOND);
    room.hits(at, 1);
    room.until_answered(&all[1]);
    assert_eq!(room.how_to_stop_all(&tree), None);
    // It is gone: what comes to be at work now is not stopped by a click where it was.
    room.hits(at, 1);
    room.works(&all[2], "");
    assert_eq!(room.how(&all[2]), "Running");
}

/// As the counts get another line, or the cards another size: who hits it then means it.
#[gpui::test]
fn stop_all_is_not_lost_when_only_what_is_under_it_moves(cx: &mut TestAppContext) {
    let mut room = open_chat("all-moves", &[], cx);
    let all = room.chats(2);
    room.open_the_tree();
    room.works(&all[0], "");
    room.go_by(HALF_SECOND);
    let at = room.middle_of(STOP_ALL);
    room.click("agent-tree-smaller");
    assert_eq!(room.middle_of(STOP_ALL), at);
    room.hits(at, 1);
    assert_ne!(room.how(&all[0]), "Running");
}

#[gpui::test]
fn what_waits_does_not_begin_work_again_after_stop_all(cx: &mut TestAppContext) {
    let mut room = open_chat("all-waits", &[], cx);
    let all = room.chats(3);
    // One that says it was stopped, and one that was done, or says no more than that. The third
    // has nothing to send.
    for (at, script) in ["", "stubborn\nhold\nstop end_turn\n"]
        .into_iter()
        .enumerate()
    {
        room.works(&all[at], script);
        room.show(at);
        let prompt = all[at].read_with(room.cx, |it, _| it.prompt.clone());
        room.cx
            .update(|window, cx| window.focus(&prompt.focus_handle(cx)));
        room.of(&all[at], |room| {
            room.say_meanwhile("say more");
            assert_eq!(room.kept(), ("say more".into(), String::new()));
        });
    }
    room.works(&all[2], "");
    room.open_the_tree();
    room.click(STOP_ALL);
    for (at, panel) in all.iter().enumerate() {
        room.until_answered(panel);
        room.go_by(HALF_SECOND * 10);
        room.of(panel, |room| {
            assert_eq!(room.chat(Chat::state), Some(ChatState::Ready));
            let (text, why) = match at {
                2 => ("", None),
                _ => ("say more", Some(BACK.to_owned())),
            };
            assert_eq!(room.kept(), (String::new(), text.into()));
            let said = room.panel.read_with(room.cx, |it, cx| it.unsaved_shown(cx));
            assert_eq!(said.1, why);
        });
    }
}

#[gpui::test]
fn the_command_stops_all_without_the_tree(cx: &mut TestAppContext) {
    let mut room = open_chat("all-command", &[], cx);
    let all = room.chats(3);
    let can = |room: &mut Room| {
        room.cx.run_until_parked();
        room.cx
            .update(|window, cx| window.is_action_available(&StopAllAgents, cx))
    };
    assert!(!can(&mut room));
    room.works(&all[1], "");
    room.does_in(&all[2], &able("fake-1", "a", "running"));
    assert!(can(&mut room));
    room.cx.dispatch_action(StopAllAgents);
    room.assert_none_was_left_out(&all);
    room.until_answered(&all[1]);
    assert_eq!(room.all_go(&all), ["Idle", "Idle", "Idle, Stopping"]);
    // Its subagent may go on.
    assert!(can(&mut room));
}

#[gpui::test]
fn new_chat_over_the_tree_leaves_all_as_it_is(cx: &mut TestAppContext) {
    let mut room = open_chat("all-new", &[], cx);
    let all = room.chats(2);
    room.works(&all[0], "");
    let tree = room.open_the_tree();
    room.click(NEW);
    // The choice is in the panel, and the tree is there with what it had.
    assert!(room.is_drawn_now(FAKE));
    assert_eq!(room.names().len(), 3);
    assert_eq!(room.all_go(&all), ["Running", "Idle"]);
    assert_eq!(room.placed_in(&tree), ["0", "1"]);
    let front = |it: &Workspace, cx: &App| it.area.pane.read(cx).active_title().cloned();
    let front = room.workspace.read_with(room.cx, front);
    assert_eq!(front.unwrap(), "Agent Tree");
    // Once more it is the same choice.
    room.click(NEW);
    assert_eq!(room.names().len(), 3);
    // With the panel hidden it is shown.
    let hide = |room: &mut Room| {
        room.cx.dispatch_action(ToggleSecondarySideDock);
        assert!(!room.is_drawn_now(FAKE));
    };
    hide(&mut room);
    room.click(NEW);
    assert!(room.is_drawn_now(FAKE));

    // Without a chat the tab has it too.
    for panel in &all {
        let chat = panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| it.leave(cx));
    }
    hide(&mut room);
    assert!(room.is_drawn("agent-tree-none"));
    room.click(NEW);
    assert!(room.is_drawn_now(FAKE));
}
