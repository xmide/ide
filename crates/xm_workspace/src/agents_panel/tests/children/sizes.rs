//! The cards of the tree are drawn in another size, and all of it is brought in view.

use gpui::{ScrollDelta, ScrollWheelEvent, TouchPhase, point};

use super::choosing::{HALF_SECOND, under};
use super::folding::two_branches;
use super::*;

const TOO_LONG: &str = "agent-tree-too-long";

impl Room<'_> {
    fn size(&mut self) -> usize {
        let tree = self.tree();
        tree.read_with(self.cx, |it, _| it.size)
    }

    fn scrolls(&mut self, delta: ScrollDelta, touch_phase: TouchPhase, modifiers: Modifiers) {
        let position = self.card("agent-card-0").center();
        self.scrolls_at(position, delta, touch_phase, modifiers);
    }

    fn scrolls_at(
        &mut self,
        position: gpui::Point<Pixels>,
        delta: ScrollDelta,
        touch_phase: TouchPhase,
        modifiers: Modifiers,
    ) {
        self.cx.simulate_event(ScrollWheelEvent {
            position,
            delta,
            modifiers,
            touch_phase,
        });
        self.cx.run_until_parked();
    }
}

fn notch(by: f32) -> ScrollDelta {
    ScrollDelta::Lines(point(0.0, by))
}

fn many(count: usize) -> String {
    let its = (0..count).map(|it| under("fake-1", &format!("s{it}")));
    its.collect()
}

#[gpui::test]
fn a_smaller_card_says_less_and_the_rest_beside_the_pointer(cx: &mut TestAppContext) {
    let mut room = open_chat("size-says", &[], cx);
    // Before there is any, as what was drawn once is still told of.
    room.open_tree("nothing");
    room.types("cmd-- cmd--");
    let what = |id| told("fake-1", id, json!({"description": "Looks at it"}));
    room.does(&(two_branches() + &what("a") + &what("b") + &asks("e")));
    room.let_pass(HALF_SECOND);
    room.click("agent-card-fold-0");
    let tree = room.tree();
    let whole = |room: &mut Room, at: usize| {
        let key = room.chat(|it| it.subagents()[at].key);
        let whole = tree
            .read_with(room.cx, |it, cx| it.whole(it.card_of(key), cx))
            .unwrap();
        (whole.over.map(|it| it.text.to_string()), whole.state)
    };
    // The name, how it goes, how many are in it, and that one of those needs the user.
    let [small, state, count, asked] = [
        room.card("agent-card-0"),
        room.card("agent-card-state-0"),
        room.card("agent-card-fold-0"),
        room.card("agent-card-asked-0"),
    ];
    for its in [state, count, asked] {
        assert!(its.bottom() <= small.bottom() && its.right() <= small.right());
    }
    assert!(state.right() <= count.left());
    for more in [
        "agent-card-whose-0",
        "agent-card-folded-0",
        "agent-card-said-4",
    ] {
        assert!(!room.is_drawn(more), "{more}");
    }
    let (over, said) = whole(&mut room, 0);
    assert_eq!(over.as_deref(), Some("the chat"));
    assert!(said.ends_with("1 needs you, 1 running, 1 done."), "{said}");

    room.types("cmd-+");
    // How those go that are folded is in the place of whose it is.
    assert!(room.is_drawn("agent-card-whose-4") && !room.is_drawn("agent-card-whose-0"));
    assert!(room.is_drawn("agent-card-folded-0") && !room.is_drawn("agent-card-said-4"));
    assert!(whole(&mut room, 0).0.is_some());
    room.types("cmd-+");
    assert!(room.is_drawn("agent-card-whose-0") && room.is_drawn("agent-card-said-4"));
    assert_eq!(whole(&mut room, 0).0, None);
    // What it says has room in the larger ones too.
    for by in [1.0, 1.25, 1.5] {
        let (card, folded) = (room.card("agent-card-0"), room.card("agent-card-folded-0"));
        assert!(card.size.height == px(96.0 * by) && folded.bottom() <= card.bottom());
        room.types("cmd-+");
    }
}

