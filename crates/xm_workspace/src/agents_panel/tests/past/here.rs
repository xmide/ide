//! One that is open in another chat of this window is gone to.

use super::*;

const HALF_SECOND: Duration = Duration::from_millis(500);

impl Room<'_> {
    /// How many places the window has for chats.
    pub(super) fn count_places(&mut self) -> usize {
        self.cx.run_until_parked();
        self.workspace.read_with(self.cx, |it, cx| {
            it.agent_chats.as_ref().unwrap().read(cx).in_line().len()
        })
    }

    /// New Chat, and the past chats of the agent there.
    fn list_beside(&mut self, count: usize) -> Entity<AgentsPanel> {
        self.click("agent-new-chat");
        self.go_by(HALF_SECOND);
        self.click(LINK);
        let chats = self
            .workspace
            .read_with(self.cx, |it, _| it.agent_chats.clone().unwrap());
        let panel = chats.read_with(self.cx, |it, _| it.panel().clone());
        self.of(&panel, |room| room.until_past(count));
        self.go_by(HALF_SECOND);
        panel
    }

    /// The same where a list is shown: Past Chats would go to that one.
    fn second_list(&mut self, count: usize) -> Entity<AgentsPanel> {
        let panel = self.add_chat();
        let chat = panel.read_with(self.cx, |it, _| it.chat.clone());
        chat.update(self.cx, |it, cx| {
            it.start(key("acme", "fake"), Aim::Past, cx)
        });
        self.show(1);
        self.of(&panel, |room| room.until_past(count));
        self.go_by(HALF_SECOND);
        panel
    }

    pub(in crate::agents_panel::tests) fn states_of(&mut self, at: usize) -> (String, String) {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, cx| {
            let now = (jiff::Timestamp::now(), jiff::tz::TimeZone::UTC);
            let past = &it.chat.read(cx).chat().unwrap().past_rows()[at].past;
            let state = it.past_state(past, &now, cx);
            (state.word, state.whole.text)
        })
    }
}

fn two() -> [(&'static str, Value, &'static str); 2] {
    [
        ("a", json!("One"), "say old"),
        ("b", json!("Two"), "say old"),
    ]
}

#[gpui::test]
fn one_that_is_open_here_is_gone_to(cx: &mut TestAppContext) {
    let mut room = open_list("past-here", &two(), &[], cx);
    room.until_past(2);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    room.cx.simulate_input("a draft");
    let process = room.process();
    for by_keyboard in [false, true] {
        let list = room.list_beside(2);
        assert_eq!(room.count_places(), 2);
        let (word, whole) = room.of(&list, |room| room.states_of(0));
        assert_eq!(word, "Open here");
        assert!(whole.contains("choosing it goes there"), "{whole}");
        let (word, _) = room.of(&list, |room| room.states_of(1));
        assert_eq!(word, "2 Jan 2020");
        match by_keyboard {
            // The rest of a double click, or another click, is on what is there by then.
            false => (0..2).for_each(|_| {
                room.cx.run_until_parked();
                if room.is_drawn_now("agent-past-0") {
                    room.click("agent-past-0");
                }
            }),
            // Pressed twice, and then held.
            true => {
                let enter = gpui::Keystroke::parse("enter").unwrap();
                room.press_enter(false);
                room.cx
                    .simulate_event(gpui::KeyUpEvent { keystroke: enter });
                for is_held in [false, true, true] {
                    room.press_enter(is_held);
                }
            }
        }
        // The place that one came from is gone, and so is its agent.
        assert_eq!(room.count_places(), 1);
        let own = room.panel.clone();
        assert_eq!(room.shown_of(&[own]), 0);
        assert_eq!(
            (room.process(), room.written()),
            (process, "a draft".into())
        );
        let chat = list.read_with(room.cx, |it, _| it.chat.clone());
        assert!(chat.read_with(room.cx, |it, _| it.chat().is_none()));
        // It has the keyboard.
        room.cx.simulate_input("x");
        assert_eq!(room.written(), "a draftx");
        room.cx.simulate_keystrokes("backspace");
    }
    assert_eq!(room.copy_all(), "old");
}

