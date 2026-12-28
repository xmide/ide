//! A card of the tree is chosen, with the pointer or the keyboard, and opens its conversation.

use super::tree::tells;
use super::*;
use crate::tests::let_go_of_enter;
use crate::{MoveTabToNewWindow, ShowAgentTree};

pub(super) const HALF_SECOND: Duration = Duration::from_millis(500);
pub(super) const ASKING: &str = "agent-tree-asking";

pub(super) fn under(over: &str, id: &str) -> String {
    let said = json!({"title": id, "state": {"state": "running"}});
    told(over, id, said)
}

impl Room<'_> {
    /// What the chosen card is called. `None` for the chat.
    pub(super) fn chosen_card(&mut self) -> Option<String> {
        let tree = self.tree();
        let key = tree.read_with(self.cx, |it, _| it.chosen)?.key?;
        let name = |it: &Chat| it.name_of(key).text.to_string();
        self.chat(name)
    }

    /// Whether the chosen card is among those that are drawn.
    pub(super) fn is_chosen_in_view(&mut self) -> bool {
        let tree = self.tree();
        let (row, shown) = tree.read_with(self.cx, |it, _| it.chosen_row());
        shown.contains(&row)
    }

    /// The tab with these subagents, whose cards take a click.
    pub(super) fn open_tree(&mut self, script: &str) {
        self.does(script);
        self.cx.dispatch_action(ShowAgentTree);
        self.cx.run_until_parked();
        self.let_pass(HALF_SECOND);
    }
}

#[gpui::test]
fn a_card_opens_its_conversation(cx: &mut TestAppContext) {
    let mut room = open_chat("choose-open", &[], cx);
    let all = named("a", "a", "running") + &under("a", "c") + &under("fake-1", "b");
    room.does(&all);
    room.cx.dispatch_action(ShowAgentTree);
    // What was clicked was not this yet.
    room.click("agent-card-1");
    assert_eq!((room.is_read(), room.chosen_card()), (None, None));
    room.let_pass(HALF_SECOND);
    room.click("agent-card-1");
    assert_eq!(
        (room.is_read(), room.chosen_card()),
        (Some("c".into()), Some("c".into()))
    );
    assert!(room.has_messages_the_keyboard());
    room.click("agent-card-chat");
    assert_eq!((room.is_read(), room.chosen_card()), (None, None));
    assert!(room.has_prompt_the_keyboard());

    // Also when the panel is not in view.
    let toggle = |room: &mut Room| {
        room.workspace.update(room.cx, |it, cx| {
            it.toggle_secondary_side_dock(cx);
            it.secondary_dock.is_visible()
        })
    };
    assert!(!toggle(&mut room));
    room.let_pass(HALF_SECOND);
    room.click("agent-card-2");
    let is_visible = |room: &mut Room| {
        room.workspace
            .read_with(room.cx, |it, _| it.secondary_dock.is_visible())
    };
    assert!(is_visible(&mut room));
    assert_eq!(room.is_read().as_deref(), Some("b"));

    // One that is gone since it was drawn opens nothing, nor the chat in its place.
    assert!(!toggle(&mut room));
    let (tree, chat) = (
        room.tree(),
        room.panel.read_with(room.cx, |it, _| it.chat.clone()),
    );
    room.cx.update(|window, cx| {
        let gone = tree.read(cx).chosen;
        assert!(gone.unwrap().key.is_some());
        chat.update(cx, AgentChat::let_go_of_subagents);
        tree.update(cx, |it, cx| it.open(gone.unwrap(), false, window, cx));
    });
    assert!(!is_visible(&mut room));
    // Nor does the chat when it was left.
    let tree = room.tree();
    room.cx.update(|window, cx| {
        let gone = tree.read(cx).card_of(None);
        chat.update(cx, AgentChat::leave);
        tree.update(cx, |it, cx| it.open(gone, false, window, cx));
    });
    assert!(!is_visible(&mut room));
}

