//! The tree of the chat in its tab (`agent_tree.rs`): its cards, how they follow, and the tab.

use super::*;
use crate::ShowAgentTree;
use crate::agent_tree::{AgentTree, in_two_lines};
use crate::agents_panel::not_there;

const CHAT: &str = "agent-card-chat";
const ASKING: &str = "agent-tree-asking";
const NONE: &str = "agent-tree-none";

type Bounds = gpui::Bounds<Pixels>;

/// What `from` says to the subagent `to`, in the conversation of that one.
pub(super) fn tells(from: &str, to: &str, text: &str) -> String {
    let said = json!({"sessionUpdate": "session_message", "messageId": text,
        "senderSessionId": from, "recipientSessionId": to,
        "content": [{"type": "text", "text": text}]});
    format!("in {to} {said}\n")
}

impl Room<'_> {
    pub(super) fn tree(&mut self) -> Entity<AgentTree> {
        self.cx.run_until_parked();
        let tree = self
            .workspace
            .read_with(self.cx, |it, _| it.agent_tree.clone());
        tree.unwrap().upgrade().unwrap()
    }

    pub(super) fn card(&mut self, name: &'static str) -> Bounds {
        self.cx.run_until_parked();
        let bounds = self.cx.debug_bounds(name);
        bounds.unwrap_or_else(|| panic!("no {name}"))
    }

    /// How many times the cards were placed, and how many rows of them are made now.
    pub(super) fn made(&mut self) -> [usize; 2] {
        let tree = self.tree();
        let [placed, before] = tree.read_with(self.cx, |it, _| it.made);
        tree.update(self.cx, |_, cx| cx.notify());
        self.cx.run_until_parked();
        [placed, tree.read_with(self.cx, |it, _| it.made[1]) - before]
    }

    /// What each was given to do.
    fn given(&mut self) -> Vec<String> {
        let read = |it: &Chat| {
            let given = it.subagents().iter().map(|its| it.given(its, 300));
            given
                .map(|it| it.map(Option::unwrap_or_default).join("|"))
                .collect()
        };
        self.chat(read).unwrap()
    }

    fn own_state(&mut self) -> &'static str {
        self.chat(|it| it.own_state().0).unwrap()
    }
}

#[gpui::test]
fn each_card_is_under_who_started_it_and_follows_how_it_goes(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-cards", &[], cx);
    let under = told(
        "a",
        "c",
        json!({"title": "Reader", "state": {"state": "running"}}),
    );
    let said = told(
        "fake-1",
        "b",
        json!({"title": "b", "description": "Looks\n\u{202e}at it\n"}),
    );
    let script = [
        named("a", "Explore", "running"),
        under,
        said,
        tells("b", "a", "Not from who started it"),
        tells("fake-1", "a", "Find what \u{202e}blocks"),
        tells("fake-1", "a", "And more"),
        tells("fake-1", "b", "Not this, as it is said what it is for"),
        tells("a", "b", "Not from who started it either"),
    ];
    room.does(&script.concat());
    room.click("agent-tree-open");
    let (chat, a, c, b) = (
        room.card(CHAT),
        room.card("agent-card-0"),
        room.card("agent-card-1"),
        room.card("agent-card-2"),
    );
    assert!(chat.bottom() < a.top() && a.bottom() < c.top());
    assert!(a.left() < c.left() && c.right() <= a.right());
    // Beside it, and the chat is over the middle of both.
    assert!(a.top() == b.top() && a.right() < b.left());
    let middle = (a.left() + b.right()) / 2.0;
    assert!((chat.center().x - middle).abs() < px(1.0));

    // And what each was told last, if that is another thing.
    let expected = [
        "Find what \u{fffd}blocks|And more",
        "|",
        "Looks \u{fffd}at it|Not this, as it is said what it is for",
    ];
    assert_eq!(room.given(), expected);
    assert!(room.is_drawn("agent-card-said-0") && !room.is_drawn("agent-card-said-1"));
    assert!(!room.is_drawn(ASKING));

    // What it was told is drawn when it comes, though nothing else changed; and how it goes.
    room.does(&tells("a", "c", "Read all of it"));
    assert!(room.is_drawn("agent-card-said-1"));
    assert_eq!(room.given()[1], "Read all of it|");
    let [placed, _] = room.made();
    room.does(&asks("c"));
    assert!(room.is_drawn(ASKING));
    assert_eq!(room.subagents()[1], "  Reader: Needs you");
    assert_eq!((room.made()[0], room.card("agent-card-2")), (placed, b));

    // One that comes under the first moves only what is under that.
    room.does(&told("a", "d", json!({"title": "Late"})));
    assert_eq!(room.made()[0], placed + 1);
    assert_eq!([room.card(CHAT), room.card("agent-card-3")], [chat, b]);
    assert!(room.card("agent-card-2").top() > c.bottom());

    room.cx.simulate_resize(gpui::size(px(1200.0), px(1500.0)));
    let b = room.card("agent-card-3");
    // A branch is at the end of the shortest column, and stays when that is not so any more.
    room.does(&named("e", "New", "running"));
    let e = room.card("agent-card-4");
    assert!(e.left() == b.left() && e.top() > b.bottom());
    let under = ["f", "g", "h", "i"].map(|it| told("b", it, json!({"title": it})));
    room.does(&under.concat());
    let now = room.card("agent-card-8");
    assert_eq!(room.subagents()[8], "New: Running");
    assert!(now.left() == b.left() && now.top() > e.top());
}

