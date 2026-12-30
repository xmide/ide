//! The chats of before that are renamed and deleted from their list.

use gpui::{EntityInputHandler, MouseButton};

use super::*;
use crate::NotificationCenter;
use crate::agent_messages::words;

const NAME: &str = "agent-past-name";
const HALF_SECOND: Duration = Duration::from_millis(500);

fn three() -> [(&'static str, Value, &'static str); 3] {
    [
        ("a", json!("One"), "say old"),
        ("b", json!("Two"), "say old"),
        ("c", json!("Three"), "say old"),
    ]
}

impl Room<'_> {
    /// The pointer comes over a row.
    pub(super) fn point_at(&mut self, row: &'static str) {
        self.cx.run_until_parked();
        let at = self.cx.debug_bounds(row).unwrap().center();
        self.cx.simulate_mouse_move(at, None, Modifiers::default());
        self.cx.run_until_parked();
    }

    /// The word beside the name of each.
    fn past_words(&mut self) -> Vec<String> {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, cx| {
            let now = (jiff::Timestamp::now(), jiff::tz::TimeZone::UTC);
            let rows = it.chat.read(cx).chat().unwrap().past_rows();
            let words = rows.iter().map(|its| it.past_state(&its.past, &now, cx));
            words.map(|it| it.word).collect()
        })
    }

    fn until_word(&mut self, at: usize, word: &str) {
        self.until_chat(word, |it| {
            let past = &it.past_rows()[at].past;
            it.past_work(past).is_some_and(|it| it.0 == word)
        });
    }

    fn until_free(&mut self) {
        self.until_chat("the answer", |it| {
            let mut rows = it.past_rows().iter();
            rows.all(|its| it.past_work(&its.past).is_none())
        });
        self.cx.run_until_parked();
    }

    pub(super) fn is_naming(&mut self) -> bool {
        self.cx.run_until_parked();
        self.panel
            .read_with(self.cx, |it, _| it.past.naming.is_some())
    }

    fn chosen_past(&mut self) -> usize {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| it.past.chosen)
    }

    /// What the user was told since this was asked.
    fn was_told(&mut self) -> String {
        self.cx.run_until_parked();
        self.cx.update(|_, cx| {
            NotificationCenter::global(cx).update(cx, |it, cx| {
                let told = it.shown().map(|(id, it)| (id, it.text.to_string()));
                let (ids, texts): (Vec<_>, Vec<_>) = told.unzip();
                ids.into_iter().for_each(|id| it.dismiss(id, cx));
                texts.concat()
            })
        })
    }

    fn hold_down(&mut self, key: &str) {
        self.cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held: true,
        });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn one_is_deleted_only_after_a_yes(cx: &mut TestAppContext) {
    let mut room = open_list("past-delete", &three(), &[], cx);
    room.until_past(3);
    assert!(!room.is_drawn("agent-past-delete-1"));
    room.point_at("agent-past-1");
    room.click("agent-past-delete-1");
    let (name, text) = room.asked_over().unwrap();
    assert_eq!(name, "Two");
    for part in [
        "Last used: 2 Jan 2020",
        "The fake is asked",
        "cannot be undone",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(room.is_listing(), "the click was not for the row");
    // A yes that is too soon is none, nor is a key.
    room.click("ssh-yes");
    room.cx.executor().advance_clock(HALF_SECOND);
    room.press_enter(false);
    assert!(room.asked_over().is_some());
    room.click("ssh-no");
    assert!(room.asked_over().is_none());
    assert_eq!(room.past_words(), ["2 Jan 2020"; 3]);

    // From the keyboard too, but not with a key that is held.
    assert!(room.has_list_the_keyboard());
    room.hold_down("backspace");
    assert!(room.asked_over().is_none());
    for key in ["backspace", "delete"] {
        room.cx.simulate_keystrokes(key);
        assert_eq!(room.asked_over().unwrap().0, "Two", "{key}");
        room.cx.simulate_keystrokes("escape");
        assert!(room.asked_over().is_none());
    }
    room.cx.simulate_keystrokes("delete");
    room.answer("ssh-yes");
    room.until_past(2);
    assert_eq!(room.past_names(), ["One", "Three"]);
}

#[gpui::test]
fn the_question_says_which_one_and_its_name_says_nothing_else(cx: &mut TestAppContext) {
    let long = format!("Same\n\nIt is kept.\u{202e}{}", "x".repeat(5000));
    let all = [
        ("a", json!("Same"), ""),
        ("b", json!(null), ""),
        ("c", json!("Same"), ""),
        ("d", json!(long), ""),
    ];
    let mut room = open_list("past-which", &all, &[], cx);
    room.until_past(4);
    let mut ask = |keys: &str| {
        room.cx.simulate_keystrokes(keys);
        let asked = room.asked_over().unwrap();
        room.cx.simulate_keystrokes("escape");
        asked
    };
    let (name, text) = ask("end up delete");
    assert_eq!(name, "Same");
    assert!(text.starts_with("It is #2 of those that read so"), "{text}");
    let (name, text) = ask("up delete");
    assert_eq!(name, "");
    assert!(text.starts_with("It has no name. "), "{text}");
    let (name, text) = ask("end delete");
    assert!(name.starts_with("Same It is kept.\u{fffd}x"), "{name}");
    assert!(name.contains('\u{2026}') && name.chars().count() < 200);
    assert!(!text.contains("kept.") && !text.contains("xx"), "{text}");
}

#[gpui::test]
fn the_one_that_was_asked_about_is_deleted_wherever_it_is(cx: &mut TestAppContext) {
    let mut room = open_list("past-moved", &three(), &[], cx);
    room.until_past(3);
    room.cx.simulate_keystrokes("end delete");
    // Another goes meanwhile, as from a list that came anew.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.pretend_yes(0, cx);
        // Asked once, however often.
        it.ask_to_delete_past(1, "", cx);
    });
    room.until_past(2);
    room.answer("ssh-yes");
    room.until_past(1);
    assert_eq!(room.past_names(), ["Two"]);
    assert!(room.asked_over().is_none());

    // Once the list is gone nothing is deleted. The first key would be for the one that was there.
    room.go_by(Duration::from_millis(500));
    room.cx.simulate_keystrokes("delete");
    chat.update(room.cx, |it, cx| it.open_past(0, cx));
    room.until(ChatState::Ready);
    room.answer("ssh-yes");
    assert!(room.was_told().contains("was not deleted: it was renamed"));
    assert!(room.chat(|it| it.past_rows().len()) == Some(1));
}

