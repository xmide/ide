//! The tree of several chats (`agent_tree.rs`). Their agents use the same names for sessions.

use super::*;
use crate::ShowAgentTree;
use crate::agent_tree::AgentTree;

const NEW: &str = "agent-new-chat";
const ASKING: &str = "agent-tree-asking";
const FOLD_ALL: &str = "agent-tree-fold-all";
const FAKE: &str = "agent-acme-fake";
pub(super) const CARDS: [&str; 7] = [
    "agent-card-0",
    "agent-card-1",
    "agent-card-2",
    "agent-card-3",
    "agent-card-4",
    "agent-card-5",
    "agent-card-6",
];

/// A line of a script: the session `over` says how its subagent `id` goes.
pub(super) fn goes(over: &str, id: &str, state: &str) -> String {
    let state = json!({"state": state, "stopReason": "end_turn"});
    let said = json!({"sessionUpdate": "subagent_update", "sessionId": id, "title": id,
        "state": state});
    format!("in {over} {said}\n")
}

/// a with b under it, and c.
pub(super) fn some() -> String {
    goes("fake-1", "a", "running") + &goes("a", "b", "running") + &goes("fake-1", "c", "idle")
}

impl Room<'_> {
    pub(super) fn does_in(&mut self, panel: &Entity<AgentsPanel>, script: &str) {
        self.of(panel, |room| {
            room.say_and_leave(script.trim_end());
            room.until(ChatState::Ready);
        });
    }

    /// The tab with the tree, whose cards take a click.
    pub(super) fn open_the_tree(&mut self) -> Entity<AgentTree> {
        self.cx.dispatch_action(ShowAgentTree);
        self.go_by(HALF_SECOND);
        let tree = self
            .workspace
            .read_with(self.cx, |it, _| it.agent_tree.clone());
        tree.unwrap().upgrade().unwrap()
    }

    /// What is in each column, from the top: a chat by its place, and a subagent as its chat calls
    /// it, after the place of that.
    pub(super) fn placed_in(&mut self, tree: &Entity<AgentTree>) -> Vec<String> {
        self.cx.run_until_parked();
        let columns = tree.read_with(self.cx, |it, cx| it.columns_of(cx));
        let chats = self.workspace.read_with(self.cx, |it, cx| {
            let all = it.all_agent_chats(cx).cloned();
            all.filter(|it| it.read(cx).chat().is_some())
                .collect::<Vec<_>>()
        });
        let name = |(at, key): &(usize, Option<_>)| match key {
            None => at.to_string(),
            Some(key) => {
                let name = |it: &AgentChat| it.chat().unwrap().name_of(*key).text;
                format!("{at}{}", chats[*at].read_with(self.cx, |it, _| name(it)))
            }
        };
        let columns = columns.iter().map(|it| it.iter().map(name));
        columns.map(|it| it.collect::<Vec<_>>().join(" ")).collect()
    }

    /// The chosen card, as in [`Self::placed_in`].
    pub(super) fn chosen_in(&mut self, tree: &Entity<AgentTree>) -> String {
        self.cx.run_until_parked();
        let (at, name) = tree.read_with(self.cx, |it, cx| it.chosen_one(cx)).unwrap();
        format!("{at}{name}")
    }

    /// How many the filter does not show.
    fn left_out_of(&mut self, tree: &Entity<AgentTree>) -> Option<usize> {
        self.cx.run_until_parked();
        tree.read_with(self.cx, |it, _| it.left_out())
    }

    /// How many there are, in words.
    fn said_over(&mut self, tree: &Entity<AgentTree>) -> String {
        self.cx.run_until_parked();
        tree.read_with(self.cx, |it, cx| it.how_many(cx))
    }

    fn cards(&mut self, count: usize) -> Vec<gpui::Bounds<Pixels>> {
        self.cx.run_until_parked();
        let bounds = |it: &&'static str| self.cx.debug_bounds(it).unwrap();
        CARDS[..count].iter().map(bounds).collect()
    }

    /// How many need the user: what the tree, the tab and the status bar say.
    fn who_needs(&mut self, tree: &Entity<AgentTree>) -> (usize, Option<usize>, Option<String>) {
        self.cx.run_until_parked();
        let count = tree.read_with(self.cx, |it, cx| it.asking(cx));
        (count, self.count_on_tab(), self.status())
    }
}