#[gpui::test]
fn a_click_is_not_for_a_card_that_just_came_there(cx: &mut TestAppContext) {
    let mut room = open_chat("choose-moved", &[], cx);
    let first = named("a", "a", "running") + &under("a", "c");
    let rest = ["b", "d", "e", "f", "g", "h"].map(|it| under("fake-1", it));
    room.open_tree(&(first + &rest.concat()));
    // Where one was that is under the first now there is another, and it is further down.
    let places = [
        "agent-card-0",
        "agent-card-1",
        "agent-card-2",
        "agent-card-3",
    ];
    let before = places.map(|it| room.card(it));
    let below = (4..8).map(|at| room.card(format!("agent-card-{at}").leak()));
    let below: Vec<_> = below.collect();
    let moved = below.iter().find(|it| it.left() == before[0].left());
    let moved = moved.expect("one under the first").center();
    room.does(&under("a", "new"));
    assert_eq!(room.subagents()[2], "  new: Running");
    assert!(room.card("agent-card-2").contains(&moved));
    let click = |room: &mut Room| {
        room.cx.simulate_click(moved, Modifiers::default());
        room.cx.run_until_parked();
    };
    click(&mut room);
    assert_eq!(room.is_read(), None);
    // Nor does the one that was there, where it is now.
    let index = below.iter().position(|it| it.contains(&moved)).unwrap();
    let pushed: &'static str = format!("agent-card-{}", index + 5).leak();
    assert!(room.card(pushed).top() > moved.y);
    room.click(pushed);
    assert_eq!(room.is_read(), None);
    // One that stayed where it was takes it.
    room.click("agent-card-1");
    assert_eq!(room.is_read().as_deref(), Some("c"));
    room.let_pass(HALF_SECOND - Duration::from_millis(10));
    click(&mut room);
    assert_eq!(room.is_read().as_deref(), Some("c"));
    room.let_pass(Duration::from_millis(10));
    click(&mut room);
    assert_eq!(room.is_read().as_deref(), Some("new"));

    // Where nothing moved a click is taken, also when the chosen one went further down in view.
    room.cx.simulate_resize(gpui::size(px(1200.0), px(1300.0)));
    room.let_pass(HALF_SECOND);
    let (tree, below) = (room.tree(), room.card("agent-card-2"));
    let chosen = room.chat(|it| it.subagents()[2].key);
    tree.update(room.cx, |it, _| it.chosen = Some(it.card_of(chosen)));
    room.does(&under("c", "deeper"));
    assert_eq!(room.chosen_card().as_deref(), Some("new"));
    assert!(room.card("agent-card-3").top() > below.top());
    room.click("agent-card-0");
    assert_eq!(room.is_read().as_deref(), Some("a"));
    room.click("agent-card-3");
    assert_eq!(room.is_read().as_deref(), Some("a"));
    room.cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    room.let_pass(HALF_SECOND);
    room.click("agent-card-3");
    assert_eq!(room.is_read().as_deref(), Some("new"));

    // The second of two clicks is not for what the first one brought.
    let position = room.card("agent-card-1").center();
    room.cx.simulate_event(gpui::MouseDownEvent {
        position,
        click_count: 2,
        ..gpui::MouseDownEvent::default()
    });
    room.cx.simulate_event(gpui::MouseUpEvent {
        position,
        click_count: 2,
        ..gpui::MouseUpEvent::default()
    });
    assert_eq!(room.is_read().as_deref(), Some("new"));

    // Nor when all of them moved, though each is after the same ones.
    room.click("agent-card-0");
    assert_eq!(room.is_read().as_deref(), Some("a"));
    room.cx.simulate_resize(gpui::size(px(1230.0), px(900.0)));
    room.click("agent-card-1");
    assert_eq!(room.is_read().as_deref(), Some("a"));
    room.let_pass(HALF_SECOND);
    room.click("agent-card-1");
    assert_eq!(room.is_read().as_deref(), Some("c"));

    // The button went down before it was there.
    let at = room.card("agent-card-0").center();
    let none = Modifiers::default();
    room.cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    room.cx.run_until_parked();
    room.cx.simulate_mouse_down(at, MouseButton::Left, none);
    room.let_pass(HALF_SECOND);
    room.cx.simulate_mouse_up(at, MouseButton::Left, none);
    assert_eq!(room.is_read().as_deref(), Some("c"));
}

