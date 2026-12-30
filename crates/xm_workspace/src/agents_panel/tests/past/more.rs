//! What is under the rows, with the keyboard; and the list is left with it.

use super::*;

impl Room<'_> {
    fn is_at_more(&mut self) -> bool {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| it.past.is_more)
    }

    fn chosen_row(&mut self) -> usize {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| it.past.chosen)
    }
}

#[gpui::test]
fn more_are_asked_for_with_the_keyboard(cx: &mut TestAppContext) {
    let all = ["a", "b", "c", "d", "e"].map(|it| (it, json!(it.repeat(3)), "say old"));
    let mut room = open_list("past-more-keys", &all, &["--page=2"], cx);
    room.until_past(2);
    room.cx.simulate_keystrokes("down");
    assert!(!room.is_at_more());
    let is_last = |room: &mut Room| room.panel.read_with(room.cx, |it, _| it.past.is_chosen(1));
    assert!(is_last(&mut room));
    room.cx.simulate_keystrokes("down down");
    assert!(room.is_at_more() && !is_last(&mut room));
    // Neither is for what is not a chat, nor a key that is held.
    room.cx.simulate_keystrokes("delete f2");
    room.press_enter(true);
    assert!(room.asked_over().is_none() && !room.is_drawn("agent-past-name"));
    assert!(room.is_at_more());
    assert_eq!(room.past_names().len(), 2);
    // What is done to a row chooses that.
    let row = room.cx.debug_bounds("agent-past-0").unwrap().center();
    room.cx
        .simulate_mouse_move(row, None, gpui::Modifiers::default());
    room.click("agent-past-delete-0");
    room.cx.simulate_keystrokes("escape");
    assert_eq!((room.is_at_more(), room.chosen_row()), (false, 0));
    room.cx.simulate_keystrokes("end");
    room.press_enter(false);
    room.until_past(4);
    assert!(room.is_at_more(), "there are more");
    room.press_enter(false);
    room.until_past(5);
    // The first that came is chosen, and an Enter for more does not open it.
    assert_eq!((room.is_at_more(), room.chosen_row()), (false, 4));
    room.press_enter(false);
    assert!(room.is_listing());
    room.cx.simulate_keystrokes("home end");
    assert_eq!((room.is_at_more(), room.chosen_row()), (false, 4));
    room.cx.executor().advance_clock(Duration::from_millis(500));
    room.press_enter(false);
    assert!(!room.is_listing());
}

#[gpui::test]
fn the_list_is_tried_again_and_left_with_the_keyboard(cx: &mut TestAppContext) {
    let account = std::env::temp_dir().join(format!("xm-account-keys-{}", std::process::id()));
    let its = format!("--account={}", account.display());
    let all = [
        ("a", json!("One"), "say old"),
        ("b", json!("Two"), "say old"),
    ];
    let args = [&*its, "--past-signed-in", "--page=1"];
    let mut room = open_list("past-again-keys", &all, &args, cx);
    room.until_failed();
    // It is all there is.
    assert!(room.is_at_more());
    std::fs::write(&account, "").unwrap();
    room.press_enter(false);
    room.until_past(1);
    // There are more, and the first is what one came for.
    assert_eq!((room.is_at_more(), room.chosen_row()), (false, 0));
    room.press_enter(false);
    assert!(room.is_listing());
    room.cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("escape").unwrap(),
        is_held: true,
    });
    assert!(room.is_listing());
    room.go_by(Duration::from_millis(500));
    // The field of a name takes the first.
    room.cx.simulate_keystrokes("f2 escape");
    assert!(room.is_listing());
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.state(), None);
    let chosen = room.panel.update_in(room.cx, |it, window, _| {
        let its = it.choices.last.clone();
        (its, it.focus_handle.is_focused(window))
    });
    let past = super::super::super::choice::Choice::Past(key("acme", "fake"));
    assert_eq!(chosen, (Some(past), true));

    // The next list starts at its first.
    room.click(LINK);
    room.until_past(1);
    room.cx.simulate_keystrokes("end");
    assert!(room.is_at_more());
    room.cx.simulate_keystrokes("escape");
    room.click(LINK);
    room.until_past(1);
    assert_eq!((room.is_at_more(), room.chosen_row()), (false, 0));
    room.press_enter(false);
    assert!(!room.is_listing(), "nothing was there before");
    room.until(ChatState::Ready);
    std::fs::remove_file(&account).unwrap();
}
