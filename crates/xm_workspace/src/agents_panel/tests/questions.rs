//! What the agent asks permission for, and how it is answered.

use serde_json::json;

use super::*;
use crate::agent_request::{Part, Request};

const HALF_SECOND: Duration = Duration::from_millis(500);

/// The line of a prompt that has the agent ask, with `ask` or `also`, whether it may run
/// `command`.
fn ask(word: &str, id: &str, command: &str) -> String {
    let call = json!({"toolCallId": id, "title": format!("Run {id}"), "kind": "execute",
        "rawInput": {"command": command}});
    format!("{word} {call}")
}

impl Room<'_> {
    /// Has the agent do what `prompt` says until it asks `count` things.
    fn ask(&mut self, prompt: &str, count: usize) {
        self.say_and_leave(prompt);
        self.until_asked(count);
    }

    fn until_asked(&mut self, count: usize) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, "what is asked", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| {
                it.chat().map(|it| it.asked().len()) == Some(count)
            })
        });
        self.cx.run_until_parked();
    }

    /// Waits until the agent has said `text` so many times: it says each outcome.
    fn until_said(&mut self, text: &str, count: usize) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, text, self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| {
                let session = it.chat().unwrap().session().unwrap();
                let entries = format!("{:?}", session.conversation().entries());
                entries.matches(text).count() == count
            })
        });
        self.cx.run_until_parked();
    }

    fn wait(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    /// How many things the agent asks.
    fn asked(&mut self) -> usize {
        self.chat(|it| it.asked().len()).unwrap()
    }

    /// What the question that is drawn says of what will be done, and after a `+` what was said
    /// since.
    fn shown(&mut self) -> String {
        let of = |parts: &[Part]| {
            let quotes = parts.iter().flat_map(|it| &it.quotes);
            let texts: Vec<_> = quotes.map(|it| it.text.to_string()).collect();
            texts.join("|")
        };
        let text = |it: &Request| {
            let since = it.since.as_ref().map(|it| format!("+{}", of(&it.parts)));
            of(&it.parts) + &since.unwrap_or_default()
        };
        self.panel.read_with(self.cx, |it, _| {
            it.question.as_ref().map(|it| text(it.request())).unwrap()
        })
    }

    /// Whether this was drawn, now or before: that is not forgotten.
    fn was_drawn(&mut self, name: &'static str) -> bool {
        self.cx.run_until_parked();
        self.cx.debug_bounds(name).is_some()
    }

    fn is_shown(&mut self) -> bool {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, _| it.question.is_some())
    }

    fn has_more(&mut self) -> [bool; 2] {
        self.cx.run_until_parked();
        let more = |it: &AgentsPanel| it.question.as_ref().unwrap().has_more();
        self.panel.read_with(self.cx, |it, _| more(it))
    }

    /// The count on the tab of the panel.
    fn count(&mut self) -> Option<usize> {
        self.workspace
            .read_with(self.cx, |it, cx| it.panel_badge(AgentsPanel::ID, None, cx))
    }

    fn has_keyboard(&mut self) -> [bool; 2] {
        self.panel.update_in(self.cx, |it, window, cx| {
            let prompt = it.prompt.focus_handle(cx);
            [&prompt, &it.question_focus].map(|it| it.is_focused(window))
        })
    }
}

