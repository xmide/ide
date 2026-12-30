//! What a subagent asks is answered in the chat, for that one alone.

use xm_agents::{Asked, EntryKind};

use super::*;
use crate::agent_request::Part;

const HALF_SECOND: Duration = Duration::from_millis(500);
const ASKER: &str = "agent-question-asker";

/// The one with which `of` asks whether it may do `title`: a yes is `yes-<of>`.
fn wants(of: &str, title: &str) -> String {
    let yes = |kind: &str, id: String| json!({"optionId": id, "name": "Yes", "kind": kind});
    let options = [
        yes("allow_once", format!("yes-{of}")),
        yes("allow_always", format!("always-{of}")),
    ];
    let ask = json!({"sessionId": of, "toolCallId": title, "title": title, "kind": "execute",
        "options": options});
    format!("also {ask}\n")
}

impl Room<'_> {
    pub(super) fn open_row(&mut self, at: usize) {
        self.panel.update_in(self.cx, |it, window, cx| {
            let key = it.rows(cx)[at].key;
            it.go_to_session(key, window, cx);
        });
        self.cx.run_until_parked();
    }

    pub(super) fn until_waits_for(&mut self, count: usize) {
        let panel = self.panel.clone();
        wait_until(&self.workspace, "what is asked", self.cx, &|cx| {
            let chat = panel.read_with(cx, |it, _| it.chat.clone());
            chat.read_with(cx, |it, _| it.chat().map(Chat::waiting)) == Some(count)
        });
        self.cx.run_until_parked();
    }

    /// Whose question is drawn, and what it says.
    fn question(&mut self) -> (Option<String>, String) {
        self.cx.run_until_parked();
        self.panel.read_with(self.cx, |it, cx| {
            let question = it.question.as_ref().unwrap();
            let chat = it.chat.read(cx).chat().unwrap();
            let asker = chat.asker(chat.asked_first().unwrap());
            let asker = asker.map(|(key, _)| {
                let heading = chat.asked_by(key);
                format!("{} {}", heading.words, heading.other.unwrap().1.text)
            });
            let said = |part: &Part| {
                let quotes: Vec<_> = part.quotes.iter().map(|it| it.text.to_string()).collect();
                format!("{}: {}", part.label, quotes.join("|"))
            };
            let said: Vec<_> = question.request().parts.iter().map(said).collect();
            (asker, said.join("; "))
        })
    }

    /// How many times the agent heard this, which it says then.
    fn heard(&mut self, answer: &str) -> usize {
        let count = |it: &Chat| {
            let entries = it.session().unwrap().conversation().entries().iter();
            let said = entries.filter_map(|it| match it.kind() {
                EntryKind::Message(it) if !it.sent => Some(format!("{:?}", it.content)),
                _ => None,
            });
            said.map(|it| it.matches(answer).count()).sum()
        };
        self.chat(count).unwrap()
    }

    fn until_heard(&mut self, answer: &str) {
        for _ in 0..500 {
            self.cx.run_until_parked();
            if self.heard(answer) > 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{answer} was not heard");
    }

    fn has_question_the_keyboard(&mut self) -> bool {
        self.panel.update_in(self.cx, |it, window, _| {
            it.question_focus.is_focused(window)
        })
    }
}

