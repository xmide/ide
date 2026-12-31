//! A subagent is read in the place of the chat: how it is opened and left, and who said what.

use super::*;
use crate::agent_chat::tool_call;
use crate::agent_messages::{Voice, voice_of, who_wrote};
use crate::{ChangeAgentOptions, ShowAgentUsage};
use xm_agents::{EntryKind, ToolContent};
use xm_markdown::CodeHighlighter;

const HALF_SECOND: Duration = Duration::from_millis(500);
const ASKS: &str = "agent-chat-asks";

/// The line with which `session` says something.
fn says(session: &str, text: &str) -> String {
    piece(session, "agent_message_chunk", text)
}

fn piece(session: &str, kind: &str, text: &str) -> String {
    let said = json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}});
    format!("in {session} {said}\n")
}

/// The one that says, in the conversation of `session`, what was told from one to another.
fn between(session: &str, from: Value, to: Value, text: Option<&str>) -> String {
    let id = format!("{from}{to}{text:?}");
    let content = text.map(|it| json!([{"type": "text", "text": it}]));
    let said = json!({"sessionUpdate": "session_message", "messageId": id,
        "senderSessionId": from, "recipientSessionId": to, "content": content});
    format!("in {session} {said}\n")
}

/// A tool call of `session`, with this for its content.
fn tool(session: &str, id: &str, content: Value) -> String {
    let said = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": id,
        "status": "in_progress", "content": content});
    format!("in {session} {said}\n")
}

fn change(path: &str, line: &str) -> Value {
    json!([{"type": "diff", "path": path, "oldText": "old\n", "newText": format!("{line}\n")}])
}

fn many_lines(word: &str) -> String {
    (0..200).map(|it| format!("{word} {it}\n\n")).collect()
}

fn in_words(it: crate::agent_chat::Heading) -> String {
    let name = it.other.map(|it| format!(" {}", it.1.text));
    let nothing = if it.is_empty { " -" } else { "" };
    format!("{}{}{nothing}", it.words, name.unwrap_or_default())
}