#[gpui::test]
fn each_chat_is_a_card_with_its_subagents_under_it(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-all", &[], cx);
    let first = room.panel.clone();
    room.does_in(&first, &some());
    let tree = room.open_the_tree();
    // One chat is over the columns, as always.
    assert!(room.is_drawn("agent-card-chat"));
    assert_eq!(room.placed_in(&tree), ["0a 0b", "0c"]);
    assert_eq!(room.said_over(&tree), "3 subagents");
    // One that has no agent yet is none.
    room.click(NEW);
    assert_eq!(room.placed_in(&tree), ["0a 0b", "0c"]);
    room.go_by(HALF_SECOND);
    room.click(FAKE);
    let second = room.shown_panel();
    room.of(&second, |room| room.until(ChatState::Ready));
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 0c", "1"]);
    assert_eq!(room.said_over(&tree), "2 chats, 3 subagents");
    assert_eq!(room.chosen_in(&tree), "1");
    // Both have a subagent with the same name, and the same key here.
    room.does_in(&second, &goes("fake-1", "a", "running"));
    let third = room.add_chat();
    room.start_in(&third, "fake");
    room.of(&third, |room| room.until(ChatState::Ready));
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 0c", "1 1a 2"]);
    let before = room.cards(4);
    // What comes under the last one, or goes, moves nothing of the others.
    room.does_in(&third, &some());
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 0c", "1 1a 2 2a 2b 2c"]);
    assert_eq!(room.cards(4), before);
    // They are called as in the line, with their agent under that.
    let whole = |room: &mut Room, at: usize| {
        let whole = tree.read_with(room.cx, |it, cx| it.whole_of(at, cx));
        (whole.name.text.to_string(), whole.state)
    };
    let title = json!({"sessionUpdate": "session_info_update", "title": "Read the files"});
    room.does_in(&first, &format!("update {title}"));
    assert_eq!(room.names()[0], "Read the files");
    let state = "Idle. Chat with The fake.";
    assert_eq!(whole(&mut room, 0), ("Read the files".into(), state.into()));

    // Those of the first go with it, and the others stay where they are.
    room.of(&first, |room| {
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| it.leave(cx));
    });
    assert_eq!(room.placed_in(&tree), ["", "0 0a 1 1a 1b 1c"]);
    room.of(&second, |room| {
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| it.leave(cx));
    });
    assert!(room.is_drawn("agent-card-chat"));
    assert_eq!(room.placed_in(&tree), ["0a 0b", "0c"]);
}

#[gpui::test]
fn a_card_shows_its_chat_and_the_one_that_is_shown_is_chosen(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-shows", &[], cx);
    let all = room.chats(3);
    room.does_in(&all[0], &some());
    room.does_in(&all[1], &some());
    let tree = room.open_the_tree();
    let is_read = |room: &mut Room| {
        room.workspace
            .read_with(room.cx, |it, cx| it.is_subagent_read(cx))
    };
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 0c 2", "1 1a 1b 1c"]);
    // A subagent of one that is not shown.
    room.click(CARDS[5]);
    assert_eq!((room.shown_of(&all), is_read(&mut room)), (1, true));
    assert_eq!(room.chosen_in(&tree), "1a");
    // And a chat: its box has the keyboard.
    room.go_by(HALF_SECOND);
    room.click(CARDS[0]);
    assert_eq!((room.shown_of(&all), is_read(&mut room)), (0, false));
    room.cx.simulate_input("x");
    assert_eq!(room.written(), "x");
    // The line has the chat chosen, or what is read of it.
    room.show(1);
    assert_eq!(room.chosen_in(&tree), "1a");
    room.show(2);
    assert_eq!(room.chosen_in(&tree), "2");
    // One of its that is chosen stays so.
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("home down down");
    assert_eq!(room.chosen_in(&tree), "0b");
    // Also with news of another chat, and when its own is shown.
    room.does_in(&all[1], "fail no");
    assert_eq!(room.states()[1], "Failed");
    assert_eq!(room.chosen_in(&tree), "0b");
    room.show(0);
    assert_eq!(room.chosen_in(&tree), "0b");

    // What a chat asks is not seen while a subagent is read: it comes before that of the others.
    room.show(1);
    for panel in &all[..2] {
        room.asks_in(panel);
    }
    // The tab leads to the others though the subagent stays.
    for shown in [0, 1] {
        room.click("dock-tab-agents");
        assert_eq!(room.shown_of(&all), shown);
    }
    room.click(STATUS);
    assert_eq!(room.shown_of(&all), 1);
    assert!(!is_read(&mut room));
}