#[gpui::test]
fn the_keys_go_to_parent_child_and_neighbour(cx: &mut TestAppContext) {
    let mut room = open_chat("choose-keys", &[], cx);
    let all = [
        named("a", "a", "running"),
        under("a", "b"),
        under("b", "c"),
        under("a", "d"),
        under("fake-1", "e"),
        under("e", "f"),
        under("fake-1", "g"),
    ];
    // In two columns: a, b, c, d and e, f, g.
    room.open_tree(&all.concat());
    assert!(room.card("agent-card-6").left() == room.card("agent-card-4").left());
    assert_eq!(room.chosen_card(), None);
    for (key, name) in [
        ("up", ""),
        ("left", ""),
        ("right", ""),
        ("down", "a"),
        ("down", "b"),
        ("down", "c"),
        ("left", "b"),
        ("down", "c"),
        ("down", "d"),
        ("down", "d"),
        // In a column that is not so long, the last.
        ("right", "g"),
        ("right", "g"),
        ("left", "c"),
        ("left", "b"),
        ("left", "a"),
        ("left", "a"),
        ("right", "e"),
        ("left", "a"),
        ("up", ""),
        ("end", "g"),
        ("up", "f"),
        ("home", ""),
        ("cmd-down", ""),
    ] {
        room.cx.simulate_keystrokes(key);
        assert_eq!(room.chosen_card().unwrap_or_default(), name, "{key}");
    }
    assert_eq!(room.is_read(), None);
    room.cx.simulate_keystrokes("end");
    room.hold("enter");
    assert_eq!(room.is_read(), None);
    room.cx.simulate_keystrokes("enter");
    assert_eq!(room.is_read().as_deref(), Some("g"));
    assert!(room.has_messages_the_keyboard());

    // The Enter that opens the chat is held on, and sends nothing.
    room.click("agent-card-chat");
    room.cx.simulate_input("a draft");
    room.cx.dispatch_action(ShowAgentTree);
    let_go_of_enter(room.cx);
    room.cx.simulate_keystrokes("home enter");
    assert!(room.has_prompt_the_keyboard());
    room.cx.simulate_keystrokes("enter enter");
    assert_eq!(room.written(), "a draft");
    // By the pointer it is not held.
    let_go_of_enter(room.cx);
    room.click("agent-card-chat");
    room.cx.simulate_keystrokes("enter");
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "");
}

#[gpui::test]
fn the_chosen_one_stays_and_stays_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("choose-stays", &[], cx);
    room.cx.simulate_resize(gpui::size(px(760.0), px(600.0)));
    let rows = |range: std::ops::Range<usize>, over: &str| -> String {
        range.map(|it| under(over, &format!("s{it}"))).collect()
    };
    room.open_tree(&rows(0..12, "fake-1"));
    room.cx.simulate_keystrokes("end");
    assert!(room.chosen_card().as_deref() == Some("s11") && room.is_chosen_in_view());
    room.does(&rows(20..40, "s0"));
    assert!(room.chosen_card().as_deref() == Some("s11") && room.is_chosen_in_view());

    // Who goes elsewhere stays there.
    room.cx.simulate_keystrokes("home down");
    assert_eq!(room.chosen_card().as_deref(), Some("s0"));
    room.cx.simulate_keystrokes("end");
    let at = room.tree();
    at.update(room.cx, |it, cx| it.scroll_to_start(cx));
    assert!(!room.is_chosen_in_view());
    room.does(&rows(40..45, "s0"));
    assert!(!room.is_chosen_in_view());

    // Another chat has others, though they have the same keys here: also if the tab was not in view
    // when they came.
    let tree = room.tree();
    let old = tree.read_with(room.cx, |it, _| it.chosen).unwrap();
    room.workspace
        .update_in(room.cx, |it, window, cx| it.open_key_bindings(window, cx));
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::leave));
    room.let_pass(HALF_SECOND);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.does(&rows(0..50, "fake-1"));
    assert!(room.chat(|it| it.subagents().iter().any(|it| Some(it.key) == old.key)) == Some(true));
    tree.update_in(room.cx, |it, window, cx| it.open(old, false, window, cx));
    assert_eq!(room.is_read(), None);
    room.cx.dispatch_action(ShowAgentTree);
    assert_eq!(room.chosen_card(), None);
}

