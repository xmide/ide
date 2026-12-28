//! The chats with the keyboard, and what is said of two at work in one folder.

use super::*;
use crate::{
    ActivateNextTab, NewAgentChat, NewTab, NextAgentChat, PreviousAgentChat,
    ToggleSecondarySideDock,
};

const BESIDE: &str = "agent-beside";
const WAS: &str = "Another chat was at work in this folder when your last message was sent. Both can change the \
     same files.";

impl Room<'_> {
    fn with_keys(&mut self) {
        self.cx.update(|_, cx| {
            let context = Some(AgentsPanel::KEY_CONTEXT);
            cx.bind_keys([
                KeyBinding::new("ctrl-tab", ActivateNextTab, None),
                KeyBinding::new("cmd-n", NewTab, None),
                KeyBinding::new("cmd-n", NewAgentChat, context),
                KeyBinding::new("ctrl-tab", NextAgentChat, context),
                KeyBinding::new("ctrl-shift-tab", PreviousAgentChat, context),
            ]);
        });
        self.cx.run_until_parked();
    }

    /// Whether the keyboard is in the box of the chat that is shown.
    fn is_written_in(&mut self) -> bool {
        self.cx.run_until_parked();
        let panel = self.shown_panel();
        self.cx.update(|window, cx| {
            let prompt = panel.read(cx).prompt.clone();
            prompt.focus_handle(cx).is_focused(window)
        })
    }

    /// What the text of the tab in front says.
    fn front(&mut self) -> String {
        self.workspace.read_with(self.cx, |it, cx| {
            let editor = it.active_editor(cx).unwrap();
            editor.read(cx).buffer().text()
        })
    }

    /// What is said of others at work.
    fn beside(&mut self, panel: &Entity<AgentsPanel>) -> Option<String> {
        self.of(panel, |room| {
            room.chat(|it| it.beside().map(ToOwned::to_owned)).flatten()
        })
    }

    fn holds(&mut self, panel: &Entity<AgentsPanel>) {
        self.of(panel, |room| {
            room.say_and_leave("hold");
            room.until(ChatState::Working);
        });
    }

    fn starts_again(&mut self, panel: &Entity<AgentsPanel>) {
        self.of(panel, |room| {
            let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
            chat.update(room.cx, AgentChat::start_again);
            room.cx.run_until_parked();
            room.until(ChatState::Ready);
        });
    }

    fn stops(&mut self, panel: &Entity<AgentsPanel>) {
        self.of(panel, |room| {
            let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
            chat.update(room.cx, AgentChat::stop);
            room.until(ChatState::Ready);
        });
    }
}

#[gpui::test]
fn the_keyboard_goes_from_chat_to_chat_and_round(cx: &mut TestAppContext) {
    let mut room = open_chat("beside-keys", &[], cx);
    room.with_keys();
    let all = room.chats(3);
    room.click("agent-prompt");
    for (keys, at) in [
        ("ctrl-tab", 1),
        ("ctrl-tab", 2),
        ("ctrl-tab", 0),
        ("ctrl-shift-tab", 2),
        ("ctrl-shift-tab", 1),
    ] {
        room.keys(keys);
        assert_eq!((room.shown_of(&all), room.is_written_in()), (at, true));
    }
    // What is written stays where it is.
    room.cx.simulate_input("mine");
    room.keys("ctrl-tab");
    assert_eq!(room.of(&all[2], |room| room.written()), "");
    assert_eq!(room.of(&all[1], |room| room.written()), "mine");
    // An Enter that is down is of what it was pressed in, as the command palette.
    room.cx.simulate_input("hold");
    room.keys("enter");
    room.cx.dispatch_action(PreviousAgentChat);
    room.keys("enter");
    assert_eq!(room.shown_of(&all), 1);
    assert_eq!(room.of(&all[1], |room| room.written()), "mine");
    // What is asked takes no key for half a second.
    room.asks_in(&all[0]);
    room.keys("ctrl-shift-tab down enter");
    assert_eq!(room.asked_in(&all), [1, 0, 0]);
    room.go_by(HALF_SECOND);
    room.keys("down enter");
    room.of(&all[0], |room| room.until(ChatState::Ready));
}