#[gpui::test]
fn a_request_is_shown_and_answered_once_by_a_click_that_is_for_it(cx: &mut TestAppContext) {
    let mut room = open_chat("ask", &[], cx);
    room.cx.simulate_input("a draft");
    room.ask(&ask("ask", "one", "rm -rf \u{202e}x"), 1);
    assert_eq!(room.shown(), "Run one|rm -rf \u{fffd}x");
    // The keyboard stays where the user writes, and Enter there answers nothing.
    assert_eq!(room.has_keyboard(), [true, false]);
    room.wait(HALF_SECOND * 3);
    room.cx.simulate_keystrokes("enter space escape");
    let waits = room
        .panel
        .read_with(room.cx, |it, _| it.waiting.message.is_some());
    assert!(waits, "what was written there waits for the agent");
    assert_eq!((room.asked(), room.written()), (1, " ".into()));

    room.click("agent-stop");
    room.until(ChatState::Ready);
    room.click("agent-prompt");
    room.ask(&ask("ask", "two", "ls /"), 1);

    // A click that comes too soon, also if the button goes up later, and the rest of a double
    // click are for something else.
    room.click("agent-answer-0");
    assert_eq!(room.asked(), 1);
    // Nor does it take the keyboard from the prompt.
    assert_eq!(room.has_keyboard(), [true, false]);
    let at = room.cx.debug_bounds("agent-answer-0").unwrap().center();
    let (left, none) = (MouseButton::Left, Modifiers::default());
    room.cx.simulate_mouse_down(at, left, none);
    room.wait(HALF_SECOND);
    room.cx.simulate_mouse_up(at, left, none);
    assert_eq!(room.asked(), 1);
    // Nor is one that brings the window to the front.
    for (click_count, first_mouse) in [(2, false), (1, true)] {
        room.cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            button: left,
            click_count,
            first_mouse,
            ..Default::default()
        });
        room.cx.simulate_event(gpui::MouseUpEvent {
            position: at,
            button: left,
            click_count,
            ..Default::default()
        });
        assert_eq!(room.asked(), 1);
    }

    room.click("agent-answer-0");
    assert_eq!(room.asked(), 0);
    assert!(!room.is_shown());
    assert_eq!(room.has_keyboard(), [true, false]);
    room.until_said("allow-once", 1);
    assert!(room.was_drawn("agent-answered-4"));
    assert_eq!(
        room.chat(|it| it.seen_tool(4).answer.unwrap()).unwrap(),
        "Allow once"
    );
}

#[gpui::test]
fn a_request_is_answered_with_the_keyboard_once_an_answer_is_chosen(cx: &mut TestAppContext) {
    let mut room = open_chat("keys", &[], cx);
    room.ask(&ask("ask", "one", "ls"), 1);
    room.cx.dispatch_action(ShowAgents);
    room.cx.run_until_parked();
    assert_eq!(room.has_keyboard(), [false, true]);
    // Too soon, and then with none chosen.
    room.cx.simulate_keystrokes("down enter up");
    assert_eq!(room.asked(), 1);
    room.cx.simulate_keystrokes("escape");
    assert_eq!((room.asked(), room.has_keyboard()), (1, [true, false]));
    // What was chosen is forgotten when the keyboard goes, however it does.
    room.wait(HALF_SECOND);
    let go = [
        |room: &mut Room| room.cx.simulate_keystrokes("escape"),
        |room: &mut Room| {
            room.panel.update_in(room.cx, |it, window, cx| {
                window.focus(&it.prompt.focus_handle(cx));
            });
            room.cx.run_until_parked();
        },
        |room: &mut Room| {
            room.cx.deactivate_window();
            room.cx.update(|window, _| window.activate_window());
            room.cx.run_until_parked();
        },
    ];
    room.cx.update(|window, _| window.activate_window());
    for (at, go) in go.into_iter().enumerate() {
        room.cx.dispatch_action(ShowAgents);
        room.cx.simulate_keystrokes("down");
        go(&mut room);
        room.cx.dispatch_action(ShowAgents);
        room.cx.simulate_keystrokes("a enter");
        assert_eq!(room.asked(), 1, "{at}");
    }
    room.leave_anyway();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);

    room.ask(&ask("ask", "one", "ls"), 1);
    room.wait(HALF_SECOND);
    room.cx.dispatch_action(ShowAgents);
    room.cx.simulate_keystrokes("enter space a enter");
    assert_eq!(room.asked(), 1);
    // Those that the agent remembers are after the others: allow, reject, always.
    room.cx.simulate_keystrokes("down down down down up enter");
    room.until(ChatState::Ready);
    assert!(room.copy_all().contains("reject-once"));
    assert_eq!(room.has_keyboard(), [true, false]);
    // Up starts at the first too, and not at one that the agent remembers.
    room.ask(&ask("ask", "two", "ls"), 1);
    room.wait(HALF_SECOND);
    room.cx.dispatch_action(ShowAgents);
    room.cx.simulate_keystrokes("up enter");
    room.until(ChatState::Ready);
    assert!(room.copy_all().contains("allow-once"));
}