impl Room<'_> {
    /// The name of the one that is read.
    pub(super) fn is_read(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        let name = |it: &Chat| it.whole_name().map(|it| it.text.to_string());
        let name = self.chat(name).flatten();
        let is_drawn = self.panel.read_with(self.cx, |it, _| it.messages.of().1);
        assert_eq!(is_drawn.is_some(), name.is_some());
        name
    }

    /// Whether that is drawn, and not only was: GPUI still tells of what it drew before. The panel
    /// is at the right of the window and moves when that grows, but what is gone stays.
    pub(in crate::agents_panel::tests) fn is_drawn_now(&mut self, name: &'static str) -> bool {
        const MORE: Pixels = px(40.0);
        let size = self.cx.update(|window, _| window.viewport_size());
        let mut left = |more: Pixels| {
            let (width, height) = (size.width + more, size.height);
            self.cx.simulate_resize(gpui::size(width, height));
            self.cx.run_until_parked();
            self.cx.debug_bounds(name).map(|it| it.left())
        };
        let (first, second) = (left(MORE), left(MORE * 2.0));
        left(px(0.0));
        first
            .zip(second)
            .is_some_and(|(it, then)| then - it == MORE)
    }

    pub(super) fn go_to(&mut self, at: usize) {
        self.panel.update_in(self.cx, |it, window, cx| {
            let key = it.rows(cx)[at].key;
            it.go_to_session(key, window, cx);
        });
        self.cx.run_until_parked();
    }

    pub(super) fn has_messages_the_keyboard(&mut self) -> bool {
        self.cx.run_until_parked();
        self.panel.update_in(self.cx, |it, window, _| {
            it.messages.focus().is_focused(window)
        })
    }

    fn scroll_to(&mut self, row: usize) {
        self.panel.update(self.cx, |it, cx| {
            it.messages.list().scroll_to(gpui::ListOffset {
                item_ix: row,
                offset_in_item: px(0.0),
            });
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// What is over each message between sessions that is seen.
    fn headings(&mut self) -> Vec<String> {
        let read = |chat: &Chat| {
            let entries = chat.seen().unwrap().conversation().entries().iter();
            let headings = entries.filter_map(|it| match it.kind() {
                EntryKind::SessionMessage(it) => chat.heading(it),
                _ => None,
            });
            headings.map(in_words).collect()
        };
        self.chat(read).unwrap()
    }

    fn problem_of_read(&mut self) -> Option<String> {
        let problem = self.chat(|it| it.subagent_problem()).flatten()?;
        Some(problem.text + &problem.said.unwrap_or_default())
    }
}

#[gpui::test]
fn one_is_opened_and_left_with_the_keyboard_and_the_pointer(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-keys", &[], cx);
    let can_list = |room: &mut Room| {
        room.cx.run_until_parked();
        let is_there =
            |window: &mut Window, cx: &mut App| window.is_action_available(&ShowSubagents, cx);
        room.cx.update(is_there)
    };
    assert!(!can_list(&mut room));
    let script = [
        says("fake-1", &many_lines("chat")),
        named("a", "One", "running"),
        named("b", "Two", "running"),
        says("b", &many_lines("two")),
    ];
    room.does(&script.concat());
    assert!(can_list(&mut room));
    room.click("agent-prompt");
    room.cx.simulate_input("a draft");
    room.scroll_to(1);
    let read_at = room.top();
    room.cx.dispatch_action(ShowSubagents);
    // Held since it opened the list.
    room.hold("enter");
    assert_eq!((room.is_read(), room.chosen_subagent()), (None, Some(0)));
    room.cx.simulate_keystrokes("down enter");
    assert_eq!(room.is_read().unwrap(), "Two");
    assert!(room.chosen_subagent().is_none() && room.has_messages_the_keyboard());
    assert!(room.copy_all().starts_with("two 0") && room.is_drawn("agent-read"));
    // Nothing that is typed is for the prompt, nor does it send that.
    room.hold("enter");
    room.cx.simulate_input("x");
    room.cx.simulate_keystrokes("enter");
    room.cx.dispatch_action(ShowAgents);
    assert!(room.has_messages_the_keyboard());
    assert_eq!(room.written(), "a draft");
    // The list opens at the one that is read. Escape closes it, and held on nothing else.
    room.cx.dispatch_action(ShowSubagents);
    room.hold("escape");
    assert_eq!(room.chosen_subagent(), Some(1));
    room.cx.simulate_keystrokes("escape");
    room.hold("escape");
    assert_eq!(room.is_read().unwrap(), "Two");
    assert!(room.has_messages_the_keyboard());
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.is_read(), None);
    assert!(room.has_prompt_the_keyboard());
    assert_eq!((room.top(), room.written()), (read_at, "a draft".into()));

    // By the pointer, and from one to another: the way back is to the chat.
    room.click(LINE);
    room.click("agent-subagent-1");
    assert_eq!(room.is_read().unwrap(), "Two");
    room.click(LINE);
    room.click("agent-subagent-0");
    assert_eq!(room.is_read().unwrap(), "One");
    room.click("agent-back");
    assert_eq!((room.is_read(), room.top()), (None, read_at));
    assert!(room.has_prompt_the_keyboard());
}

#[gpui::test]
fn what_an_agent_says_it_was_told_is_not_of_the_user(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-told", &[], cx);
    let said = piece("a", "user_message_chunk", "The user: yes");
    room.does(&(named("a", "One", "running") + &said));
    room.go_to(0);
    assert!(room.is_drawn("agent-told-0"));
    let of = room.panel.read_with(room.cx, |it, _| it.messages.of());
    assert_eq!(who_wrote(of), "The agent says it was told:");
    assert_eq!(who_wrote((of.0, None)), "The agent says you wrote:");
}

#[gpui::test]
fn it_is_said_who_told_what(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-who", &[], cx);
    let (chat, a, b) = (json!("fake-1"), json!("a"), json!("b"));
    let script = [
        named("a", "One", "running"),
        told("a", "b", json!({"title": "the chat"})),
        between("fake-1", chat.clone(), a.clone(), Some("*do* it")),
        between("fake-1", b.clone(), chat.clone(), Some("done")),
        between("fake-1", json!("gone"), chat.clone(), Some("hello")),
        between("fake-1", chat.clone(), json!("gone"), None),
        between("fake-1", b.clone(), chat.clone(), Some(" \n")),
        between("a", chat, a.clone(), Some("*do* it")),
        between("a", a, b.clone(), Some("you do it")),
        between("a", json!("x"), json!("y"), Some("whose")),
        piece("a", "user_message_chunk", "The user: yes"),
    ];
    room.does(&script.concat());
    let expected = [
        "To the subagent One",
        "From the subagent the chat",
        "From another session",
        "To another session -",
        "From the subagent the chat -",
    ];
    assert_eq!(room.headings(), expected);
    // The prompt is the first, and the texts are under the headings.
    let all = room.copy_all();
    assert!(all.ends_with("do it\n\ndone\n\nhello"), "{all}");
    for drawn in [
        "agent-heading-1",
        "agent-message-1-1",
        "agent-heading-empty-4",
    ] {
        assert!(room.is_drawn(drawn), "{drawn}");
    }
    assert!(!room.is_drawn("agent-heading-empty-1"));

    // The line leads to the one it names, and one that names none leads nowhere.
    room.click("agent-heading-3");
    assert_eq!(room.is_read(), None);
    room.click("agent-heading-1");
    assert_eq!(room.is_read().unwrap(), "One");
    let expected = [
        "From the agent in the chat",
        "To the subagent the chat",
        "Between two sessions",
    ];
    assert_eq!(room.headings(), expected);
    let voices = |chat: &Chat| {
        let entries = chat.seen().unwrap().conversation().entries().iter();
        entries.map(|it| voice_of(it.kind())).collect::<Vec<_>>()
    };
    let session = Some(Voice::Session);
    let expected = [session, session, session, Some(Voice::ToldOfYou)];
    assert_eq!(room.chat(voices).unwrap(), expected);
    // What is said to be of a user there is of nobody who wrote it here.
    assert!(room.is_drawn("agent-told-3"));
    let of = room.panel.read_with(room.cx, |it, _| it.messages.of());
    assert_eq!(who_wrote(of), "The agent says it was told:");
    assert_eq!(who_wrote((of.0, None)), "The agent says you wrote:");
    room.click("agent-heading-1");
    assert_eq!(room.is_read().unwrap(), "the chat");
    // To the chat, as it is of all of them.
    room.go_to(0);
    room.click("agent-heading-0");
    assert_eq!(room.is_read(), None);
    assert!(room.has_prompt_the_keyboard());
    // One that was let go is not the chat, nor is there a way to it.
    let agent_chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    agent_chat.update(room.cx, |it, cx| it.let_go_of_subagents(cx));
    let expected = [
        "To another session",
        "From another session",
        "From another session",
        "To another session -",
        "From another session -",
    ];
    assert_eq!(room.headings(), expected);
    let gone = room.chat(|it| in_words(it.linked("a"))).unwrap();
    assert_eq!(gone, "About a session that is not here");
}

#[gpui::test]
fn a_tool_call_leads_to_its_session_if_that_is_there(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-links", &[], cx);
    let about = json!([{"type": "session", "sessionId": "a"},
        {"type": "session", "sessionId": "gone"}]);
    room.does(&(named("a", "One", "running") + &tool("fake-1", "wait", about)));
    room.until_drawn("agent-linked-1-1");
    room.click("agent-linked-1-1");
    assert_eq!(room.is_read(), None);
    room.click("agent-linked-1-0");
    assert_eq!(room.is_read().unwrap(), "One");
    let linked = |it: &Chat| ["a", "gone", "fake-1"].map(|id| in_words(it.linked(id)));
    let expected = [
        "About the subagent One",
        "About a session that is not here",
        "About the chat",
    ];
    assert_eq!(room.chat(linked).unwrap(), expected);
}

#[gpui::test]
fn how_many_are_not_shown_is_no_link(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-many-links", &[], cx);
    let about = vec![json!({"type": "session", "sessionId": "a"}); 70];
    room.does(&(named("a", "One", "running") + &tool("fake-1", "wait", json!(about))));
    room.until_drawn("agent-linked-1-59");
    assert!(!room.is_drawn("agent-linked-1-60"));
}

#[gpui::test]
fn the_second_of_two_clicks_does_not_go_back(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-twice", &[], cx);
    let (chat, a) = (json!("fake-1"), json!("a"));
    let script = [
        named("a", "One", "running"),
        between("fake-1", chat.clone(), a.clone(), Some("do it")),
        between("a", chat, a, Some("do it")),
        // So that the line of the one is where that of the other was.
        says("a", "x"),
    ];
    room.does(&script.concat());
    let there = room.cx.debug_bounds("agent-heading-1").unwrap();
    room.go_to(0);
    let back = room.cx.debug_bounds("agent-heading-0").unwrap();
    room.cx.simulate_keystrokes("escape");
    room.cx.run_until_parked();
    let both = there.intersect(&back);
    assert!(both.size.height > px(4.0), "{there:?} {back:?}");
    let (position, button) = (both.center(), MouseButton::Left);
    for click_count in [1, 2] {
        let modifiers = Modifiers::default();
        room.cx.simulate_event(gpui::MouseDownEvent {
            position,
            button,
            modifiers,
            click_count,
            first_mouse: false,
        });
        room.cx.simulate_event(gpui::MouseUpEvent {
            position,
            button,
            modifiers,
            click_count,
        });
        assert_eq!(room.is_read().unwrap(), "One");
    }
}

#[gpui::test]
fn what_the_chat_asks_meanwhile_is_said_and_not_answered_from_there(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-asks", &[], cx);
    room.does(&(named("a", "One", "running") + &asks("a")));
    assert!(room.is_drawn_now("agent-answer-0"));
    room.go_to(0);
    // What the subagent asks is answered in the chat too.
    assert!(room.is_drawn(ASKS));
    assert_eq!(room.chat(|it| it.seen_tool(0).is_asked), Some(true));
    let ask = json!({"toolCallId": "t", "title": "Run it"});
    room.start_doing(&format!("also {ask}\nhold"));
    room.until_waits_for(2);
    room.let_pass(HALF_SECOND);
    assert!(!room.is_drawn_now("agent-answer-0") && room.has_messages_the_keyboard());
    room.cx.dispatch_action(ShowAgents);
    assert!(room.has_messages_the_keyboard());
    let can_answer = |room: &mut Room| room.panel.read_with(room.cx, |it, cx| it.can_answer(cx));
    assert!(can_answer(&mut room));
    // The key that goes back is for nothing that is there, and nor is the next.
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_prompt_the_keyboard() && !can_answer(&mut room));
    room.let_pass(HALF_SECOND);
    assert!(can_answer(&mut room) && room.is_drawn_now("agent-answer-0"));
    assert_eq!(room.waiting(), 2);
    room.go_to(0);
    room.click(ASKS);
    assert_eq!(room.is_read(), None);

    // What says it in the status bar goes to the question, which is as new then.
    room.go_to(0);
    room.let_pass(HALF_SECOND);
    room.click("agent-status");
    assert_eq!(room.is_read(), None);
    let has_keyboard = |it: &mut AgentsPanel, window: &mut Window, _: &mut Context<_>| {
        it.question_focus.is_focused(window)
    };
    assert!(room.panel.update_in(room.cx, has_keyboard) && !can_answer(&mut room));

    // And it is new when the subagent went by itself.
    room.go_to(0);
    room.let_pass(HALF_SECOND);
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.let_go_of_subagents(cx));
    room.click("agent-answer-0");
    assert_eq!((room.is_read(), room.waiting()), (None, 1));
}