#[gpui::test]
fn all_that_does_not_fit_in_the_first_line_is_for_the_second(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let mut lines = |text: &str| {
        let width = px(120.0);
        cx.update(|_, cx| in_two_lines(text, width, px(11.0), &"Menlo".into(), cx))
    };
    assert_eq!(lines("Look"), ["Look", ""]);
    for text in ["canción más larga ".repeat(9), "日本語の".repeat(30)] {
        let [first, rest] = lines(text.trim());
        assert!(!first.is_empty() && rest.len() > first.len());
        let whole = format!("{first}{rest}").replace(' ', "");
        assert_eq!(whole, text.replace(' ', ""));
    }
}

#[gpui::test]
fn what_one_is_told_is_drawn_without_other_news(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-follows", &[], cx);
    let all = (0..20).map(|it| tells("fake-1", "a", &format!("Look {it}")));
    let all: String = all.collect();
    room.does(&(named("a", "One", "idle") + &all + &named("b", "Two", "idle")));
    room.cx.dispatch_action(ShowAgentTree);
    assert!(room.is_drawn("agent-card-said-0") && !room.is_drawn(ASKING));

    // Whoever else draws the chat again, the tab does it itself.
    let tree = room.tree();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let drawn = Rc::new(Cell::new(0));
    let count = drawn.clone();
    room.cx.update(|_, cx| {
        cx.observe(&tree, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    chat.update(room.cx, |it, cx| it.hear_entry(false, 0, cx));
    assert_eq!(drawn.get(), 1);
    // However late, as that is what it was told last.
    chat.update(room.cx, |it, cx| it.hear_entry(false, 19, cx));
    assert_eq!(drawn.get(), 2);
    assert_eq!(room.given()[0], "Look 0|Look 19");
}

#[gpui::test]
fn the_chat_has_a_card_that_says_no_more_than_is_known(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-chat", &[], cx);
    room.cx.dispatch_action(ShowAgentTree);
    assert!(room.is_drawn(CHAT) && room.is_drawn("agent-card-state-chat"));
    assert_eq!(room.own_state(), "Idle");
    room.start_doing("stubborn\nhold");
    room.until(ChatState::Working);
    assert_eq!(room.own_state(), "Running");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.stop(cx);
        assert_eq!(it.chat().unwrap().own_state().0, "Stopping");
    });
    room.until(ChatState::Ready);
    let ask = json!({"toolCallId": "t", "title": "Run it"});
    room.say_until_waiting(&format!("also {ask}\nhold"), 1);
    assert_eq!(room.own_state(), "Needs you");
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::stop));
    room.until(ChatState::Ready);
    // It goes on after its answer with what a subagent brought, and does not say until when.
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "late", "title": "Late"});
    room.start_doing(&format!("{}answer\nupdate {call}", named("a", "a", "idle")));
    for _ in 0..500 {
        room.cx.run_until_parked();
        if room.chat(Chat::may_go_on) == Some(true) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(room.own_state(), "Not known");
    room.start_doing("exit");
    room.until(ChatState::Over);
    assert_eq!(room.own_state(), "Ended");
}

