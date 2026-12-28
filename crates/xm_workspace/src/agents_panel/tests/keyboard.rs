//! Where the keyboard goes when a question is not there any more, and the Enter that is held.

use serde_json::json;

use super::*;
use crate::AgentTrust;

const HALF_SECOND: Duration = Duration::from_millis(500);

/// The line of a prompt that has the agent ask whether it may do something, with `ask` or `also`.
fn permission(word: &str, id: &str) -> String {
    format!(
        "{word} {}",
        json!({"toolCallId": id, "title": format!("Run {id}")})
    )
}

/// And the one that has it ask for a page.
fn page() -> String {
    let params = json!({"mode": "url", "url": "https://example.com", "elicitationId": "one",
        "message": "Sign in"});
    format!("also-elicit {params}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum At {
    Prompt,
    Question,
    /// The panel, where no key does anything.
    Nothing,
}

impl Room<'_> {
    pub(super) fn keyboard(&mut self) -> Option<At> {
        self.cx.run_until_parked();
        self.panel.update_in(self.cx, |it, window, cx| {
            let all = [
                (it.prompt.focus_handle(cx), At::Prompt),
                (it.question_focus.clone(), At::Question),
                (it.focus_handle.clone(), At::Nothing),
            ];
            let at = all.into_iter().find(|(it, _)| it.is_focused(window));
            at.map(|it| it.1)
        })
    }

    /// Enter comes again, as it is held.
    fn hold_enter(&mut self) {
        self.cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
            is_held: true,
        });
    }

    /// Answers the last permission that is asked, which is not shown: the agent goes on.
    fn answer_last(&mut self) {
        self.panel.update(self.cx, |it, cx| {
            it.chat.update(cx, |it, cx| {
                let id = it.chat().unwrap().asked().last().unwrap().id;
                it.answer(id, 0, cx);
            });
        });
    }

    /// Has the agent ask what `prompt` says, `count` things, with a draft in the prompt and the
    /// keyboard on the first of them.
    fn ask_over_a_draft(&mut self, prompt: &str, count: usize) {
        self.say_until_waiting(prompt, count);
        self.cx.simulate_input("a draft");
        self.let_pass(HALF_SECOND);
        self.cx.dispatch_action(ShowAgents);
        assert_eq!(self.keyboard(), Some(At::Question));
    }
}

#[gpui::test]
fn what_is_typed_on_when_a_question_goes_by_itself_is_for_nobody(cx: &mut TestAppContext) {
    let mut room = open_chat("goes", &[], cx);
    let another = format!("withdraw\n{}\nhold", permission("also", "next"));
    for asks in [permission("also", "a"), page()] {
        for (goes, left, state) in [
            ("withdraw", 0, ChatState::Ready),
            (&another, 1, ChatState::Working),
            ("stop", 0, ChatState::Ready),
            ("exit", 0, ChatState::Over),
            ("trust", 0, ChatState::Over),
        ] {
            let what = format!("{goes}: {asks}");
            let script = [&asks, &permission("ask", "wait"), goes];
            room.ask_over_a_draft(&script.join("\n"), 2);
            room.cx.simulate_keystrokes("down");
            let number = room.chat(|it| it.number).unwrap();
            let first = |it: &Chat| it.asked_first().map(|it| it.number());
            let before = room.chat(first).unwrap();
            let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
            match goes {
                "stop" => chat.update(room.cx, AgentChat::stop),
                "trust" => chat.update(room.cx, |it, cx| {
                    it.keep_if_trusted(number, &AgentTrust::No, cx);
                }),
                _ => room.answer_last(),
            }
            wait_until(&room.workspace, &what, room.cx, &|cx| {
                let is_so =
                    |it: &Chat| (it.state(), it.waiting()) == (state, left) && first(it) != before;
                chat.read_with(cx, |it, _| it.chat().is_some_and(is_so))
            });
            assert_eq!(room.keyboard(), Some(At::Nothing), "{what}");
            room.let_pass(HALF_SECOND);
            room.cx.simulate_keystrokes("enter down enter z enter");
            room.hold_enter();
            assert_eq!((room.waiting(), room.written()), (left, "a draft".into()));
            assert_eq!(room.state(), Some(state), "{what}");
            // It is given back with the key for that.
            room.cx.dispatch_action(ShowAgents);
            let back = match left {
                0 => At::Prompt,
                _ => At::Question,
            };
            assert_eq!(room.keyboard(), Some(back), "{what}");
            room.leave_anyway();
            room.click("agent-acme-fake");
            room.until(ChatState::Ready);
            room.panel.update(room.cx, |it, cx| {
                let document = it.prompt.read(cx).document().clone();
                document.update(cx, |document, cx| document.reload("", cx));
            });
        }
    }
}

#[gpui::test]
fn more_that_is_said_of_a_request_leaves_the_keyboard_on_it(cx: &mut TestAppContext) {
    let mut room = open_chat("more-said", &[], cx);
    let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "a", "title": "Else"});
    let script = [
        permission("also", "a"),
        permission("ask", "wait"),
        format!("update {update}"),
        "hold".into(),
    ];
    room.ask_over_a_draft(&script.join("\n"), 2);
    room.answer_last();
    let panel = room.panel.clone();
    wait_until(&room.workspace, "what is said since", room.cx, &|cx| {
        panel.read_with(cx, |it, _| {
            let request = it.question.as_ref().map(|it| it.request());
            request.is_some_and(|it| it.since.is_some())
        })
    });
    assert_eq!(room.keyboard(), Some(At::Question));
}

#[gpui::test]
fn an_enter_that_is_held_since_an_answer_sends_nothing(cx: &mut TestAppContext) {
    let mut room = open_chat("held", &[], cx);
    let first = permission("ask", "a");
    let page = page().replace("also-elicit", "elicit");
    for (asks, keys) in [(&first, "down enter"), (&page, "down down down enter")] {
        // The agent is done while it is held, however slowly it is repeated.
        room.ask_over_a_draft(asks, 1);
        room.cx.simulate_keystrokes(keys);
        room.until(ChatState::Ready);
        assert_eq!(room.keyboard(), Some(At::Prompt));
        for _ in 0..4 {
            room.let_pass(Duration::from_millis(1800));
            room.hold_enter();
            assert_eq!(room.written(), "a draft", "{asks}");
        }
        // Once it is up, one Enter sends.
        room.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        room.cx.simulate_keystrokes("enter");
        room.until(ChatState::Ready);
        assert_eq!(room.written(), "", "{asks}");
    }

    // Held over the next question, which it does not answer.
    let both = [permission("also", "a"), permission("ask", "b")];
    room.ask_over_a_draft(&both.join("\n"), 2);
    room.cx.simulate_keystrokes("down enter");
    assert_eq!((room.waiting(), room.keyboard()), (1, Some(At::Question)));
    for _ in 0..4 {
        room.let_pass(HALF_SECOND);
        room.cx.simulate_keystrokes("down");
        room.hold_enter();
        assert_eq!(room.waiting(), 1);
    }
    room.click("agent-answer-0");
    room.until(ChatState::Ready);
    assert_eq!(room.keyboard(), Some(At::Prompt));
    room.hold_enter();
    assert_eq!(room.written(), "a draft");
    // It was let go where the panel does not hear it, as in a browser.
    room.let_pass(Duration::from_secs(2));
    room.cx.simulate_keystrokes("enter");
    room.until(ChatState::Ready);
    assert_eq!(room.written(), "");
}