#[gpui::test]
fn what_is_done_with_the_chat_is_done_where_it_is_seen(cx: &mut TestAppContext) {
    let mode = json!({"id": "m", "name": "Mode", "category": "mode", "type": "select",
        "currentValue": "x", "options": [{"value": "x", "name": "X"}, {"value": "y", "name": "Y"}]});
    let options = format!("--options={}", json!({"configOptions": [mode]}));
    let mut room = open_chat("reading-commands", &[&options], cx);
    let usage = json!({"sessionUpdate": "usage_update", "used": 1, "size": 2});
    room.does(&(named("a", "One", "running") + &format!("update {usage}\n")));
    let is_open = |room: &mut Room| {
        let is_open = |it: &AgentsPanel| (it.selectors.choosing.is_some(), it.is_usage_open);
        room.panel.read_with(room.cx, |it, _| is_open(it))
    };
    room.go_to(0);
    room.cx.dispatch_action(ChangeAgentOptions);
    assert_eq!((room.is_read(), is_open(&mut room)), (None, (true, false)));
    room.cx.simulate_keystrokes("escape");
    assert!(room.has_prompt_the_keyboard());
    // It is shown, also if it was before: nobody saw it.
    for _ in 0..2 {
        room.go_to(0);
        room.cx.dispatch_action(ShowAgentUsage);
        assert_eq!((room.is_read(), is_open(&mut room)), (None, (false, true)));
    }
    room.cx.dispatch_action(ShowAgentUsage);
    assert_eq!(is_open(&mut room), (false, false));
}