#[gpui::test]
fn the_keys_are_for_it_while_it_has_the_keyboard(cx: &mut TestAppContext) {
    let mut room = open_chat("size-keys", &[], cx);
    room.open_tree(&many(3));
    for (key, size) in [
        ("cmd-+", 3),
        ("cmd-=", 4),
        // There is none larger.
        ("cmd-+", 4),
        ("cmd-0", 2),
        ("cmd--", 1),
        ("cmd-shift-=", 2),
        ("cmd-shift-+", 3),
        ("cmd-shift-0", 2),
        ("- + 0 = alt-- ctrl-0", 2),
        ("cmd-- cmd-- cmd--", 0),
    ] {
        room.types(key);
        assert_eq!(room.size(), size, "{key}");
    }
    // At its limit nothing moves, and a click is taken at once.
    room.let_pass(HALF_SECOND);
    room.types("cmd--");
    room.click("agent-card-1");
    assert_eq!(room.is_read().as_deref(), Some("s1"));
    assert!(room.has_messages_the_keyboard());
    room.types("cmd-0");
    assert_eq!(room.size(), 0);

    room.click("agent-tree-larger");
    assert_eq!(room.size(), 1);
    // All of them moved.
    room.click("agent-card-0");
    assert_eq!(room.is_read().as_deref(), Some("s1"));
    room.click("agent-tree-smaller");
    assert_eq!(room.size(), 0);

    // It is of the tab, also with another chat.
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::leave));
    room.let_pass(HALF_SECOND);
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.does(&many(1));
    assert_eq!((room.size(), room.chosen_card()), (0, None));
}

#[gpui::test]
fn what_is_under_the_pointer_or_chosen_stays_where_it_is(cx: &mut TestAppContext) {
    let mut room = open_chat("size-stays", &[], cx);
    room.cx.simulate_resize(gpui::size(px(1200.0), px(1100.0)));
    room.open_tree(&many(300));
    // Somewhere in the middle: at the ends there is not always more to scroll.
    room.types("pagedown ".repeat(12).trim());
    let named = |room: &mut Room, name: &str| -> &'static str {
        let at = |it: &Chat| {
            let mut rows = it.subagents().iter();
            rows.position(|it| it.name().text == name).unwrap()
        };
        format!("agent-card-{}", room.chat(at).unwrap()).leak()
    };
    let tree = room.tree();
    let key = tree.read_with(room.cx, |it, _| it.chosen);
    let chosen = room.chosen_card().unwrap();
    let chosen = named(&mut room, &chosen);
    for keys in ["cmd--", "cmd--", "cmd-0", "cmd-+", "cmd-+", "cmd-0"] {
        let before = room.card(chosen).center().y;
        room.types(keys);
        let now = room.card(chosen).center().y;
        // The row is over the card in part, for the lines.
        assert!((now - before).abs() < px(10.0), "{keys}: {before} {now}");
        assert!(room.is_chosen_in_view());
    }

    // With the pointer it is the one under it, wherever the chosen one goes. It can be in another
    // column then, but it is as high as it was.
    let command = Modifiers::secondary_key();
    room.types("up up right");
    for by in [-1.0, -1.0, 1.0, 1.0, 1.0] {
        let place = room.card(chosen).center();
        room.scrolls_at(place, notch(by), TouchPhase::Moved, command);
        // Where it was is still told of if it is not drawn.
        assert!(tree.read_with(room.cx, |it, _| it.is_in_view(key.unwrap())));
        let now = room.card(chosen);
        assert!(
            now.top() <= place.y && place.y <= now.bottom(),
            "{by}: {now:?}"
        );
    }
}