#[gpui::test]
fn the_keyboard_goes_through_all_of_them(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-keys", &[], cx);
    let all = room.chats(3);
    room.does_in(&all[0], &some());
    room.does_in(&all[1], &some());
    let tree = room.open_the_tree();
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 0c 2", "1 1a 1b 1c"]);
    room.cx.dispatch_action(ShowAgentTree);
    for (key, chosen) in [
        ("home", "0"),
        // There is nothing over it.
        ("up", "0"),
        ("left", "0"),
        ("pageup", "0"),
        ("down", "0a"),
        ("right", "1a"),
        ("left", "1"),
        ("left", "0"),
        ("right", "1"),
        ("pagedown", "1c"),
        ("left", "1"),
        ("end", "2"),
        ("up", "0c"),
        ("pageup", "0"),
    ] {
        room.cx.simulate_keystrokes(key);
        assert_eq!(room.chosen_in(&tree), chosen, "{key}");
    }
    // Enter goes there as a click does.
    room.cx.simulate_keystrokes("end enter");
    assert_eq!(room.shown_of(&all), 2);
}

#[gpui::test]
fn counts_the_filter_and_folding_are_over_all_and_stay(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-counts", &[], cx);
    let all = room.chats(3);
    room.does_in(&all[0], &some());
    room.does_in(&all[1], &some());
    let tree = room.open_the_tree();
    assert_eq!(room.said_over(&tree), "3 chats, 6 subagents");
    room.click("agent-tree-state-Running");
    assert_eq!(room.placed_in(&tree), ["0 0a 0b", "1 1a 1b"]);
    assert_eq!(room.left_out_of(&tree), Some(3));
    // It stays when another chat is shown, and when one comes or goes.
    room.show(2);
    assert_eq!(room.placed_in(&tree), ["0 0a 0b", "1 1a 1b"]);
    room.of(&all[2], |room| room.say_and_leave("hold"));
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 2", "1 1a 1b"]);
    room.show(0);
    let chat = all[2].read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.leave(cx));
    assert_eq!(room.placed_in(&tree), ["0 0a 0b", "1 1a 1b"]);
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 0c", "1 1a 1b 1c"]);

    // Folded, only what is of that chat is: the other has one with the same key.
    room.go_by(HALF_SECOND);
    room.click("agent-card-fold-1");
    assert_eq!(room.placed_in(&tree), ["0 0a 0c", "1 1a 1b 1c"]);
    room.show(1);
    room.show(0);
    assert_eq!(room.placed_in(&tree), ["0 0a 0c", "1 1a 1b 1c"]);
    // All, with the button and the key: only the chats are left, and each says how its go.
    room.click(FOLD_ALL);
    assert_eq!(room.placed_in(&tree), ["0", "1"]);
    let whole = tree.read_with(room.cx, |it, cx| it.whole_of(0, cx));
    assert!(whole.state.ends_with("Folded under it: 2 running, 1 done."));
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("a");
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 0c", "1 1a 1b 1c"]);
    room.cx.simulate_keystrokes("a");
    assert_eq!(room.placed_in(&tree), ["0", "1"]);
    // A chat among several is a card as the others.
    room.cx.simulate_keystrokes("home space");
    assert_eq!(room.placed_in(&tree), ["0 0a 0b 0c", "1"]);
}