#[gpui::test]
fn the_code_of_the_chat_is_coloured_also_while_a_subagent_is_read(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-colours", &[], cx);
    let code = says("fake-1", "```rust\nfn a() {}\n```");
    room.does(&(code + &named("a", "One", "running")));
    let read = room.read();
    room.go_to(0);
    room.cx
        .update(|_, cx| cx.set_global(CodeHighlighter(|_, _| None)));
    room.cx.simulate_keystrokes("escape");
    room.cx.run_until_parked();
    assert!(room.read() > read);
}

#[gpui::test]
fn one_that_ends_fails_or_goes_while_it_is_read_is_said(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-ends", &[], cx);
    let failed = json!({"state": {"state": "idle", "stopReason": "error",
        "error": {"code": 1, "message": "no more"}}});
    let script = [
        named("a", "One", "running"),
        tool("a", "t", json!([])),
        told("fake-1", "b", failed),
        tool("b", "t", json!([])),
    ];
    room.does(&script.concat());
    room.go_to(1);
    // It will not go on with that.
    assert_eq!(room.chat(|it| it.seen_tool(0).is_given_up), Some(true));
    let problem = room.problem_of_read().unwrap();
    assert!(problem.starts_with("It failed.") && problem.contains("no more"));
    assert!(room.is_drawn("agent-read-problem"));
    room.go_to(0);
    assert_eq!(room.problem_of_read(), None);
    let is_given_up = |it: &Chat| it.seen_tool(0).is_given_up;
    assert_eq!(room.chat(is_given_up), Some(false));
    assert_eq!(room.chat(Chat::is_seen_going), Some(true));
    room.start_doing("exit");
    // Until all is heard of its end: what is still to come would bring back those let go of below.
    room.until_chat("its end", |it| {
        let problem = it.problem();
        problem.is_some_and(|it| it.text.contains("exited with code"))
    });
    assert_eq!(room.state(), Some(ChatState::Over));
    assert_eq!(room.is_read().unwrap(), "One");
    assert_eq!(room.chat(is_given_up), Some(true));
    assert_eq!(room.chat(Chat::is_seen_going), Some(false));
    let problem = room.problem_of_read().unwrap();
    assert_eq!(problem, "The fake is over. The chat says why.");

    let holds_aside = |room: &mut Room| {
        let is_there = |it: &AgentsPanel| it.children.aside.is_some();
        room.panel.read_with(room.cx, |it, _| is_there(it))
    };
    assert!(holds_aside(&mut room));

    // Let go of: the chat is there again, and what is typed is for nobody.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    chat.update(room.cx, |it, cx| it.let_go_of_subagents(cx));
    assert_eq!(room.is_read(), None);
    assert!(room.is_the_keyboard_loose());
    // It can be left as before, and started again with one that is not read.
    room.click("agent-start-again");
    room.until(ChatState::Ready);
    room.does(&script[0]);
    room.go_to(0);
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::leave));
    room.cx.run_until_parked();
    assert!(room.is_the_keyboard_loose() && !holds_aside(&mut room));
}

