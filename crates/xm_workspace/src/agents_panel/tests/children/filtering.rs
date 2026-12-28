//! A count over the tree leaves only the cards of that state, with those over them.

use super::choosing::{ASKING, HALF_SECOND, under};
use super::folding::two_branches;
use super::*;

const DONE: &str = "agent-tree-state-Done";
const RUNNING: &str = "agent-tree-state-Running";

fn goes(over: &str, id: &str, state: &str) -> String {
    let state = json!({"state": state, "stopReason": "end_turn"});
    told(over, id, json!({"title": id, "state": state}))
}

/// a with c, d and e, b with f, and g. Two are done: c and g.
fn some() -> String {
    two_branches() + &goes("fake-1", "g", "idle")
}

impl Room<'_> {
    /// How many are not shown, if only some are.
    fn left_out(&mut self) -> Option<usize> {
        let tree = self.tree();
        tree.read_with(self.cx, |it, _| it.left_out())
    }

    /// Why the card of this one is there, if it is paler than the others.
    fn why(&mut self, name: &str) -> &'static str {
        let tree = self.tree();
        let key = |it: &Chat| {
            let mut rows = it.subagents().iter();
            rows.find(|it| it.name().text == name).map(|it| it.key)
        };
        let key = self.chat(key).unwrap();
        let whole = tree.read_with(self.cx, |it, cx| it.whole(it.card_of(key), cx));
        let said = whole.unwrap().state;
        match () {
            () if said.contains("for what is under it") => "over",
            () if said.contains("placed anew (F)") => "was",
            () => "",
        }
    }

    fn places(&mut self) -> Vec<gpui::Bounds<Pixels>> {
        let names = (0..7).map(|at| format!("agent-card-{at}").leak() as &'static str);
        names.map(|it| self.card(it)).collect()
    }
}

#[gpui::test]
fn a_count_leaves_its_cards_and_the_way_to_them(cx: &mut TestAppContext) {
    let mut room = open_chat("filter-count", &[], cx);
    room.open_tree(&some());
    let all = "a c d e b f g";
    assert_eq!((room.placed().as_str(), room.left_out()), (all, None));
    let before = room.places();
    room.click(DONE);
    assert_eq!(
        (room.placed().as_str(), room.left_out()),
        ("a c g", Some(4))
    );
    assert_eq!(["a", "c", "g"].map(|it| room.why(it)), ["over", "", ""]);
    // They are placed anew, and no click is for what was there before.
    assert_eq!(room.card("agent-card-6").top(), before[0].top());
    room.click("agent-card-0");
    assert_eq!(room.is_read(), None);
    room.let_pass(HALF_SECOND);
    room.click("agent-card-0");
    assert_eq!(room.is_read().as_deref(), Some("a"));

    // Again, and all are where they were.
    room.click(DONE);
    assert_eq!((room.placed().as_str(), room.left_out()), (all, None));
    assert_eq!(room.places(), before);

    // With the keyboard, one after the other.
    room.cx.dispatch_action(crate::ShowAgentTree);
    for (key, placed) in [
        ("s", "a d e b f"),
        ("s", "a c g"),
        ("s", all),
        ("s", "a d e b f"),
        ("escape", all),
    ] {
        room.types(key);
        assert_eq!(room.placed(), placed, "{key}");
    }
    // From one to the other the places of all are kept too, but not for other columns.
    room.types("s s");
    room.types("escape");
    assert_eq!(room.places(), before);
    // Also where they would not be if they were placed now: h is under g, which is longer now.
    room.cx.simulate_resize(gpui::size(px(1200.0), px(2200.0)));
    room.does(&goes("fake-1", "h", "running"));
    let more: String = (0..6).map(|it| under("g", &format!("g{it}"))).collect();
    room.does(&more);
    let (g, h) = ("agent-card-6", "agent-card-13");
    assert_eq!(room.card(g).left(), room.card(h).left());
    room.types("s escape");
    assert_eq!(room.card(g).left(), room.card(h).left());
    room.types("f cmd-0");
    assert!(room.card(g).left() != room.card(h).left());
    room.types("s cmd-- cmd-- escape");
    let (first, last) = (room.card("agent-card-0"), room.card(g));
    assert!(first.top() == last.top(), "{first:?} {last:?}");

    // Another chat has others.
    room.types("s");
    assert!(room.left_out().is_some());
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::leave));
    room.let_pass(HALF_SECOND);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.does(&some());
    assert_eq!((room.placed().as_str(), room.left_out()), (all, None));
}