#[gpui::test]
fn there_is_one_tab_which_is_of_the_chat_of_the_window(cx: &mut TestAppContext) {
    let mut room = open("tree-tab", &[], cx);
    room.trust();
    // There is no chat to draw.
    room.cx.dispatch_action(ShowAgentTree);
    let has_tab = |room: &mut Room| {
        room.workspace
            .read_with(room.cx, |it, _| it.agent_tree.is_some())
    };
    assert!(!has_tab(&mut room));
    let tabs = |room: &mut Room| {
        room.workspace
            .read_with(room.cx, |it, cx| it.area.pane.read(cx).tab_count())
    };
    let before = tabs(&mut room);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.does(&named("a", "One", "running"));
    room.cx.dispatch_action(ShowAgentTree);
    let tree = room.tree();
    room.click("agent-tree-open");
    assert_eq!((room.tree(), tabs(&mut room)), (tree.clone(), before + 1));
    assert!(room.is_drawn("agent-card-0") && !room.is_drawn(NONE));

    // Without the chat it says so, and the next one takes its place.
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::leave));
    assert!(room.is_drawn(NONE));
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    let rows = tree.read_with(room.cx, |it, _| it.placed().len());
    assert_eq!((rows, room.subagents().len()), (0, 0));
    room.does(&(named("b", "Two", "running") + &named("c", "Three", "running")));
    assert_eq!(tree.read_with(room.cx, |it, _| it.placed().len()), 2);

    // In less room they are one under the other.
    let beside = [room.card("agent-card-0"), room.card("agent-card-1")];
    assert_eq!(beside[0].top(), beside[1].top());
    room.cx.simulate_resize(gpui::size(px(760.0), px(900.0)));
    let under = [room.card("agent-card-0"), room.card("agent-card-1")];
    assert!(under[0].bottom() < under[1].top() && under[0].left() == under[1].left());
}

#[gpui::test]
fn of_a_thousand_only_those_in_view_are_made(cx: &mut TestAppContext) {
    let mut room = open_chat("tree-many", &[], cx);
    let under = |over: usize, it: usize| {
        let said = json!({"title": format!("s{it}"), "state": {"state": "idle"}});
        told(&format!("s{over}"), &format!("s{it}"), said)
    };
    let all = (0..1000).map(|it| match it % 5 {
        0 => named(&format!("s{it}"), "One", "idle"),
        _ => under(it - it % 5, it),
    });
    room.does(&all.collect::<String>());
    room.cx.dispatch_action(ShowAgentTree);
    let [placed, rows] = room.made();
    assert!((2..20).contains(&rows), "{rows}");
    assert!(room.is_drawn("agent-card-0") && !room.is_drawn("agent-card-900"));

    // One that goes on places nothing again.
    for state in ["running", "idle", "running"] {
        room.does(&named("s0", "One", state));
    }
    assert_eq!(room.made(), [placed, rows]);
    assert_eq!(room.subagents()[0], "One #1: Running");

    // One that makes room for another is gone, and comes back as a new one, after the others.
    let names = |it: &Chat| {
        let rows = it.subagents().iter().take(5);
        rows.map(|it| (it.name().text.to_string(), it.key))
            .collect()
    };
    let before: Vec<_> = room.chat(names).unwrap();
    assert_eq!(room.chat(|it| not_there(&[it])), Some([None, None]));
    room.cx.simulate_keystrokes("down down");
    assert_eq!(room.chosen_card().as_deref(), Some("s1"));
    room.does(&named("new", "Three", "running"));
    let after: Vec<_> = room.chat(names).unwrap();
    assert_eq!((&before[1].0[..], &after[1]), ("s1", &before[2]));
    // It was chosen, and now the one that had started it is. That one is not there is said.
    assert_eq!(room.chosen_card().as_deref(), Some("One"));
    assert!(room.is_drawn("agent-tree-not-there"));
    assert!(room.chat(|it| not_there(&[it])).unwrap()[0].is_some());
    let branch = room.card("agent-card-0");
    room.does(&under(0, 1));
    let again: Vec<_> = room.chat(names).unwrap();
    // In its place another one went.
    let read: Vec<_> = again.iter().map(|it| &it.0[..]).collect();
    assert_eq!(read, ["One", "s3", "s4", "s1", "One"]);
    assert!(again[3].1 != before[1].1);
    assert_eq!(room.line(), "1001 subagents, 2 running");
    let tree = room.tree();
    let there = |it: &Chat| it.subagents().iter().map(|it| it.key).collect();
    let there = room.chat(there).unwrap();
    assert_eq!(tree.read_with(room.cx, |it, _| it.placed()), there);
    assert_eq!(there.len(), 1000);
    assert_eq!(room.card("agent-card-0"), branch);
}