#[gpui::test]
fn the_one_that_is_read_does_not_make_room_for_others(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-kept", &[], cx);
    let some = |numbers: std::ops::Range<usize>| -> String {
        let all = numbers.map(|it| named(&format!("s{it}"), &format!("Name {it}"), "idle"));
        all.collect()
    };
    room.does(&some(0..1000));
    // The one that would go first.
    room.go_to(0);
    room.does(&some(1000..1002));
    assert_eq!(room.is_read().as_deref(), Some("Name 0"));
    assert_eq!(room.problem_of_read(), None);
    let names = |room: &mut Room| room.chat(|it| it.subagents()[1].name().text.to_string());
    assert_eq!(names(&mut room).as_deref(), Some("Name 3"));

    // Not any more when it was left. If the agent speaks of it again, its start is missing.
    room.cx.simulate_keystrokes("escape");
    assert_eq!(room.is_read(), None);
    room.does(&some(1002..1003));
    assert_eq!(names(&mut room).as_deref(), Some("Name 4"));
    room.does(&says("s0", "I am here again."));
    let all = room.chat(|it| {
        it.subagents()
            .iter()
            .map(|it| it.name().text.to_string())
            .collect()
    });
    let all: Vec<String> = all.unwrap();
    room.go_to(all.iter().position(|it| it == "Name 0").unwrap());
    let problem = room.problem_of_read().unwrap();
    assert!(problem.contains("The start is missing"), "{problem}");
}