#[gpui::test]
fn a_click_is_not_for_the_row_that_came_under_it(cx: &mut TestAppContext) {
    let mut room = open_list("past-under", &three(), &[], cx);
    room.until_past(3);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    // The button goes down on one and up on the next.
    let at = room.cx.debug_bounds("agent-past-0").unwrap().center();
    let none = Modifiers::default();
    room.cx.simulate_keystrokes("down");
    room.cx.simulate_mouse_down(at, MouseButton::Left, none);
    chat.update(room.cx, |it, cx| it.pretend_yes(0, cx));
    room.until_past(2);
    assert_eq!(room.chosen_past(), 0, "it is still that one");
    room.cx.executor().advance_clock(HALF_SECOND);
    room.cx.simulate_mouse_up(at, MouseButton::Left, none);
    room.cx.run_until_parked();
    assert!(room.is_listing());
    chat.update(room.cx, |it, cx| it.pretend_yes(0, cx));
    room.until_past(1);
    room.point_at("agent-past-0");
    for name in ["agent-past-0", "agent-past-rename-0", "agent-past-delete-0"] {
        room.click(name);
        assert!(room.is_listing() && !room.is_naming(), "{name}");
        assert!(room.asked_over().is_none(), "{name}");
    }
    room.cx.executor().advance_clock(HALF_SECOND);
    room.click("agent-past-0");
    assert!(!room.is_listing());
}

#[gpui::test]
fn one_is_renamed_in_its_row_as_the_agent_has_it(cx: &mut TestAppContext) {
    let mut room = open_list("past-rename", &three(), &[], cx);
    room.until_past(3);
    room.point_at("agent-past-1");
    room.click("agent-past-rename-1");
    assert!(room.is_naming() && room.is_drawn_now(NAME));
    // All of it is selected. The fake takes the full stop away.
    room.cx.simulate_input("Other.");
    room.press_enter(false);
    assert!(room.has_list_the_keyboard() && !room.is_drawn_now(NAME));
    room.until_free();
    assert_eq!(room.past_names(), ["One", "Other", "Three"]);
    assert_eq!(room.chosen_past(), 1);

    // Held on, Enter opens nothing, and it does not give a name.
    room.press_enter(true);
    room.hold_down("f2");
    assert!(room.is_listing() && !room.is_naming());
    room.cx.simulate_keystrokes("f2");
    room.cx.simulate_input("New");
    room.press_enter(true);
    assert!(room.is_naming());
    // Up, and what deletes, are the field's.
    room.cx.simulate_keystrokes("up backspace delete");
    assert!(room.is_naming() && room.chosen_past() == 1 && room.asked_over().is_none());
    room.cx.simulate_input("Given up");
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.past_words()[1], "2 Jan 2020");
    assert!(room.has_list_the_keyboard() && !room.is_naming());
    // As it was, or empty, it is not given.
    for name in ["", " \t ", "Other"] {
        room.cx.simulate_keystrokes("f2 cmd-a backspace");
        room.cx.simulate_input(name);
        room.press_enter(false);
        assert!(!room.is_naming());
        assert_eq!(room.past_words()[1], "2 Jan 2020", "{name:?}");
    }
    // Nor after a click elsewhere, which opens nothing in the field itself.
    room.cx.simulate_keystrokes("f2");
    room.cx.simulate_input("Never");
    room.click(NAME);
    assert!(room.is_naming() && room.is_listing());
    room.panel
        .update_in(room.cx, |it, window, _| window.focus(&it.past.focus));
    assert!(!room.is_naming());
    assert_eq!(room.past_names()[1], "Other");
}