#[gpui::test]
fn who_needs_the_user_is_the_same_in_the_tree_and_out_of_it(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-needs", &[], cx);
    let all = room.chats(4);
    let tree = room.open_the_tree();
    assert_eq!(room.who_needs(&tree), (0, None, None));
    assert!(!room.is_drawn(ASKING));
    // A chat, a subagent of another, and what waits to be sent in a third.
    room.asks_in(&all[0]);
    let ask = json!({"sessionId": "b", "toolCallId": "t", "title": "Run it"});
    room.does_in(&all[1], &(some() + &format!("also {ask}")));
    let says = |count: usize| {
        let status = format!("{count} chats wait for your answer");
        (count, Some(count), Some(status))
    };
    assert_eq!(room.who_needs(&tree), says(2));
    let third = all[2].read_with(room.cx, |it, _| it.chat.clone());
    let waits = |room: &mut Room, waits: bool| {
        third.update(room.cx, |it, cx| {
            it.is_message_asked = waits;
            cx.notify();
        });
    };
    waits(&mut room, true);
    assert_eq!(room.who_needs(&tree), says(3));
    // N goes from one to the next, and unfolds.
    room.click(FOLD_ALL);
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("end");
    for chosen in ["0", "1b", "2", "0"] {
        room.cx.simulate_keystrokes("n");
        assert_eq!(room.chosen_in(&tree), chosen);
    }
    // Nothing is shown in the panel for that, nor answered.
    assert_eq!(room.shown_of(&all), 0);
    waits(&mut room, false);
    assert_eq!(room.who_needs(&tree), says(2));
}

#[gpui::test]
fn a_chat_whose_last_prompt_failed_says_so_until_the_next(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-failed", &[], cx);
    let tree = room.open_the_tree();
    let failed = "agent-tree-state-Failed";
    assert!(!room.is_drawn(failed));
    let own = room.panel.clone();
    room.does_in(&own, "fail no");
    // Also when there is only one.
    assert!(room.is_drawn(failed));
    let all = room.chats(2);
    room.does_in(&all[1], "hello");
    assert_eq!(room.states(), ["Failed", "Idle"]);
    room.click(failed);
    assert_eq!(room.placed_in(&tree).concat(), "0");
    room.does_in(&own, "hello");
    assert_eq!(room.states(), ["Idle", "Idle"]);
    // It is said also while its subagents are at work.
    room.does_in(&own, &(goes("fake-1", "a", "running") + "fail no"));
    assert_eq!(room.states(), ["Failed", "Idle"]);
    room.does_in(&own, "hello");
    assert_eq!(room.states(), ["Running", "Idle"]);
}

#[gpui::test]
fn news_of_a_hidden_chat_draw_the_window_only_while_the_tree_is_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-draws", &[], cx);
    let all = room.chats(3);
    let tree = room.open_the_tree();
    let chats = room.its_chats();
    let draws = |room: &mut Room| {
        room.cx.run_until_parked();
        chats.read_with(room.cx, |it, _| it.draws)
    };
    let news = |room: &mut Room| {
        let before = draws(room);
        for panel in &all[1..] {
            let chat = panel.read_with(room.cx, |it, _| it.chat.clone());
            chat.update(room.cx, |_, cx| cx.notify());
            room.cx.run_until_parked();
        }
        draws(room) - before
    };
    // The tab does it itself, whoever else draws them.
    let told = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = told.clone();
    room.cx.update(|_, cx| {
        cx.observe(&tree, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    assert_eq!((news(&mut room), told.get()), (2, 2));
    // Under another tab it does not follow, and is as it has to be when it is back.
    let file = room.folder.0.join("work/a.txt");
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.open_file(file, window, cx);
    });
    assert_eq!(news(&mut room), 0);
    room.does_in(&all[2], &goes("fake-1", "a", "running"));
    let panel = room.add_chat();
    room.start_in(&panel, "fake");
    room.of(&panel, |room| room.until(ChatState::Ready));
    room.cx.dispatch_action(ShowAgentTree);
    let placed = room.placed_in(&tree).join(" ");
    assert!(
        placed.contains("2 2a") && placed.contains('3'),
        "{placed:?}"
    );
    assert!(news(&mut room) > 0);
}

#[gpui::test]
fn what_is_folded_stays_so_with_one_more_chat(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-keeps", &[], cx);
    let first = room.panel.clone();
    room.does_in(&first, &some());
    let tree = room.open_the_tree();
    room.click("agent-card-fold-0");
    assert_eq!(room.placed_in(&tree), ["0a", "0c"]);
    room.chats(2);
    assert_eq!(room.placed_in(&tree), ["0 0a 0c", "1"]);
}