#[gpui::test]
fn the_wheel_goes_in_steps(cx: &mut TestAppContext) {
    let mut room = open_chat("size-wheel", &[], cx);
    room.open_tree(&many(40));
    let (none, command) = (Modifiers::default(), Modifiers::secondary_key());
    let pixels = |by: f32| ScrollDelta::Pixels(point(px(0.0), px(by)));
    // Without Command it only scrolls, and with it only the size changes.
    let first = room.card("agent-card-0");
    room.scrolls(notch(-1.0), TouchPhase::Moved, none);
    let scrolled = room.card("agent-card-0");
    assert!(room.size() == 2 && scrolled.top() < first.top());
    room.scrolls(notch(3.0), TouchPhase::Moved, command);
    room.scrolls(notch(0.0), TouchPhase::Moved, command);
    assert_eq!(room.size(), 3);
    room.scrolls(notch(-0.1), TouchPhase::Moved, command);
    assert_eq!(room.size(), 2);

    // Of a trackpad a step for each part of the way.
    room.scrolls(pixels(0.0), TouchPhase::Started, command);
    for (by, size) in [(-30.0, 2), (-30.0, 2), (-30.0, 1), (-70.0, 1), (-20.0, 0)] {
        room.scrolls(pixels(by), TouchPhase::Moved, command);
        assert_eq!(room.size(), size, "{by}");
    }
    room.scrolls(pixels(70.0), TouchPhase::Moved, command);
    // What goes on once the fingers have left it is for none, however long.
    room.scrolls(pixels(0.0), TouchPhase::Ended, command);
    for _ in 0..5 {
        room.let_pass(Duration::from_millis(100));
        room.scrolls(pixels(90.0), TouchPhase::Moved, command);
    }
    assert_eq!(room.size(), 0);
    // Nor does it scroll when Command is let go meanwhile, until the fingers are there again.
    let still = room.card("agent-card-0");
    room.scrolls(pixels(-90.0), TouchPhase::Moved, none);
    assert_eq!((room.size(), room.card("agent-card-0")), (0, still));
    room.scrolls(pixels(0.0), TouchPhase::Started, none);
    room.scrolls(pixels(-90.0), TouchPhase::Moved, none);
    room.scrolls(pixels(0.0), TouchPhase::Ended, none);
    let scrolled = room.card("agent-card-0");
    assert!(scrolled.top() < still.top());
    room.scrolls(pixels(90.0), TouchPhase::Moved, none);
    assert!(room.card("agent-card-0").top() > scrolled.top());
    // Also when it began before Command was held. The wheel of a mouse is not that.
    room.scrolls(pixels(0.0), TouchPhase::Started, none);
    room.scrolls(pixels(0.0), TouchPhase::Ended, none);
    room.scrolls(pixels(90.0), TouchPhase::Moved, command);
    assert_eq!(room.size(), 0);
    room.scrolls(notch(1.0), TouchPhase::Moved, command);
    assert_eq!(room.size(), 1);
    // The next time it begins anew: what was left of the last is not for it.
    room.scrolls(pixels(0.0), TouchPhase::Started, command);
    room.scrolls(pixels(70.0), TouchPhase::Moved, command);
    assert_eq!(room.size(), 1);
    room.scrolls(pixels(10.0), TouchPhase::Moved, command);
    assert_eq!(room.size(), 2);
    // One that says nothing of its fingers is heard again after a moment.
    room.scrolls(pixels(0.0), TouchPhase::Ended, command);
    room.let_pass(Duration::from_millis(200));
    room.scrolls(pixels(80.0), TouchPhase::Moved, command);
    assert_eq!(room.size(), 3);
}