#[gpui::test]
fn from_the_count_it_goes_to_the_next_that_needs_the_user(cx: &mut TestAppContext) {
    let mut room = open_chat("choose-asking", &[], cx);
    room.cx.simulate_resize(gpui::size(px(760.0), px(600.0)));
    let all: String = (0..12)
        .map(|it| under("fake-1", &format!("s{it}")))
        .collect();
    room.open_tree(&(all + &asks("s3") + &asks("s10")));
    for name in ["s3", "s10", "s3"] {
        room.click(ASKING);
        assert_eq!(room.chosen_card().as_deref(), Some(name));
        assert!(room.is_chosen_in_view());
    }
    room.cx.simulate_keystrokes("n");
    assert_eq!(room.chosen_card().as_deref(), Some("s10"));
    // It is only gone to: nothing is opened or answered.
    assert_eq!((room.is_read(), room.waiting()), (None, 2));
    room.cx.simulate_keystrokes("enter");
    assert_eq!(
        (room.is_read().as_deref(), room.waiting()),
        (Some("s10"), 2)
    );
}

#[gpui::test]
fn what_is_cut_on_a_card_is_whole_beside_the_pointer(cx: &mut TestAppContext) {
    let mut room = open_chat("choose-whole", &[], cx);
    let (name, task) = ("Long name ".repeat(15), "Do all of this. ".repeat(40));
    let all = named("a", &name, "running")
        + &tells("fake-1", "a", &task)
        + &tells("fake-1", "a", "And that");
    room.open_tree(&all);
    let tree = room.tree();
    let whole = |room: &mut Room, at: Option<usize>| {
        let key = at.and_then(|at| room.chat(|it| it.subagents()[at].key));
        let whole = tree
            .read_with(room.cx, |it, cx| it.whole(it.card_of(key), cx))
            .unwrap();
        let said = whole.said.map(|it| it.unwrap_or_default().to_string());
        (whole.name.text.to_string(), said, whole.state)
    };
    let (its, [first, last], state) = whole(&mut room, Some(0));
    assert_eq!((its, first), (name.trim().into(), task.trim().into()));
    let how = "Running. The agent says so. Its agent does not let it be stopped alone.";
    assert_eq!((last, state), ("And that".into(), how.into()));
    let of_chat = whole(&mut room, None);
    assert_eq!((&of_chat.0[..], &of_chat.2[..]), ("The fake", "Idle"));

    assert!(!room.is_drawn("agent-whole"));
    // Two texts as long as they can be have room in the window.
    room.does(&(under("fake-1", "b") + &tells("fake-1", "b", &task.repeat(2))));
    room.does(&tells("fake-1", "b", &"And that. ".repeat(110)));
    room.let_pass(HALF_SECOND);
    let at = room.card("agent-card-1").center();
    room.cx.simulate_mouse_move(at, None, Modifiers::default());
    room.let_pass(Duration::from_secs(2));
    assert!(room.is_drawn("agent-whole-last"));
    let whole = room.card("agent-whole");
    assert!(
        whole.bottom() <= px(900.0) && whole.top() >= px(0.0),
        "{whole:?}"
    );
}

#[gpui::test]
fn the_panel_and_the_tree_can_be_in_other_windows(cx: &mut TestAppContext) {
    let mut room = open_chat("choose-windows", &[], cx);
    room.open_tree(&(named("a", "a", "running") + &under("fake-1", "b")));
    let main = room.cx.update(|window, _| window.window_handle());
    // The tab in one of its own.
    room.cx.dispatch_action(MoveTabToNewWindow);
    room.cx.run_until_parked();
    let its = room.cx.update(|_, cx| *cx.windows().last().unwrap());
    assert!(its != main);
    let mut its = VisualTestContext::from_window(its, room.cx);
    its.run_until_parked();
    room.let_pass(HALF_SECOND);
    let click = |name: &'static str, its: &mut VisualTestContext| {
        its.update(|window, _| window.activate_window());
        its.run_until_parked();
        let at = its.debug_bounds(name).unwrap().center();
        its.simulate_click(at, Modifiers::default());
        its.run_until_parked();
    };
    click("agent-card-0", &mut its);
    assert_eq!(room.is_read().as_deref(), Some("a"));
    assert!(room.has_messages_the_keyboard());
    assert!(room.cx.update(|_, cx| cx.active_window()) == Some(main));

    // And the panel in another.
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    room.cx.run_until_parked();
    let own = room
        .workspace
        .read_with(room.cx, |it, _| it.dock_window(PanelDock::Secondary));
    click("agent-card-1", &mut its);
    assert_eq!(room.is_read().as_deref(), Some("b"));
    assert!(room.cx.update(|_, cx| cx.active_window()) == own);
}