#[gpui::test]
fn each_question_is_answered_for_the_one_that_asks_in_the_order_they_came(cx: &mut TestAppContext) {
    let mut room = open_chat("asking-order", &[], cx);
    let elsewhere = json!({"title": "Two", "cwd": "/elsewhere",
        "state": {"state": "running"}});
    let script = [
        named("a", "One", "running"),
        told("fake-1", "b", elsewhere),
        wants("b", "ls b"),
        wants("a", "ls a"),
        wants("fake-1", "ls"),
        wants("b", "ls again"),
        "hold".into(),
    ];
    room.start_doing(&script.concat());
    room.until_waits_for(4);
    let by = |name: &str| Some(format!("Asked by the subagent {name}"));
    let words = "In the words of the agent";
    let elsewhere = "It works in another folder than the chat: /elsewhere";
    let of_b = |what: &str| (by("Two"), format!("{elsewhere}; {words}: {what}"));
    assert_eq!(room.question(), of_b("ls b"));
    assert!(room.is_drawn(ASKER) && room.is_drawn("agent-question-for-whom"));
    let badge = |it: &mut Workspace, cx: &mut Context<Workspace>| it.agent_questions(cx);
    assert_eq!(room.workspace.update(room.cx, badge), 4);
    // Not before it was there for a while, nor when the next is in its place.
    room.click("agent-answer-0");
    assert_eq!(room.waiting(), 4);
    room.let_pass(HALF_SECOND);
    room.click("agent-answer-0");
    room.click("agent-answer-0");
    room.until_heard("yes-b");
    assert_eq!(room.waiting(), 3);
    assert_eq!(room.question(), (by("One"), format!("{words}: ls a")));
    room.let_pass(HALF_SECOND);
    room.click("agent-answer-1");
    room.until_heard("always-a");
    // That of the chat is as ever.
    assert_eq!(room.question(), (None, format!("{words}: ls")));
    assert_eq!(room.chat(|it| it.answers.len()), Some(2));
    room.let_pass(HALF_SECOND);
    room.click("agent-answer-0");
    room.until_heard("yes-fake-1");
    assert_eq!(room.chat(|it| it.answers.len()), Some(3));
    assert_eq!(room.question(), of_b("ls again"));
    assert_eq!(["yes-a", "always-b"].map(|it| room.heard(it)), [0, 0]);

    // With the keyboard, after the prompt was answered too.
    let stop = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    assert_eq!(room.subagents(), ["One: Running", "Two: Needs you"]);
    room.cx.dispatch_action(ShowAgents);
    room.let_pass(HALF_SECOND);
    room.cx.simulate_keystrokes("down enter");
    assert_eq!(room.waiting(), 0);
    // At once, and not when the agent says something.
    assert_eq!(room.subagents(), ["One: Running", "Two: Running"]);
    stop.update(room.cx, AgentChat::stop);
    room.until(ChatState::Ready);
    room.does(&wants("a", "later"));
    room.let_pass(HALF_SECOND);
    assert_eq!(room.question().0, by("One"));
}

#[gpui::test]
fn what_was_answered_is_said_with_the_tool_call_of_the_one_that_asked(cx: &mut TestAppContext) {
    const ANSWERED: &str = "agent-answered-1";
    let mut room = open_chat("asking-answered", &[], cx);
    let answer = |room: &mut Room| room.chat(|it| it.seen_tool(1).answer).unwrap();
    let in_a = |mut said: Value, kind: &str| {
        said["sessionUpdate"] = kind.into();
        format!("in a {said}\n")
    };
    let hello = json!({"content": {"type": "text", "text": "Hello"}});
    // The tool call is the second entry in the chat, after the prompt, and in the subagent.
    let ask = |of: &str, name: &str| {
        let ask = json!({"sessionId": of, "toolCallId": "t", "title": "Run it", "kind": "execute",
            "options": [{"optionId": name, "name": name, "kind": "allow_once"}]});
        format!("also {ask}\n")
    };
    let script = [
        ask("fake-1", "For the chat"),
        named("a", "One", "running"),
        in_a(hello, "agent_message_chunk"),
        ask("a", "For One"),
    ];
    room.start_doing(&(script.concat() + "hold"));
    room.until_waits_for(2);
    room.let_pass(HALF_SECOND);
    room.click("agent-answer-0");
    room.until_waits_for(1);
    assert_eq!(answer(&mut room).unwrap(), "For the chat");
    assert!(room.is_drawn_now(ANSWERED));
    // Nothing was answered to the subagent yet.
    room.open_row(0);
    assert_eq!(answer(&mut room), None);
    assert!(!room.is_drawn_now(ANSWERED));
    room.click("agent-chat-asks");
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    let state = chat.update(room.cx, |it, cx| {
        let Some(Asked::Permission(asked)) = it.chat().unwrap().asked_first() else {
            panic!("nothing is asked");
        };
        it.answer(asked.id, 0, cx);
        it.chat().unwrap().subagents()[0].state.0
    });
    // At once, and not when the agent says something.
    assert_eq!(state, "Running");
    room.until_waits_for(0);
    assert_eq!(answer(&mut room).unwrap(), "For the chat");
    room.open_row(0);
    assert_eq!(answer(&mut room).unwrap(), "For One");
    assert!(room.is_drawn_now(ANSWERED));

    // It is there while the tool goes on, and not when the entry says something else.
    chat.update(room.cx, AgentChat::stop);
    room.until(ChatState::Ready);
    let done = json!({"toolCallId": "t", "status": "completed"});
    room.does(&in_a(done, "tool_call_update"));
    assert_eq!(answer(&mut room).unwrap(), "For One");
    let other = json!({"toolCallId": "t", "title": "Run another"});
    room.does(&in_a(other, "tool_call_update"));
    assert_eq!(answer(&mut room), None);
    assert!(!room.is_drawn_now(ANSWERED));
    assert_eq!(room.chat(|it| it.answers.len()), Some(1));
}