#[gpui::test]
fn in_place_of_a_chosen_chat_that_is_gone_comes_the_one_that_is_shown(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-gone", &[], cx);
    let all = room.chats(3);
    room.does_in(&all[1], &some());
    let tree = room.open_the_tree();
    let leave = |room: &mut Room, at: usize| {
        let chat = all[at].read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| it.leave(cx));
    };
    room.show(2);
    // Neither the chosen one nor the one that is shown is running: the first that is there.
    room.click("agent-tree-state-Running");
    assert_eq!(room.chosen_in(&tree), "1");
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("escape down");
    assert_eq!(room.chosen_in(&tree), "1a");
    leave(&mut room, 1);
    assert_eq!(room.chosen_in(&tree), "1");
    // The only one, with nothing under it, for another such.
    leave(&mut room, 0);
    room.let_pass(HALF_SECOND);
    let old = tree.read_with(room.cx, |it, _| it.chosen).unwrap();
    leave(&mut room, 2);
    room.start_in(&all[2], "fake");
    room.of(&all[2], |room| room.until(ChatState::Ready));
    assert!(room.is_drawn("agent-card-chat"));
    let new = tree.read_with(room.cx, |it, _| it.chosen).unwrap();
    assert!(new != old && new.key.is_none());
    assert!(tree.read_with(room.cx, |it, _| it.is_in_view(new)));
}

#[gpui::test]
fn a_chat_that_is_shown_has_a_card_chosen_that_is_drawn(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-shown-folded", &[], cx);
    let all = room.chats(3);
    room.does_in(&all[1], &some());
    let tree = room.open_the_tree();
    assert_eq!(room.placed_in(&tree), ["0 2", "1 1a 1b 1c"]);
    room.click(CARDS[2]);
    assert_eq!(room.chosen_in(&tree), "1a");
    // What is read of it is folded in its chat.
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("a home");
    room.show(0);
    assert_eq!(room.chosen_in(&tree), "0");
    room.show(1);
    assert_eq!(room.chosen_in(&tree), "1");
    // Nothing of it is shown by the filter: the keys go on from the one that was chosen.
    room.click("agent-tree-state-Running");
    room.show(2);
    assert_eq!(room.chosen_in(&tree), "1");
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("space down");
    assert_eq!(room.chosen_in(&tree), "1a");
}

#[gpui::test]
fn the_only_chat_that_is_left_takes_no_click_as_it_comes_over_the_others(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-left", &[], cx);
    let all = room.chats(2);
    room.does_in(&all[1], &goes("fake-1", "a", "running"));
    let tree = room.open_the_tree();
    assert_eq!(room.placed_in(&tree), ["0", "1 1a"]);
    room.click(CARDS[2]);
    room.cx.dispatch_action(ShowAgentTree);
    room.cx.simulate_keystrokes("up");
    assert_eq!(room.chosen_in(&tree), "1");
    let first = all[0].read_with(room.cx, |it, _| it.chat.clone());
    room.go_by(HALF_SECOND);
    first.update(room.cx, |it, cx| it.leave(cx));
    for is_read in [true, false] {
        room.click("agent-card-chat");
        let seen = |it: &Workspace, cx: &gpui::App| it.is_subagent_read(cx);
        assert_eq!(room.workspace.read_with(room.cx, seen), is_read);
        room.go_by(HALF_SECOND);
    }
}

#[gpui::test]
fn the_tree_opens_where_the_chat_is_that_is_shown(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-opens", &[], cx);
    let all = room.chats(3);
    let many: String = (0..12)
        .map(|it| goes("fake-1", &format!("s{it}"), "running"))
        .collect();
    for panel in &all {
        room.does_in(panel, &many);
    }
    room.show(2);
    let tree = room.open_the_tree();
    assert_eq!(room.chosen_in(&tree), "2");
    let is_in_view = |it: &AgentTree| it.is_in_view(it.card_of(None));
    assert!(tree.read_with(room.cx, |it, _| is_in_view(it)));
}