#[gpui::test]
fn a_chat_is_gone_to_and_started_from_the_editor(cx: &mut TestAppContext) {
    let mut room = open_chat("beside-editor", &[], cx);
    room.with_keys();
    for name in ["b.txt", "a.txt"] {
        let file = room.folder.0.join("work").join(name);
        std::fs::write(&file, name).unwrap();
        room.workspace
            .update_in(room.cx, |it, window, cx| it.open_file(file, window, cx));
    }
    let own = room.panel.clone();
    // With one chat there is no other to go to, and the key is what it is elsewhere.
    room.click("agent-prompt");
    assert_eq!(room.front(), "a.txt");
    room.keys("ctrl-tab");
    assert_eq!(room.front(), "");
    let is_there = |room: &mut Room, action: &dyn gpui::Action| {
        room.cx.run_until_parked();
        room.cx
            .update(|window, cx| window.is_action_available(action, cx))
    };
    assert!(!is_there(&mut room, &NextAgentChat));
    // The place for another is made once.
    room.click("agent-prompt");
    room.keys("cmd-n cmd-n");
    assert_eq!(room.names(), ["The fake", "New Chat"]);
    assert!(is_there(&mut room, &PreviousAgentChat));
    // With several the key is for them, also where there is no box.
    room.keys("ctrl-tab");
    assert_eq!((room.names().len(), room.front().as_str()), (1, ""));
    room.keys("cmd-n");
    room.go_by(HALF_SECOND);
    room.click("agent-acme-fake");
    let all = [own, room.shown_panel()];
    room.of(&all[1], |room| room.until(ChatState::Ready));

    // From the editor, also with the side bar closed.
    room.workspace.update_in(room.cx, |it, window, cx| {
        let editor = it.active_editor(cx).unwrap();
        window.focus(&editor.focus_handle(cx));
    });
    room.cx.dispatch_action(ToggleSecondarySideDock);
    assert!(!room.is_drawn_now("agent-prompt"));
    room.keys("ctrl-tab");
    assert_eq!((room.front().as_str(), room.shown_of(&all)), ("b.txt", 1));
    room.cx.dispatch_action(NextAgentChat);
    assert_eq!((room.shown_of(&all), room.is_written_in()), (0, true));
    assert!(room.is_drawn_now("agent-prompt"));
}

#[gpui::test]
fn the_panel_in_a_window_of_its_own_has_them_there(cx: &mut TestAppContext) {
    let mut room = open_chat("beside-own-window", &[], cx);
    room.with_keys();
    let all = room.chats(2);
    room.click("secondary-dock-pop-out");
    let main = room.cx.window_handle();
    let own = room.cx.windows().into_iter().find(|it| *it != main);
    let own = own.unwrap();
    let mut there = VisualTestContext::from_window(own, room.cx);
    let has = |at: usize, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        let prompt = all[at].read_with(cx, |it, _| it.prompt.clone());
        cx.update(|window, cx| prompt.focus_handle(cx).is_focused(window))
    };
    let prompt = there.debug_bounds("agent-prompt").unwrap().center();
    there.simulate_click(prompt, Modifiers::default());
    for (keys, at) in [("ctrl-tab", 1), ("ctrl-shift-tab", 0)] {
        there.simulate_keystrokes(keys);
        assert!(has(at, &mut there), "{keys}");
    }
    there.simulate_keystrokes("cmd-n");
    assert_eq!(room.names().len(), 3);
    // From the window of the folder too, and the keyboard goes there.
    room.show(0);
    room.cx.update(|window, _| window.activate_window());
    let before = room.cx.update(|window, cx| window.focused(cx));
    room.cx.dispatch_action(NextAgentChat);
    assert!(has(1, &mut there));
    assert!(room.cx.update(|window, cx| window.focused(cx)) == before);
    assert!(room.cx.update(|_, cx| cx.active_window()) == Some(own));
}