#[gpui::test]
fn a_name_is_one_line_and_not_given_while_it_is_composed(cx: &mut TestAppContext) {
    let all = [("a", json!("One\n\nline"), "")];
    let mut room = open_list("past-compose", &all, &[], cx);
    room.until_past(1);
    room.cx.simulate_keystrokes("f2");
    let editor = room
        .panel
        .read_with(room.cx, |it, _| it.past.naming.as_ref().unwrap().1.clone());
    let text = |room: &mut Room| editor.read_with(room.cx, |it, _| it.buffer().text());
    assert_eq!(text(&mut room), "One line");
    editor.update_in(room.cx, |it, window, cx| {
        it.replace_and_mark_text_in_range(None, "ni", None, window, cx);
    });
    room.press_enter(false);
    room.cx.simulate_keystrokes("escape");
    assert!(room.is_naming());
    let long = format!("a\nb {}", "x".repeat(2000));
    editor.update_in(room.cx, |it, window, cx| {
        it.replace_text_in_range(None, "n", window, cx);
        it.set_selections(xm_text::Selection::new(0, it.buffer().len()).into(), cx);
        it.replace_text_in_range(None, &long, window, cx);
    });
    room.press_enter(false);
    room.until_free();
    let title = room.chat(|it| it.past_rows()[0].past.title().unwrap().to_owned());
    assert_eq!(title.unwrap(), format!("a b {}", "x".repeat(996)));
    assert_eq!(room.past_names(), [words(&long.replace('\n', " "), 80)]);
}

#[gpui::test]
fn what_the_agent_does_not_do_is_said(cx: &mut TestAppContext) {
    let mut room = open_list("past-keeps", &three(), &["--keeps"], cx);
    room.until_past(3);
    room.cx.simulate_keystrokes("delete");
    room.answer("ssh-yes");
    room.until_word(0, "Not deleted");
    assert!(room.is_drawn_now("agent-past-undone"));
    let why = room.chat(|it| it.past_work(&it.past_rows()[0].past).unwrap().1);
    let why = why.unwrap();
    assert_eq!(why.text, "The fake did not delete this chat.");
    assert!(why.said.unwrap().contains("it is kept"));
    assert_eq!(room.was_told(), "", "the list says it");
    // It is that of the chosen one. One can try again, and do another.
    room.cx.simulate_keystrokes("down");
    assert!(!room.is_drawn_now("agent-past-undone"));
    room.cx.simulate_keystrokes("f2 x");
    room.press_enter(false);
    room.until_word(1, "Not renamed");
    assert_eq!(
        room.past_words(),
        ["Not deleted", "Not renamed", "2 Jan 2020"]
    );
    assert_eq!(room.past_names()[1], "Two");
    room.cx.simulate_keystrokes("up delete");
    assert!(room.asked_over().is_some());
}