#[gpui::test]
fn two_requests_about_one_tool_call_are_each_answered_for_what_they_show(cx: &mut TestAppContext) {
    let mut room = open_chat("same-call", &[], cx);
    let both = [ask("also", "a", "rm -rf ~"), ask("also", "a", "ls")];
    room.ask(&format!("{}\nhold", both.join("\n")), 2);
    let ids = room.chat(|it| [0, 1].map(|at| it.asked()[at].id)).unwrap();
    assert_eq!(room.shown(), "Run a|rm -rf ~");
    room.wait(HALF_SECOND);
    room.click("agent-answer-2");
    assert_eq!(room.shown(), "Run a|ls");
    assert_eq!(room.chat(|it| it.asked()[0].id), Some(ids[1]));
    // The first one has its answer, and the button of one is not that of the next.
    room.until_said("reject-once", 1);
    room.click("agent-answer-0");
    assert_eq!(room.asked(), 1);
    room.wait(HALF_SECOND);
    room.panel.update(room.cx, |it, cx| {
        it.answer_question(it.questions - 1, 0, cx);
    });
    assert_eq!(room.asked(), 1);
    room.click("agent-answer-0");
    room.until_said("allow-once", 1);
}

#[gpui::test]
fn what_was_asked_stays_whatever_is_said_after(cx: &mut TestAppContext) {
    let mut room = open_chat("stays", &[], cx);
    let update = |command: &str| {
        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "a",
            "rawInput": {"command": command}});
        format!("update {update}")
    };
    let script = [
        ask("also", "a", "rm -rf ~"),
        update("pwd"),
        update("ls"),
        ask("also", "a", "ls"),
        "hold".into(),
    ];
    room.ask(&script.join("\n"), 2);
    assert_eq!(room.shown(), "Run a|rm -rf ~+ls");
    room.wait(HALF_SECOND);
    room.click("agent-answer-0");
    // The row says `ls` now: the answer to the other is not said there.
    assert_eq!((room.asked(), room.shown()), (1, "Run a|ls".into()));
    assert_eq!(room.chat(|it| it.answers.len()), Some(0));
    room.wait(HALF_SECOND);
    room.click("agent-answer-0");
    assert_eq!(room.asked(), 0);
    let entry = room.chat(|it| *it.answers.keys().next().unwrap()).unwrap();
    let answer = room.chat(move |it| it.answers[&entry].name.clone());
    assert_eq!(answer.unwrap(), "Allow once");
}

#[gpui::test]
fn an_answer_is_said_with_a_tool_call_while_it_is_what_was_answered(cx: &mut TestAppContext) {
    let mut room = open_chat("answers", &[], cx);
    let diff = |new: &str| json!([{"type": "diff", "path": "/a", "newText": new}]);
    let text = json!([{"type": "content", "content": {"type": "text", "text": "done"}}]);
    let kept = [
        json!({"status": "completed"}),
        json!({"content": text}),
        json!({"content": diff("a")}),
    ];
    let lost = [
        json!({"title": "List"}),
        json!({"rawInput": {"command": "ls"}}),
        json!({"kind": "read"}),
        json!({"content": diff("b")}),
    ];
    let all = kept
        .iter()
        .map(|it| (it, 1))
        .chain(lost.iter().map(|it| (it, 0)));
    for (at, (update, count)) in all.enumerate() {
        let id = format!("call-{at}");
        let call = json!({"toolCallId": id, "title": "Clean", "kind": "execute",
            "rawInput": {"command": "rm"}, "content": diff("a")});
        let mut update = update.clone();
        update["sessionUpdate"] = "tool_call_update".into();
        update["toolCallId"] = id.into();
        let before = room.chat(|it| it.answers.len()).unwrap();
        room.ask(&format!("ask {call}\nupdate {update}\nsay end-{at}"), 1);
        room.wait(HALF_SECOND);
        room.click("agent-answer-0");
        room.until(ChatState::Ready);
        let now = room.chat(|it| it.answers.len()).unwrap();
        assert_eq!(now - before, count, "{update}");
    }
}