#[gpui::test]
fn one_that_goes_on_stays_until_all_are_placed_anew(cx: &mut TestAppContext) {
    let mut room = open_chat("filter-stays", &[], cx);
    room.open_tree(&some());
    room.click(RUNNING);
    assert_eq!(room.placed(), "a d e b f");
    let before = [room.card("agent-card-3"), room.card("agent-card-5")];
    let [placed, _] = room.made();
    // It is there still and nothing moves, however often it goes on.
    room.does(&goes("d", "e", "idle"));
    assert_eq!(
        (room.placed().as_str(), room.why("e")),
        ("a d e b f", "was")
    );
    room.does(&goes("d", "e", "running"));
    assert_eq!((room.placed().as_str(), room.why("e")), ("a d e b f", ""));
    room.does(&goes("d", "e", "idle"));
    // One that has such ones under it stays for them, also when all are placed anew.
    room.does(&goes("a", "d", "idle"));
    assert_eq!(room.why("d"), "was");
    room.does(&goes("fake-1", "a", "idle"));
    room.does(&goes("a", "d", "running"));
    assert_eq!(room.why("a"), "over");
    room.does(&goes("fake-1", "a", "running"));
    let now = [room.card("agent-card-3"), room.card("agent-card-5")];
    assert_eq!((now, room.made()[0]), (before, placed));
    // One that comes to be of it comes there.
    room.does(&goes("fake-1", "g", "running"));
    assert_eq!(
        (room.placed().as_str(), room.left_out()),
        ("a d e b f g", Some(1))
    );
    room.types("f");
    assert_eq!(
        (room.placed().as_str(), room.left_out()),
        ("a d b f g", Some(2))
    );

    // There is none any more: it is said, and can be taken away.
    let all = [
        ("fake-1", "a"),
        ("a", "d"),
        ("fake-1", "b"),
        ("b", "f"),
        ("fake-1", "g"),
    ];
    room.does(&all.map(|it| goes(it.0, it.1, "idle")).concat());
    assert_eq!(
        (room.placed().as_str(), room.why("a")),
        ("a d b f g", "was")
    );
    room.types("f");
    assert_eq!((room.placed().as_str(), room.left_out()), ("", Some(7)));
    room.types("end down up");
    assert_eq!(room.chosen_card(), None);
    room.click(RUNNING);
    assert_eq!(
        (room.placed().as_str(), room.left_out()),
        ("a c d e b f g", None)
    );
}

#[gpui::test]
fn one_that_needs_the_user_is_gone_to_though_it_is_not_shown(cx: &mut TestAppContext) {
    let mut room = open_chat("filter-asking", &[], cx);
    room.open_tree(&some());
    room.click(DONE);
    room.does(&asks("e"));
    // It moves nothing here, and is said where it always is.
    assert_eq!(
        (room.placed().as_str(), room.left_out()),
        ("a c g", Some(4))
    );
    room.click(ASKING);
    assert_eq!(room.chosen_card().as_deref(), Some("e"));
    assert_eq!(
        (room.placed().as_str(), room.left_out()),
        ("a c d e g", Some(2))
    );
    assert_eq!((room.why("d"), room.why("e")), ("over", ""));
    // Also in one that is folded.
    room.types("home down space");
    assert_eq!(room.placed(), "a g");
    room.types("n");
    assert_eq!(room.placed(), "a c d e g");
    assert!(room.is_chosen_in_view());
    // One that goes on after it stays as others do, though it never was of the state.
    room.does(&goes("fake-1", "b", "requires_action"));
    room.types("n");
    assert_eq!(room.chosen_card().as_deref(), Some("b"));
    room.does(&goes("fake-1", "b", "running"));
    assert_eq!(
        (room.placed().as_str(), room.why("b")),
        ("a c d e b g", "was")
    );
}

#[gpui::test]
fn the_keys_and_what_is_folded_are_for_those_that_are_shown(cx: &mut TestAppContext) {
    let mut room = open_chat("filter-folded", &[], cx);
    room.open_tree(&(some() + &goes("fake-1", "h", "running")));
    let first = room.card("agent-card-0").left();
    // In the place of the chosen one, the nearest over it that is drawn.
    room.types("down down down down");
    assert_eq!(room.chosen_card().as_deref(), Some("e"));
    room.click(DONE);
    assert_eq!(room.chosen_card().as_deref(), Some("a"));
    room.types("end");
    assert_eq!(room.chosen_card().as_deref(), Some("g"));
    // What is folded stays so: its card says how many are in it, and is as the others.
    room.types("home down space");
    assert_eq!((room.placed().as_str(), room.why("a")), ("a g", ""));
    room.types("escape");
    assert_eq!(room.placed(), "a b f g h");
    // The first that is drawn is not the first there is.
    room.does(&goes("b", "f", "idle"));
    room.does(&(goes("a", "c", "running") + &goes("fake-1", "g", "running")));
    room.click(DONE);
    assert_eq!(room.placed(), "b f");
    assert_eq!(room.card("agent-card-4").left(), first);
    room.types("home down");
    assert_eq!(room.chosen_card().as_deref(), Some("b"));
}

#[gpui::test]
fn the_chosen_one_is_brought_in_view(cx: &mut TestAppContext) {
    let mut room = open_chat("filter-view", &[], cx);
    room.cx.simulate_resize(gpui::size(px(760.0), px(700.0)));
    let state = |it: usize| ["idle", "running"][it % 2];
    let all = (0..60).map(|it| goes("fake-1", &format!("s{it}"), state(it)));
    room.open_tree(&all.collect::<String>());
    room.types("end");
    let tree = room.tree();
    for key in ["s", "escape"] {
        tree.update(room.cx, |it, cx| it.scroll_to_start(cx));
        room.cx.run_until_parked();
        room.types(key);
        assert_eq!(room.chosen_card().as_deref(), Some("s59"));
        assert!(room.is_chosen_in_view(), "{key}");
    }
}