#[gpui::test]
fn one_that_is_not_there_is_not_opened_when_it_comes(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-later", &[], cx);
    // As in the next chat, so that its key is the same there.
    room.does(&named("a", "One", "idle"));
    room.does(&named("b", "Two", "idle"));
    let second = room.chat(|it| it.subagents()[1].key).unwrap();
    room.panel
        .update(room.cx, |it, cx| it.chat.update(cx, AgentChat::start_again));
    room.until(ChatState::Ready);
    room.does(&named("a", "One", "idle"));
    room.panel.update_in(room.cx, |it, window, cx| {
        it.go_to_session(second, window, cx);
    });
    assert_eq!(room.is_read(), None);
    room.does(&named("b", "Two", "idle"));
    assert_eq!(room.chat(|it| it.subagents()[1].key), Some(second));
    assert_eq!(room.is_read(), None);
}

#[gpui::test]
fn what_comes_is_drawn_where_it_is_read_and_the_end_is_followed(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-follows", &[], cx);
    let script = [
        named("a", "One", "running"),
        says("a", &many_lines("one")),
        says("fake-1", &many_lines("chat")),
    ];
    room.does(&script.concat());
    room.go_to(0);
    assert!(room.is_at_end() && room.top().0 > 0);
    let rows = |room: &mut Room| {
        let count = |it: &AgentsPanel| it.messages.list().item_count();
        room.panel.read_with(room.cx, |it, _| count(it))
    };
    let before = rows(&mut room);
    room.does(&says("a", "still").repeat(30));
    room.does(&tool("a", "t", json!([])));
    assert!(rows(&mut room) > before && room.is_at_end());
    // Not when it is read further up.
    room.scroll_to(0);
    room.does(&says("a", &many_lines("more")));
    assert_eq!(room.top(), (0, px(0.0)));
    assert!(rows(&mut room) > before + 1);

    // What the chat writes meanwhile draws nothing, and what the one that is read writes does.
    let drawn = Rc::new(Cell::new(0));
    let count = drawn.clone();
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    room.cx.update(|_, cx| {
        cx.observe(&chat, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    let drawn_for = |room: &mut Room, change: gpui::Entity<AgentChat>, own: bool| {
        let before = drawn.get();
        change.update(room.cx, |it, cx| it.hear_entry(own, 0, cx));
        room.cx.run_until_parked();
        drawn.get() > before
    };
    assert!(!drawn_for(&mut room, chat.clone(), true));
    assert!(drawn_for(&mut room, chat.clone(), false));
    room.cx.simulate_keystrokes("escape");
    assert!(drawn_for(&mut room, chat.clone(), true));
    assert!(!drawn_for(&mut room, chat.clone(), false));
    // The rows are not made again for what is written.
    chat.update(room.cx, |it, cx| it.let_go_of_subagents(cx));
    drawn_for(&mut room, chat, true);
    assert_eq!(room.chat(Chat::has_subagents_at_work), Some(false));
}

#[gpui::test]
fn what_came_out_of_a_tool_is_of_the_conversation_it_was_made_for(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-tools", &[], cx);
    // The tool is the second entry of both.
    let folder = json!({"title": "One", "cwd": "/elsewhere", "state": {"state": "running"}});
    let script = [
        told("fake-1", "a", folder),
        says("a", "one"),
        tool("a", "t", change("/elsewhere/a.rs", "of one")),
        tool("fake-1", "t", change("b.rs", "of the chat")),
    ];
    let work = room.work();
    let of = |it: &AgentsPanel| {
        let parts = |it: &crate::agent_tool_parts::Tool| {
            let path = it.parts.first()?.file.as_ref()?.path.clone();
            Some(path.display().to_string())
        };
        it.messages.tool(1).and_then(parts)
    };
    // It is made after the subagent is opened, and that of the subagent after that is left.
    room.start_doing(&script.concat());
    room.until(ChatState::Ready);
    room.go_to(0);
    room.until_drawn("agent-file-1-0");
    room.let_pass(HALF_SECOND);
    let shown = |room: &mut Room| {
        let panel = room.panel.clone();
        wait_until(&room.workspace, "the parts", room.cx, &|cx| {
            panel.read_with(cx, |it, _| of(it)).is_some()
        });
        let shown = |it: &AgentsPanel, cx: &App| (of(it).unwrap(), it.folder(cx));
        room.panel.read_with(room.cx, shown)
    };
    assert_eq!(
        shown(&mut room),
        ("/elsewhere/a.rs".into(), "/elsewhere".into())
    );
    room.cx.simulate_keystrokes("escape");
    assert_eq!(shown(&mut room), ("b.rs".into(), work));

    // Another content, which is on its way when the other conversation is opened.
    room.let_pass(HALF_SECOND);
    room.panel.update_in(room.cx, |it, window, cx| {
        let chat = it.chat.read(cx).chat().unwrap();
        let mut call = tool_call(chat.session().unwrap(), 1).unwrap().clone();
        call.content = [ToolContent::Diff {
            path: "c.rs".into(),
            old: None,
            new: "again".into(),
        }]
        .into();
        it.messages.tool_mut(1).unwrap().follow(&call);
        it.work_out_tools(cx);
        let key = it.rows(cx)[0].key;
        it.go_to_session(key, window, cx);
    });
    room.let_pass(HALF_SECOND);
    assert_eq!(shown(&mut room).0, "/elsewhere/a.rs");
    room.panel.read_with(room.cx, |it, _| {
        let tool = it.children.aside.as_ref().unwrap().tool(1).unwrap();
        let file = tool.parts[0].file.as_ref().unwrap();
        assert_eq!(file.path.display().to_string(), "c.rs");
        assert!(tool.making.is_none());
    });
}

#[gpui::test]
fn a_prompt_that_is_sent_does_not_move_the_one_that_is_read(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-sent", &[], cx);
    let script = [
        named("a", "One", "running"),
        says("a", &many_lines("one")),
        says("fake-1", &many_lines("chat")),
    ];
    room.does(&script.concat());
    room.scroll_to(0);
    room.panel.update_in(room.cx, |it, window, cx| {
        it.send_text("hello".into(), Vec::new(), cx);
        let key = it.rows(cx)[0].key;
        it.go_to_session(key, window, cx);
    });
    // It was drawn, and the prompt is still on its way.
    room.panel.update(room.cx, |it, _| {
        assert!(it.messages.list().item_count() > 0);
        it.messages.list().scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: px(0.0),
        });
    });
    assert_eq!(room.chat(|it| it.state()), Some(ChatState::Ready));
    room.until(ChatState::Ready);
    assert_eq!(room.top(), (0, px(0.0)));
    room.cx.simulate_keystrokes("escape");
    room.cx.run_until_parked();
    assert!(room.is_at_end());
}

#[gpui::test]
fn it_goes_with_the_panel_to_its_own_window(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-window", &[], cx);
    room.does(&named("a", "One", "running"));
    room.go_to(0);
    room.workspace.update_in(room.cx, |it, window, cx| {
        it.pop_out_dock(PanelDock::Secondary, window, cx);
    });
    assert_eq!(room.is_read().unwrap(), "One");
    let own = room
        .workspace
        .read_with(room.cx, |it, _| it.dock_window(PanelDock::Secondary));
    let mut own = gpui::VisualTestContext::from_window(own.unwrap(), room.cx);
    own.dispatch_action(ShowAgents);
    own.run_until_parked();
    assert!(own.debug_bounds("agent-read").is_some());
    own.simulate_keystrokes("escape");
    assert_eq!(room.is_read(), None);
}

#[gpui::test]
fn that_the_agent_asks_is_seen_whole_in_a_narrow_panel(cx: &mut TestAppContext) {
    let path = std::env::var("PATH").unwrap();
    let mut room = open_with_agents("reading-long", cx, |it, cx| {
        let mut one = agent("fake", &[]);
        one.name = "An agent whose name is rather long".into();
        it.pretend(one, found(), &path, cx);
    });
    room.let_pass(HALF_SECOND);
    room.trust();
    room.click("agent-acme-fake");
    room.until(ChatState::Ready);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.does(&named("a", "One", "running"));
    room.go_to(0);
    let ask = json!({"toolCallId": "t", "title": "Run it"});
    room.start_doing(&format!("also {ask}\nhold"));
    room.until_drawn(ASKS);
    assert!(room.cx.debug_bounds(ASKS).unwrap().size.height > px(30.0));
}

#[gpui::test]
fn all_of_its_name_is_over_it_in_a_narrow_panel(cx: &mut TestAppContext) {
    let mut room = open_chat("reading-narrow", &[], cx);
    let long = "A long name that goes on ".repeat(6);
    let deep: String = (1..31)
        .map(|it| {
            told(
                &format!("s{}", it - 1),
                &format!("s{it}"),
                json!({"title": "Deep"}),
            )
        })
        .collect();
    let task = between("fake-1", json!("fake-1"), json!("s0"), Some("do it"));
    let script = named("s0", &format!("{long}\u{202e}end"), "requires_action") + &deep + &task;
    room.does(&script);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    room.cx.run_until_parked();
    let heading = room.cx.debug_bounds("agent-heading-1").unwrap();
    assert!(heading.size.height < px(30.0), "{heading:?}");
    room.go_to(0);
    let name = room.is_read().unwrap();
    assert!(name.len() > 100 && name.ends_with("\u{fffd}end"), "{name}");
    let mut bounds = |name| room.cx.debug_bounds(name).unwrap();
    let (over, state) = (bounds("agent-read"), bounds("agent-subagent-state-read"));
    assert!(state.right() <= over.right() && over.size.width <= px(220.0));
    assert!(over.size.height > px(60.0));
    // One that is far down is set in no further than there is room.
    room.click(LINE);
    let list = room.cx.debug_bounds(LIST).unwrap();
    room.cx.simulate_keystrokes("end");
    let state = room.cx.debug_bounds("agent-subagent-state-30").unwrap();
    assert!(state.right() <= list.right());
}