#[gpui::test]
fn all_of_it_is_brought_in_view_or_it_is_said(cx: &mut TestAppContext) {
    let mut room = open_chat("size-all", &[], cx);
    room.cx.simulate_resize(gpui::size(px(1200.0), px(1100.0)));
    room.open_tree(&many(4));
    // No larger than it is at first.
    for keys in ["cmd-- cmd-- f", "cmd-+ f"] {
        room.types(keys);
        assert_eq!(room.size(), 2, "{keys}");
    }
    // The largest of the sizes that all of it has room in, whichever it had.
    let tree = room.tree();
    let is_all = |room: &mut Room| tree.read_with(room.cx, |it, _| it.is_all_in_view());
    let mut sizes = Vec::new();
    for count in (4..100).step_by(4) {
        room.does(&many(count));
        room.types("end f");
        let size = room.size();
        for keys in ["cmd-- cmd-- cmd-- f", "cmd-0 cmd-+ cmd-+ f"] {
            room.types(keys);
            assert_eq!(room.size(), size, "{keys}, {count}");
        }
        if !is_all(&mut room) {
            break;
        }
        assert!(!room.is_drawn(TOO_LONG));
        room.types("cmd-+");
        assert!(size == 2 || !is_all(&mut room), "{count}");
        sizes.push(size);
    }
    sizes.dedup();
    assert_eq!(sizes, [2, 1, 0]);
    // What has no room in the smallest is in that one, and it is said.
    assert!(room.size() == 0 && room.is_drawn(TOO_LONG));
}

#[gpui::test]
fn all_of_it_is_placed_anew_to_have_room(cx: &mut TestAppContext) {
    let mut room = open_chat("size-anew", &[], cx);
    room.cx.simulate_resize(gpui::size(px(1200.0), px(1100.0)));
    // Two columns, of which one gets long: it has no room, and there is some in the other.
    let first = |of: &str, count: usize| -> String {
        let its = (0..count).map(|it| under(of, &format!("{of}{it}")));
        its.collect()
    };
    room.open_tree(&many(4));
    room.does(&(first("s0", 3) + &first("s2", 3)));
    let tree = room.tree();
    let is_all = |room: &mut Room| tree.read_with(room.cx, |it, _| it.is_all_in_view());
    assert!(!is_all(&mut room));
    room.types("f");
    assert!(room.size() == 2 && is_all(&mut room));
}

#[gpui::test]
fn from_size_to_size_the_tree_does_not_go_away(cx: &mut TestAppContext) {
    let mut room = open_chat("size-wander", &[], cx);
    room.cx.simulate_resize(gpui::size(px(1900.0), px(900.0)));
    room.open_tree(&many(400));
    room.types("pagedown ".repeat(9).trim());
    let tree = room.tree();
    let row = |room: &mut Room| tree.read_with(room.cx, |it, _| it.chosen_row());
    let card = |room: &mut Room| {
        let name = room.chosen_card().unwrap();
        let at = room.chat(|it| {
            let mut rows = it.subagents().iter();
            rows.position(|it| it.name().text == name).unwrap()
        });
        room.card(format!("agent-card-{}", at.unwrap()).leak())
    };
    let mut place = card(&mut room).center();
    let command = Modifiers::secondary_key();
    let before = row(&mut room);
    for _ in 0..5 {
        for by in [-1.0, -1.0, 1.0, 1.0, 1.0, 1.0, -1.0, -1.0] {
            room.scrolls_at(place, notch(by), TouchPhase::Moved, command);
        }
        assert_eq!((room.size(), row(&mut room)), (2, before.clone()));
    }

    // Once it was scrolled, or for another place, it is the card that is there now.
    let rows = |by: f32| ScrollDelta::Pixels(point(px(0.0), px(by)));
    room.scrolls_at(
        place,
        rows(-3.0 * 116.0),
        TouchPhase::Moved,
        Modifiers::default(),
    );
    for _ in 0..2 {
        room.let_pass(HALF_SECOND);
        room.cx.simulate_click(place, Modifiers::default());
        assert!(card(&mut room).contains(&place));
        room.scrolls_at(place, notch(-1.0), TouchPhase::Moved, command);
        let now = card(&mut room);
        assert!(now.top() <= place.y && place.y <= now.bottom(), "{now:?}");
        // The one over it, in the size that they have now.
        place = now.center() - point(px(0.0), px(66.0));
    }
}
