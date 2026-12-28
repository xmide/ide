//! What is under a card of the tree is folded and unfolded, and is said then.

use super::choosing::{ASKING, HALF_SECOND, under};
use super::*;
use crate::ShowAgentTree;

const FOLDED: &str = "agent-card-folded-0";

impl Room<'_> {
    /// Those that have a card, in view or not, in the order of the list.
    pub(super) fn placed(&mut self) -> String {
        let tree = self.tree();
        let placed = tree.read_with(self.cx, |it, _| it.placed());
        let names = |it: &Chat| {
            let its = it.subagents().iter().filter(|it| placed.contains(&it.key));
            let names: Vec<_> = its.map(|it| it.name().text.to_string()).collect();
            names.join(" ")
        };
        self.chat(names).unwrap()
    }

    /// What its card says of those that are folded under it.
    fn folded(&mut self, at: usize) -> Option<String> {
        let tree = self.tree();
        let key = self.chat(|it| it.subagents()[at].key);
        let whole = tree
            .read_with(self.cx, |it, cx| it.whole(it.card_of(key), cx))
            .unwrap();
        let (_, folded) = whole.state.split_once("Folded under it: ")?;
        Some(folded.to_owned())
    }

    pub(super) fn types(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }
}

/// In one column or in two: a, c, d, e and b, f.
pub(super) fn two_branches() -> String {
    let c = told(
        "a",
        "c",
        json!({"title": "c", "state": {"state": "idle", "stopReason": "end_turn"}}),
    );
    let first = named("a", "a", "running") + &c + &under("a", "d") + &under("d", "e");
    first + &under("fake-1", "b") + &under("b", "f")
}

#[gpui::test]
fn a_branch_is_folded_and_says_what_is_in_it(cx: &mut TestAppContext) {
    let mut room = open_chat("fold-branch", &[], cx);
    room.does(&two_branches());
    room.cx.dispatch_action(ShowAgentTree);
    // The click was for what was there before.
    room.click("agent-card-fold-0");
    assert_eq!(room.placed(), "a c d e b f");
    room.let_pass(HALF_SECOND);
    let (a, f) = (room.card("agent-card-0"), room.card("agent-card-5"));
    assert!(!room.is_drawn(FOLDED));
    room.click("agent-card-fold-0");
    assert_eq!(room.placed(), "a b f");
    assert!(room.is_drawn(FOLDED));
    assert_eq!(room.folded(0).as_deref(), Some("2 running, 1 done."));
    assert_eq!(room.folded(4), None);
    // Nothing is opened, it is chosen, and nothing beside or over it moved.
    assert_eq!(
        (room.is_read(), room.chosen_card()),
        (None, Some("a".into()))
    );
    assert_eq!(
        [room.card("agent-card-0"), room.card("agent-card-5")],
        [a, f]
    );

    // What comes into it, and that one needs the user, is said and moves nothing.
    room.does(&(under("e", "g") + &asks("e")));
    assert_eq!(room.placed(), "a b f");
    let said = Some("1 needs you, 2 running, 1 done.");
    assert_eq!(room.folded(0).as_deref(), said);
    assert_eq!(room.card("agent-card-6"), f);

    // One of the others, further down than it was, and back.
    room.does(&asks("g"));
    let said = Some("2 need you, 1 running, 1 done.");
    assert_eq!(room.folded(0).as_deref(), said);
    room.hold("space");
    assert_eq!(room.placed(), "a b f");
    room.types("space");
    assert_eq!(
        (room.placed().as_str(), room.folded(0)),
        ("a c d e g b f", None)
    );
    // What has just come there takes no click, neither for its conversation nor to be folded.
    room.click("agent-card-fold-2");
    room.click("agent-card-1");
    assert_eq!(
        (room.placed().as_str(), room.is_read()),
        ("a c d e g b f", None)
    );
    room.let_pass(HALF_SECOND);
    room.click("agent-card-fold-2");
    assert_eq!(room.placed(), "a c d b f");
    assert_eq!(room.folded(2).as_deref(), Some("2 need you."));
    // The rest of the card is still for the conversation.
    room.click("agent-card-2");
    assert_eq!(room.is_read().as_deref(), Some("d"));
}

#[gpui::test]
fn the_chosen_card_is_one_that_is_drawn(cx: &mut TestAppContext) {
    let mut room = open_chat("fold-chosen", &[], cx);
    room.open_tree(&two_branches());
    for (keys, chosen, placed) in [
        // One with nothing under it.
        ("down down space", "c", "a c d e b f"),
        ("down space", "d", "a c d b f"),
        ("down", "d", "a c d b f"),
        ("left space", "a", "a b f"),
        ("down", "a", "a b f"),
        ("right space", "b", "a b"),
        ("home end", "b", "a b"),
        ("left space", "a", "a c d b"),
        ("space space", "a", "a c d b"),
    ] {
        room.types(keys);
        let now = (room.chosen_card().unwrap_or_default(), room.placed());
        assert_eq!(now, (chosen.into(), placed.into()), "{keys}");
    }
    // There was nothing to fold under c: what comes there is drawn.
    room.does(&under("c", "new"));
    assert_eq!(room.placed(), "a c new d b");
    // One in it was chosen when another over it is folded.
    room.types("down down down");
    assert_eq!(room.chosen_card().as_deref(), Some("d"));
    room.click("agent-card-fold-0");
    assert_eq!(room.chosen_card().as_deref(), Some("a"));
}