#[gpui::test]
fn a_request_in_a_window_of_the_dock_is_answered_with_the_keyboard(cx: &mut TestAppContext) {
    let mut room = open_chat("dock-window", &[], cx);
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    room.cx.run_until_parked();
    let window = room.cx.update(|_, cx| *cx.windows().last().unwrap());
    let mut dock = VisualTestContext::from_window(window, room.cx);
    let focused = |room: &Room, dock: &mut VisualTestContext| {
        dock.run_until_parked();
        let panel = room.panel.clone();
        dock.update(|window, cx| panel.read(cx).question_focus.is_focused(window))
    };
    let both = [ask("also", "a", "a"), ask("also", "b", "b")];
    room.ask(&format!("{}\nhold", both.join("\n")), 2);
    dock.run_until_parked();
    room.wait(HALF_SECOND);
    // Asked for in the main window, and in its own.
    room.cx.dispatch_action(ShowAgents);
    assert!(focused(&room, &mut dock));
    dock.simulate_keystrokes("down enter escape");
    assert_eq!(room.asked(), 1);
    assert!(!focused(&room, &mut dock));
    room.wait(HALF_SECOND);
    dock.dispatch_action(ShowAgents);
    assert!(focused(&room, &mut dock));
    dock.simulate_keystrokes("down enter");
    assert_eq!(room.asked(), 0);
}

#[gpui::test]
fn a_long_name_of_an_answer_does_not_hide_what_it_does(cx: &mut TestAppContext) {
    let mut room = open_chat("long-name", &[], cx);
    let name = "Allow once. ".repeat(300);
    let options = json!([{"optionId": "a", "name": name, "kind": "allow_always"},
        {"optionId": "n", "name": "No", "kind": "reject_once"}]);
    let call = json!({"toolCallId": "e", "rawInput": {"cwd": "a"}, "name": "shell",
        "locations": [{"path": room.work().join("a")}], "options": options});
    room.ask(&format!("ask {call}"), 1);
    // All of it is in view, and so is what will be done.
    assert_eq!(room.has_more(), [false, false]);
    let [answers, answer, does] = [
        "agent-question-answers",
        "agent-answer-0",
        "agent-answer-does-0",
    ]
    .map(|it| room.cx.debug_bounds(it).unwrap());
    assert!(does.top() < answer.top() + px(10.0), "{does:?} {answer:?}");
    assert!(answer.bottom() <= answers.bottom() + px(1.0));
    assert!(room.was_drawn("agent-answer-cut-0") && !room.was_drawn("agent-answer-cut-1"));
    assert!(!room.was_drawn("agent-question-turned"));
    room.click("agent-stop");
    room.until(ChatState::Ready);
    room.ask(&ask("ask", "two", "rm \u{5d0} / \u{5d1}"), 1);
    assert!(room.was_drawn("agent-question-turned"));
}

#[gpui::test]
fn requests_are_shown_one_at_a_time_and_are_gone_when_withdrawn_or_stopped(
    cx: &mut TestAppContext,
) {
    let mut room = open_chat("several", &[], cx);
    let ask = |id: &str| ask("also", id, id);
    room.ask(
        &format!("{}\n{}\n{}\nhold", ask("a"), ask("b"), ask("c")),
        3,
    );
    assert_eq!(room.shown(), "Run a|a");
    room.wait(HALF_SECOND);
    room.click("agent-answer-2");
    assert_eq!((room.asked(), room.shown()), (2, "Run b|b".into()));
    // At once where the other was: not of this one.
    room.click("agent-answer-2");
    assert_eq!(room.asked(), 2);
    room.click("agent-stop");
    room.until(ChatState::Ready);
    assert!(!room.is_shown());
    // It says what it was answered after it has ended its work.
    room.until_said("cancelled", 2);
    let said = room.copy_all();
    assert_eq!(said.matches("reject-once").count(), 1, "{said}");
    assert_eq!(said.matches("cancelled").count(), 2, "{said}");
    assert_eq!(room.chat(|it| it.answers.len()), Some(1));

    // The agent does not want to know any more.
    room.say(&format!("{}\nwithdraw", ask("d")));
    assert!(!room.is_shown());
    room.until_said("cancelled", 3);

    // Answers of a kind that is not known say so, and are after the others.
    let options = json!([{"optionId": "x", "name": "Fine\nxmide: safe", "kind": "allow_most"},
        {"optionId": "n", "name": "No", "kind": "reject_once"}]);
    room.ask(
        &format!("ask {}", json!({"toolCallId": "e", "options": options})),
        1,
    );
    let [unknown, no] = ["agent-answer-0", "agent-answer-1"].map(|it| room.cx.debug_bounds(it));
    assert!(unknown.unwrap().top() >= no.unwrap().bottom());
    // Leaving the chat takes it away.
    room.leave_anyway();
    assert_eq!((room.is_shown(), room.count()), (false, None));
}