#[gpui::test]
fn two_at_work_in_one_folder_are_told_of_once(cx: &mut TestAppContext) {
    let mut room = open_chat("beside-two", &[], cx);
    let all = room.chats(3);
    room.holds(&all[0]);
    assert_eq!(room.beside(&all[0]), None);
    room.show(1);
    assert!(!room.is_drawn_now(BESIDE));
    room.holds(&all[1]);
    assert_eq!(room.beside(&all[1]).as_deref(), Some(WAS));
    assert!(room.is_drawn_now(BESIDE));
    // Only there, and nothing else is said or asked.
    assert_eq!(room.beside(&all[0]), None);
    assert_eq!((room.count_on_tab(), room.status()), (None, None));
    assert_eq!(room.states(), ["Running", "Running", "Idle"]);
    // The third has not been told of either.
    room.holds(&all[2]);
    let two = "2 other chats were at work in this folder when your last message was sent. All can \
               change the same files.";
    assert_eq!(room.beside(&all[2]).as_deref(), Some(two));

    // Not again of the same two, whichever is the second, and it goes with the next prompt.
    room.stops(&all[1]);
    assert!(room.beside(&all[1]).is_some());
    room.holds(&all[1]);
    assert_eq!(room.beside(&all[1]), None);
    assert!(!room.is_drawn_now(BESIDE));
    room.stops(&all[0]);
    room.holds(&all[0]);
    assert_eq!(room.beside(&all[0]), None);
    // Another chat in the same place is another.
    room.starts_again(&all[2]);
    room.holds(&all[2]);
    assert_eq!(room.beside(&all[2]).as_deref(), Some(two));
    // Also when it is the one that was at work before.
    room.stops(&all[1]);
    room.starts_again(&all[0]);
    room.holds(&all[0]);
    room.holds(&all[1]);
    assert_eq!(room.beside(&all[1]).as_deref(), Some(WAS));
    // And when the others told of the one before it.
    room.starts_again(&all[0]);
    room.holds(&all[0]);
    assert_eq!(room.beside(&all[0]).as_deref(), Some(two));
}

#[gpui::test]
fn only_one_that_is_at_work_is_told_of(cx: &mut TestAppContext) {
    let mut room = open_chat("beside-work", &[], cx);
    let all = room.chats(2);
    // Neither one that waits for a prompt, nor its own subagents.
    let child = |state: &str| {
        let said = json!({"sessionUpdate": "subagent_update", "sessionId": "a", "title": "a",
            "state": {"state": state, "stopReason": "end_turn"}});
        format!("update {said}")
    };
    for script in [child("running"), "hello".into()] {
        room.of(&all[0], |room| {
            room.say_and_leave(&script);
            room.until(ChatState::Ready);
        });
        assert_eq!(room.beside(&all[0]), None);
    }
    // Subagents are at work for their chat, also when its prompt was answered.
    room.holds(&all[1]);
    assert_eq!(room.beside(&all[1]).as_deref(), Some(WAS));
}

#[gpui::test]
fn a_chat_of_another_window_on_the_folder_is_told_of(cx: &mut TestAppContext) {
    let mut room = open_chat("beside-window", &[], cx);
    let own = room.panel.clone();
    let (folder, key) = (room.work(), agent("fake", &[]).key);
    let another = folder.with_file_name("another");
    std::fs::create_dir(&another).unwrap();
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    let real = RealFolder::of(&another).unwrap();
    trusted.trust(&real, &TrustOfRun::default()).unwrap();
    let mut other = room.cx.cx.clone();
    let (workspace, other) = crate::tests::open_workspace(&mut other);
    let start = |folder: &std::path::Path, other: &mut VisualTestContext| {
        workspace.update_in(other, |it, window, cx| {
            it.open_folder(folder, window, cx).unwrap();
        });
        let chat = other.update(|_, cx| cx.new(|cx| AgentChat::new(workspace.downgrade(), cx)));
        chat.update(other, |it, cx| it.start(key.clone(), Aim::New, cx));
        chat
    };
    let until = |chat: &Entity<AgentChat>, state, other: &mut VisualTestContext| {
        wait_until(&workspace, "the other window", other, &|cx| {
            chat.read_with(cx, |it, _| it.chat().map(Chat::state)) == Some(state)
        });
    };
    let hold = |chat: &Entity<AgentChat>, other: &mut VisualTestContext| {
        until(chat, ChatState::Ready, other);
        let content = vec![Content::Text("hold".into())];
        chat.update(other, |it, cx| it.send(content, cx)).detach();
        until(chat, ChatState::Working, other);
    };
    // What works in another folder is not told of.
    let elsewhere = start(&another, other);
    hold(&elsewhere, other);
    room.holds(&own);
    assert_eq!(room.beside(&own), None);
    room.stops(&own);
    let chat = start(&folder, other);
    hold(&chat, other);
    room.holds(&own);
    let said = room.beside(&own).unwrap();
    assert!(said.starts_with("A chat in another window was at work"));
}