#[gpui::test]
fn to_one_that_needs_the_user_what_it_is_in_is_unfolded(cx: &mut TestAppContext) {
    let mut room = open_chat("fold-asking", &[], cx);
    room.cx.simulate_resize(gpui::size(px(760.0), px(600.0)));
    let many: String = (0..12).map(|it| under("a", &format!("s{it}"))).collect();
    room.open_tree(&(two_branches() + &many + &asks("e") + &asks("f")));
    // d in a, both folded, and b.
    room.types("down down down space left space");
    room.types("end left space");
    assert_eq!(room.placed(), "a b");
    room.types("home");
    room.click(ASKING);
    assert_eq!(room.chosen_card().as_deref(), Some("e"));
    assert!(room.is_chosen_in_view());
    assert!(room.placed().starts_with("a c d e s0") && room.placed().ends_with("s11 b"));
    room.types("n");
    assert_eq!(room.chosen_card().as_deref(), Some("f"));
    assert!(room.is_chosen_in_view());
    // From the card that it is folded in too, and nothing is answered by it.
    room.types("left space n");
    assert_eq!(room.chosen_card().as_deref(), Some("f"));
    assert_eq!((room.is_read(), room.waiting()), (None, 2));

    // Space brings in view what it is for.
    room.types("left");
    let tree = room.tree();
    tree.update(room.cx, |it, cx| it.scroll_to_start(cx));
    assert!(!room.is_chosen_in_view());
    room.types("space");
    assert!(room.is_chosen_in_view() && room.placed().ends_with("s11 b"));
    // Also one with nothing under it, and at once: later it would move what is clicked then.
    room.types("end up");
    tree.update(room.cx, |it, cx| it.scroll_to_start(cx));
    assert!(!room.is_chosen_in_view());
    room.types("space");
    assert!(room.is_chosen_in_view());
}

#[gpui::test]
fn all_branches_are_folded_at_the_chat(cx: &mut TestAppContext) {
    let mut room = open_chat("fold-all", &[], cx);
    room.open_tree(&under("fake-1", "alone"));
    // Of those with nothing under them there is nothing to fold.
    assert!(!room.is_drawn("agent-card-fold-chat"));
    room.types("space");
    room.does(&(two_branches() + &under("fake-1", "g") + &under("g", "h")));
    assert_eq!(room.placed(), "alone a c d e b f g h");
    let g = room.card("agent-card-7");
    room.let_pass(HALF_SECOND);
    room.click("agent-card-fold-chat");
    assert_eq!(room.placed(), "alone a b g");
    assert_eq!((room.chosen_card(), room.is_read()), (None, None));
    // They are where there is room now.
    let now = room.card("agent-card-7");
    assert!(now.top() < g.top() && now.left() == room.card("agent-card-1").left());
    // More come: those that are folded stay so, and the next time the others are too.
    room.does(&(under("alone", "k") + &under("fake-1", "i") + &under("i", "j")));
    assert_eq!(room.placed(), "alone k a b g i j");
    room.types("space");
    assert_eq!(room.placed(), "alone a b g i");
    room.types("space");
    assert_eq!(room.placed(), "alone k a c d e b f g h i j");

    // Of another chat nothing is folded, whatever keys it has.
    room.types("space");
    let tree = room.tree();
    let old = tree.read_with(room.cx, |it, _| it.placed());
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::leave));
    room.let_pass(HALF_SECOND);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.does(&(under("fake-1", "x") + &two_branches()));
    assert!(room.chat(|it| it.subagents().iter().any(|it| old.contains(&it.key))) == Some(true));
    assert_eq!(room.placed(), "x a c d e b f");
}

#[gpui::test]
fn a_page_is_gone_up_and_down(cx: &mut TestAppContext) {
    let mut room = open_chat("fold-page", &[], cx);
    room.cx.simulate_resize(gpui::size(px(760.0), px(1100.0)));
    let all: String = (0..30)
        .map(|it| under("fake-1", &format!("s{it}")))
        .collect();
    room.open_tree(&all);
    let mut at = |key: &str| {
        room.types(key);
        assert!(room.is_chosen_in_view(), "{key}");
        let name = room.chosen_card();
        name.map_or(0, |it| it[1..].parse::<usize>().unwrap() + 1)
    };
    let page = at("pagedown");
    assert!((2..6).contains(&page), "{page}");
    assert_eq!(
        [at("pagedown"), at("pageup"), at("pageup")],
        [2 * page, page, 0]
    );
    assert_eq!([at("pageup"), at("end"), at("pagedown")], [0, 30, 30]);
    assert_eq!(at("pageup"), 30 - page);
}

#[gpui::test]
fn a_click_is_not_for_a_card_that_came_there_as_the_tree_got_shorter(cx: &mut TestAppContext) {
    let mut room = open_chat("fold-shorter", &[], cx);
    room.cx.simulate_resize(gpui::size(px(760.0), px(600.0)));
    let all: String = (0..12)
        .map(|it| under("fake-1", &format!("s{it}")))
        .collect();
    room.open_tree(&(all + &under("s11", "p") + &under("s11", "q")));
    // At its end there is no more to scroll once these two are gone: all of it comes down.
    room.types("end left");
    let before = room.card("agent-card-10");
    room.let_pass(HALF_SECOND);
    room.click("agent-card-fold-11");
    let now = room.card("agent-card-10");
    assert!(now.top() > before.top(), "{now:?}, {before:?}");
    room.click("agent-card-10");
    assert_eq!(room.is_read(), None);
    room.let_pass(HALF_SECOND);
    room.click("agent-card-10");
    assert_eq!(room.is_read().as_deref(), Some("s10"));
}