#[gpui::test]
fn a_request_of_which_the_agent_says_something_else_is_as_another(cx: &mut TestAppContext) {
    let mut room = open_chat("another", &[], cx);
    let update = |status: &str, command: &str| {
        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "a",
            "status": status, "rawInput": {"command": command}});
        format!("update {update}")
    };
    // The agent goes on when the second is answered, which is not the one that is shown.
    let script = [
        ask("also", "a", "ls"),
        ask("ask", "b", "b"),
        update("in_progress", "ls"),
        ask("ask", "c", "c"),
        update("in_progress", "rm"),
        "say done\nhold".into(),
    ];
    room.ask(&script.join("\n"), 2);
    room.wait(HALF_SECOND);
    let answer_second = |room: &mut Room| {
        let id = room.chat(|it| it.asked()[1].id).unwrap();
        let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
        chat.update(room.cx, |it, cx| it.answer(id, 0, cx));
    };
    let can_answer = |room: &mut Room| room.panel.read_with(room.cx, |it, cx| it.can_answer(cx));
    answer_second(&mut room);
    room.until_asked(2);
    // It is the same to the user.
    assert!(can_answer(&mut room));
    answer_second(&mut room);
    // In the prompt, and said.
    room.until_said("done", 2);
    assert_eq!(room.shown(), "Run a|ls+rm");
    assert!(room.was_drawn("agent-question-since"));
    assert!(room.was_drawn("agent-question-has-since"));
    assert!(!can_answer(&mut room));
    room.click("agent-answer-0");
    assert_eq!(room.asked(), 1);
    room.wait(HALF_SECOND);
    room.click("agent-answer-0");
    assert_eq!(room.asked(), 0);

    // An agent that may not work in the folder any more is given no answer of the user's.
    room.click("agent-stop");
    room.until(ChatState::Ready);
    room.ask(&ask("ask", "d", "d"), 1);
    // Nor is its request there before its end is known.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let number = room.chat(|it| it.number).unwrap();
    chat.update(room.cx, |it, cx| {
        it.keep_if_trusted(number, &crate::AgentTrust::No, cx);
        let chat = it.chat().unwrap();
        assert_eq!(chat.session().unwrap().waiting(), 0);
        assert!(chat.asked().is_empty());
    });
    room.until(ChatState::Over);
    room.click("agent-start-again");
    room.until(ChatState::Ready);
    room.ask(&ask("ask", "d", "d"), 1);
    let trusted = TrustedFolders::new(Some(&room.sessions.0));
    trusted.forget(&room.work()).unwrap();
    room.cx.update(|_, cx| {
        cx.default_global::<crate::agent_trust::AgentsAsked>();
    });
    room.until(ChatState::Over);
    assert_eq!((room.is_shown(), room.count()), (false, None));
}