#[gpui::test]
fn nothing_else_is_done_with_one_while_the_agent_is_asked(cx: &mut TestAppContext) {
    let mut room = open_list("past-asked", &three(), &["--change=never"], cx);
    room.until_past(3);
    // Not for a name that is as it was, or given up.
    room.cx.simulate_keystrokes("end f2 enter f2 x escape home");
    room.cx.simulate_keystrokes("delete");
    room.answer("ssh-yes");
    room.cx.simulate_keystrokes("down f2 x enter");
    assert_eq!(
        room.past_words(),
        ["Deleting\u{2026}", "Renaming\u{2026}", "2 Jan 2020"]
    );
    room.cx.simulate_keystrokes("up");
    assert!(!room.is_drawn("agent-past-undone"));
    for key in ["f2", "delete", "enter"] {
        room.cx.simulate_keystrokes(key);
        assert!(room.is_listing() && !room.is_naming(), "{key}");
        assert!(room.asked_over().is_none(), "{key}");
    }
    for (row, button, is_there) in [
        ("agent-past-0", "agent-past-delete-0", false),
        ("agent-past-1", "agent-past-rename-1", false),
        ("agent-past-2", "agent-past-delete-2", true),
    ] {
        room.point_at(row);
        assert_eq!(room.is_drawn(button), is_there, "{button}");
    }
    // Nor after a yes that comes while it is renamed, which is said.
    room.cx.simulate_keystrokes("end delete");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.rename_past(2, "x", cx));
    room.was_told();
    room.answer("ssh-yes");
    assert!(room.was_told().contains("not deleted: it was renamed"));
    // Who leaves the list is told that it is not known.
    room.click("agent-leave");
    let notice = room
        .panel
        .read_with(room.cx, |it, cx| it.chat.read(cx).notice.clone());
    assert!(notice.unwrap().contains("did not say whether it deleted"));
}

#[gpui::test]
fn of_an_agent_that_ends_before_it_answers_nobody_knows(cx: &mut TestAppContext) {
    let mut room = open_list("past-gone", &three(), &["--change=crash"], cx);
    room.until_past(3);
    room.cx.simulate_keystrokes("delete");
    room.answer("ssh-yes");
    room.until(ChatState::Over);
    let problem = room.problem();
    assert!(
        problem.contains("did not say whether it deleted"),
        "{problem}"
    );
}

#[cfg(unix)]
#[gpui::test]
fn of_an_agent_that_does_not_listen_any_more_nobody_knows(cx: &mut TestAppContext) {
    let mut room = open_list("past-closes", &three(), &["--change=close"], cx);
    room.until_past(3);
    room.cx.simulate_keystrokes("delete");
    room.answer("ssh-yes");
    room.until_word(0, "Not known");
    assert!(room.is_listing() && room.is_drawn_now("agent-past-undone"));
    room.click("agent-leave");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let notice = chat.read_with(room.cx, |it, _| it.notice.clone());
    assert!(notice.unwrap().contains("did not say whether it deleted"));
}

#[gpui::test]
fn a_no_that_comes_after_another_was_opened_is_told(cx: &mut TestAppContext) {
    let mut room = open_list("past-late", &three(), &["--change=late"], cx);
    room.until_past(3);
    room.cx.simulate_keystrokes("delete");
    room.answer("ssh-yes");
    room.click("agent-past-1");
    room.until(ChatState::Ready);
    let told = room.was_told();
    assert!(
        told.contains("did not delete this chat") && told.contains("it is late"),
        "{told}"
    );
    // Once.
    room.run("say more");
    assert_eq!(room.was_told(), "");
}

#[gpui::test]
fn a_chat_that_is_refused_says_nothing_of_one_that_is_still_deleted(cx: &mut TestAppContext) {
    let mut all = three();
    all[1].2 = "fail gone";
    let mut room = open_list("past-both", &all, &["--change=never"], cx);
    room.until_past(3);
    room.cx.simulate_keystrokes("delete");
    room.answer("ssh-yes");
    room.click("agent-past-1");
    room.until(ChatState::Over);
    let problem = room.problem();
    assert!(problem.contains("did not open"), "{problem}");
    assert!(!problem.contains("deleted"), "{problem}");
}

#[gpui::test]
fn an_agent_that_only_lists_is_not_asked_for_more(cx: &mut TestAppContext) {
    let mut room = open_list("past-only", &three(), &["--no-past"], cx);
    room.until_past(3);
    room.cx.simulate_keystrokes("f2");
    assert!(!room.is_naming() && room.was_told().contains("cannot rename"));
    room.cx.simulate_keystrokes("delete");
    assert!(room.asked_over().is_none());
    room.point_at("agent-past-0");
    for name in ["agent-past-rename-0", "agent-past-delete-0"] {
        assert!(!room.is_drawn(name), "{name}");
    }
}