#[gpui::test]
fn who_is_asked_while_a_subagent_is_read_is_led_to_the_question(cx: &mut TestAppContext) {
    let mut room = open_chat("asking-read", &[], cx);
    room.does(&(named("a", "One", "running") + &wants("a", "ls")));
    room.open_row(0);
    room.click("agent-chat-asks");
    assert!(room.is_drawn(ASKER) && room.chat(|it| it.open_subagent().is_none()).unwrap());
    // What asks is seen from the question.
    room.click(ASKER);
    assert!(room.chat(|it| it.open_subagent().is_some()).unwrap());
    room.click("agent-status");
    assert!(room.chat(|it| it.open_subagent().is_none()).unwrap());
    assert!(room.has_question_the_keyboard());
    // It went with the one that asked: the next key is for nothing.
    let chat = room.panel.read_with(room.cx, |it, _| it.chat.clone());
    room.let_pass(HALF_SECOND);
    chat.update(room.cx, |it, cx| it.let_go_of_subagents(cx));
    room.cx.run_until_parked();
    assert_eq!(room.waiting(), 0);
    assert!(room.is_the_keyboard_loose());
    room.cx.simulate_keystrokes("down enter");
    assert_eq!(room.heard("yes-a"), 0);
}

#[gpui::test]
fn pages_and_forms_of_a_subagent_are_answered_for_it(cx: &mut TestAppContext) {
    let mut room = open_chat("asking-page", &[], cx);
    let page = json!({"sessionId": "a", "mode": "url", "elicitationId": "e",
        "url": "https://example.com", "message": "Look"});
    let form = json!({"sessionId": "a", "mode": "form", "message": "Say",
        "requestedSchema": {"type": "object", "properties": {"n": {"type": "string"}}}});
    let script = format!(
        "{}also-elicit {page}\nalso-elicit {form}\n{}",
        named("a", "One", "running"),
        wants("a", "")
    );
    room.does(&script);
    for (answer, heard, left) in [
        ("agent-answer-0", "decline", 2),
        ("agent-answer-2", "accept", 1),
    ] {
        assert_eq!(room.question().0.unwrap(), "Asked by the subagent One");
        room.let_pass(HALF_SECOND);
        room.click(answer);
        room.until_heard(heard);
        assert_eq!(room.waiting(), left);
    }
    // One that says nothing says so, also from another folder.
    let elsewhere = json!({"cwd": "/elsewhere"});
    room.let_pass(HALF_SECOND);
    room.click("agent-answer-0");
    room.does(&(told("fake-1", "a", elsewhere) + &wants("a", "")));
    let is_empty = |it: &AgentsPanel| it.question.as_ref().unwrap().request().is_empty();
    assert!(room.question().1.contains("/elsewhere"));
    assert!(room.panel.read_with(room.cx, |it, _| is_empty(it)));
}

#[gpui::test]
fn a_question_is_new_when_the_folder_it_is_about_is_another(cx: &mut TestAppContext) {
    let mut room = open_chat("asking-moved", &[], cx);
    room.does(&(named("a", "One", "running") + &wants("a", "rm -rf build")));
    room.let_pass(HALF_SECOND);
    room.does(&told("fake-1", "a", json!({"cwd": "/elsewhere"})));
    assert!(room.question().1.contains("/elsewhere"));
    room.click("agent-answer-0");
    assert_eq!(room.waiting(), 1);
    room.let_pass(HALF_SECOND);
    room.click("agent-answer-0");
    assert_eq!(room.waiting(), 0);
}

#[gpui::test]
fn whose_question_it_is_is_seen_whole_in_a_narrow_panel(cx: &mut TestAppContext) {
    let mut room = open_chat("asking-narrow", &[], cx);
    room.workspace.update(room.cx, |it, cx| {
        it.secondary_dock.resize(px(220.0));
        cx.notify();
    });
    let name = "Look at the files of the project, and take out the old ones";
    room.does(&(named("a", name, "running") + &wants("a", "ls")));
    let bounds = |room: &mut Room, name| {
        room.cx.run_until_parked();
        room.cx.debug_bounds(name).unwrap()
    };
    assert!(bounds(&mut room, ASKER).size.height > px(60.0));
    // In a low window the answers have the room.
    room.cx.simulate_resize(gpui::size(px(1200.0), px(500.0)));
    assert!(bounds(&mut room, ASKER).size.height < px(30.0));
}