#[gpui::test]
fn two_places_that_choose_the_same_have_one_chat(cx: &mut TestAppContext) {
    let mut room = open_list("past-here-twice", &two(), &[], cx);
    room.until_past(2);
    let list = room.second_list(2);
    let (first, second) = (room.panel.clone(), list.clone());
    // Before the agent of the first is asked for it.
    room.cx.update(|window, cx| {
        for panel in [&first, &second] {
            panel.update(cx, |it, cx| it.open_past(0, window, cx));
        }
    });
    assert_eq!(room.count_places(), 1);
    assert_eq!(room.shown_of(&[first]), 0);
    room.until(ChatState::Ready);
    assert_eq!(room.copy_all(), "old");
}

#[gpui::test]
fn another_one_is_opened_beside_it(cx: &mut TestAppContext) {
    let mut room = open_list("past-here-other", &two(), &[], cx);
    room.until_past(2);
    let list = room.second_list(2);
    let first = room.panel.clone();
    // Also while the first is being opened.
    room.cx.update(|window, cx| {
        first.update(cx, |it, cx| it.open_past(0, window, cx));
        list.update(cx, |it, cx| it.open_past(1, window, cx));
    });
    for it in [&first, &list] {
        room.of(it, |room| room.until(ChatState::Ready));
    }
    assert_eq!(room.count_places(), 2);
}

#[gpui::test]
fn one_of_another_folder_is_not_the_one_of_the_list(cx: &mut TestAppContext) {
    let mut room = open_list("past-here-folder", &two(), &[], cx);
    room.until_past(2);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    let list = room.list_beside(2);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, _| it.pretend_in("/elsewhere".into()));
    // It is not gone to, nor opened a second time.
    assert_eq!(room.of(&list, |room| room.states_of(0)).0, "Open");
    room.click("agent-past-0");
    assert!(room.of(&list, |room| room.is_listing()));
}

#[gpui::test]
fn one_that_is_open_here_is_not_changed_and_what_is_written_beside_the_list_stays(
    cx: &mut TestAppContext,
) {
    let mut room = open_list("past-here-change", &two(), &["--change=never"], cx);
    room.until_past(2);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    let list = room.list_beside(2);
    let prompt = list.read_with(room.cx, |it, _| it.prompt.clone());
    prompt.update(room.cx, |it, cx| it.replace_selection("kept", cx));
    room.of(&list, |room| {
        for key in ["f2", "delete"] {
            room.cx.simulate_keystrokes(key);
            assert!(room.is_listing() && room.asked_over().is_none(), "{key}");
            let told = crate::tests::told(room.cx).concat();
            assert!(told.contains("leave it there first"), "{told}");
        }
    });
    // Another is asked to go, and nobody will know whether it did: that is said.
    let chat = list.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.pretend_yes(1, cx));
    room.click("agent-past-0");
    let own = room.panel.clone();
    assert_eq!(room.shown_of(&[own]), 0);
    let told = crate::tests::told(room.cx).concat();
    assert!(told.contains("did not say whether it deleted"), "{told}");
    // Its place stays with what is written there.
    assert_eq!(room.count_places(), 2);
    assert_eq!(
        room.of(&list, |room| (room.state(), room.written())),
        (None, "kept".into())
    );
}

#[gpui::test]
fn one_whose_agent_has_ended_here_is_opened_again(cx: &mut TestAppContext) {
    let mut room = open_list("past-here-over", &two(), &[], cx);
    room.until_past(2);
    room.click("agent-past-0");
    room.until(ChatState::Ready);
    let list = room.list_beside(2);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, _| it.end());
    room.until(ChatState::Over);
    assert_eq!(room.of(&list, |room| room.states_of(0)).0, "2 Jan 2020");
    room.click("agent-past-0");
    room.of(&list, |room| room.until(ChatState::Ready));
    assert_eq!(room.count_places(), 2);
    // Also if it ended before it was asked to open one.
    let again = room.list_beside(2);
    let chat = again.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| {
        it.end();
        it.open_past(1, cx);
    });
    room.of(&again, |room| room.until(ChatState::Over));
    let next = room.list_beside(2);
    assert_eq!(room.of(&next, |room| room.states_of(1)).0, "2 Jan 2020");
}