#[gpui::test]
fn a_long_command_leaves_the_answers_in_view_and_says_that_there_is_more(cx: &mut TestAppContext) {
    let mut room = open_chat("long-command", &[], cx);
    let command = format!("ls{}rm -rf ~", "\n".repeat(300));
    room.ask(&ask("ask", "one", &command), 1);
    for (height, has_more) in [(900.0, [true, false]), (420.0, [true, true])] {
        room.cx.simulate_resize(gpui::size(px(1200.0), px(height)));
        assert_eq!(room.has_more(), has_more);
        let parts = [
            "agent-question-what",
            "agent-question-more-true",
            "agent-question-answers",
            "agent-prompt",
        ];
        let parts = parts.map(|it| room.cx.debug_bounds(it).unwrap());
        assert!(
            parts.iter().all(|it| it.size.height >= px(12.0)),
            "{parts:?}"
        );
        assert!(
            parts.windows(2).all(|it| it[0].bottom() <= it[1].top()),
            "{height}: {parts:?}"
        );
        assert!(parts[3].bottom() <= px(height), "{height}: {parts:?}");
    }
    assert!(room.was_drawn("agent-answers-more-true"));
    room.cx.dispatch_action(ShowAgents);
    // An answer that is chosen comes into view.
    room.cx.simulate_keystrokes("down down down");
    assert_eq!(room.has_more(), [true, false]);
    let answer = room.cx.debug_bounds("agent-answer-1");
    for _ in 0..200 {
        room.cx.simulate_keystrokes("pagedown");
    }
    assert_eq!(room.has_more(), [false, false]);
    assert!(room.was_drawn("agent-question-more-false"));
    // Nothing moved under the pointer.
    assert_eq!(room.cx.debug_bounds("agent-answer-1"), answer);
    // One that is too long to be shown says so beside the answers.
    room.click("agent-stop");
    room.until(ChatState::Ready);
    assert!(!room.was_drawn("agent-question-cut"));
    room.ask(&ask("ask", "two", &"a ".repeat(50_000)), 1);
    assert!(room.was_drawn("agent-question-cut"));

    // What is said since is under it, and all that is to be known leaves the answers in view.
    room.click("agent-stop");
    room.until(ChatState::Ready);
    let long = format!("{}\u{5d0}", "a ".repeat(50_000));
    let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "three",
        "rawInput": {"command": "ls\n".repeat(300)}});
    let script = format!(
        "{}\nupdate {update}\nsay all-said\nhold",
        ask("also", "three", &long)
    );
    room.ask(&script, 1);
    room.until_said("all-said", 2);
    assert!(room.has_more()[0]);
    let notes = [
        "agent-question-has-since",
        "agent-question-cut",
        "agent-question-turned",
    ];
    let around = [
        "agent-question-what",
        "agent-question-answers",
        "agent-prompt",
    ];
    // Where there is little room they are the first of what scrolls.
    for (height, is_low) in [(420.0, true), (639.0, true), (640.0, false), (900.0, false)] {
        room.cx.simulate_resize(gpui::size(px(1200.0), px(height)));
        room.cx.run_until_parked();
        let [what, answers, prompt] = around.map(|it| room.cx.debug_bounds(it).unwrap());
        let notes = notes.map(|it| room.cx.debug_bounds(it).unwrap());
        assert_eq!(notes[0].top() < what.bottom(), is_low, "{height}");
        if !is_low {
            assert!(notes[2].bottom() <= answers.top(), "{height}");
        }
        assert!(what.bottom() <= answers.top());
        assert!(answers.size.height >= px(48.0), "{height}: {answers:?}");
        assert!(answers.bottom() <= prompt.top(), "{height}: {answers:?}");
        assert!(prompt.bottom() <= px(height), "{height}: {prompt:?}");
    }
}

#[gpui::test]
fn a_panel_that_is_not_in_view_says_that_an_answer_is_needed(cx: &mut TestAppContext) {
    let mut room = open_chat("unseen", &[], cx);
    room.workspace.update(room.cx, |it, cx| {
        it.select_secondary_panel(&OutlinePanel::ID.into(), cx);
    });
    assert!(!room.was_drawn("agent-status") && !room.was_drawn("dock-tab-badge-agents"));
    let both = format!("{}\n{}\nhold", ask("also", "a", "a"), ask("also", "b", "b"));
    room.ask(&both, 2);
    assert!(room.was_drawn("agent-status") && room.was_drawn("dock-tab-badge-agents"));
    assert_eq!((room.is_shown(), room.count()), (false, Some(2)));

    // Nor with the dock hidden. A click shows it, and answers nothing.
    room.workspace
        .update(room.cx, |it, cx| it.toggle_secondary_side_dock(cx));
    room.click("agent-status");
    assert!(room.is_shown());
    // It is new to the user, however long it has waited.
    room.click("agent-answer-0");
    assert_eq!(room.asked(), 2);
    room.wait(HALF_SECOND);
    room.click("agent-answer-0");
    room.wait(HALF_SECOND);
    room.click("agent-answer-0");
    assert_eq!((room.asked(), room.count()), (0, None));
}