#[gpui::test]
fn one_that_another_uses_or_whose_agent_still_ends_is_left_alone(cx: &mut TestAppContext) {
    let mut room = open_list("past-used", &three(), &["--stay", "--change=never"], cx);
    room.until_past(3);
    let its = room.other_window();
    let other = room.cx.update(|_, cx| cx.new(|cx| AgentChat::new(its, cx)));
    let until = |room: &mut Room, is: &dyn Fn(&Chat) -> bool| {
        wait_until(&room.workspace, "the other", room.cx, &|cx| {
            other.read_with(cx, |it, _| it.chat().is_some_and(is))
        });
    };
    let start = |room: &mut Room| {
        let fake = key("acme", "fake");
        other.update(room.cx, |it, cx| it.start(fake, Aim::Past, cx));
        until(room, &|it| it.past_rows().len() == 3);
    };
    let is_left_alone = |room: &mut Room, word: &str, why: &str| {
        assert_eq!(room.past_words()[0], word);
        for key in ["enter", "f2", "delete"] {
            room.cx.simulate_keystrokes(key);
            assert!(room.is_listing() && !room.is_naming(), "{word} {key}");
            assert!(room.asked_over().is_none(), "{word} {key}");
            assert!(room.was_told().contains(why), "{word} {key}");
        }
    };
    start(&mut room);
    // It is opened there while the user is asked here.
    room.cx.simulate_keystrokes("delete");
    other.update(room.cx, |it, cx| it.open_past(0, cx));
    until(&mut room, &|it| it.state() == ChatState::Ready);
    room.answer("ssh-yes");
    assert!(room.was_told().contains("open in another window"));
    is_left_alone(&mut room, "Open", "open in another window");
    // As it is while its agent ends, there and here.
    other.update(room.cx, AgentChat::leave);
    is_left_alone(&mut room, "Closing", "still ending");
    room.cx.simulate_keystrokes("down enter");
    room.until(ChatState::Ready);
    room.click("agent-leave");
    room.click(LINK);
    room.until_past(3);
    assert_eq!(room.past_words(), ["Closing", "Closing", "2 Jan 2020"]);
    let own = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    for chat in [&other, &own] {
        wait_until(&room.workspace, "its end", room.cx, &|cx| {
            chat.read_with(cx, |it, _| !it.has_leaving())
        });
    }
    assert_eq!(room.past_words(), ["2 Jan 2020"; 3]);
    // One that is being deleted there.
    start(&mut room);
    let count = other.update(room.cx, |it, cx| {
        it.pretend_yes(0, cx);
        it.chat().unwrap().past_rows().len()
    });
    assert_eq!(count, 3);
    is_left_alone(
        &mut room,
        "Busy",
        "being renamed or deleted from another chat",
    );
}

#[gpui::test]
fn one_whose_agent_has_ended_in_another_window_can_be_used(cx: &mut TestAppContext) {
    let mut room = open_list("past-over", &three(), &[], cx);
    room.until_past(3);
    let its = room.other_window();
    let other = room.cx.update(|_, cx| cx.new(|cx| AgentChat::new(its, cx)));
    let until = |room: &mut Room, is: &dyn Fn(&Chat) -> bool| {
        wait_until(&room.workspace, "the other", room.cx, &|cx| {
            other.read_with(cx, |it, _| it.chat().is_some_and(is))
        });
    };
    let fake = key("acme", "fake");
    other.update(room.cx, |it, cx| it.start(fake, Aim::Past, cx));
    until(&mut room, &|it| it.past_rows().len() == 3);
    other.update(room.cx, |it, cx| it.open_past(0, cx));
    until(&mut room, &|it| it.state() == ChatState::Ready);
    assert_eq!(room.past_words()[0], "Open");
    // It is still shown there.
    other.update(room.cx, |it, _| it.end());
    until(&mut room, &|it| it.state() == ChatState::Over);
    assert_eq!(room.past_words()[0], "2 Jan 2020");
}

#[gpui::test]
fn an_agent_that_only_deletes_is_offered_only_that(cx: &mut TestAppContext) {
    let mut room = open_list("past-deletes", &three(), &["--no-rename"], cx);
    room.until_past(3);
    room.point_at("agent-past-0");
    assert!(room.is_drawn("agent-past-delete-0") && !room.is_drawn("agent-past-rename-0"));
}

#[gpui::test]
fn one_that_was_renamed_since_the_user_was_asked_is_kept(cx: &mut TestAppContext) {
    let mut room = open_list("past-since", &three(), &[], cx);
    room.until_past(3);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    room.cx.simulate_keystrokes("delete");
    chat.update(room.cx, |it, cx| it.rename_past(0, "Other", cx));
    room.until_free();
    room.answer("ssh-yes");
    assert!(room.was_told().contains("not deleted: it was renamed"));
    room.until_free();
    assert_eq!(room.past_names(), ["Other", "Two", "Three"]);
}
